// Zebronics / other Compx-based wireless mice on the 2.4 GHz receiver 3554:FC0A.
//
// Source: local USB capture on a Zebronics wireless mouse with receiver 3554:FC0A.
// This PID and report shape are specific to it. The receiver can answer from cached
// state even when the mouse battery has been removed.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::hex4;

pub fn poll_zebronics(ctx: &mut PollContext) {
    const VID: u16 = 0x3554;
    const PID: u16 = 0xFC0A;
    const REPORT: u8 = 0x06;

    for (vid, pid) in ctx.products(VID) {
        if pid != PID {
            continue;
        }

        let colls = ctx
            .find(vid, pid, |c| {
                c.page == 0xFF02 && c.usage == 0x0002 && c.feat_len >= 8
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in &colls {
            let Some(dev) = HidDev::open_feature_only(coll) else {
                continue;
            };
            let Some(reply) = dev.get_feature(REPORT) else {
                continue;
            };
            if reply.len() < 8
                || reply.get(0) != Some(&REPORT)
                || reply.get(1) != Some(&0x00)
                || reply.get(2) != Some(&0x02)
            {
                continue;
            }
            let Some(&percent) = reply.get(5) else {
                continue;
            };
            if percent > 100 {
                continue;
            }

            let base = format!("zebronics:{}:{}", hex4(vid), hex4(pid));
            let mut status = DeviceStatus::new(
                &ctx.stable_key(&base),
                "Zebronics wireless mouse",
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.grace_sec = 1800;
            ctx.add(status, vid, pid);
            break;
        }
    }
}
