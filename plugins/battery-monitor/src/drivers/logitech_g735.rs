// Logitech G735 on its LIGHTSPEED dongle (046D:0AD8). The FF03:0001
// collection wraps Centurion-style HID++ 2.0 messages in report F2.
// Source: a USB-level capture of G HUB 2026.11. These are the two
// reproduced read-only requests; software ID 0xB separates their replies.
use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x046D;
const PID: u16 = 0x0AD8;
const REPORT: u8 = 0xF2;
const SOFTWARE_ID: u8 = 0x0B;
const PAYLOAD: usize = 16;
const DEADLINE_MS: u64 = 1000;
const HEADER: [u8; PAYLOAD] = [
    0xF2, 0x01, 0x05, 0x1E, 0xFA, 0x82, 0x40, 0xCE,
    0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00,
];

enum CallResult {
    Reply(Vec<u8>),
    Error,
    NoAnswer,
}

fn call(dev: &HidDev, end: u64, idx: u8, function: u8, params: &[u8]) -> CallResult {
    let fnsw = (function << 4) | SOFTWARE_ID;
    let mut request = Vec::from(HEADER);
    request.push(idx);
    request.push(fnsw);
    request.extend_from_slice(params);
    dev.flush();
    if !dev.write(&request, 250) {
        return CallResult::NoAnswer;
    }

    loop {
        let left = end as i128 - tick_ms() as i128;
        if left <= 0 {
            return CallResult::NoAnswer;
        }
        let Some(reply) = dev.read(left.min(u32::MAX as i128) as u32) else {
            return CallResult::NoAnswer;
        };
        if reply.len() < PAYLOAD + 4
            || reply.first() != Some(&REPORT)
            || reply.get(1) != Some(&0)
        {
            continue;
        }
        if reply.get(PAYLOAD) == Some(&idx) && reply.get(PAYLOAD + 1) == Some(&fnsw) {
            return CallResult::Reply(reply[PAYLOAD + 2..].to_vec());
        }
        if reply.get(PAYLOAD) == Some(&0xFF)
            && reply.get(PAYLOAD + 1) == Some(&idx)
            && reply.get(PAYLOAD + 2) == Some(&fnsw)
        {
            return CallResult::Error;
        }
    }
}

pub fn poll_logitech_g735(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, PID, |c| {
            c.page == 0xFF03
                && c.usage == 0x0001
                && c.in_len == 271
                && c.out_len == 271
        })
        .into_iter()
        .cloned()
        .collect();
    let Some(coll) = colls.first() else {
        return;
    };
    let Some(dev) = HidDev::open(coll) else {
        return;
    };

    let mut status = DeviceStatus::new(
        &format!("g735:{}", hex4(PID)),
        "Logitech G735",
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );
    let end = tick_ms() + DEADLINE_MS;
    // Root getFeature(0x0104). An absent headset returns an error or no answer.
    let idx = match call(&dev, end, 0, 0, &[0x01, 0x04]) {
        CallResult::Reply(data) => data.first().copied().unwrap_or(0),
        CallResult::Error | CallResult::NoAnswer => 0,
    };
    if idx != 0 {
        match call(&dev, end, idx, 0, &[]) {
            CallResult::Reply(data) if data.first().is_some_and(|&p| p <= 100) => {
                status.percent = data.first().copied();
                status.charging = matches!(data.get(2), Some(1 | 2));
            }
            CallResult::Reply(_) | CallResult::Error | CallResult::NoAnswer => {
                status.connected = false;
            }
        }
    } else {
        status.connected = false;
    }
    ctx.add(status, VID, PID);
}
