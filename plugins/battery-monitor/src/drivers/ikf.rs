// iKF Hub's HIDManager and ProtocolHandler provide the receiver framing.
// PIDs and names come from iKF Hub's public product list (pcGameProduct/list,
// hasDongle=1). Only 0x3411 was hardware-tested in the original.
// The 0xFA-prefixed answer is asynchronous. Payload key 0x0C contains the
// percentage in its second byte; the vendor app reads no charging flag.

use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x38B1;
const PAGE: u16 = 0xFF00;
const USAGE: u16 = 0x0001;
const REPORT_ID_OUT: u8 = 0x02;
const REPORT_ID_IN: u8 = 0x03;
const REPORT_LEN: u16 = 64;
const BATTERY_KEY: u8 = 0x0C;

static SEQUENCE: Mutex<u8> = Mutex::new(0);

const MODELS: &[(u16, &str, &str)] = &[
    (0x3411, "iKF-V11 Pro", "ikf:38b1:3411"),
    (0x3412, "iKF-King G", "ikf:38b1:3412"),
    (0x3418, "iKF-影刺 Pro", "ikf:38b1:3418"),
    (0x3419, "iKF-V11 Pro 2.0", "ikf:38b1:3419"),
    (0x341A, "iKF-V11 Turbo", "ikf:38b1:341a"),
];

fn battery_query(seq: u8) -> [u8; REPORT_LEN as usize] {
    let mut frame = [0u8; REPORT_LEN as usize];
    frame[..12].copy_from_slice(&[
        REPORT_ID_OUT,
        0x55,
        0x80,
        0x00,
        0x06,
        0x00,
        0xFF,
        seq,
        0x02,
        0xFA,
        BATTERY_KEY,
        0xAA,
    ]);
    frame
}

fn decode_battery(data: &[u8]) -> Option<u8> {
    if data.len() < 12
        || data.first().copied() != Some(REPORT_ID_IN)
        || data.get(1).copied() != Some(0x55)
        || data.get(2).copied()? & 0x80 == 0
        || data.get(6).copied() != Some(0xFF)
    {
        return None;
    }

    let payload_len = usize::from(*data.get(8)?);
    if payload_len < 2 || data.len() < 9 + payload_len + 1 {
        return None;
    }
    if data.get(9 + payload_len).copied() != Some(0xAA)
        || data.get(9).copied() != Some(BATTERY_KEY)
    {
        return None;
    }

    let percent = *data.get(10)?;
    (percent <= 100).then_some(percent)
}

fn query_battery(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open(coll)?;
    for _ in 0..2 {
        dev.flush();
        let seq = {
            let mut sequence = SEQUENCE.lock().unwrap_or_else(|p| p.into_inner());
            let current = *sequence;
            *sequence = current.wrapping_add(1);
            current
        };
        if !dev.write(&battery_query(seq), 300) {
            return None;
        }

        let deadline = tick_ms().saturating_add(800);
        loop {
            let remaining = deadline.saturating_sub(tick_ms());
            if remaining == 0 {
                break;
            }
            let Some(reply) = dev.read(remaining as u32) else {
                break;
            };
            if let Some(percent) = decode_battery(&reply) {
                return Some(percent);
            }
        }
    }
    None
}

pub fn poll_ikf(ctx: &mut PollContext) {
    for &(pid, name, key) in MODELS {
        if ctx.is_claimed(VID, pid) {
            continue;
        }

        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |coll| {
                coll.page == PAGE
                    && coll.usage == USAGE
                    && coll.in_len == REPORT_LEN
                    && coll.out_len == REPORT_LEN
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            let Some(percent) = query_battery(&coll) else {
                continue;
            };

            let mut status =
                DeviceStatus::new(key, name, "2.4 GHz receiver", DeviceKind::Headset);
            status.percent = Some(percent);
            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            break;
        }
    }
}
