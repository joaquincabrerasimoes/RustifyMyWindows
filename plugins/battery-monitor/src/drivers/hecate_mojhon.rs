// HECATE G5 Max protocol was captured from HECATE's software by a user
// and verified over its receiver and cable.
// MOJHON protocol: VigilWatt (MIT), github.com/evren-oct/vigil-watt,
// docs/hardware/brands/mojhon.md, from captures of the maker's app.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::ask_hid;

pub fn poll_hecate_g5(ctx: &mut PollContext) {
    const VID: u16 = 0x35BB;

    // The cable is asked first; both connections are one headset.
    for (pid, report, reply_kind, via) in [
        (0xA211, 0xE0, 0x07, "USB cable"),
        (0xA00B, 0xD0, 0x0A, "2.4 GHz receiver"),
    ] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        if ctx.out.iter().any(|s| s.key == "hecate:g5max") {
            ctx.claim(VID, pid);
            continue;
        }
        let colls = ctx
            .find(VID, pid, |c| {
                c.page == 0xFF02
                    && c.usage == 0x0002
                    && c.in_len == 64
                    && c.out_len == 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        if colls.is_empty() {
            continue;
        }

        let mut status =
            DeviceStatus::new("hecate:g5max", "HECATE G5 Max", via, DeviceKind::Headset);
        status.grace_sec = 600;
        status.connected = false;

        for coll in &colls {
            let Some(dev) = HidDev::open(coll) else {
                continue;
            };
            if ask_hid(&dev, &[report, 0x35, 0xBB, 0x01], 800, true, |r| {
                if r.len() < 8
                    || r.get(0) != Some(&report)
                    || r.get(1) != Some(&0x35)
                    || r.get(2) != Some(&0xBB)
                    || r.get(3) != Some(&reply_kind)
                    || r.get(4) != Some(&0x00)
                    || r.get(5) != Some(&0x01)
                {
                    return false;
                }
                let Some(&level) = r.get(6) else {
                    return false;
                };
                if !(1..=100).contains(&level) {
                    return false;
                }
                status.percent = Some(level);
                status.charging = r.get(7).copied().unwrap_or(0) != 0;
                status.connected = true;
                true
            }) {
                break;
            }
        }
        ctx.add(status, VID, pid);
    }
}

fn poll_mojhon_pad(
    ctx: &mut PollContext,
    vid: u16,
    pid: u16,
    page: u16,
    key: &str,
    name: &str,
    unproven: bool,
) {
    if ctx.is_claimed(vid, pid) {
        return;
    }
    let colls = ctx
        .find(vid, pid, |c| {
            c.page == page && c.in_len == 65 && c.out_len == 65
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let Some(coll) = colls.first() else {
        return;
    };
    let Some(dev) = HidDev::open(coll) else {
        return;
    };

    let mut status = DeviceStatus::new(key, name, "2.4 GHz receiver", DeviceKind::Gamepad);
    status.grace_sec = 300;
    status.connected = false;
    ask_hid(
        &dev,
        &[0x00, 0xA5, 0x04, 0x04, 0xAD],
        800,
        true,
        |r| {
            if r.len() < 2 {
                return false;
            }
            let Some(&length_byte) = r.get(1) else {
                return false;
            };
            let len = usize::from(length_byte);
            if r.get(0) != Some(&0xA5) || len < 5 || len > r.len() || r.get(2) != Some(&0x04) {
                return false;
            }
            let Some(&level) = r.get(3) else {
                return false;
            };
            if level > 100 {
                return false;
            }
            let sum = r[..len - 1]
                .iter()
                .fold(0u8, |acc, byte| acc.wrapping_add(*byte));
            if r.get(len - 1) != Some(&sum) {
                return false;
            }
            status.percent = Some(level);
            status.charging = len > 5 && r.get(4) == Some(&0x01);
            status.connected = true;
            true
        },
    );
    if unproven && !status.connected {
        return; // Never answered: leave the ID to the other readers.
    }
    ctx.add(status, vid, pid);
}

pub fn poll_mojhon(ctx: &mut PollContext) {
    poll_mojhon_pad(ctx, 0xE2B7, 0x122C, 0xFFAB, "mojhon:122c", "MOJHON gamepad", false);
    poll_mojhon_pad(ctx, 0x413D, 0x2104, 0xFF7A, "mojhon:2104", "MOJHON BLITZ 2", false);
    // The same collection as the BLITZ 2; hardware untested.
    poll_mojhon_pad(ctx, 0x413D, 0x2204, 0xFF7A, "mojhon:2204", "MOJHON gamepad", true);
    poll_mojhon_pad(ctx, 0x413D, 0x2106, 0xFF7A, "mojhon:2106", "MOJHON gamepad", true);
    poll_mojhon_pad(ctx, 0x3537, 0x2106, 0xFF7A, "mojhon:3537:2106", "MOJHON gamepad", true);
}
