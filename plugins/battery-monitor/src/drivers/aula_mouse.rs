// AULA X9 Ultra, verified on receiver 320F:22A0, FF1C:0092, 64-byte reports.
// Protocol references: https://github.com/HeyOkay/HaloBattery/issues/325
// and https://github.com/ahmedkhursheed23/HaloBattery/blob/main/providers/lofree.py
// Independently verified: START 01, battery 1A, END 02, report ID 04.
// The receiver caches the level. A pushed AA link-down frame marks it asleep;
// lack of a heartbeat is not proof of disconnection. Zero is an uninitialised cache.
// Only read-state transactions; no settings, pairing or firmware commands.
// AULA X9 on receiver 320F:22BA ("AULA-X9", same collection and protocol;
// device request, untested here).
use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x320F;

struct Receiver {
    pid: u16,
    product: &'static str,
    name: &'static str,
    key: &'static str,
}

const RECEIVERS: [Receiver; 2] = [
    Receiver {
        pid: 0x22A0,
        product: "AULA-8K Dongle",
        name: "AULA wireless mouse (X9 / V9)",
        key: "aula_mouse:320F:22A0",
    },
    Receiver {
        pid: 0x22BA,
        product: "AULA-X9",
        name: "AULA X9",
        key: "aula_mouse:320F:22BA",
    },
];

fn request(cmd: u8) -> [u8; 64] {
    let mut frame = [0; 64];
    frame[0] = 4;
    frame[3] = cmd;
    frame
}

fn is_heartbeat(reply: &[u8]) -> bool {
    reply.len() >= 9
        && reply.get(0) == Some(&4)
        && reply.get(1) == Some(&0xAA)
        && reply.get(2) == Some(&0)
        && reply.get(3) == Some(&0xAA)
        && matches!(reply.get(8), Some(0 | 0xFF))
}

fn is_reply(reply: &[u8], cmd: u8) -> bool {
    reply.len() >= 8
        && reply.get(0) == Some(&4)
        && reply.get(1) == Some(&0)
        && reply.get(2) == Some(&0)
        && reply.get(3) == Some(&cmd)
        && reply.get(4) == Some(&0)
        && reply.get(5) == Some(&0)
        && reply.get(6) == Some(&0)
        && reply.get(7) == Some(&0)
}

fn parse_battery(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 10 || !is_reply(reply, 0x1A) {
        return None;
    }
    let (&percent, &power) = (reply.get(8)?, reply.get(9)?);
    if percent == 0 || percent > 100 || power > 2 {
        return None;
    }
    Some((percent, power != 0))
}

fn wait_reply(dev: &HidDev, cmd: u8, end: u64, link_down: &mut bool) -> Option<Vec<u8>> {
    while tick_ms() < end {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            break;
        }
        let Some(reply) = dev.read(left.min(100) as u32) else {
            continue;
        };
        if is_heartbeat(&reply) {
            *link_down = reply.get(8) == Some(&0);
            continue;
        }
        if is_reply(&reply, cmd) && (cmd != 0x1A || reply.len() >= 10) {
            return Some(reply);
        }
    }
    None
}

fn read_battery(c: &HidColl, link_down: &mut bool) -> Option<(u8, bool)> {
    let dev = HidDev::open(c)?;
    dev.flush();
    // Entire transaction, including cleanup, is bounded to one second.
    let end = tick_ms().saturating_add(1000);
    if !dev.write(&request(1), 150) {
        return None;
    }

    let started = wait_reply(&dev, 1, end.saturating_sub(550), link_down).is_some();
    let mut battery = None;
    if started && dev.write(&request(0x1A), 150) {
        if let Some(reply) = wait_reply(&dev, 0x1A, end.saturating_sub(200), link_down) {
            battery = parse_battery(&reply);
        }
    }

    // End even after a missing acknowledgement, to leave no transaction open.
    if dev.write(&request(2), 100) {
        let _ = wait_reply(&dev, 2, end, link_down);
    }
    battery
}

pub fn poll_aula_mouse(ctx: &mut PollContext) {
    for receiver in &RECEIVERS {
        if ctx.is_claimed(VID, receiver.pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, receiver.pid, |c| {
                c.iface == 1
                    && c.page == 0xFF1C
                    && c.usage == 0x0092
                    && c.in_len == 64
                    && c.out_len == 64
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            if hid::hid_product(&coll) != receiver.product {
                continue;
            }
            let mut status = DeviceStatus::new(
                receiver.key,
                receiver.name,
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.grace_sec = 1800;
            let mut link_down = false;
            if let Some((percent, charging)) = read_battery(&coll, &mut link_down) {
                if !link_down {
                    status.percent = Some(percent);
                    status.charging = charging;
                } else {
                    status.asleep = true;
                }
            } else {
                status.asleep = true;
            }
            ctx.add(status, VID, receiver.pid);
            break;
        }
    }
}
