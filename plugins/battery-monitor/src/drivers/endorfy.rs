// ENDORFY Viro Wireless, LIV Plus Wireless, and Celeris 1800 receivers.
// No ENDORFY source documents the Viro dongle. Its battery query follows the
// generic Airoha RACE query documented by HaloBattery
// (github.com/HeyOkay/HaloBattery, MIT), drawing on Headroom
// (patalbansishashank/Headroom), Skull-HQ captures, and HeadsetControl.
// The RACE reply has no charging flag. A receiver that does not answer is
// still claimed so another driver does not write to it.
use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{sleep_ms, tick_ms};

const ENDORFY_VID: u16 = 0x3738;
const VIRO_DONGLES: [u16; 3] = [0x0072, 0x00EE, 0x00F0];
const LIV_VID: u16 = 0x3299;
const LIV_DONGLE: u16 = 0x00A7;
const CELERIS_DONGLE: u16 = 0x00BB;
const RACE_REPORT_LEN: usize = 62;
const RACE_READS: usize = 12;
const RACE_READ_DELAY_MS: u64 = 60;

static NEXT_CELERIS_ID: Mutex<u16> = Mutex::new(0);

fn compx_checksum(bytes: &[u8]) -> u8 {
    let sum: u32 = bytes.iter().take(16).map(|&byte| u32::from(byte)).sum();
    0x55u8.wrapping_sub(sum as u8)
}

fn compx_query(dev: &HidDev, cmd: u8) -> Option<Vec<u8>> {
    let mut req = vec![0; 17];
    req[0] = 0x08;
    req[1] = cmd;
    req[16] = compx_checksum(&req);
    dev.flush();
    if !dev.write(&req, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 17 {
            return None;
        }
        if reply.get(0) == Some(&0x08)
            && reply.get(1) == Some(&cmd)
            && reply.get(16) == Some(&compx_checksum(&reply))
        {
            return Some(reply);
        }
    }
}

// Report 04 echoes the request ID and command 1A. Bytes 8 and 9 carry
// the level and charge state.
pub fn evision_read_battery(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    for _ in 0..2 {
        let id = {
            let mut next = NEXT_CELERIS_ID
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *next == 0 {
                *next = tick_ms() as u16;
                if *next == 0 {
                    *next = 1;
                }
            }
            let id = *next;
            *next = (*next).wrapping_add(1);
            if *next == 0 {
                *next = 1;
            }
            id
        };

        let mut req = vec![0; 64];
        req[0] = 0x04;
        req[1] = id as u8;
        req[2] = (id >> 8) as u8;
        req[3] = 0x1A;
        dev.flush();
        if !dev.write(&req, 500) {
            continue;
        }

        let end = tick_ms().saturating_add(500);
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(reply) = dev.read(left.min(u64::from(u32::MAX)) as u32) else {
                break;
            };
            if reply.len() < 10 {
                break;
            }
            if reply.get(0) != Some(&0x04)
                || reply.get(1) != Some(&(id as u8))
                || reply.get(2) != Some(&((id >> 8) as u8))
                || reply.get(3) != Some(&0x1A)
            {
                continue;
            }
            if reply.get(4..8) != Some(&[0, 0, 0, 0][..]) {
                continue;
            }
            let (Some(&level), Some(&charge)) = (reply.get(8), reply.get(9)) else {
                continue;
            };
            if level > 100 || charge > 2 {
                continue;
            }
            status.percent = Some(level);
            status.charging = charge != 0;
            return true;
        }
    }
    false
}

fn race_battery_percent(reply: &[u8]) -> Option<u8> {
    if reply.len() < 9 || reply.first() != Some(&0x07) {
        return None;
    }
    let mut i = 3usize;
    while i + 6 <= reply.len() {
        if reply.get(i) != Some(&0x05) {
            i += 1;
            continue;
        }
        let len = usize::from(*reply.get(i + 2)?)
            | (usize::from(*reply.get(i + 3)?) << 8);
        if len < 2 || i + 4 + len > reply.len() {
            break;
        }
        let opcode = u16::from(*reply.get(i + 4)?)
            | (u16::from(*reply.get(i + 5)?) << 8);
        if reply.get(i + 1) == Some(&0x5D)
            && opcode == 0x0CD6
            && len >= 5
            && reply.get(i + 6) == Some(&0)
        {
            if let Some(&level) = reply.get(i + 8) {
                if level <= 100 {
                    return Some(level);
                }
            }
        }
        i += 4 + len;
    }
    None
}

