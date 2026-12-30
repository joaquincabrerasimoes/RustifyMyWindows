// Motorola Moto Buds (Buds / Buds+ / Buds Bass family) over Bluetooth.
//
// Protocol facts from Juanipis/motobuds, ThisWasAryan/MotoBudsDesktopUtility,
// and StudioKeys/Quietbar (all MIT). The buds also offer a vendor GATT service;
// this driver uses only RFCOMM. Buds Pro / Sound by Bose is a different device.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use crate::bt_gate::Gate;
use crate::devices::PollContext;
use crate::devprops::{
    all_present_devices, DevPropKey, Guid as PropGuid, DEVPKEY_DEVICE_FRIENDLY_NAME,
    DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::rfcomm::{Guid, RfcommSocket};
use crate::util::tick_ms;

const BT_PROPERTY_GUID: PropGuid = PropGuid {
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

const SERVICES: [Guid; 2] = [
    Guid {
        data1: 0xFC9D9FE0,
        data2: 0x4899,
        data3: 0x11EE,
        data4: [0xBE, 0x56, 0x02, 0x42, 0xAC, 0x12, 0x00, 0x02],
    },
    Guid {
        data1: 0x00009FE0,
        data2: 0x4899,
        data3: 0x11EE,
        data4: [0xBE, 0x56, 0x02, 0x42, 0xAC, 0x12, 0x00, 0x02],
    },
];

static GATE: Mutex<Gate<DeviceStatus>> = Mutex::new(Gate::new());
static SEQUENCE: AtomicU16 = AtomicU16::new(1);

struct Buds {
    name: String,
    addr_text: String,
    addr: u64,
}

#[derive(Default)]
struct Battery {
    left: Option<u8>,
    right: Option<u8>,
    case_level: Option<u8>,
    left_charging: bool,
    right_charging: bool,
    case_charging: bool,
}

fn property_guid(bytes: &[u8]) -> Option<Guid> {
    Some(Guid {
        data1: u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?),
        data2: u16::from_le_bytes(bytes.get(4..6)?.try_into().ok()?),
        data3: u16::from_le_bytes(bytes.get(6..8)?.try_into().ok()?),
        data4: bytes.get(8..16)?.try_into().ok()?,
    })
}

fn find_connected_buds() -> Vec<Buds> {
    const GUID_TYPE: u32 = 0x0D;
    const BOOLEAN_TYPE: u32 = 0x11;
    const STRING_TYPE: u32 = 0x12;

    let devices = all_present_devices();
    let mut with_service = HashSet::new();

    for device in &devices {
        if !device
            .instance_id
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("BTHENUM\\"))
        {
            continue;
        }
        let Some((GUID_TYPE, bytes)) = device.property(&BT_SERVICE_GUID) else {
            continue;
        };
        let Some(service) = property_guid(bytes) else {
            continue;
        };
        if !SERVICES.contains(&service) {
            continue;
        }
        let Some((STRING_TYPE, _)) = device.property(&BT_DEVICE_ADDR) else {
            continue;
        };
        let Some(address_text) = device.string_property(&BT_DEVICE_ADDR) else {
            continue;
        };
        if let Ok(address) = u64::from_str_radix(&address_text, 16) {
            if address != 0 {
                with_service.insert(address);
            }
        }
    }

    let mut out = Vec::new();
    for device in &devices {
        let Some(prefix) = device.instance_id.get(..12) else {
            continue;
        };
        if !prefix.eq_ignore_ascii_case("BTHENUM\\DEV_") {
            continue;
        }
        let Some(hex) = device.instance_id.get(12..24) else {
            continue;
        };
        let Ok(address) = u64::from_str_radix(hex, 16) else {
            continue;
        };
        if address == 0 {
            continue;
        }

        // Never page a device that Windows does not report as connected.
        let Some((BOOLEAN_TYPE, value)) = device.property(&DEVPKEY_DEVICE_IS_CONNECTED) else {
            continue;
        };
        if value.first().copied().unwrap_or(0) == 0 {
            continue;
        }
        let Some((STRING_TYPE, _)) = device.property(&DEVPKEY_DEVICE_FRIENDLY_NAME) else {
            continue;
        };
        let Some(name) = device.string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME) else {
            continue;
        };
        let lower = name.to_lowercase();
        let named = lower.contains("moto buds") && !lower.contains("bose");
        if !with_service.contains(&address) && !named {
            continue;
        }
        out.push(Buds {
            name,
            addr_text: hex.to_owned(),
            addr: address,
        });
    }
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320_u32 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

fn request(sequence: u16) -> Vec<u8> {
    // Opcode 0005, no payload. The CRC covers HEAD, length, and frame.
    let frame = [
        0x00,
        0x05,
        0x80,
        0x00,
        0x00,
        0x00,
        sequence as u8,
        (sequence >> 8) as u8,
    ];
    let mut request = Vec::with_capacity(22);
    request.extend_from_slice(b"HEAD");
    request.extend_from_slice(&(frame.len() as u16).to_le_bytes());
    request.extend_from_slice(&frame);
    let crc = crc32(&request);
    request.extend_from_slice(&crc.to_le_bytes());
    request.extend_from_slice(b"TAIL");
    request
}

