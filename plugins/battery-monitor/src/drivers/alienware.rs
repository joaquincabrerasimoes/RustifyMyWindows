// Alienware AW920H dongle protocol from Alienware Command Center's AlienFX
// SubAgent packet log and AW920H plugin GetRFBatteryStatus / IsChecksumOk.
// Verified on AW920H. A529 uses the matching collection layout but is untested.
use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const VENDOR: u16 = 0x413C;
const DONGLES: [(u16, &str); 2] = [
    (0xA515, "Alienware AW920H"),
    (0xA529, "Alienware Pro Wireless Headset"),
];
const REQUEST_ID: u8 = 0x06;
const REPLY_ID: u8 = 0x07;
const BATTERY_CMD_0: u8 = 0xC0;
const BATTERY_CMD_1: u8 = 0x0A;
const ATTEMPTS: usize = 3;
const ATTEMPT_MS: u64 = 180;
const TOTAL_TIMEOUT_MS: u64 = 600;

fn is_vendor_collection(coll: &HidColl) -> bool {
    coll.iface == 5
        && coll.page == 0xFF13
        && coll.usage == 0x0001
        && coll.in_len == 62
        && coll.out_len == 62
}

// Command Center rejects an invalid checksum or a zero primary level.
fn decode_battery(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 14
        || reply.get(0) != Some(&REPLY_ID)
        || reply.get(1) != Some(&BATTERY_CMD_0)
        || reply.get(2) != Some(&BATTERY_CMD_1)
        || reply.get(3) != Some(&0x09)
    {
        return None;
    }
    let checksum = reply.get(3..=12)?.iter().fold(0u8, |sum, &byte| sum ^ byte);
    if reply.get(13) != Some(&checksum) || reply.get(6) == Some(&0) {
        return None;
    }
    let percent = if reply.get(8) == Some(&1) {
        *reply.get(11)?
    } else {
        *reply.get(6)?
    };
    if percent > 100 {
        return None;
    }
    Some((percent, reply.get(7) == Some(&1)))
}

fn query_battery(dev: &HidDev) -> Option<(u8, bool)> {
    let mut request = [0u8; 62];
    request[0] = REQUEST_ID;
    request[1] = BATTERY_CMD_0;
    request[2] = BATTERY_CMD_1;

    // Send through the control pipe as Command Center does. Also accept a
    // valid interrupt reply that arrives during the initial read.
    let deadline = tick_ms().saturating_add(TOTAL_TIMEOUT_MS);
    for _ in 0..ATTEMPTS {
        if tick_ms() >= deadline {
            break;
        }
        if let Some(reply) = dev.set_output_and_read(&request, 20) {
            if let Some(battery) = decode_battery(&reply) {
                return Some(battery);
            }
        }
        let attempt_end = deadline.min(tick_ms().saturating_add(ATTEMPT_MS));
        loop {
            sleep_ms(15);
            if let Some(reply) = dev.get_input(REPLY_ID) {
                if let Some(battery) = decode_battery(&reply) {
                    return Some(battery);
                }
            }
            if tick_ms() >= attempt_end {
                break;
            }
        }
    }
    None
}

pub fn poll_alienware(ctx: &mut PollContext) {
    for (pid, name) in DONGLES {
        if ctx.is_claimed(VENDOR, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VENDOR, pid, is_vendor_collection)
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let Some((percent, charging)) = query_battery(&dev) else {
                // Keep generic fallbacks off this dongle while the headset is
                // off, out of range, or missing every reply.
                ctx.claim(VENDOR, pid);
                break;
            };
            let key = format!("alienware:{}", hex4(pid));
            let mut status =
                DeviceStatus::new(&key, name, "2.4 GHz dongle", DeviceKind::Headset);
            status.percent = Some(percent);
            status.charging = charging;
            status.grace_sec = 180;
            ctx.add(status, VENDOR, pid);
            break;
        }
    }
}
