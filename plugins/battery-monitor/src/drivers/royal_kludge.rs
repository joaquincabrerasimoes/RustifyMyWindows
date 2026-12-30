// Royal Kludge RK MG6 Pro protocol and product IDs come from the RK web driver
// at drive.rkgaming.com. Its QiWang battery query uses an unencrypted output
// report on the vendor collection.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

fn is_cable(pid: u16) -> bool {
    pid == 0x00A5 || pid == 0x00E5
}

fn poll_mg6(ctx: &mut PollContext, vid: u16, pid: u16) -> bool {
    let page = if is_cable(pid) { 0xFFF2 } else { 0xFF00 };
    let colls = ctx
        .find(vid, pid, |coll| {
            coll.page == page
                && coll.usage == 1
                && coll.out_len == 65
                && coll.in_len == 65
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in colls {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };

        let mut answered = false;
        let mut online = false;
        let mut percent = None;
        let mut millivolts = 0_u16;
        let mut plugged = false;

        for attempt in 0..3 {
            if online {
                break;
            }
            if attempt != 0 {
                sleep_ms(100);
            }
            dev.flush();
            if !dev.write(&[0x00, 0x01, 0x01, 0x02, 0x01], 500) {
                break;
            }

            // Other notifications can arrive on this collection.
            let end = tick_ms().saturating_add(600);
            while let Some(left) = end.checked_sub(tick_ms()).filter(|&left| left > 0) {
                let Some(reply) = dev.read(left as u32) else {
                    break;
                };
                if reply.len() < 11 {
                    break;
                }
                let Some(header) = reply.get(0..4) else {
                    break;
                };
                if (header[0] & 0x1F) != 0x01
                    || (header[1] & 0x0F) != 0x01
                    || header[2] != 0x02
                {
                    continue;
                }

                answered = true;
                if (header[3] & 0x10) == 0 {
                    break;
                }

                let Some(percent_bytes) = reply.get(6..8) else {
                    break;
                };
                let Ok(percent_bytes) = <[u8; 2]>::try_from(percent_bytes) else {
                    break;
                };
                let value = u16::from_le_bytes(percent_bytes);
                if value > 100 {
                    break;
                }

                let Some(voltage_bytes) = reply.get(4..6) else {
                    break;
                };
                let Ok(voltage_bytes) = <[u8; 2]>::try_from(voltage_bytes) else {
                    break;
                };
                online = true;
                percent = Some(value as u8);
                millivolts = u16::from_le_bytes(voltage_bytes);
                plugged = reply.get(10) != Some(&0);
                break;
            }
        }

        if !answered {
            continue;
        }

        let key = format!("rk:{}:{}", hex4(vid), hex4(pid));
        let via = if is_cable(pid) {
            "USB cable"
        } else {
            "2.4 GHz receiver"
        };
        let mut status = DeviceStatus::new(&key, "RK MG6 Pro", via, DeviceKind::Mouse);
        if online {
            status.percent = percent;
            if (3000..=4500).contains(&millivolts) {
                status.millivolts = millivolts;
            }
            status.charging = plugged || is_cable(pid);
        } else {
            // The receiver answered, but the mouse may be asleep or off.
            status.asleep = true;
        }
        ctx.add(status, vid, pid);
        return true;
    }
    false
}

pub fn poll_royal_kludge(ctx: &mut PollContext) {
    const VID: u16 = 0x2E3C;
    for (vid, pid) in ctx.products(VID) {
        if matches!(pid, 0x00A5 | 0x00A6 | 0x00E5 | 0x00E6) {
            poll_mg6(ctx, vid, pid);
        }
    }
}
