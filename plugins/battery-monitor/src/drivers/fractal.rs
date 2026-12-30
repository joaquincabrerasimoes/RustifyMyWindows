// Fractal Design Scape headset protocol from Fractal's Adjust Pro WebHID
// configurator (adjust.fractal-design.com), classes BTDongle and Headset.
// Its charging bit was checked on a Scape with firmware shipped in 2026.
// The headset unlinks from the dongle while on its charging stand.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const REPORT_ID: u8 = 0x02;
const TYPE_DONGLE: u8 = 0x11;
const TYPE_HEADSET: u8 = 0xF1;
const GET_DEVICE_STATE: u8 = 0x21;

fn get_state(dev: &HidDev, device_type: u8) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(&[REPORT_ID, device_type, GET_DEVICE_STATE], 500) {
        return None;
    }

    let end = tick_ms().saturating_add(1000);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let response = dev.read(left.min(u32::MAX as u64) as u32)?;
        if response.len() >= 24
            && response.get(0) == Some(&REPORT_ID)
            && response.get(1) == Some(&device_type)
            && response.get(2) == Some(&GET_DEVICE_STATE)
        {
            return Some(response);
        }
    }
}

pub fn poll_fractal(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x36BC) {
        if pid != 0x0001 && pid != 0x2001 {
            continue;
        }
        let cable = pid == 0x2001;
        let colls = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF00
                    && coll.usage == 0x0001
                    && coll.out_len >= 4
                    && coll.in_len >= 24
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let mut status = DeviceStatus::new(
                "fractal:scape",
                "Fractal Scape",
                if cable { "USB cable" } else { "2.4 GHz dongle" },
                DeviceKind::Headset,
            );

            if !cable {
                let Some(response) = get_state(&dev, TYPE_DONGLE) else {
                    continue;
                };
                if response.get(4) != Some(&1) {
                    status.connected = false;
                    ctx.add(status, vid, pid);
                    break;
                }
            }

            let Some(response) = get_state(&dev, TYPE_HEADSET) else {
                continue;
            };
            let Some(&percent) = response.get(15) else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            status.percent = Some(percent);
            status.charging = response.get(23) == Some(&1);
            ctx.add(status, vid, pid);
            break;
        }
    }
}
