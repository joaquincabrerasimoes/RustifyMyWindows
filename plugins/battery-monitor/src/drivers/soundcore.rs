// Anker Soundcore Bluetooth battery protocol.
// Protocol and per-model scales were verified against Oppzippy/OpenSCQ30 and
// live captures from a Soundcore Life Q30 (A3028, firmware 04.33).

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::bt_gate::Gate;
use crate::devices::PollContext;
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::rfcomm::{Guid, RfcommSocket};
use crate::util::tick_ms;

const SPP: Guid = Guid {
    data1: 0x00001101,
    data2: 0x0000,
    data3: 0x1000,
    data4: [0x80, 0x00, 0x00, 0x80, 0x5F, 0x9B, 0x34, 0xFB],
};

const FAST_PAIR: Guid = Guid {
    data1: 0xDF21FE2C,
    data2: 0x2515,
    data3: 0x4FDB,
    data4: [0x88, 0x86, 0xF1, 0x2C, 0x4D, 0x67, 0x92, 0x7C],
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct DevPropKey {
    fmtid: WinGuid,
    pid: u32,
}

#[repr(C)]
#[derive(Default)]
struct SpDevinfoData {
    cb_size: u32,
    class_guid: WinGuid,
    dev_inst: u32,
    reserved: usize,
}

const BT_PROPERTY_GUID: WinGuid = WinGuid {
    data1: 0x2BD67D8B,
    data2: 0x8BEB,
    data3: 0x48D5,
    data4: [0x87, 0xE0, 0x6C, 0xDA, 0x34, 0x28, 0x04, 0x0A],
};

const BT_DEVICE_ADDR: DevPropKey = DevPropKey {
    fmtid: BT_PROPERTY_GUID,
    pid: 1,
};

const BT_SERVICE_GUID: DevPropKey = DevPropKey {
    fmtid: BT_PROPERTY_GUID,
    pid: 2,
};

const IS_CONNECTED: DevPropKey = DevPropKey {
    fmtid: WinGuid {
        data1: 0x83DA6326,
        data2: 0x97A6,
        data3: 0x4088,
        data4: [0x94, 0x53, 0xA1, 0x92, 0x3F, 0x57, 0x3B, 0x29],
    },
    pid: 15,
};

const FRIENDLY_NAME: DevPropKey = DevPropKey {
    fmtid: WinGuid {
        data1: 0xA45C254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

const DEVPROP_TYPE_GUID: u32 = 0x000D;
const DEVPROP_TYPE_BOOLEAN: u32 = 0x0011;
const DEVPROP_TYPE_STRING: u32 = 0x0012;
const DIGCF_PRESENT: u32 = 0x00000002;
const DIGCF_ALLCLASSES: u32 = 0x00000004;

#[link(name = "setupapi", kind = "raw-dylib")]
unsafe extern "system" {
    #[link_name = "SetupDiGetClassDevsW"]
    fn setup_di_get_class_devs(
        class_guid: *const WinGuid,
        enumerator: *const u16,
        hwnd_parent: isize,
        flags: u32,
    ) -> isize;

    #[link_name = "SetupDiEnumDeviceInfo"]
    fn setup_di_enum_device_info(
        device_info_set: isize,
        member_index: u32,
        device_info_data: *mut SpDevinfoData,
    ) -> i32;

    #[link_name = "SetupDiGetDevicePropertyW"]
    fn setup_di_get_device_property(
        device_info_set: isize,
        device_info_data: *mut SpDevinfoData,
        property_key: *const DevPropKey,
        property_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: u32,
        required_size: *mut u32,
        flags: u32,
    ) -> i32;

    #[link_name = "SetupDiGetDeviceInstanceIdW"]
    fn setup_di_get_device_instance_id(
        device_info_set: isize,
        device_info_data: *mut SpDevinfoData,
        device_instance_id: *mut u16,
        device_instance_id_size: u32,
        required_size: *mut u32,
    ) -> i32;

    #[link_name = "SetupDiDestroyDeviceInfoList"]
    fn setup_di_destroy_device_info_list(device_info_set: isize) -> i32;
}

struct DeviceInfoSet(isize);

impl Drop for DeviceInfoSet {
    fn drop(&mut self) {
        unsafe {
            setup_di_destroy_device_info_list(self.0);
        }
    }
}

fn bthenum_devices() -> Option<DeviceInfoSet> {
    let enumerator: Vec<u16> = "BTHENUM".encode_utf16().chain(Some(0)).collect();
    let handle = unsafe {
        setup_di_get_class_devs(
            std::ptr::null(),
            enumerator.as_ptr(),
            0,
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        )
    };
    (handle != -1).then_some(DeviceInfoSet(handle))
}

fn device_property<const N: usize>(
    set: &DeviceInfoSet,
    device: &mut SpDevinfoData,
    key: &DevPropKey,
) -> Option<(u32, [u8; N])> {
    let mut property_type = 0u32;
    let mut bytes = [0u8; N];
    let size = u32::try_from(N).ok()?;
    let ok = unsafe {
        setup_di_get_device_property(
            set.0,
            device,
            key,
            &mut property_type,
            bytes.as_mut_ptr(),
            size,
            std::ptr::null_mut(),
            0,
        )
    };
    (ok != 0).then_some((property_type, bytes))
}

fn device_instance_id(set: &DeviceInfoSet, device: &mut SpDevinfoData) -> Option<String> {
    let mut units = [0u16; 512];
    let ok = unsafe {
        setup_di_get_device_instance_id(
            set.0,
            device,
            units.as_mut_ptr(),
            512,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let end = units.iter().position(|unit| *unit == 0)?;
    String::from_utf16(units.get(..end)?).ok()
}

fn property_guid(bytes: &[u8]) -> Option<Guid> {
    Some(Guid {
        data1: u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?),
        data2: u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?),
        data3: u16::from_le_bytes(bytes.get(6..8)?.try_into().ok()?),
        data4: bytes.get(8..16)?.try_into().ok()?,
    })
}

fn property_string(bytes: &[u8]) -> Option<String> {
    let mut units = Vec::new();
    for pair in bytes.chunks_exact(2) {
        let unit = u16::from_le_bytes([pair[0], pair[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16(&units).ok()
}

#[derive(Clone)]
struct SoundcoreDev {
    name: String,
    addr_text: String,
    addr: u64,
    services: Vec<Guid>,
}

#[derive(Clone, Copy, Default)]
struct Scale {
    max_level: i32,
    level_offset: i32,
    known: bool,
}

#[derive(Default)]
struct BatteryStatus {
    dual: bool,
    percent: Option<u8>,
    left: Option<u8>,
    right: Option<u8>,
    charging: bool,
    left_charging: bool,
    right_charging: bool,
}

#[derive(Default)]
struct CachedModel {
    scale: Scale,
    dual_hint: bool,
    probed: bool,
    last_percent: Option<u8>,
    last_charging: bool,
    last_dual: bool,
    last_left: Option<u8>,
    last_right: Option<u8>,
}

#[derive(Default)]
struct DriverState {
    gate: Gate<i32>,
    models: BTreeMap<u64, CachedModel>,
}

fn driver_state() -> &'static Mutex<DriverState> {
    static STATE: OnceLock<Mutex<DriverState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(DriverState::default()))
}

fn vendor_uuid(guid: &Guid) -> bool {
    guid.data1 == 0x0CF12D31
        && guid.data2 == 0xFAC3
        && guid.data3 == 0x4553
        && guid.data4.get(..5) == Some(&[0xBD, 0x80, 0xD6, 0x83, 0x2E][..])
        && guid.data4.get(5).is_some_and(|byte| byte & 0xF0 == 0x70)
}

fn lower_ascii(name: &str) -> String {
    name.chars()
        .map(|ch| if ch.is_ascii() { ch.to_ascii_lowercase() } else { '?' })
        .collect()
}

fn looks_like_soundcore(name: &str) -> bool {
    let lower = lower_ascii(name);
    [
        "soundcore", "anker",
        "life q20", "life q30", "life q35", "life tune", "life p3",
        "life a3", "life dot", "life note",
        "space q45", "space one", "space a40",
        "liberty ", "sport x10", "sport x20", "aerofit", "aeroclip",
        "vr p10", "sleep a10", "sleep a20",
    ]
    .iter()
    .any(|hint| lower.contains(hint))
}

fn find_connected_soundcore() -> Vec<SoundcoreDev> {
    let Some(set) = bthenum_devices() else {
        return Vec::new();
    };

    let mut vendor_services: BTreeMap<u64, Vec<Guid>> = BTreeMap::new();
    let mut index = 0u32;
    loop {
        let mut device = SpDevinfoData {
            cb_size: std::mem::size_of::<SpDevinfoData>() as u32,
            ..SpDevinfoData::default()
        };
        if unsafe { setup_di_enum_device_info(set.0, index, &mut device) } == 0 {
            break;
        }
        index += 1;

        let Some((guid_type, guid_bytes)) =
            device_property::<16>(&set, &mut device, &BT_SERVICE_GUID)
        else {
            continue;
        };
        if guid_type != DEVPROP_TYPE_GUID {
            continue;
        }
        let Some(service) = property_guid(&guid_bytes) else {
            continue;
        };
        if !vendor_uuid(&service) {
            continue;
        }

        let Some((addr_type, addr_bytes)) =
            device_property::<62>(&set, &mut device, &BT_DEVICE_ADDR)
        else {
            continue;
        };
        if addr_type != DEVPROP_TYPE_STRING {
            continue;
        }
        let Some(addr_text) = property_string(&addr_bytes) else {
            continue;
        };
        let Ok(addr) = u64::from_str_radix(&addr_text, 16) else {
            continue;
        };
        if addr != 0 {
            vendor_services.entry(addr).or_default().push(service);
        }
    }

    let mut found = Vec::new();
    let mut index = 0u32;
    loop {
        let mut device = SpDevinfoData {
            cb_size: std::mem::size_of::<SpDevinfoData>() as u32,
            ..SpDevinfoData::default()
        };
        if unsafe { setup_di_enum_device_info(set.0, index, &mut device) } == 0 {
            break;
        }
        index += 1;

        let Some(instance_id) = device_instance_id(&set, &mut device) else {
            continue;
        };
        if !instance_id
            .get(..12)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("BTHENUM\\DEV_"))
        {
            continue;
        }
        let Some(addr_text) = instance_id.get(12..24) else {
            continue;
        };
        let Ok(addr) = u64::from_str_radix(addr_text, 16) else {
            continue;
        };
        if addr == 0 {
            continue;
        }

        // Never page a device Windows does not report as connected.
        let Some((connected_type, connected_bytes)) =
            device_property::<1>(&set, &mut device, &IS_CONNECTED)
        else {
            continue;
        };
        if connected_type != DEVPROP_TYPE_BOOLEAN
            || connected_bytes.first().copied() == Some(0)
        {
            continue;
        }

        let Some((name_type, name_bytes)) =
            device_property::<510>(&set, &mut device, &FRIENDLY_NAME)
        else {
            continue;
        };
        if name_type != DEVPROP_TYPE_STRING {
            continue;
        }
        let Some(name) = property_string(&name_bytes) else {
            continue;
        };

        let mut services = vendor_services.get(&addr).cloned().unwrap_or_default();
        if services.is_empty() && !looks_like_soundcore(&name) {
            continue;
        }
        services.push(FAST_PAIR);
        services.push(SPP);
        found.push(SoundcoreDev {
            name,
            addr_text: addr_text.to_owned(),
            addr,
            services,
        });
    }

    found
}

fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

fn empty_request(group: u8, id: u8) -> [u8; 10] {
    let mut packet = [0x08, 0xEE, 0, 0, 0, group, id, 0x0A, 0, 0];
    packet[9] = checksum(&packet[..9]);
    packet
}

// Return the last valid matching packet in the accumulated input.
fn inbound_packet(data: &[u8], group: u8, id: u8) -> Option<Vec<u8>> {
    let mut found = None;
    let mut i = 0usize;
    while i + 10 <= data.len() {
        if data.get(i..i + 5) != Some(&[0x09, 0xFF, 0, 0, 1][..]) {
            i += 1;
            continue;
        }
        let Some(length_bytes) = data.get(i + 7..i + 9) else {
            break;
        };
        let length = usize::from(u16::from_le_bytes([
            *length_bytes.first()?,
            *length_bytes.get(1)?,
        ]));
        if !(10..=1024).contains(&length) || length > data.len() - i {
            i += 1;
            continue;
        }
        let Some(packet) = data.get(i..i + length) else {
            break;
        };
        if checksum(packet.get(..length - 1)?) != *packet.get(length - 1)? {
            i += 1;
            continue;
        }
        if packet.get(5) == Some(&group) && packet.get(6) == Some(&id) {
            found = Some(packet.get(9..length - 1)?.to_vec());
        }
        i += length;
    }
    found
}

fn scale_for_model_code(code: &str) -> Scale {
    if ["3005", "3062", "3388", "3876", "3957"].contains(&code) {
        return Scale { max_level: 10, level_offset: 1, known: true };
    }
    if code == "3959" {
        return Scale { max_level: 10, level_offset: 0, known: true };
    }
    if code == "3954" {
        return Scale { max_level: 100, level_offset: 0, known: true };
    }
    let bytes = code.as_bytes();
    if bytes.len() == 4
        && bytes.first() == Some(&b'3')
        && bytes.get(1..).is_some_and(|tail| tail.iter().all(u8::is_ascii_digit))
    {
        return Scale { max_level: 5, level_offset: 0, known: true };
    }
    Scale::default()
}

fn scale_from_name_lower(name: &str) -> Scale {
    if ["space one pro", "liberty 5", "aeroclip"]
        .iter()
        .any(|hint| name.contains(hint))
    {
        return Scale { max_level: 10, level_offset: 1, known: true };
    }
    if name.contains("liberty 4 pro") {
        return Scale { max_level: 100, level_offset: 0, known: true };
    }
    if name.contains("p30i") || name.contains("r50i nc") {
        return Scale { max_level: 10, level_offset: 0, known: true };
    }
    Scale::default()
}

fn is_dual_model_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    bytes.len() == 4
        && bytes.first() == Some(&b'3')
        && (bytes.get(1) == Some(&b'9')
            || ["3031", "3330", "3388", "3876"].contains(&code))
}

fn is_serial_at(body: &[u8], pos: usize) -> bool {
    let Some(serial) = body.get(pos..pos.saturating_add(16)) else {
        return false;
    };
    serial.first() == Some(&b'3')
        && serial.get(1..4).is_some_and(|part| part.iter().all(u8::is_ascii_digit))
        && serial.get(4..).is_some_and(|part| {
            part.iter()
                .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
        })
}

fn is_firmware_at(body: &[u8], pos: usize) -> bool {
    let Some(firmware) = body.get(pos..pos.saturating_add(5)) else {
        return false;
    };
    firmware.first().is_some_and(u8::is_ascii_digit)
        && firmware.get(1).is_some_and(u8::is_ascii_digit)
        && firmware.get(2) == Some(&b'.')
        && firmware.get(3).is_some_and(u8::is_ascii_digit)
        && firmware.get(4).is_some_and(u8::is_ascii_digit)
}

fn extract_model_code(body: &[u8]) -> Option<String> {
    for i in 0..=body.len().saturating_sub(21) {
        if !is_firmware_at(body, i) {
            continue;
        }
        let mut serial = i + 5;
        if is_firmware_at(body, serial) {
            serial += 5;
        }
        if is_serial_at(body, serial) {
            return String::from_utf8(body.get(serial..serial + 4)?.to_vec()).ok();
        }
    }
    for i in 0..=body.len().saturating_sub(16) {
        if i > 0
            && body.get(i - 1).is_some_and(|byte| {
                byte.is_ascii_digit() || *byte == b'.'
            })
        {
            continue;
        }
        if is_serial_at(body, i) {
            return String::from_utf8(body.get(i..i + 4)?.to_vec()).ok();
        }
    }
    None
}

fn raw_to_percent(raw: u8, scale: Scale) -> Option<u8> {
    if raw == 0xFF {
        return None;
    }
    if scale.known {
        let value = i32::from(raw) + scale.level_offset;
        if value < 0 || scale.max_level <= 0 {
            return None;
        }
        return Some((value * 100 / scale.max_level).clamp(0, 100) as u8);
    }
    match raw {
        0..=5 => Some(raw * 20),
        6..=10 => Some(raw * 10),
        11..=100 => Some(raw),
        _ => None,
    }
}

fn parse_battery_level(body: &[u8], scale: Scale, out: &mut BatteryStatus) -> bool {
    let Some(&first) = body.first() else {
        return false;
    };
    if body.len() == 1 {
        let Some(percent) = raw_to_percent(first, scale) else {
            return false;
        };
        out.dual = false;
        out.percent = Some(percent);
        return true;
    }
    let left = raw_to_percent(first, scale);
    let right = body.get(1).and_then(|value| raw_to_percent(*value, scale));
    if left.is_none() && right.is_none() {
        return false;
    }
    out.dual = true;
    out.left = left;
    out.right = right;
    out.percent = match (left, right) {
        (Some(l), Some(r)) => Some(l.min(r)),
        (Some(l), None) => Some(l),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    };
    true
}

fn apply_battery_charging(body: &[u8], out: &mut BatteryStatus) -> bool {
    let Some(&first) = body.first() else {
        return false;
    };
    if body.len() == 1 {
        out.charging = first == 1;
        return true;
    }
    out.left_charging = first == 1;
    out.right_charging = body.get(1) == Some(&1);
    out.charging = (out.left.is_some() && out.left_charging)
        || (out.right.is_some() && out.right_charging);
    true
}

fn parse_state_update(
    body: &[u8],
    scale: Scale,
    is_dual: bool,
    out: &mut BatteryStatus,
) -> bool {
    if is_dual {
        let Some(bytes) = body.get(..6) else {
            return false;
        };
        let left = bytes.get(2).and_then(|byte| raw_to_percent(*byte, scale));
        let right = bytes.get(3).and_then(|byte| raw_to_percent(*byte, scale));
        if left.is_none() && right.is_none() {
            return false;
        }
        out.dual = true;
        out.left = left;
        out.right = right;
        out.percent = match (left, right) {
            (Some(l), Some(r)) => Some(l.min(r)),
            (Some(l), None) => Some(l),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        };
        out.left_charging = bytes.get(4) == Some(&1);
        out.right_charging = bytes.get(5) == Some(&1);
        out.charging = (left.is_some() && out.left_charging)
            || (right.is_some() && out.right_charging);
        return true;
    }
    let Some(percent) = body.first().and_then(|byte| raw_to_percent(*byte, scale)) else {
        return false;
    };
    let Some(charging) = body.get(1) else {
        return false;
    };
    out.dual = false;
    out.percent = Some(percent);
    out.charging = *charging == 1;
    true
}

fn parse_fast_pair_stream(data: &[u8], out: &mut BatteryStatus) -> bool {
    let mut i = 0usize;
    let mut found = false;
    while i + 4 <= data.len() {
        let Some(&group) = data.get(i) else { break };
        let Some(&code) = data.get(i + 1) else { break };
        let Some(&hi) = data.get(i + 2) else { break };
        let Some(&lo) = data.get(i + 3) else { break };
        let length = usize::from(u16::from_be_bytes([hi, lo]));
        if length > data.len() - i - 4 {
            break;
        }
        let Some(payload) = data.get(i + 4..i + 4 + length) else {
            break;
        };
        if group == 0x03 && code == 0x03 {
            if payload.len() == 1 {
                let Some(&byte) = payload.first() else { break };
                out.charging = byte & 0x80 != 0;
                let percent = byte & 0x7F;
                if percent <= 100 {
                    out.percent = Some(percent);
                    out.dual = false;
                    found = true;
                }
            } else if payload.len() >= 2 {
                out.dual = true;
                let Some(&left) = payload.first() else { break };
                let Some(&right) = payload.get(1) else { break };
                out.left = (left & 0x7F <= 100).then_some(left & 0x7F);
                out.right = (right & 0x7F <= 100).then_some(right & 0x7F);
                out.left_charging = left & 0x80 != 0;
                out.right_charging = right & 0x80 != 0;
                if let (Some(l), Some(r)) = (out.left, out.right) {
                    out.percent = Some(l.min(r));
                } else if let Some(l) = out.left {
                    out.percent = Some(l);
                } else if let Some(r) = out.right {
                    out.percent = Some(r);
                }
                out.charging = (out.left.is_some() && out.left_charging)
                    || (out.right.is_some() && out.right_charging);
                found = out.percent.is_some();
            }
        }
        i += 4 + length;
    }
    found
}

fn exchange(socket: &mut RfcommSocket, group: u8, id: u8, timeout_ms: u64) -> Option<Vec<u8>> {
    let request = empty_request(group, id);
    if !socket.send_all(&request, Duration::from_millis(timeout_ms)) {
        return None;
    }

    let deadline = tick_ms().saturating_add(timeout_ms);
    let mut buffer = Vec::new();
    while buffer.len() < 4096 {
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        let mut chunk = [0u8; 512];
        let Some(count) =
            socket.recv_timeout(&mut chunk, Duration::from_millis(deadline - now))
        else {
            break;
        };
        if count == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..count.min(chunk.len())]);
        if let Some(reply) = inbound_packet(&buffer, group, id) {
            return Some(reply);
        }
    }
    None
}

fn query_device(
    dev: &SoundcoreDev,
    service: Guid,
    cache: &mut CachedModel,
    out: &mut BatteryStatus,
) -> bool {
    let Some(mut socket) =
        RfcommSocket::connect_uuid(dev.addr, service, Duration::from_millis(2500))
    else {
        return false;
    };

    if service == FAST_PAIR {
        let deadline = tick_ms().saturating_add(3000);
        let mut buffer = Vec::new();
        while tick_ms() < deadline {
            let now = tick_ms();
            if now >= deadline {
                break;
            }
            let mut chunk = [0u8; 256];
            let wait_ms = (deadline - now).min(300);
            let Some(count) =
                socket.recv_timeout(&mut chunk, Duration::from_millis(wait_ms))
            else {
                continue;
            };
            if count == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..count.min(chunk.len())]);
            if parse_fast_pair_stream(&buffer, out) {
                return true;
            }
        }
        return false;
    }

    if !cache.probed {
        cache.probed = true;
        cache.scale = scale_from_name_lower(&lower_ascii(&dev.name));
        if let Some(serial_body) = exchange(&mut socket, 0x01, 0x05, 600) {
            if let Some(code) = extract_model_code(&serial_body) {
                cache.scale = scale_for_model_code(&code);
                cache.dual_hint = is_dual_model_code(&code);
            }
        }
    }

    if let Some(level_body) = exchange(&mut socket, 0x01, 0x03, 1000) {
        if parse_battery_level(&level_body, cache.scale, out) {
            if let Some(charging_body) = exchange(&mut socket, 0x01, 0x04, 800) {
                apply_battery_charging(&charging_body, out);
            }
            return true;
        }
    }

    // Some models report battery only in the state update packet.
    if let Some(state_body) = exchange(&mut socket, 0x01, 0x01, 1200) {
        if let Some(code) = extract_model_code(&state_body) {
            cache.scale = scale_for_model_code(&code);
            cache.dual_hint = is_dual_model_code(&code);
        }
        return parse_state_update(&state_body, cache.scale, cache.dual_hint, out);
    }
    false
}

