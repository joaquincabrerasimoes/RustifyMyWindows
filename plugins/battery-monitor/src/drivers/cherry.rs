// CHERRY keyboard battery framing comes from B1Chat/BatteryWatch (MIT).
// The PIXIU 75 receiver was verified there. Other listed models expose the same
// FF1C:0092 collection, but not all were tested on hardware.
// Bluetooth levels are supplied by Windows.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x046A;
const PAGE: u16 = 0xFF1C;
const USAGE: u16 = 0x0092;
const LEN: u16 = 64;
const REPORT_ID: u8 = 0x04;
const STATUS_TYPE: u8 = 0x1A;

struct Model {
    key: &'static str,
    name: &'static str,
    receiver_pid: u16,
    cable_pid: u16,
}

const MODELS: &[Model] = &[
    Model { key: "cherry:mx30s", name: "CHERRY MX 3.0S Wireless", receiver_pid: 0x00EA, cable_pid: 0x00E3 },
    Model { key: "cherry:mxlp21", name: "CHERRY MX-LP 2.1 Compact Wireless", receiver_pid: 0x01B7, cable_pid: 0x01B2 },
    Model { key: "cherry:pixiu75", name: "CHERRY PIXIU 75", receiver_pid: 0x01E4, cable_pid: 0 },
    Model { key: "cherry:pixiu75p", name: "CHERRY PIXIU 75 Pokemon", receiver_pid: 0x01F9, cable_pid: 0 },
    Model { key: "cherry:pixiu98", name: "CHERRY PIXIU 98", receiver_pid: 0x01E8, cable_pid: 0 },
    Model { key: "cherry:mx83", name: "CHERRY MX 8.3", receiver_pid: 0x01DB, cable_pid: 0x01DA },
    Model { key: "cherry:mx82", name: "CHERRY MX 8.2 TKL Wireless", receiver_pid: 0x00EC, cable_pid: 0x00E5 },
    Model { key: "cherry:mx82xaga", name: "CHERRY MX 8.2 Xaga TKL Wireless", receiver_pid: 0x01C3, cable_pid: 0x01C2 },
    Model { key: "cherry:mx20s", name: "CHERRY MX 2.0S Wireless", receiver_pid: 0x01AC, cable_pid: 0 },
    Model { key: "cherry:mx20spro", name: "CHERRY MX 2.0S Pro", receiver_pid: 0x01E0, cable_pid: 0 },
    Model { key: "cherry:mx30sp", name: "CHERRY MX 3.0S Pokemon", receiver_pid: 0x01CF, cable_pid: 0x01CE },
    Model { key: "cherry:mx30spro", name: "CHERRY MX 3.0S Pro RGB Wireless", receiver_pid: 0x0305, cable_pid: 0 },
    Model { key: "cherry:mx101", name: "CHERRY MX 10.1", receiver_pid: 0x01F1, cable_pid: 0 },
];

fn build_query() -> Vec<u8> {
    let mut frame = vec![0; LEN as usize];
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
}

fn query(coll: &HidColl) -> Option<Vec<u8>> {
    let dev = HidDev::open(coll)?;
    dev.flush();
    let request = build_query();

    // The dongle answers only while the keyboard is awake.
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
            let Some(reply) = dev.read(left.min(u64::from(u32::MAX)) as u32) else {
                break;
            };
            if is_status_reply(&reply) {
                return Some(reply);
            }
        }
    }
    None
}

fn poll_cherry_keyboard(ctx: &mut PollContext, model: &Model) {
    // Prefer the cable and report at most one entry per model.
    for (pid, via) in [
        (model.cable_pid, "USB cable"),
        (model.receiver_pid, "2.4 GHz receiver"),
    ] {
        if pid == 0 || ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |coll| {
                coll.page == PAGE
                    && coll.usage == USAGE
                    && coll.in_len == LEN
                    && coll.out_len == LEN
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(reply) = query(&coll) else {
                continue;
            };
            let mut status = DeviceStatus::new(model.key, model.name, via, DeviceKind::Keyboard);
            if let (Some(&percent), Some(&powered)) = (reply.get(8), reply.get(9)) {
                if percent <= 100 {
                    status.percent = Some(percent);
                    status.charging = powered != 0;
                } else {
                    status.asleep = true;
                }
            }
            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            return;
        }
    }
}

// Cherry XTRFY 1K Mouse Receiver: 17-byte CompX reports on FF02:0002.
// Only link status (03) and power (04) are queried.
const XTRFY_PID: u16 = 0x0330;
const XTRFY_LEN: usize = 17;
const XTRFY_REPORT_ID: u8 = 0x08;
const XTRFY_LINK: u8 = 0x03;
const XTRFY_POWER: u8 = 0x04;

fn xtrfy_query(command: u8) -> Vec<u8> {
    let mut frame = vec![0; XTRFY_LEN];
    frame[0] = XTRFY_REPORT_ID;
    frame[1] = command;
    let sum = frame[..XTRFY_LEN - 1]
        .iter()
        .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    frame[XTRFY_LEN - 1] = 0x55u8.wrapping_sub(sum);
    frame
}

fn xtrfy_checksum_ok(reply: &[u8]) -> bool {
    if reply.len() != XTRFY_LEN {
        return false;
    }
    let sum = reply[..XTRFY_LEN - 1]
        .iter()
        .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    reply.get(XTRFY_LEN - 1) == Some(&0x55u8.wrapping_sub(sum))
}

fn xtrfy_exchange(dev: &HidDev, command: u8) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(&xtrfy_query(command), 300) {
        return None;
    }
    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() == XTRFY_LEN
            && reply.get(0) == Some(&XTRFY_REPORT_ID)
            && reply.get(1) == Some(&command)
            && xtrfy_checksum_ok(&reply)
        {
            return Some(reply);
        }
    }
}

fn poll_cherry_xtrfy(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, XTRFY_PID) {
        return;
    }
    let colls = ctx
        .find(VID, XTRFY_PID, |coll| {
            coll.page == 0xFF02
                && coll.usage == 0x0002
                && coll.in_len == XTRFY_LEN as u16
                && coll.out_len == XTRFY_LEN as u16
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    for coll in colls {
        let Some(dev) = HidDev::open(&coll) else {
            return;
        };
        let mut status = DeviceStatus::new(
            "cherry:xtrfy",
            "Cherry XTRFY wireless mouse",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        let mut answered = false;

        // Check the link before asking for power.
        if let Some(reply) = xtrfy_exchange(&dev, XTRFY_LINK) {
            answered = true;
            status.connected = reply.get(6).is_some_and(|&value| value != 0);
        }
        if !answered || status.connected {
            if let Some(reply) = xtrfy_exchange(&dev, XTRFY_POWER) {
                answered = true;
                status.connected = true;
                if let Some(&percent) = reply.get(6) {
                    if percent <= 100 {
                        status.percent = Some(percent);
                    }
                }
                status.charging = reply.get(7).is_some_and(|&value| value != 0);
                if let (Some(&high), Some(&low)) = (reply.get(8), reply.get(9)) {
                    status.millivolts = (u16::from(high) << 8) | u16::from(low);
                }
            } else if answered && status.connected {
                status.asleep = true;
            }
        }
        if !answered {
            return;
        }
        if !status.connected {
            ctx.claim(VID, XTRFY_PID);
            return;
        }
        status.grace_sec = 1800;
        ctx.add(status, VID, XTRFY_PID);
        return;
    }
}

pub fn poll_cherry(ctx: &mut PollContext) {
    for model in MODELS {
        poll_cherry_keyboard(ctx, model);
    }
    poll_cherry_xtrfy(ctx);
}
