// AJAZZ AK992 on the Telink 2.4 GHz receiver.
// EVision's read-only battery query is documented at
// https://github.com/HeyOkay/HaloBattery/blob/main/docs/protocols.md
// and was verified on this receiver. Numbered report 04 echoes the
// little-endian request ID and command 1A, then reports percentage
// and charging at bytes 8 and 9, including the report ID.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x320F;
const PID: u16 = 0x50C3;
const REPORT: u8 = 0x04;
const BATTERY_COMMAND: u8 = 0x1A;
const REPORT_SIZE: u16 = 64;

fn read_battery(device: &HidDev, status: &mut DeviceStatus) -> bool {
    let sequence = tick_ms() as u16;
    let low = sequence as u8;
    let high = (sequence >> 8) as u8;

    device.flush();
    if !device.write(&[REPORT, low, high, BATTERY_COMMAND], 300) {
        return false;
    }

    let deadline = tick_ms().saturating_add(600);
    loop {
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        let remaining = (deadline - now) as u32;
        let Some(reply) = device.read(remaining) else {
            return false;
        };
        let valid = reply.len() >= 10
            && reply.get(0) == Some(&REPORT)
            && reply.get(1) == Some(&low)
            && reply.get(2) == Some(&high)
            && reply.get(3) == Some(&BATTERY_COMMAND)
            && reply.get(5) == Some(&0)
            && reply.get(6) == Some(&0)
            && reply.get(8).is_some_and(|level| *level <= 100)
            && reply.get(9).is_some_and(|state| *state <= 2);
        if !valid {
            continue;
        }
        status.percent = reply.get(8).copied();
        status.charging = reply.get(9).is_some_and(|state| *state != 0);
        return true;
    }
    false
}

pub fn poll_ajazz_ak992(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let collections: Vec<_> = ctx
        .find(VID, PID, |collection| {
            collection.iface == 1
                && collection.page == 0xFF1C
                && collection.usage == 0x0092
                && collection.in_len == REPORT_SIZE
                && collection.out_len == REPORT_SIZE
                && collection.feat_len == 0
        })
        .into_iter()
        .cloned()
        .collect();

    for collection in collections {
        let Some(device) = HidDev::open(&collection) else {
            continue;
        };
        let mut status = DeviceStatus::new(
            "ajazz-ak992:320F:50C3",
            "AJAZZ AK992",
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        if !read_battery(&device, &mut status) {
            continue;
        }
        status.grace_sec = 1800;
        ctx.add(status, VID, PID);
        return;
    }
}
