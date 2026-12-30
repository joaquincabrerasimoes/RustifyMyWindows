// Redragon wireless mice on the Evision 2.4 GHz receiver (320F:226F).
// Same battery request as the ATK V75X driver, from HaloBattery / ATK HUB.
// Confirmed on a Redragon M999 by a USB capture of the vendor software.
// The receiver can repeat its last value when the mouse switches to wired mode.
// The vendor software asks about every 300 ms; this app asks once per poll.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};
use std::sync::Mutex;

const VID: u16 = 0x320F;
const RECEIVER: u16 = 0x226F;
static SEQUENCE: Mutex<u16> = Mutex::new(0);

fn read_battery(coll: &HidColl) -> Option<(u8, bool)> {
    let seq = {
        let mut sequence = SEQUENCE.lock().unwrap_or_else(|p| p.into_inner());
        *sequence = (*sequence % 0xFFFF) + 1;
        *sequence
    };

    let dev = HidDev::open(coll)?;
    dev.flush();

    let mut request = [0u8; 32];
    request[0] = 0x04;
    request[1] = seq as u8;
    request[2] = (seq >> 8) as u8;
    request[3] = 0x1A;
    request[4] = 0x02; // Sent by the vendor software for this receiver.
    if !dev.write(&request, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(1000);
    while end.saturating_sub(tick_ms()) > 0 {
        let Some(reply) = dev.read(100) else {
            continue;
        };
        if reply.len() < 10
            || reply.get(0) != Some(&0x04)
            || reply.get(1) != Some(&(seq as u8))
            || reply.get(2) != Some(&((seq >> 8) as u8))
            || reply.get(3) != Some(&0x1A)
            || reply.get(5) != Some(&0)
            || reply.get(6) != Some(&0)
        {
            continue;
        }
        let (Some(&percent), Some(&state)) = (reply.get(8), reply.get(9)) else {
            continue;
        };
        if percent > 100 || state > 2 {
            return None;
        }
        return Some((percent, state == 1 || state == 2));
    }
    None
}

pub fn poll_redragon_evision(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, RECEIVER) {
        return;
    }
    let collections = ctx
        .find(VID, RECEIVER, |coll| coll.page == 0xFF1C && coll.usage == 0x0092)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        let mut status = DeviceStatus::new(
            &format!("redragon_evision:{}", hex4(RECEIVER)),
            "Redragon wireless mouse",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        // The receiver ID may be shared by several models; only the M999 is verified.
        status.grace_sec = 1800;
        if let Some((percent, charging)) = read_battery(&coll) {
            status.percent = Some(percent);
            status.charging = charging;
        } else {
            status.asleep = true; // No reply: asleep, off or busy; keep the last value.
        }
        ctx.add(status, VID, RECEIVER);
        return;
    }
}
