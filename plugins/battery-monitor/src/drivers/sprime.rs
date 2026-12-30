// Sprime PM1 protocol and product IDs: Sprime web driver (sprime.pro).
// Uses the same Nordic feature report 05 status query as the Ninjutso Sora V2.
// The bootloader (AC0B) is never queried.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

fn is_cable(pid: u16) -> bool {
    matches!(pid, 0xAC11 | 0xAC12 | 0xAC13)
}

fn is_receiver(pid: u16) -> bool {
    matches!(pid, 0xAC1C | 0xAD8C)
}

pub fn nordic_status_read(dev: &HidDev, cable: bool, status: &mut DeviceStatus) -> bool {
    let mut req = [0u8; 32];
    req[0] = 0x05;
    req[1] = 0x15;
    req[4] = 0x01;

    let mut answered = false;
    for attempt in 0..4 {
        if attempt != 0 {
            sleep_ms(90);
        }
        if !dev.set_feature(&req) {
            break;
        }
        sleep_ms(15);

        let Some(report) = dev.get_feature(0x05) else {
            continue;
        };
        if report.len() < 13
            || report.get(0) != Some(&0x05)
            || report.get(1) != Some(&0x15)
        {
            continue;
        }
        let (Some(&percent), Some(&charging), Some(&full), Some(&online)) = (
            report.get(9),
            report.get(10),
            report.get(11),
            report.get(12),
        ) else {
            continue;
        };
        if percent > 100 {
            continue;
        }

        answered = true;
        let full = full != 0;
        status.connected = cable || online != 0; // Receiver present, mouse off or out of range.
        status.percent = if !status.connected {
            None
        } else if full {
            Some(100)
        } else {
            Some(percent)
        };
        status.charging = status.connected && charging != 0 && !full;
        status.full = status.connected && full; // PR #632.
        if status.connected {
            break;
        }
    }
    answered
}

pub fn poll_sprime(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x1915) {
        if !is_cable(pid) && !is_receiver(pid) {
            continue;
        }
        let collections = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFFA0 && coll.usage == 1 && coll.feat_len >= 32
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let cable = is_cable(pid);
            let mut status = DeviceStatus::new("", "", "", DeviceKind::Mouse);
            if !nordic_status_read(&dev, cable, &mut status) {
                continue;
            }
            status.key = format!("sprime:{}:{}", hex4(vid), hex4(pid));
            status.name = "Sprime PM1".to_owned();
            status.via = if cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            }
            .to_owned();
            ctx.add(status, vid, pid);
            break;
        }
    }
}
