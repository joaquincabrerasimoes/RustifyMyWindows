// Niceboy MW400 protocol from Niceboy MW400.exe and replies read from an MW400.
// The 248A vendor ID is shared, so only receiver product FA02 is matched.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VENDOR: u16 = 0x248A;
const MW400_RECEIVER: u16 = 0xFA02;
const REPORT: u8 = 0x05;
const REPLY_TIMEOUT_MS: u64 = 500;

fn is_vendor_collection(coll: &HidColl) -> bool {
    coll.iface == 0
        && coll.page == 0x0001
        && coll.usage == 0x0000
        && coll.in_len == 33
        && coll.out_len == 33
}

fn percent_from_millivolts(mv: i32) -> u8 {
    const MV: [i32; 9] = [4200, 4100, 4000, 3900, 3800, 3700, 3500, 3400, 3200];
    const PCT: [u8; 9] = [100, 90, 80, 70, 60, 50, 40, 30, 20];
    for index in 0..MV.len() {
        if mv >= MV[index] {
            return PCT[index];
        }
    }
    10
}

fn is_battery_reply(report: &[u8]) -> bool {
    report.len() >= 7
        && report.get(0) == Some(&REPORT)
        && report.get(2) == Some(&0xFA)
        && report.get(3) == Some(&0x48)
}

// Skip other report 05 traffic until the original absolute deadline.
fn read_battery_reply(dev: &HidDev) -> Option<Vec<u8>> {
    let end = tick_ms().saturating_add(REPLY_TIMEOUT_MS);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let report = dev.read(left.min(u32::MAX as u64) as u32)?;
        if is_battery_reply(&report) {
            return Some(report);
        }
    }
}

pub fn poll_niceboy(ctx: &mut PollContext) {
    if ctx.is_claimed(VENDOR, MW400_RECEIVER) {
        return;
    }

    let colls = ctx
        .find(VENDOR, MW400_RECEIVER, is_vendor_collection)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in colls {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        dev.flush();
        if !dev.write(&[REPORT, 0x24, 0xFA, 0x48], 500) {
            continue;
        }
        let Some(report) = read_battery_reply(&dev) else {
            continue;
        };
        let (Some(&lo), Some(&hi), Some(&charging)) =
            (report.get(4), report.get(5), report.get(6))
        else {
            continue;
        };

        let key = format!("niceboy:{}", hex4(MW400_RECEIVER));
        let mut status =
            DeviceStatus::new(&key, "Niceboy MW400", "2.4 GHz receiver", DeviceKind::Mouse);
        status.grace_sec = 1800;
        if (lo | hi | charging) == 0 {
            // Receiver answered, but the mouse is asleep or off: keep the last level.
            status.asleep = true;
        } else {
            let raw = i32::from(lo) | (i32::from(hi) << 8);
            let millivolts = raw * 990 / 240;
            status.millivolts = millivolts.clamp(0, u16::MAX as i32) as u16;
            status.percent = Some(percent_from_millivolts(millivolts));
            status.charging = charging != 0;
        }
        ctx.add(status, VENDOR, MW400_RECEIVER);
        break;
    }
}
