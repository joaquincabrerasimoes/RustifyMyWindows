// PUC Pro Symm 3 Wireless Mouse on its 2.4 GHz dongle (3662:2012, issue #4974).
// Protocol from Pwnage's official Drivers Hub web app
// (https://pwnage.com/pages/drivers-hub, hub-3.4.4.min.js), confirmed by USBPcap.
// The hub also lists wired PID 2011; it is omitted because no wired device was tested.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x3662;
const PID: u16 = 0x2012;
const REPORT_ID: u8 = 0x08;
const CMD_BATTERY: u8 = 0x04;
const TIMEOUT_MS: u32 = 1000;

fn checksum(bytes: &[u8]) -> u8 {
    let sum = bytes
        .iter()
        .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    85u8.wrapping_sub(sum).wrapping_sub(8)
}

fn is_battery_collection(coll: &HidColl) -> bool {
    coll.iface == 1
        && coll.page == 0xFF02
        && coll.usage == 0x0002
        && coll.in_len == 17
        && coll.out_len == 17
}

fn parse_battery(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() != 17
        || reply.get(0) != Some(&REPORT_ID)
        || reply.get(1) != Some(&CMD_BATTERY)
        || reply.get(2) != Some(&0)
        || reply.get(3) != Some(&0)
        || reply.get(4) != Some(&0)
        || reply.get(5) != Some(&2)
    {
        return None;
    }

    if reply.get(16).copied()? != checksum(reply.get(1..16)?) {
        return None;
    }

    let percent = reply.get(6).copied()?;
    let charging = reply.get(7).copied()?;
    if percent > 100 || charging > 1 {
        return None;
    }
    Some((percent, charging != 0))
}

fn read_battery(dev: &HidDev) -> Option<(u8, bool)> {
    let mut request = [0u8; 17];
    request[0] = REPORT_ID;
    request[1] = CMD_BATTERY; // Address zero, no payload.
    request[16] = checksum(&request[1..16]);

    dev.flush();
    let deadline = tick_ms().saturating_add(u64::from(TIMEOUT_MS));
    let mut reply = dev.write_and_read(&request, TIMEOUT_MS)?;

    for _ in 0..32 {
        if reply.is_empty() {
            break;
        }
        if let Some(reading) = parse_battery(&reply) {
            return Some(reading);
        }
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        reply = dev.read((deadline - now) as u32)?;
    }
    None
}

pub fn poll_pwnage(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let collections: Vec<HidColl> = ctx
        .find(VID, PID, is_battery_collection)
        .into_iter()
        .cloned()
        .collect();

    for coll in collections {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        let Some((percent, charging)) = read_battery(&dev) else {
            continue; // Asleep or off: keep the last reading.
        };

        let mut status = DeviceStatus::new(
            &format!("pwnage:{}", hex4(PID)),
            "PUC Pro Symm 3 Wireless Mouse",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        status.percent = Some(percent);
        status.charging = charging;
        status.grace_sec = 1800; // Keep the last reading while the mouse sleeps.
        ctx.add(status, VID, PID);
        return;
    }
}
