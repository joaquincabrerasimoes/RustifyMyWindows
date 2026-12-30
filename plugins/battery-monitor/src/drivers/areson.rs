// Redragon wireless mice on Areson/CompX 25A7 receivers.
// Sources: https://github.com/Qehbr/m913-ctl,
// https://github.com/Doomguy-BFG9000/redragon-m913-battery-tray,
// and the owner's capture of official Redragon software with an M915RGB-WL.
// Only the listed product IDs use this query. FA7B and FA7C use another scale.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, sleep_ms};

#[derive(Default)]
struct Power {
    percent: Option<u8>,
    charging: bool,
}

fn flexible_level(report: &[u8], level: usize, charge: usize) -> Option<(u8, bool)> {
    let percent = *report.get(level)?;
    let charging = *report.get(charge)?;
    if !(1..=100).contains(&percent) || charging > 1 {
        return None;
    }
    Some((percent, charging != 0))
}

fn query_power(cmd: &HidDev, reply: &HidDev, out: &mut Power, flexible: bool) -> bool {
    let mut request = [0u8; 17];
    request[0] = 0x08;
    request[1] = 0x04;
    let sum: u32 = request[..16].iter().map(|&byte| u32::from(byte)).sum();
    request[16] = 0x55u8.wrapping_sub(sum as u8);

    for attempt in 0..2 {
        if attempt != 0 {
            sleep_ms(200);
        }
        // A queued report must not be mistaken for the answer.
        reply.flush();
        if !cmd.set_feature(&request) {
            return false;
        }
        let Some(report) = reply.read(1800) else {
            continue;
        };
        if report.len() < 17 {
            continue;
        }

        let total = report
            .iter()
            .fold(0u32, |sum, &byte| sum.wrapping_add(u32::from(byte)));
        if total & 0xFF == 0x55
            && report.get(0) == Some(&0x09)
            && report.get(1) == Some(&0x04)
            && report.get(2) == Some(&0x00)
            && report.get(6).is_some_and(|&level| level <= 10)
        {
            out.percent = report.get(6).map(|&level| clamp100(i32::from(level) * 10));
            out.charging = report.get(7).is_some_and(|&charge| charge != 0);
            return true;
        }

        if flexible {
            // FA99 also accepts the sibling Fantech reply layout.
            let value = if report.get(0) == Some(&0x04) {
                flexible_level(&report, 5, 6)
                    .or_else(|| flexible_level(&report, 4, 5))
            } else {
                None
            }
            .or_else(|| {
                if report.get(1) == Some(&0x04) {
                    flexible_level(&report, 6, 7)
                } else {
                    None
                }
            });
            if let Some((percent, charging)) = value {
                out.percent = Some(percent);
                out.charging = charging;
                return true;
            }
        }
    }
    false
}

fn probe(ctx: &mut PollContext, cmd_coll: &HidColl, reply_coll: &HidColl, vid: u16, pid: u16) -> bool {
    let Some(cmd) = HidDev::open_feature_only(cmd_coll) else {
        return false;
    };
    let Some(reply) = HidDev::open(reply_coll) else {
        return false;
    };
    let mut power = Power::default();
    if !query_power(&cmd, &reply, &mut power, pid == 0xFA99) {
        return false;
    }

    let key = format!("areson:{}:{}", hex4(vid), hex4(pid));
    let mut status = DeviceStatus::new(
        &key,
        if pid == 0xFA99 {
            "Xtrfy M4 RGB Wireless"
        } else {
            "Redragon wireless mouse"
        },
        "2.4 GHz receiver",
        DeviceKind::Mouse,
    );
    status.percent = power.percent;
    status.charging = power.charging;
    status.grace_sec = 1800;
    ctx.add(status, vid, pid);
    true
}

pub fn poll_areson(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x25A7) {
        if !matches!(
            pid,
            0xFA07
                | 0xFA08
                | 0xFA09
                | 0xFA0A
                | 0xFA34
                | 0xFA48
                | 0xFA49
                | 0xFA55
                | 0xFA99
                | 0xFA4A
        ) {
            continue;
        }

        let commands = ctx
            .find(vid, pid, |coll| {
                coll.iface == 1
                    && coll.page == 0xFF02
                    && coll.usage == 0x0002
                    && coll.feat_len >= 17
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let replies = ctx
            .find(vid, pid, |coll| {
                coll.iface == 1
                    && coll.page == 0xFF01
                    && coll.usage == 0x0000
                    && coll.in_len >= 17
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        let mut done = false;
        for command in &commands {
            for reply in &replies {
                if probe(ctx, command, reply, vid, pid) {
                    done = true;
                    break;
                }
            }
            if done {
                break;
            }
        }
    }
}
