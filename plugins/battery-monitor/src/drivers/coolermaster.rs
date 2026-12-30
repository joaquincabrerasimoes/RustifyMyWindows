// Cooler Master MM712 and MM731 protocol:
// github.com/syntactic-spice/coolermaster-usb-protocol (docs/PROTOCOL.md)
// github.com/riVFerd/MM731-Controller
// MM712 was verified on hardware. MM731 battery and model bytes were not.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x2516;
const DONGLE: u16 = 0x01B7;
const MM712_CABLE: u16 = 0x0169;
const MM731_CABLE: u16 = 0x0167;

fn model_name(pid: u16, model: u8) -> &'static str {
    if pid == MM712_CABLE || (pid == DONGLE && model == 0x50) {
        "Cooler Master MM712"
    } else if pid == MM731_CABLE || (pid == DONGLE && model == 0x70) {
        "Cooler Master MM731"
    } else {
        "Cooler Master wireless mouse"
    }
}

fn query_status(dev: &HidDev) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(&[0x00, 0x46, 0x81, 0x00], 500) {
        return None;
    }
    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 13 {
            return None;
        }
        if reply.get(0) == Some(&0x47) && reply.get(1) == Some(&0x81) {
            return Some(reply);
        }
    }
}

pub fn poll_cooler_master(ctx: &mut PollContext) {
    // Product IDs are sorted, so the cable IDs are examined before the dongle.
    for (vid, pid) in ctx.products(VID) {
        if pid != DONGLE && pid != MM712_CABLE && pid != MM731_CABLE {
            continue;
        }
        let colls = ctx
            .find(vid, pid, |coll| coll.iface == 3 && coll.page == 0xFF0A)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let Some(reply) = query_status(&dev) else {
                continue;
            };
            let (Some(&model), Some(&percent), Some(&charging), Some(&link)) =
                (reply.get(2), reply.get(10), reply.get(11), reply.get(12))
            else {
                continue;
            };

            let key = format!("coolermaster:{}", hex4(pid));
            let name = model_name(pid, model);
            let via = if link == 0 {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, name, via, DeviceKind::Mouse);
            if (1..=100).contains(&percent) {
                status.percent = Some(percent);
            }
            status.charging = charging != 0;
            status.grace_sec = 1800;

            // Cable and dongle can both report the same mouse.
            let mut duplicate = false;
            for existing in &mut ctx.out {
                if existing.name == status.name {
                    duplicate = true;
                    existing.charging |= status.charging;
                }
            }
            if duplicate {
                ctx.claim(vid, pid);
            } else {
                ctx.add(status, vid, pid);
            }
            break;
        }
    }
}
