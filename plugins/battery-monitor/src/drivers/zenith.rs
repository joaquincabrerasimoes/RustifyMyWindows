// Zenith Pro mouse (260D:1114, "Segment" vendor software).
// The request and response checksums make the byte sum 0x55 modulo 256.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

fn poll_zenith_pid(ctx: &mut PollContext, pid: u16, via: &str) {
    const VID: u16 = 0x260D;

    if ctx.is_claimed(VID, pid) {
        return;
    }
    let colls = ctx
        .find(VID, pid, |c| {
            c.iface == 1
                && c.page == 0xFF02
                && c.usage == 2
                && c.in_len == 17
                && c.out_len == 17
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    if colls.len() != 1 {
        return;
    }

    let Some(dev) = HidDev::open(&colls[0]) else {
        return;
    };
    let mut request = [0u8; 17];
    request[0] = 0x08;
    request[1] = 0x04;
    request[16] = 0x49;
    dev.flush();
    if !dev.write(&request, 500) {
        return;
    }

    let end = tick_ms().saturating_add(1000);
    for _ in 0..32 {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return;
        }
        let Some(reply) = dev.read(left.min(u32::MAX as u64) as u32) else {
            return;
        };
        if reply.len() != 17
            || reply.get(0) != Some(&0x08)
            || reply.get(1) != Some(&0x04)
        {
            continue;
        }
        let Some(&percent) = reply.get(6) else {
            continue;
        };
        if percent > 100
            || reply.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)) != 0x55
        {
            continue;
        }
        let (Some(&charging), Some(&mv_hi), Some(&mv_lo)) =
            (reply.get(7), reply.get(8), reply.get(9))
        else {
            continue;
        };

        let key = format!("zenith:{}:{}", hex4(VID), hex4(pid));
        let mut status = DeviceStatus::new(&key, "Zenith Pro", via, DeviceKind::Mouse);
        status.percent = Some(percent);
        status.charging = charging != 0;
        status.millivolts = (u16::from(mv_hi) << 8) | u16::from(mv_lo);
        // The dongle stops answering while the mouse sleeps.
        status.grace_sec = 1800;
        ctx.add(status, VID, pid);
        return;
    }
}

pub fn poll_zenith(ctx: &mut PollContext) {
    poll_zenith_pid(ctx, 0x1114, "2.4 GHz receiver");
    poll_zenith_pid(ctx, 0x1143, "USB cable");
}
