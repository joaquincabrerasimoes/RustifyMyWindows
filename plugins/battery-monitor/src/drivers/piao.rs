// IPI PIAO / PIAO-2.4G protocol, confirmed on hardware and in IPI's
// official web driver: https://shan.ipigame.cn/devices
// Only the original link and battery feature queries are sent.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

const VID: u16 = 0x372E;
const REPORT_ID: u8 = 0x03;
const LEN: usize = 64;

fn is_piao(pid: u16) -> Option<bool> {
    match pid {
        0x1014 => Some(true),
        0x1015 | 0x1028 | 0x1056 => Some(false),
        _ => None,
    }
}

fn request(cmd: u8, sub: u8) -> [u8; LEN] {
    let mut frame = [0u8; LEN];
    frame[0] = REPORT_ID;
    frame[2] = 0x50;
    frame[5] = cmd;
    frame[6] = sub;
    frame[1] = frame[1..]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    frame
}

fn query(dev: &HidDev, cmd: u8, sub: u8) -> Option<Vec<u8>> {
    if !dev.set_feature(&request(cmd, sub)) {
        return None;
    }

    // A sleeping mouse needs several frames. Poke the link before the fourth
    // getBasics read, just as the original driver does.
    for attempt in 0..6 {
        if attempt == 3 && cmd == 0x4F {
            let _ = dev.set_feature(&request(0x47, 0x00));
        }
        sleep_ms(120);
        let Some(reply) = dev.get_feature(REPORT_ID) else {
            continue;
        };
        if reply.len() < 8
            || reply.get(0) != Some(&REPORT_ID)
            || reply.get(2) != Some(&0)
            || reply.get(4) != Some(&0)
        {
            continue;
        }

        // Link frames may echo cmd at byte 5. Value frames may echo the sub,
        // its low nibble, or its low seven bits there.
        let offset = if reply.get(5) == Some(&cmd) {
            7usize
        } else if reply.get(5) == Some(&sub)
            || reply.get(5) == Some(&(sub & 0x0F))
            || reply.get(5) == Some(&(sub & 0x7F))
        {
            6usize
        } else {
            continue;
        };
        let Some(&length_byte) = reply.get(3) else {
            continue;
        };
        let length = usize::from(length_byte);
        if length == 0 {
            continue;
        }
        if let Some(data) = reply.get(offset..offset + length) {
            return Some(data.to_vec());
        }
    }
    None
}

pub fn poll_piao(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        let Some(wireless) = is_piao(pid) else {
            continue;
        };
        let colls: Vec<HidColl> = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF00 && coll.usage == 1 && usize::from(coll.feat_len) == LEN
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let key = format!("piao:{}:{}", hex4(vid), hex4(pid));
            let via = if wireless {
                "2.4 GHz receiver"
            } else {
                "USB cable"
            };
            let mut status =
                DeviceStatus::new(&key, "IPI PIAO wireless mouse", via, DeviceKind::Mouse);
            status.grace_sec = 600;

            if wireless {
                let Some(link) = query(&dev, 0x47, 0x00) else {
                    continue;
                };
                if link.first().is_none_or(|value| *value == 0) {
                    status.connected = false;
                    ctx.add(status, vid, pid);
                    break;
                }
            }

            let Some(data) = query(&dev, 0x4F, 0x81) else {
                // The receiver is linked, but getBasics may report a sleeping mouse.
                status.asleep = true;
                ctx.add(status, vid, pid);
                break;
            };
            let Some(&raw) = data.first() else {
                status.asleep = true;
                ctx.add(status, vid, pid);
                break;
            };

            // Bit 7 is charging; bits 0-6 are percent. Raw E4 means 100%
            // while charging, as confirmed by the vendor's firmware update.
            let level = raw & 0x7F;
            if level > 100 {
                continue;
            }
            status.percent = Some(level);
            status.charging = raw & 0x80 != 0;
            status.full = status.charging && level >= 100;
            ctx.add(status, vid, pid);
            break;
        }
    }
}
