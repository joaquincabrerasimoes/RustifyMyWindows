// DEXP GS Flare protocol from krisgfx9/Wireless-Device-Battery-Monitor
// issue #4205: vendor app USBPcap captures and parser. Not hardware-tested here.
// The receiver also pushes 0E 20 reports on link changes.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x32C2;
const PID_FLARE: u16 = 0x0027;

fn query_status(device: &HidDev) -> Option<(u8, bool)> {
    device.flush();
    let mut request = [0_u8; 16];
    request[0] = 0x0E;
    request[1] = 0x20;
    if !device.write(&request, 500) {
        return None;
    }

    let deadline = tick_ms() + 1000;
    loop {
        let now = tick_ms();
        if now >= deadline {
            return None;
        }
        let wait_ms = (deadline - now).min(200) as u32;
        let Some(reply) = device.read(wait_ms) else {
            continue;
        };
        if reply.len() < 10
            || reply.first() != Some(&0x0E)
            || reply.get(1) != Some(&0x20)
        {
            continue;
        }
        return Some((*reply.get(8)?, (*reply.get(9)? & 0x80) != 0));
    }
}

pub fn poll_dexp(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        if pid != PID_FLARE {
            continue;
        }
        let collections = ctx
            .find(vid, pid, |c| {
                c.page == 0xFF0F
                    && c.usage == 0x0001
                    && c.in_len == 32
                    && c.out_len == 16
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            let Some(device) = HidDev::open(&coll) else {
                continue;
            };
            let Some((level, linked)) = query_status(&device) else {
                continue;
            };

            let key = format!("dexp:{}", hex4(pid));
            let mut status =
                DeviceStatus::new(&key, "DEXP GS Flare", "2.4 GHz receiver", DeviceKind::Mouse);
            status.connected = linked;
            if linked && (level & 0x7F) <= 100 {
                status.percent = Some(level & 0x7F);
                status.charging = (level & 0x80) != 0;
            }
            ctx.add(status, vid, pid);
            break;
        }
    }
}
