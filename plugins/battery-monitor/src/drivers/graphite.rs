// IO by Red Square Graphite 2 Pro Wireless uses a JieLi receiver (4C4A:4155,
// bcdDevice 0x0012). Its FF22:0001 feature-report mailbox tunnels read commands
// to the headset MCU (Actions ZS303AH). Only reads are sent.
// The same VID:PID is used by the Logitech G435, so this driver claims the
// device only after the Graphite mailbox handshake and battery reads succeed.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::sleep_ms;

const VID: u16 = 0x4C4A;
const PID: u16 = 0x4155;
const RECEIVER_VERSION: u16 = 0x0012;
const BATTERY_STATE: u32 = 0x0100_A078;
const CHARGER_STATUS_OFFSET: u32 = 0x142;
const VOLTAGE_OFFSET: u32 = 0x160;
const PERCENT_OFFSET: u32 = 0x1D5;
const MODULE_POINTER_ADDRESS: u32 = 0x0100_F9F8;
const EXPECTED_MODULE_POINTER: u32 = 0x0100_F9C0;
const MAX_READ: u8 = 58;

struct HeadsetBattery {
    percent: u8,
    millivolts: u16,
    charging: bool,
}

fn is_graphite_collection(coll: &HidColl) -> bool {
    coll.version == RECEIVER_VERSION
        && coll.page == 0xFF22
        && coll.usage == 0x0001
        && coll.feat_len == 64
}

// A stale reply from the previous poll has the same shape and is harmless:
// every address is read at the same length.
fn wait_reply(dev: &HidDev, command: u8, len: u8) -> Option<Vec<u8>> {
    for _ in 0..=60 {
        sleep_ms(10);
        let Some(reply) = dev.get_feature(0xAA) else {
            continue;
        };
        if reply.len() == 64
            && reply.get(0) == Some(&0xAA)
            && reply.get(1) == Some(&command)
            && reply.get(2) == Some(&len)
        {
            return Some(reply);
        }
    }
    None
}

fn memory_request(address: u32, len: u8) -> [u8; 64] {
    let mut request = [0u8; 64];
    request[0] = 0xAA;
    request[1] = 0x03;
    request[3] = 0x01;
    request[4] = len;
    request[5] = (address >> 24) as u8;
    request[6] = (address >> 16) as u8;
    request[7] = (address >> 8) as u8;
    request[8] = address as u8;
    request
}

fn read_memory(dev: &HidDev, address: u32, len: u8) -> Option<Vec<u8>> {
    if len == 0 || len > MAX_READ || !dev.set_feature(&memory_request(address, len)) {
        return None;
    }
    let reply = wait_reply(dev, 0x03, len)?;
    reply.get(3..3 + usize::from(len)).map(<[u8]>::to_vec)
}

// The headset firmware's battery level table, used when its cached
// percentage byte cannot be read.
fn percent_from_voltage(mv: u16) -> u8 {
    if mv > 4049 {
        100
    } else if mv >= 3960 {
        90
    } else if mv >= 3890 {
        80
    } else if mv >= 3810 {
        70
    } else if mv >= 3760 {
        60
    } else if mv >= 3700 {
        50
    } else if mv >= 3630 {
        40
    } else if mv >= 3530 {
        30
    } else if mv >= 3360 {
        20
    } else {
        10
    }
}

fn read_battery(coll: &HidColl) -> Option<HeadsetBattery> {
    let dev = HidDev::open_feature_only(coll)?;

    let mut request = [0u8; 64];
    request[0] = 0xAA;
    request[1] = 0x01;
    if !dev.set_feature(&request) {
        return None;
    }
    wait_reply(&dev, 0x01, 0x00)?;

    let raw = read_memory(&dev, MODULE_POINTER_ADDRESS, 4)?;
    let pointer = u32::from_le_bytes(raw.as_slice().try_into().ok()?);
    if pointer != EXPECTED_MODULE_POINTER {
        return None;
    }

    // Charger status and voltage are 30 bytes apart; read both in one round trip.
    const STATE_LEN: u8 = (VOLTAGE_OFFSET - CHARGER_STATUS_OFFSET + 2) as u8;
    let raw = read_memory(&dev, BATTERY_STATE + CHARGER_STATUS_OFFSET, STATE_LEN)?;
    let charging = raw.first().copied()? == 1;
    let voltage_index = (VOLTAGE_OFFSET - CHARGER_STATUS_OFFSET) as usize;
    let millivolts = u16::from_le_bytes([
        *raw.get(voltage_index)?,
        *raw.get(voltage_index + 1)?,
    ]);
    if !(2000..=5000).contains(&millivolts) {
        return None;
    }

    let cached = read_memory(&dev, BATTERY_STATE + PERCENT_OFFSET, 1)
        .and_then(|raw| raw.first().copied())
        .unwrap_or(0xFF);
    let percent = if cached <= 100 {
        cached
    } else {
        percent_from_voltage(millivolts)
    };

    Some(HeadsetBattery {
        percent,
        millivolts,
        charging,
    })
}

pub fn poll_graphite(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let collections = ctx
        .find(VID, PID, is_graphite_collection)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        let Some(battery) = read_battery(&coll) else {
            continue;
        };

        let mut status = DeviceStatus::new(
            "graphite:4155",
            "IO Graphite 2 Pro Wireless",
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        status.percent = Some(battery.percent);
        status.millivolts = battery.millivolts;
        status.charging = battery.charging;
        ctx.add(status, VID, PID);
        return;
    }
}
