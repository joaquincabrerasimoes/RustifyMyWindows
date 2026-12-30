// DARKRIM SHADOW protocol: https://app.darkrim.net/hub/zh.html,
// DARKRIM 0.1.26, statically inspected. See docs/darkrim.md.

use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

static NEXT_SEQ: Mutex<u8> = Mutex::new(0);

fn crc(bytes: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &byte in bytes {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x1021 } else { 0 };
        }
    }
    crc
}

fn battery_request(seq: u8) -> Vec<u8> {
    // FE seq cmdLE type index count lengthLE payload CRC-BE; then HID report ID 0.
    let mut frame = vec![0xFE, seq, 0x10, 0, 1, 0, 1, 2, 0, 1, 0];
    frame.extend_from_slice(&crc(&frame).to_be_bytes());
    frame.insert(0, 0);
    frame
}

fn battery_reply(reply: &[u8], seq: u8) -> Option<(u8, bool)> {
    if reply.len() < 11
        || reply[0] != 0xFE
        || reply[1] != seq
        || reply[2] != 0x10
        || reply[3] != 0
        || reply[4] != 2
        || reply[5] != 0
        || reply[6] > 1
    {
        return None;
    }
    let len = usize::from(u16::from_le_bytes([reply[7], reply[8]]));
    if len > 53 || len + 11 > reply.len() {
        return None;
    }
    let end = 9 + len;
    let payload_and_header = reply.get(..end)?;
    let checksum = reply.get(end..end + 2)?;
    if crc(payload_and_header) != u16::from_be_bytes([checksum[0], checksum[1]]) {
        return None;
    }
    let mut value = None;
    let mut offset = 9;
    while offset < end {
        if end - offset < 2 {
            return None;
        }
        let kind = *reply.get(offset)?;
        let size = usize::from(*reply.get(offset + 1)?);
        offset += 2;
        if size > end - offset {
            return None;
        }
        if kind == 1 {
            let battery = *reply.get(offset)?;
            if size != 1 || value.is_some() || battery & 0x7F > 100 {
                return None;
            }
            value = Some(battery);
        }
        offset += size;
    }
    let value = value?;
    Some((value & 0x7F, value & 0x80 != 0))
}

pub fn poll_darkrim(ctx: &mut PollContext) {
    const VID: u16 = 0x3654;
    const PID: u16 = 0x6901;
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<_> = ctx
        .find(VID, PID, |c| {
            c.iface == 3
                && c.page == 0xFF02
                && c.usage == 2
                && c.in_len == 65
                && c.out_len == 65
        })
        .into_iter()
        .cloned()
        .collect();
    for coll in &colls {
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        dev.flush();
        let seq = {
            let mut next = NEXT_SEQ.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *next = *next % 15 + 1;
            *next
        };
        if !dev.write(&battery_request(seq), 200) {
            continue;
        }
        // Startup notifications precede the matching GET response; keep one deadline.
        let end = tick_ms().saturating_add(800);
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(reply) = dev.read(left as u32) else {
                break;
            };
            let Some((percent, charging)) = battery_reply(&reply, seq) else {
                continue;
            };
            let mut status = DeviceStatus::new(
                "darkrim:SHADOW",
                "DARKRIM SHADOW",
                "2.4 GHz receiver",
                DeviceKind::Headset,
            );
            status.percent = Some(percent);
            status.charging = charging;
            ctx.add(status, VID, PID);
            return;
        }
    }
}
