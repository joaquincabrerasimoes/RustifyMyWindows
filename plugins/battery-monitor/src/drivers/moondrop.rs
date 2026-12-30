// MOONDROP GM01 Pro wireless headset (35D8:0133, WalkPlay chipset).
//
// The 2.4 GHz dongle exposes a WalkPlay control channel on a consumer-control
// collection. Commands are [4B][dir][cmd][len][data...]; only reads are sent.
// The battery read is command 27, and the link read is command 31.
//
// On a USB cable, interface 3 has a single consumer-control collection without
// the control channel. The level is unavailable there; the headset is charging.
// Verified on hardware with firmware 1.5.3. Protocol framing credit:
// github.com/jeromeof/devicePEQ (walkplayHidHandler.js).

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x35D8;
const GM01_PRO: u16 = 0x0133;
const REPORT: u8 = 0x4B;
const READ: u8 = 0x80;
const CMD_BATTERY: u8 = 0x27;
const CMD_LINK: u8 = 0x31;

fn query(dev: &HidDev, cmd: u8, payload_len: usize) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(&[REPORT, READ, cmd, 0x00], 500) {
        return None;
    }

    let end = tick_ms().saturating_add(400);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 4 + payload_len
            || reply.get(0) != Some(&REPORT)
            || reply.get(1) != Some(&READ)
            || reply.get(2) != Some(&cmd)
        {
            continue;
        }
        let Some(&reported_len) = reply.get(3) else {
            continue;
        };
        if usize::from(reported_len) >= payload_len
            && reply.len() >= 4 + usize::from(reported_len)
        {
            return Some(reply);
        }
    }
}

// Windows adds &colNN only when an interface has multiple top-level collections.
fn is_single_collection(coll: &HidColl) -> bool {
    !coll.path_string().to_lowercase().contains("&col")
}

fn is_consumer_control(coll: &HidColl) -> bool {
    coll.page == 0x000C && coll.usage == 0x0001
}

fn can_carry_walkplay(coll: &HidColl) -> bool {
    coll.out_len >= 4 && coll.in_len >= 10
}

pub fn poll_moondrop(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, GM01_PRO) {
        return;
    }

    let key = format!("moondrop:{}", hex4(GM01_PRO));
    let mut status = DeviceStatus::new(&key, "MOONDROP GM01 Pro", "", DeviceKind::Headset);
    status.grace_sec = 1800;

    let mut found = false;
    let mut dongle_unlinked = false;
    let mut on_cable = false;
    let colls = ctx
        .find(VID, GM01_PRO, is_consumer_control)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in &colls {
        if !can_carry_walkplay(coll) {
            on_cable |= coll.iface == 3 && is_single_collection(coll);
            continue;
        }

        found = true;
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        if !dev.has_input_output_report(REPORT) {
            continue;
        }

        if query(&dev, CMD_LINK, 1)
            .as_ref()
            .and_then(|reply| reply.get(4))
            == Some(&0)
        {
            dongle_unlinked = true;
            continue;
        }

        if let Some(reply) = query(&dev, CMD_BATTERY, 6) {
            if let (Some(&link), Some(&percent)) = (reply.get(8), reply.get(9)) {
                if link != 0 && percent <= 100 {
                    status.via = "2.4 GHz receiver".to_owned();
                    status.percent = Some(percent);
                    ctx.add(status, VID, GM01_PRO);
                    return;
                }
            }
        }
    }

    if on_cable {
        status.via = "USB cable".to_owned();
        status.charging = true; // The app retains the last level, dimmed.
        ctx.add(status, VID, GM01_PRO);
    } else if dongle_unlinked {
        status.via = "2.4 GHz receiver".to_owned();
        status.connected = false;
        ctx.add(status, VID, GM01_PRO);
    } else if found {
        // No answer: let the app retain the last value for the grace period.
        ctx.claim(VID, GM01_PRO);
    }
}
