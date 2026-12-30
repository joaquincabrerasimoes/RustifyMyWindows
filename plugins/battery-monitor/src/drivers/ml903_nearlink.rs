// Thunderobot ML903 NearLink (369B:0024), hardware-tested.
//
// The only command verified on ML903 hardware is a read-only battery query:
// A0 02 followed by 62 zero bytes. The response has an A1 02 header,
// a 02 25 marker at offsets 20–21, and the percentage at offset 22.
// The protocol was identified from the official Thunderobot software's
// read-only HID communication with a real ML903 NearLink receiver.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x369B;
const PIDS: [u16; 3] = [0x0024, 0x0114, 0x0134];
const USAGE_PAGE: u16 = 0xFFA0;
const USAGE: u16 = 0x0002;
const REPORT_LENGTH: usize = 64;
const TIMEOUT_MS: u32 = 1000;

fn query_ml903_battery(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open(coll)?;
    dev.flush();

    // A0 02 + 62 zero bytes: the only command verified on ML903 hardware.
    let mut request = vec![0; REPORT_LENGTH];
    request[0] = 0xA0;
    request[1] = 0x02;

    let result = dev.write_and_read_result(&request, TIMEOUT_MS);
    if !result.write_succeeded {
        return None;
    }
    let reply = result.response?;
    if reply.len() != REPORT_LENGTH
        || reply.get(0) != Some(&0xA1)
        || reply.get(1) != Some(&0x02)
        || reply.get(20) != Some(&0x02)
        || reply.get(21) != Some(&0x25)
    {
        return None;
    }

    let percent = *reply.get(22)?;
    (percent <= 100).then_some(percent)
}

// Other mice on this NearLink collection use 256-byte requests. Their replies
// have the same A1 02 header and 02 25 battery marker.
pub fn nearlink_query_battery(coll: &HidColl) -> Option<u8> {
    if coll.out_len < 2 {
        return None;
    }

    let dev = HidDev::open(coll)?;
    dev.flush();

    let mut request = vec![0; usize::from(coll.out_len)];
    request[0] = 0xA0;
    request[1] = 0x02;
    if !dev.write(&request, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(u64::from(TIMEOUT_MS));
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 23
            || reply.get(0) != Some(&0xA1)
            || reply.get(1) != Some(&0x02)
            || reply.get(20) != Some(&0x02)
            || reply.get(21) != Some(&0x25)
        {
            continue;
        }

        let percent = *reply.get(22)?;
        return (1..=100).contains(&percent).then_some(percent);
    }
}

pub fn poll_ml903_nearlink(ctx: &mut PollContext) {
    for pid in PIDS {
        if ctx.is_claimed(VID, pid) {
            continue;
        }

        let colls = ctx
            .find(VID, pid, |coll| {
                coll.page == USAGE_PAGE
                    && coll.usage == USAGE
                    && usize::from(coll.in_len) == REPORT_LENGTH
                    && usize::from(coll.out_len) == REPORT_LENGTH
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        if let Some(coll) = colls.first() {
            // The first product ID keeps its existing saved-settings key.
            let key = if pid == 0x0024 {
                "thunderobot:ml903:nearlink".to_owned()
            } else {
                format!("thunderobot:ml903:nearlink:{}", hex4(pid))
            };
            let mut status =
                DeviceStatus::new(&key, "Thunderobot ML903", "NearLink receiver", DeviceKind::Mouse);
            status.asleep = true;
            status.grace_sec = 1800;

            if let Some(percent) = query_ml903_battery(coll) {
                status.percent = Some(percent);
                status.asleep = false;
            }

            // Keep the device registered without an answer so the previous
            // battery reading can be retained during its grace period.
            ctx.add(status, VID, pid);
        }
    }
}
