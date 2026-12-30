// Fantech Raigor III, Raigor II WG10 and related mice on 1EA7:0066 / 0064.
// Owners reported the FFB5:0001 collection in
// krisgfx9/Wireless-Device-Battery-Monitor issues #2891, #411 and #1312.
// Protocol: github.com/tuttizpro218/t20-battery (docs/PROTOCOL.md), verified
// on a Fantech Raigor III dongle. 32C2:0064 and 32C2:0066 are untested
// device requests with the same collection and query.
// The status page retains the last radio report while the mouse sleeps.
// This firmware does not report charging.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

fn is_dongle(vid: u16, pid: u16) -> bool {
    (vid == 0x1EA7 && (pid == 0x0066 || pid == 0x0064))
        || (vid == 0x32C2 && (pid == 0x0064 || pid == 0x0066))
}

fn is_battery_collection(coll: &HidColl) -> bool {
    coll.page == 0xFFB5
        && coll.usage == 0x0001
        && coll.in_len == 8
        && coll.out_len == 8
}

pub fn raigor_query_battery(dev: &HidDev) -> Option<u8> {
    dev.flush();
    if !dev.write(&[0xB5, 0x05, 0, 0, 0, 0, 0, 0], 500) {
        return None;
    }

    let deadline = tick_ms().saturating_add(1200);
    loop {
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        let timeout = (deadline - now).min(200) as u32;
        let Some(reply) = dev.read(timeout) else {
            continue;
        };
        if reply.len() != 8 || reply.get(0) != Some(&0xB5) {
            continue;
        }

        if reply.get(1) == Some(&0x05)
            && reply.get(2) == Some(&0x94)
            && reply.get(3) == Some(&0x04)
        {
            if let Some(percent @ 0..=100) = reply.get(6).copied() {
                return Some(percent);
            }
        }
        if reply.get(1) == Some(&0x67) {
            if let Some(percent @ 0..=100) = reply.get(7).copied() {
                return Some(percent);
            }
        }
    }
    None
}

pub fn poll_raigor(ctx: &mut PollContext) {
    for vendor in [0x1EA7, 0x32C2] {
        for (vid, pid) in ctx.products(vendor) {
            if !is_dongle(vid, pid) {
                continue;
            }

            let collections: Vec<HidColl> = ctx
                .find(vid, pid, is_battery_collection)
                .into_iter()
                .cloned()
                .collect();

            for coll in collections {
                let Some(dev) = HidDev::open(&coll) else {
                    continue;
                };
                let Some(percent) = raigor_query_battery(&dev) else {
                    continue;
                };

                let mut name = hid::hid_product(&coll);
                if name.is_empty() {
                    name = "2.4 GHz mouse".to_string();
                }
                let mut kind = hid::kind_from_collections(&ctx.colls, vid, pid);
                if kind == DeviceKind::Other {
                    kind = DeviceKind::Mouse;
                }

                let mut status = DeviceStatus::new(
                    &format!("raigor:{}:{}", hex4(vid), hex4(pid)),
                    &name,
                    "2.4 GHz receiver",
                    kind,
                );
                status.percent = Some(percent);
                status.grace_sec = 1800;
                ctx.add(status, vid, pid);
                break;
            }
        }
    }
}