pub fn race_read_level(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open(coll)?;

    // Report 07 can still hold the previous answer. Accept an identical
    // report on the last read so a steady level is still shown.
    let before = dev.get_input(0x07).unwrap_or_default();
    let mut req = vec![0; RACE_REPORT_LEN];
    req[..10].copy_from_slice(&[
        0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C, 0x00,
    ]);
    if !dev.write(&req, 500) {
        return None;
    }
    for i in 0..RACE_READS {
        sleep_ms(RACE_READ_DELAY_MS);
        let Some(reply) = dev.get_input(0x07) else {
            continue;
        };
        if !before.is_empty() && reply == before && i + 1 < RACE_READS {
            continue;
        }
        if let Some(level) = race_battery_percent(&reply) {
            return Some(level);
        }
    }
    None
}

pub fn poll_endorfy(ctx: &mut PollContext) {
    // LIV Plus Wireless on its Compx receiver.
    if !ctx.is_claimed(LIV_VID, LIV_DONGLE) {
        let colls = ctx
            .find(LIV_VID, LIV_DONGLE, |c| {
                c.page == 0xFF02
                    && c.usage == 0x0002
                    && c.in_len >= 17
                    && c.out_len >= 17
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let mut status = DeviceStatus::new(
                "endorfy:liv-plus",
                "ENDORFY LIV Plus Wireless",
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            let first = compx_query(&dev, 0x03);
            let mut answered = first.is_some();
            if let Some(reply) = first {
                status.connected = reply.get(6).copied().unwrap_or(0) != 0;
            }
            if !answered || status.connected {
                if let Some(reply) = compx_query(&dev, 0x04) {
                    answered = true;
                    status.connected = true;
                    if let Some(&level) = reply.get(6) {
                        if level <= 100 {
                            status.percent = Some(level);
                        }
                    }
                    status.charging = reply.get(7).copied().unwrap_or(0) != 0;
                    if let (Some(&high), Some(&low)) = (reply.get(8), reply.get(9)) {
                        status.millivolts = (u16::from(high) << 8) | u16::from(low);
                    }
                } else if answered && status.connected {
                    status.asleep = true;
                }
            }
            if !answered {
                continue;
            }
            if !status.connected {
                ctx.claim(LIV_VID, LIV_DONGLE);
                break;
            }
            status.grace_sec = 1800;
            ctx.add(status, LIV_VID, LIV_DONGLE);
            break;
        }
    }

    // Celeris 1800 uses the FF1C:0092 vendor collection.
    if !ctx.is_claimed(ENDORFY_VID, CELERIS_DONGLE) {
        let colls = ctx
            .find(ENDORFY_VID, CELERIS_DONGLE, |c| {
                c.page == 0xFF1C
                    && c.usage == 0x0092
                    && c.in_len == 64
                    && c.out_len == 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let mut status = DeviceStatus::new(
                "endorfy:celeris-1800",
                "ENDORFY Celeris 1800",
                "2.4 GHz receiver",
                DeviceKind::Keyboard,
            );
            if !evision_read_battery(&dev, &mut status) {
                continue;
            }
            status.grace_sec = 1800;
            ctx.add(status, ENDORFY_VID, CELERIS_DONGLE);
            break;
        }
    }

    // 00EE and 00F0 are colour variants from device requests, untested.
    for pid in VIRO_DONGLES {
        if ctx.is_claimed(ENDORFY_VID, pid) {
            continue;
        }
        let colls = ctx
            .find(ENDORFY_VID, pid, |c| {
                c.page == 0xFF13
                    && c.usage == 0x0001
                    && usize::from(c.in_len) == RACE_REPORT_LEN
                    && usize::from(c.out_len) == RACE_REPORT_LEN
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(coll) = colls.first() else {
            continue;
        };
        let level = race_read_level(coll);
        ctx.claim(ENDORFY_VID, pid);
        let Some(level) = level else {
            return;
        };
        let mut status = DeviceStatus::new(
            "endorfy:viro",
            "ENDORFY Viro Wireless",
            "2.4 GHz dongle",
            DeviceKind::Headset,
        );
        status.percent = Some(level);
        status.grace_sec = 180;
        ctx.add(status, ENDORFY_VID, pid);
        return;
    }
}
