// Samsung Galaxy Buds status over Bluetooth RFCOMM. The earbuds push a status
// frame when the service opens; nothing is sent to them.
// Protocol and service UUID source: GalaxyBudsClient
// (timschneeb/GalaxyBudsClient), Message/SppMessage.cs, Utils/Crc16.cs,
// StatusUpdateDecoder.cs, ExtendedStatusUpdateDecoder.cs, Model/Constants.cs,
// and the per-model DeviceSpec files.

use std::sync::Mutex;
use std::time::Duration;

use crate::bt_gate::Gate;
use crate::devices::PollContext;
use crate::devprops::{
    all_present_devices, DEVPKEY_DEVICE_FRIENDLY_NAME, DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::rfcomm::{Guid, RfcommSocket};
use crate::util::tick_ms;

const SPP_NEW: Guid = Guid {
    data1: 0x2e73a4ad,
    data2: 0x332d,
    data3: 0x41fc,
    data4: [0x90, 0xe2, 0x16, 0xbe, 0xf0, 0x65, 0x23, 0xf2],
};
const SPP_STANDARD: Guid = Guid {
    data1: 0x00001101,
    data2: 0x0000,
    data3: 0x1000,
    data4: [0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b, 0x34, 0xfb],
};
const SPP_LEGACY: Guid = Guid {
    data1: 0x00001102,
    data2: 0x0000,
    data3: 0x1000,
    data4: [0x80, 0x00, 0x00, 0x80, 0x5f, 0x9b, 0x34, 0xfd],
};

const DEVPROP_TYPE_BOOLEAN: u32 = 0x11;
const DEVPROP_TYPE_STRING: u32 = 0x12;

static GATE: Mutex<Gate<DeviceStatus>> = Mutex::new(Gate::new());

struct Buds {
    name: String,
    addr_text: String,
    addr: u64,
}

struct Status {
    left: Option<u8>,
    right: Option<u8>,
    case_level: Option<u8>,
}

fn find_connected_buds() -> Vec<Buds> {
    let mut out = Vec::new();

    for device in all_present_devices() {
        // The device node itself: BTHENUM\DEV_<12 hex digits address>\...
        let Some(prefix) = device.instance_id.get(..12) else {
            continue;
        };
        if !prefix.eq_ignore_ascii_case("BTHENUM\\DEV_") {
            continue;
        }
        let Some(hex) = device.instance_id.get(12..24) else {
            continue;
        };
        let Ok(addr) = u64::from_str_radix(hex, 16) else {
            continue;
        };
        if addr == 0 {
            continue;
        }

        let Some((kind, connected)) = device.property(&DEVPKEY_DEVICE_IS_CONNECTED) else {
            continue;
        };
        if kind != DEVPROP_TYPE_BOOLEAN || connected.first().copied() != Some(0xff) {
            continue; // Never page a device that is not connected.
        }

        let Some((kind, _)) = device.property(&DEVPKEY_DEVICE_FRIENDLY_NAME) else {
            continue;
        };
        if kind != DEVPROP_TYPE_STRING {
            continue;
        }
        let Some(name) = device.string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME) else {
            continue;
        };
        if !name.to_lowercase().contains("buds") {
            continue;
        }

        out.push(Buds {
            name,
            addr_text: hex.to_owned(),
            addr,
        });
    }

    out
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn level(value: Option<&u8>) -> Option<u8> {
    value.copied().filter(|&v| (1..=100).contains(&v))
}

// Scans the accumulated byte stream and keeps the last valid status frame.
fn find_status(data: &[u8], legacy: bool) -> Option<Status> {
    let som = if legacy { 0xfe } else { 0xfd };
    let eom = if legacy { 0xee } else { 0xdd };
    let mut found = None;
    let mut i = 0usize;

    while data.len().saturating_sub(i) >= 6 {
        if data.get(i).copied() != Some(som) {
            i += 1;
            continue;
        }

        let len = if legacy {
            let Some(&size) = data.get(i + 2) else {
                break;
            };
            usize::from(size)
        } else {
            let (Some(&lo), Some(&hi)) = (data.get(i + 1), data.get(i + 2)) else {
                break;
            };
            let header = u16::from(lo) | (u16::from(hi) << 8);
            if header & 0x2000 != 0 {
                i += 1; // Fragments only carry firmware data.
                continue;
            }
            usize::from(header & 0x03ff)
        };

        let Some(body_start) = i.checked_add(3) else {
            break;
        };
        let Some(frame_end) = body_start.checked_add(len) else {
            break;
        };
        if len < 3 || data.get(frame_end).copied() != Some(eom) {
            i += 1;
            continue;
        }
        let Some(body) = data.get(body_start..frame_end) else {
            i += 1;
            continue;
        };
        let Some(message) = body.get(..len - 2) else {
            i += 1;
            continue;
        };
        let (Some(&crc_lo), Some(&crc_hi)) = (body.get(len - 2), body.get(len - 1)) else {
            i += 1;
            continue;
        };
        let expected_crc = u16::from(crc_lo) | (u16::from(crc_hi) << 8);
        if crc16(message) != expected_crc {
            i += 1;
            continue;
        }

        let Some((&id, payload)) = message.split_first() else {
            i += 1;
            continue;
        };
        let status = match id {
            0x61 if payload.len() >= 4 => Status {
                left: level(payload.get(2)),
                right: level(payload.get(3)),
                case_level: if !legacy && payload.len() >= 8 {
                    level(payload.get(7))
                } else {
                    None
                },
            },
            0x60 if payload.len() >= 3 => Status {
                left: level(payload.get(1)),
                right: level(payload.get(2)),
                case_level: if !legacy && payload.len() >= 7 {
                    level(payload.get(6))
                } else {
                    None
                },
            },
            _ => {
                i += 1;
                continue;
            }
        };

        found = Some(status);
        i = frame_end + 1;
    }

    found
}

fn read_status(addr: u64, service: Guid, legacy: bool) -> Option<Status> {
    let mut socket = RfcommSocket::connect_uuid(addr, service, Duration::from_millis(4000))?;
    let mut buffer = Vec::new();
    let deadline = tick_ms().saturating_add(3000);

    while buffer.len() < 8192 {
        let now = tick_ms();
        if now >= deadline {
            break;
        }

        let mut chunk = [0u8; 512];
        let Some(n) = socket.recv_timeout(&mut chunk, Duration::from_millis(deadline - now)) else {
            break;
        };
        if n == 0 {
            break;
        }

        buffer.extend_from_slice(&chunk[..n.min(chunk.len())]);
        if let Some(status) = find_status(&buffer, legacy) {
            return Some(status);
        }
    }

    None
}

fn pct(value: Option<u8>) -> String {
    value.map_or_else(|| "-".to_owned(), |v| format!("{v}%"))
}

pub fn poll_galaxy_buds(ctx: &mut PollContext) {
    let list = find_connected_buds();
    let connected: Vec<u64> = list.iter().map(|buds| buds.addr).collect();
    GATE.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .keep(&connected);

    for buds in list {
        let now = tick_ms();
        let may_open = GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .may_open(buds.addr, now);

        if !may_open {
            if let Some(last) = GATE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .last(buds.addr)
                .cloned()
            {
                ctx.out.push(last);
            }
            continue;
        }

        let status = read_status(buds.addr, SPP_NEW, false)
            .or_else(|| read_status(buds.addr, SPP_STANDARD, false))
            .or_else(|| read_status(buds.addr, SPP_LEGACY, true));
        let Some(status) = status else {
            GATE.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .failed(buds.addr, now);
            continue;
        };

        let mut device = DeviceStatus::new(
            &format!("galaxybuds:{}", buds.addr_text),
            &buds.name,
            "Bluetooth",
            DeviceKind::Headset,
        );
        // The tray shows the lower earbud; the tooltip lists each reported part.
        device.percent = match (status.left, status.right) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        };
        device.detail = tf!("L {0}, R {1}", pct(status.left), pct(status.right));
        if let Some(case_level) = status.case_level {
            device.detail.push_str(&tf!(", case {0}", pct(Some(case_level))));
        }
        if let Some(percent) = status.left {
            device.batteries.push(BatteryComponent {
                name: tr!("Left").to_string(),
                percent: Some(percent),
                charging: false,
                full: false,
            });
        }
        if let Some(percent) = status.right {
            device.batteries.push(BatteryComponent {
                name: tr!("Right").to_string(),
                percent: Some(percent),
                charging: false,
                full: false,
            });
        }
        if let Some(percent) = status.case_level {
            device.batteries.push(BatteryComponent {
                name: tr!("Case").to_string(),
                percent: Some(percent),
                charging: false,
                full: false,
            });
        }
        device.grace_sec = 180; // A busy link should not make the buds flicker.

        GATE.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .succeeded(buds.addr, now, &device);
        ctx.out.push(device);
    }
}