fn pct(percent: Option<u8>) -> String {
    percent.map_or_else(|| "-".to_owned(), |value| format!("{value}%"))
}

pub fn poll_soundcore(ctx: &mut PollContext) {
    let devices = find_connected_soundcore();
    let connected: Vec<u64> = devices.iter().map(|device| device.addr).collect();
    let mut state = driver_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.gate.keep(&connected);
    if devices.is_empty() {
        return;
    }

    for device in devices {
        let now = tick_ms();
        let mut status = BatteryStatus::default();
        let mut answered = false;

        if state.gate.may_open(device.addr, now) {
            let cache = state.models.entry(device.addr).or_default();
            for service in &device.services {
                if query_device(&device, *service, cache, &mut status) {
                    answered = true;
                    break;
                }
            }
            if let Some(percent) = status.percent.filter(|_| answered) {
                state.gate.succeeded(device.addr, now, &i32::from(percent));
            } else {
                state.gate.failed(device.addr, now);
            }
        }

        let cache = state.models.entry(device.addr).or_default();
        if answered && status.percent.is_some() {
            cache.last_percent = status.percent;
            cache.last_charging = status.charging;
            cache.last_dual = status.dual;
            cache.last_left = status.left;
            cache.last_right = status.right;
        } else if let Some(percent) = cache.last_percent {
            // Retain the last level when a query times out while still connected.
            status.percent = Some(percent);
            status.charging = cache.last_charging;
            status.dual = cache.last_dual;
            status.left = cache.last_left;
            status.right = cache.last_right;
            answered = true;
        }

        if !answered || status.percent.is_none() {
            continue;
        }

        let mut output = DeviceStatus::new(
            &format!("soundcore:{}", device.addr_text),
            &device.name,
            "Bluetooth",
            DeviceKind::Headset,
        );
        output.percent = status.percent;
        output.charging = status.charging;
        if status.dual {
            output.detail = tf!("L {0}, R {1}", pct(status.left), pct(status.right));
            if let Some(percent) = status.left {
                output.batteries.push(BatteryComponent {
                    name: tr!("Left").to_string(),
                    percent: Some(percent),
                    charging: status.left_charging,
                    full: percent >= 100 && status.left_charging,
                });
            }
            if let Some(percent) = status.right {
                output.batteries.push(BatteryComponent {
                    name: tr!("Right").to_string(),
                    percent: Some(percent),
                    charging: status.right_charging,
                    full: percent >= 100 && status.right_charging,
                });
            }
        }
        output.grace_sec = 1800;
        ctx.out.push(output);
    }
}
