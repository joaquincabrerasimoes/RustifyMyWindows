// CROCIRIS X7 series wireless mice through the 36F9:AA20 8K receiver.
// Protocol source: the vendor's WebHID driver at hub.crociris.com,
// encodeMouseFrame/parseMouseFrame in its index-*.js bundle.

use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x36F9;
const RECEIVER: u16 = 0xAA20;
const REQUEST_HEADER: u8 = 0xAA;
const REPLY_HEADER: u8 = 0x55;
const GET_DEVICE_STATUS: u8 = 0x12;
const POLL_BUDGET_MS: u64 = 1000;

static LAST_READING: Mutex<(Option<u8>, bool)> = Mutex::new((None, false));

// HidDev::read drops a leading zero report ID, so the reply starts
// with 0x55 and payload byte zero is at offset four.
fn read_battery(coll: &HidColl) -> Option<(u8, bool, bool)> {
    let dev = HidDev::open(coll)?;
    dev.flush();

    let mut request = vec![0u8; usize::from(coll.out_len)];
    *request.get_mut(0)? = 0x00; // Unnumbered report still has an ID byte in the write buffer.
    *request.get_mut(1)? = REQUEST_HEADER;
    *request.get_mut(2)? = GET_DEVICE_STATUS;
    *request.get_mut(3)? = 0x00; // Empty payload.
    *request.get_mut(4)? = 0x00;
    if !dev.write(&request, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(POLL_BUDGET_MS);
    while end.saturating_sub(tick_ms()) > 0 {
        let Some(reply) = dev.read(100) else {
            continue;
        };
        if reply.len() < 6
            || reply.get(0) != Some(&REPLY_HEADER)
            || reply.get(1) != Some(&GET_DEVICE_STATUS)
        {
            continue;
        }

        let Some(&payload_len) = reply.get(2) else {
            continue;
        };
        if payload_len < 2 || reply.len() < 4 + usize::from(payload_len) {
            continue;
        }

        let (Some(&charge_flag), Some(&percent)) = (reply.get(4), reply.get(5)) else {
            continue;
        };
        // A sleeping mouse makes the receiver answer 0%, even though the
        // mouse still works. Keep the last reading for that case.
        if charge_flag > 1 || percent == 0 || percent > 100 {
            continue;
        }

        let full = payload_len > 2 && reply.get(6) == Some(&1);
        return Some((percent, charge_flag == 1, full));
    }
    None
}

pub fn poll_crociris(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, RECEIVER) {
        return;
    }

    let colls: Vec<HidColl> = ctx
        .find(VID, RECEIVER, |coll| {
            coll.page == 0xFF0A
                && coll.usage == 0x0001
                && coll.in_len >= 6
                && coll.out_len >= 5
        })
        .into_iter()
        .cloned()
        .collect();

    for coll in &colls {
        let reading = read_battery(coll);
        let (percent, charging, full, asleep) =
            if let Some((percent, charging, full)) = reading {
                let mut last = LAST_READING.lock().unwrap_or_else(|p| p.into_inner());
                *last = (Some(percent), charging);
                (Some(percent), charging, full, false)
            } else {
                let last = LAST_READING.lock().unwrap_or_else(|p| p.into_inner());
                (last.0, last.1, false, true)
            };

        let mut name = hid::hid_product(coll);
        if name.is_empty() {
            name = "CROCIRIS X7".to_string();
        }
        let mut status = DeviceStatus::new(
            "crociris:x7",
            &name,
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        status.percent = percent;
        status.charging = charging;
        status.full = full;
        status.asleep = asleep;
        status.grace_sec = 1800;
        ctx.add(status, VID, RECEIVER);
        return;
    }
}