fn level(byte: u8) -> (Option<u8>, bool) {
    if byte == 0xFF {
        (None, false)
    } else {
        (Some((byte & 0x7F).min(100)), byte & 0x80 != 0)
    }
}

// Accept opcode 0005 answers and 0009 notifications in complete envelopes.
// Like the original reader, this checks the tail but does not validate the answer's CRC.
fn find_battery(stream: &[u8]) -> Option<Battery> {
    let mut index = 0;
    while index + 4 <= stream.len() {
        if stream.get(index..index + 4) != Some(b"HEAD".as_slice()) {
            index += 1;
            continue;
        }
        let Some(length_bytes) = stream.get(index + 4..index + 6) else {
            return None;
        };
        let len = usize::from(*length_bytes.first()?) | (usize::from(*length_bytes.get(1)?) << 8);
        if index + 14 + len > stream.len() {
            return None;
        }
        if stream.get(index + 10 + len..index + 14 + len) != Some(b"TAIL".as_slice()) {
            index += 1;
            continue;
        }
        let Some(frame) = stream.get(index + 6..index + 6 + len) else {
            return None;
        };
        if len >= 8 {
            let opcode = (u16::from(*frame.first()?) << 8) | u16::from(*frame.get(1)?);
            let payload_len =
                usize::from(*frame.get(4)?) | (usize::from(*frame.get(5)?) << 8);
            if (opcode == 5 || opcode == 9) && payload_len >= 3 && 8 + payload_len <= len {
                let (left, left_charging) = level(*frame.get(8)?);
                let (right, right_charging) = level(*frame.get(9)?);
                let (case_level, case_charging) = level(*frame.get(10)?);
                if left.is_some() || right.is_some() || case_level.is_some() {
                    return Some(Battery {
                        left,
                        right,
                        case_level,
                        left_charging,
                        right_charging,
                        case_charging,
                    });
                }
            }
        }
        index += 14 + len;
    }
    None
}

fn ask(address: u64, service: Guid) -> Option<Battery> {
    let mut socket = RfcommSocket::connect_uuid(address, service, Duration::from_millis(2500))?;
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let request = request(sequence);
    if !socket.send_all(&request, Duration::from_millis(1000)) {
        return None;
    }

    let mut stream = Vec::new();
    let deadline = tick_ms().saturating_add(2000);
    while stream.len() < 8192 {
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        let mut chunk = [0_u8; 512];
        let count = socket.recv_timeout(&mut chunk, Duration::from_millis(deadline - now))?;
        if count == 0 {
            break;
        }
        stream.extend_from_slice(chunk.get(..count)?);
        if let Some(battery) = find_battery(&stream) {
            return Some(battery);
        }
    }
    None
}

fn pct(value: Option<u8>) -> String {
    match value {
        Some(percent) => tf!("{0}%", percent),
        None => tr!("-").to_string(),
    }
}

pub fn poll_moto_buds(ctx: &mut PollContext) {
    let list = find_connected_buds();
    let connected: Vec<u64> = list.iter().map(|buds| buds.addr).collect();
    let mut gate = GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    gate.keep(&connected);

    for buds in list {
        let now = tick_ms();
        if !gate.may_open(buds.addr, now) {
            if let Some(last) = gate.last(buds.addr) {
                ctx.out.push(last.clone());
            }
            continue;
        }

        let battery = SERVICES
            .iter()
            .find_map(|&service| ask(buds.addr, service));
        let Some(battery) = battery else {
            gate.failed(buds.addr, now);
            continue;
        };

        let mut status = DeviceStatus::new(
            &format!("moto:{}", buds.addr_text),
            &buds.name,
            "Bluetooth",
            DeviceKind::Headset,
        );
        status.connected = true;
        // The tray shows the lower earbud level; the detail lists the parts.
        status.percent = match (battery.left, battery.right) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (Some(left), None) => Some(left),
            (None, right) => right,
        };
        status.charging = (battery.left.is_some() && battery.left_charging)
            || (battery.right.is_some() && battery.right_charging);
        status.detail = tf!("L {0}, R {1}", pct(battery.left), pct(battery.right));
        if battery.case_level.is_some() {
            status.detail.push_str(&tf!(", case {0}", pct(battery.case_level)));
        }
        if let Some(percent) = battery.left {
            status.batteries.push(BatteryComponent {
                name: tr!("Left").to_string(),
                percent: Some(percent),
                charging: battery.left_charging,
                full: false,
            });
        }
        if let Some(percent) = battery.right {
            status.batteries.push(BatteryComponent {
                name: tr!("Right").to_string(),
                percent: Some(percent),
                charging: battery.right_charging,
                full: false,
            });
        }
        if let Some(percent) = battery.case_level {
            status.batteries.push(BatteryComponent {
                name: tr!("Case").to_string(),
                percent: Some(percent),
                charging: battery.case_charging,
                full: false,
            });
        }
        status.grace_sec = 180;
        gate.succeeded(buds.addr, now, &status);
        ctx.out.push(status);
    }
}
