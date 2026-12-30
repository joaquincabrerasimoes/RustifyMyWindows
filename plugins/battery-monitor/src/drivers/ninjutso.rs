// Ninjutso Sora V2 protocol: NinjaForce bundled createSoraV2-DL6g5ddD.js.
// Ten / Ten Air protocol: NinjaForce (https://www.ninjaforce.co/)
// and https://github.com/DrStopor/ninjutso-battery-tray.
// Sora V3 connection behavior: HaloBattery docs/protocols.md.

use crate::devices::PollContext;
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

fn query_ten(dev: &HidDev, command: u8) -> Option<u8> {
    let mut request = [0u8; 16];
    request[0] = 0x06;
    request[1] = command;
    request[4] = 1;
    if !dev.set_feature(&request) {
        return None;
    }
    for _ in 0..3 {
        sleep_ms(30);
        if let Some(reply) = dev.get_feature(0x06) {
            if reply.len() == 16
                && reply.get(0) == Some(&0x06)
                && reply.get(1) == Some(&command)
            {
                return reply.get(8).copied();
            }
        }
    }
    None
}

fn poll_ten(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x093A) {
        let sora_v3 = pid == 0xEB02 || pid == 0xE010;
        let cable = pid == 0xE020 || pid == 0xE010;
        if pid != 0xEB01 && pid != 0xE020 && !sora_v3 {
            continue;
        }

        let colls = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF01 && coll.usage == 1 && coll.feat_len == 16
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            // NinjaForce does not ask the Sora V3 cable for online status.
            if pid != 0xE010 && query_ten(&dev, 0x13) != Some(1) {
                continue;
            }
            let Some(percent) = query_ten(&dev, 0x12) else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            let Some(charging) = query_ten(&dev, 0x11) else {
                continue;
            };

            let key = format!("ninjutso-ten:{}", hex4(pid));
            let mut name = hid::hid_product(&coll);
            if name.is_empty() {
                name = if sora_v3 {
                    "Ninjutso Sora V3"
                } else {
                    "Ninjutso Ten / Ten Air"
                }
                .to_owned();
            }
            let via = if cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, &name, via, DeviceKind::Mouse);
            status.percent = Some(percent);
            status.charging = charging != 0;
            ctx.add(status, vid, pid);
            break;
        }
    }
}

pub fn poll_ninjutso(ctx: &mut PollContext) {
    const VID: u16 = 0x1915;
    const RECEIVER_PID: u16 = 0xAE1C;
    const CABLE_PID: u16 = 0xAE11;
    const PIDS: [u16; 7] = [
        RECEIVER_PID,
        CABLE_PID,
        0xAE8A,
        0xAE8C,
        0xAE12,
        0xAE14,
        0xAE16,
    ];

    for pid in PIDS {
        let is_8k = pid != RECEIVER_PID && pid != CABLE_PID;
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let cable = pid == CABLE_PID;
        let colls = ctx
            .find(VID, pid, |coll| {
                coll.page == 0xFFA0 && coll.usage == 1 && coll.feat_len >= 32
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let mut request = [0u8; 32];
            request[0] = 0x05;
            request[1] = 0x15;
            request[4] = 1;

            let mut reading = None;
            for attempt in 0..4 {
                if attempt != 0 {
                    sleep_ms(90);
                }
                if !dev.set_feature(&request) {
                    break;
                }
                sleep_ms(15);
                let Some(reply) = dev.get_feature(0x05) else {
                    continue;
                };
                if reply.len() < 13
                    || reply.get(0) != Some(&0x05)
                    || reply.get(1) != Some(&0x15)
                {
                    continue;
                }
                let (Some(&battery), Some(&charging), Some(&online)) =
                    (reply.get(9), reply.get(10), reply.get(12))
                else {
                    continue;
                };
                if battery > 100 {
                    continue;
                }

                let connected = cable || online != 0 || (is_8k && charging != 0);
                reading = Some((connected, battery, charging));
                if connected {
                    break;
                }
            }
            let Some((connected, battery, charging)) = reading else {
                continue;
            };

            let key = format!("ninjutso:{}:{}", hex4(VID), hex4(pid));
            let name = if is_8k {
                "Ninjutso Sora V2 8K"
            } else {
                "Ninjutso Sora V2"
            };
            let via = if cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, name, via, DeviceKind::Mouse);
            status.connected = connected;
            if connected {
                status.percent = Some(if battery == 0 { 100 } else { battery });
                status.charging = charging != 0;
            }
            ctx.add(status, VID, pid);
            break;
        }
    }
    poll_ten(ctx);
}
