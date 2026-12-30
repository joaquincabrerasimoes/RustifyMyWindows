// Chimera V2 battery protocol, discovered by probing the FF02:0002 collection.
// Only the online status and battery commands are sent.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

fn query(dev: &HidDev, command: u8, deadline_ms: u64) -> Option<Vec<u8>> {
    let mut request = vec![0; 17];
    request[0] = 0x08;
    request[1] = command;
    let sum = request[..16]
        .iter()
        .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    request[16] = 0x55u8.wrapping_sub(sum);

    let end = tick_ms().saturating_add(deadline_ms);
    dev.flush();
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 || !dev.write(&request, 500) {
            return None;
        }
        if let Some(reply) = dev.read(left.min(800) as u32) {
            if reply.len() >= 17
                && reply.get(0) == Some(&0x08)
                && reply.get(1) == Some(&command)
            {
                let reply_sum = reply[..16]
                    .iter()
                    .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
                if reply.get(16) == Some(&0x55u8.wrapping_sub(reply_sum)) {
                    return Some(reply);
                }
            }
        }
    }
}

pub fn poll_chimera(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x3554) {
        if pid != 0xF512 {
            continue;
        }
        let colls = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF02
                    && coll.usage == 0x0002
                    && coll.in_len >= 17
                    && coll.out_len >= 17
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            // Wake the device with online status, then read its battery.
            let Some(online) = query(&dev, 0x03, 800) else {
                continue;
            };
            if online.len() < 7 || online.get(5) == Some(&0) {
                continue;
            }
            let Some(reply) = query(&dev, 0x04, 800) else {
                continue;
            };
            if reply.len() < 10 || reply.get(5) != Some(&0x02) {
                continue;
            }
            let Some(&percent) = reply.get(6) else {
                continue;
            };
            if !(1..=100).contains(&percent) {
                continue;
            }
            let key = format!("chimera:{}:{}", hex4(vid), hex4(pid));
            let mut status =
                DeviceStatus::new(&key, "Chimera V2", "2.4 GHz receiver", DeviceKind::Mouse);
            status.percent = Some(percent);
            status.charging = reply.get(7).is_some_and(|&value| value != 0);
            if let (Some(&high), Some(&low)) = (reply.get(8), reply.get(9)) {
                status.millivolts = (u16::from(high) << 8) | u16::from(low);
            }
            status.grace_sec = 1800;
            ctx.add(status, vid, pid);
            break;
        }
    }
}
