// HUAWEI FreeBuds 6 only: read-only Bluetooth Classic RFCOMM battery query.
// Protocol reference: https://mmk.pw/en/posts/freebuds-4i-proto/
// Battery query and response format verified on HUAWEI FreeBuds 6.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::bt_gate::Gate;
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::rfcomm::{Guid, RfcommSocket};
use crate::util::tick_ms;

#[derive(Clone, Default)]
struct Battery {
    level: [Option<u8>; 3],
    charging: [bool; 3],
}

static GATE: OnceLock<Mutex<Gate<Battery>>> = OnceLock::new();

fn gate() -> &'static Mutex<Gate<Battery>> {
    GATE.get_or_init(|| Mutex::new(Gate::new()))
}

fn crc(bytes: &[u8]) -> u16 {
    let mut value = 0u16;
    for &byte in bytes {
        value ^= u16::from(byte) << 8;
        for _ in 0..8 {
            value = (value << 1) ^ if value & 0x8000 != 0 { 0x1021 } else { 0 };
        }
    }
    value
}

fn query() -> [u8; 14] {
    let mut bytes = [0x5a, 0, 9, 0, 1, 8, 1, 0, 2, 0, 3, 0, 0, 0];
    let checksum = crc(&bytes[..12]);
    bytes[12] = (checksum >> 8) as u8;
    bytes[13] = checksum as u8;
    bytes
}

fn parse_frame(bytes: &[u8]) -> Option<Battery> {
    if bytes.len() < 8
        || bytes.get(0) != Some(&0x5a)
        || bytes.get(3) != Some(&0)
        || bytes.get(4) != Some(&1)
        || !matches!(bytes.get(5), Some(&8) | Some(&0x27))
    {
        return None;
    }

    let declared = (usize::from(*bytes.get(1)?) << 8) | usize::from(*bytes.get(2)?);
    if declared + 5 != bytes.len() {
        return None;
    }

    let payload_end = bytes.len() - 2;
    let expected = (u16::from(*bytes.get(payload_end)?) << 8)
        | u16::from(*bytes.get(payload_end + 1)?);
    if crc(bytes.get(..payload_end)?) != expected {
        return None;
    }

    let mut battery = Battery::default();
    let mut split = false;
    let mut i = 6;
    while i < payload_end {
        if payload_end - i < 2 {
            return None;
        }
        let entry = bytes.get(i..i + 2)?;
        let kind = entry[0];
        let len = usize::from(entry[1]);
        i += 2;
        if len > payload_end - i {
            return None;
        }
        let value = bytes.get(i..i + len)?;
        if kind == 2 && len == 3 {
            split = true;
            for (slot, &level) in value.iter().enumerate() {
                battery.level[slot] = (1..=100).contains(&level).then_some(level);
            }
        }
        if kind == 3 && len == 3 {
            for (slot, &state) in value.iter().enumerate() {
                battery.charging[slot] = state == 1;
            }
        }
        i += len;
    }
    (split && battery.level.iter().any(Option::is_some)).then_some(battery)
}

fn find_battery(bytes: &[u8]) -> Option<Battery> {
    for i in 0..=bytes.len().saturating_sub(8) {
        if bytes.get(i) != Some(&0x5a) {
            continue;
        }
        let size = ((usize::from(*bytes.get(i + 1)?) << 8)
            | usize::from(*bytes.get(i + 2)?))
            + 5;
        if !(8..=4096).contains(&size) || size > bytes.len() - i {
            continue;
        }
        if let Some(battery) = parse_frame(bytes.get(i..i + size)?) {
            return Some(battery);
        }
    }
    None
}

fn remaining(deadline: Instant) -> Option<Duration> {
    deadline.checked_duration_since(Instant::now())
}

fn ask(addr: u64) -> Option<Battery> {
    const SPP: Guid = Guid {
        data1: 0x00001101,
        data2: 0,
        data3: 0x1000,
        data4: [0x80, 0, 0, 0x80, 0x5f, 0x9b, 0x34, 0xfb],
    };

    let deadline = Instant::now() + Duration::from_millis(3500);
    let mut socket = RfcommSocket::connect_uuid(addr, SPP, remaining(deadline)?)?;
    if !socket.send_all(&query(), remaining(deadline)?) {
        return None;
    }

    let mut bytes = Vec::new();
    while bytes.len() < 4096 {
        let mut chunk = [0u8; 512];
        let n = socket.recv_timeout(&mut chunk, remaining(deadline)?)?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(chunk.get(..n)?);
        if let Some(battery) = find_battery(&bytes) {
            return Some(battery);
        }
    }
    None
}

fn apply(status: &mut DeviceStatus, battery: &Battery) {
    status.kind = DeviceKind::Headset;
    status.batteries.clear();
    status.detail.clear();

    let names = [tr!("Left"), tr!("Right"), tr!("Case")];
    let labels = [tr!("L "), tr!("R "), tr!("case ")];
    for i in 0..3 {
        let Some(percent) = battery.level[i] else {
            continue;
        };
        status.batteries.push(BatteryComponent {
            name: names[i].to_string(),
            percent: Some(percent),
            charging: battery.charging[i],
            full: percent == 100 && battery.charging[i],
        });
        if !status.detail.is_empty() {
            status.detail.push_str(", ");
        }
        status.detail.push_str(&labels[i]);
        status.detail.push_str(&tf!("{0}%", percent));
        if battery.charging[i] {
            status.detail.push_str(&tr!(" ⚡"));
        }
    }
}

pub fn huawei_free_buds_name(name: &str) -> bool {
    let name = name.to_lowercase();
    name == "huawei freebuds 6" || name == "freebuds 6"
}

// Called once per poll with all currently connected Classic FreeBuds 6 addresses.
// Clearing the gate on disconnect gives a reconnect a fresh session.
pub fn keep_huawei_free_buds(connected: &[u64]) {
    gate()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .keep(connected);
}

pub fn read_huawei_free_buds(addr: u64, status: &mut DeviceStatus) -> bool {
    if addr == 0 || !huawei_free_buds_name(&status.name) || !status.connected {
        return false;
    }

    let now = tick_ms();
    {
        let guard = gate()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !guard.may_open(addr, now) {
            if let Some(last) = guard.last(addr) {
                apply(status, last);
                return true;
            }
            return false;
        }
    }

    let Some(battery) = ask(addr) else {
        gate()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .failed(addr, now);
        return false;
    };
    gate()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .succeeded(addr, now, &battery);
    apply(status, &battery);
    true
}
