// Akko V9 Dash Pro (38EE:000C) and Dash V9 Ultra (38EE:000F) over 2.4 GHz.
// Protocol documented in cherry.cpp, originally from B1Chat/BatteryWatch (MIT);
// verified with both receivers.
use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x38EE;
const PAGE: u16 = 0xFF1C;
const USAGE: u16 = 0x0092;
const LEN: usize = 64;
const REPORT_ID: u8 = 0x04;
const STATUS_TYPE: u8 = 0x1A;

const MODELS: [(u16, &str, &str); 2] = [
    (0x000C, "Akko V9 Dash Pro", "akko:38ee:000c"),
    (0x000F, "Akko Dash V9 Ultra", "akko:38ee:000f"),
];

fn build_query() -> [u8; LEN] {
    let mut frame = [0u8; LEN];
    frame[0] = REPORT_ID;
    frame[3] = STATUS_TYPE;
    frame[4] = 0x03;
    frame[7] = 0x55;
    let sum: u16 = frame[3..].iter().map(|&byte| u16::from(byte)).sum();
    frame[1] = sum as u8;
    frame[2] = (sum >> 8) as u8;
    frame
}

fn is_status_reply(reply: &[u8]) -> bool {
    reply.len() >= 10
        && reply.get(0) == Some(&REPORT_ID)
        && reply.get(3) == Some(&STATUS_TYPE)
        && reply.get(8).is_some_and(|&percent| percent <= 100)
}

fn query(coll: &HidColl) -> Option<Vec<u8>> {
    let dev = HidDev::open(coll)?;
    dev.flush();
    let request = build_query();

    for _ in 0..2 {
        if !dev.write(&request, 300) {
            return None;
        }
        let end = tick_ms().saturating_add(400);
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(reply) = dev.read(left as u32) else {
                break;
            };
            if is_status_reply(&reply) {
                return Some(reply);
            }
        }
    }
    None
}

pub fn poll_akko(ctx: &mut PollContext) {
    for (pid, name, key) in MODELS {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |coll| {
                coll.page == PAGE
                    && coll.usage == USAGE
                    && usize::from(coll.in_len) == LEN
                    && usize::from(coll.out_len) == LEN
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            let Some(reply) = query(&coll) else {
                continue;
            };
            let (Some(&percent), Some(&charging)) = (reply.get(8), reply.get(9)) else {
                continue;
            };
            let mut status = DeviceStatus::new(key, name, "2.4 GHz receiver", DeviceKind::Mouse);
            status.percent = Some(percent);
            status.charging = charging != 0;
            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            break;
        }
    }
}
