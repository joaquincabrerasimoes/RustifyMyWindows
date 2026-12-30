// EWEADN S7/S9 and related BeiYing protocol mice. IDs and protocol details
// come from EWEADN's config.xml and official web driver (new-hub.eweadn.cn).
// RK M3 details come from RK's web driver (drive.rkgaming.com).
// MACHENIKE L9 X1 IDs are credited to BrimDeck, Brands/Eweadn.cs.
// Only the original read commands are sent.
use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

const VIDS: [u16; 4] = [0x372E, 0x374A, 0x41E4, 0x331A];
const REPORT_ID: u8 = 0x03;

#[derive(Clone, Copy)]
struct Model {
    vid: u16,
    pid: u16,
    name: &'static str,
    via: &'static str,
    link_check: bool,
    rk: bool,
    either: bool,
}

const MODELS: &[Model] = &[
    Model { vid: 0x372E, pid: 0x1026, name: "EWEADN wireless mouse", via: "2.4 GHz receiver", link_check: true, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x1033, name: "EWEADN wireless mouse", via: "2.4 GHz receiver", link_check: true, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x103D, name: "EWEADN wireless mouse", via: "2.4 GHz receiver", link_check: true, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x1055, name: "EWEADN wireless mouse", via: "2.4 GHz receiver", link_check: true, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x1027, name: "EWEADN S9 Ultra", via: "USB cable", link_check: false, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x1029, name: "EWEADN S9 Pro", via: "USB cable", link_check: false, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x105E, name: "EWEADN S9 Max", via: "USB cable", link_check: false, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x108D, name: "EWEADN S9 Ultra+", via: "USB cable", link_check: false, rk: false, either: false },
    Model { vid: 0x372E, pid: 0x1019, name: "RK M3", via: "2.4 GHz receiver", link_check: false, rk: true, either: false },
    Model { vid: 0x372E, pid: 0x102A, name: "RK M3", via: "USB cable", link_check: false, rk: true, either: false },
    // MACHENIKE L9 X1 receiver and cables; untested here.
    Model { vid: 0x372E, pid: 0x101F, name: "MACHENIKE L9 X1", via: "2.4 GHz receiver", link_check: false, rk: true, either: false },
    Model { vid: 0x372E, pid: 0x1020, name: "MACHENIKE L9 X1", via: "USB cable", link_check: false, rk: true, either: false },
    Model { vid: 0x372E, pid: 0x104F, name: "MACHENIKE L9 X1", via: "USB cable", link_check: false, rk: true, either: false },
    // Device-request IDs; try both protocol variants and require a valid level.
    Model { vid: 0x372E, pid: 0x103F, name: "RK MG5", via: "USB", link_check: false, rk: true, either: true },
    Model { vid: 0x372E, pid: 0x106E, name: "EWEADN S7 Ultra", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x372E, pid: 0x10C5, name: "PIAO 88 Pro", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x372E, pid: 0x101C, name: "ML9 MINI 8K", via: "USB", link_check: false, rk: true, either: true },
    Model { vid: 0x374A, pid: 0xA302, name: "Valkyrie M1 Pro", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x374A, pid: 0xA305, name: "Valkyrie M2", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x374A, pid: 0xA307, name: "Valkyrie M2 Pro", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x374A, pid: 0xA308, name: "Valkyrie M2 Pro", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x374A, pid: 0xA312, name: "Valkyrie M3", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x374A, pid: 0xA313, name: "Valkyrie M3", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x374A, pid: 0xA315, name: "Valkyrie M3 Pro", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x374A, pid: 0xA316, name: "Valkyrie M3 Pro", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x41E4, pid: 0x1001, name: "MCHOSE G7 Max", via: "USB", link_check: false, rk: false, either: true },
    Model { vid: 0x331A, pid: 0x503F, name: "Zircon 880 Pro", via: "USB", link_check: false, rk: false, either: true },
];

fn find_model(vid: u16, pid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.vid == vid && model.pid == pid)
}

fn query(dev: &HidDev, model: &Model, cmd: u8, sub: u8) -> Option<Vec<u8>> {
    let sn = if model.rk { 0x02 } else { 0x00 };
    let mut req = vec![0; 64];
    req[0] = REPORT_ID;
    req[2] = 0x50;
    req[4] = sn;
    req[5] = cmd;
    req[6] = sub;
    req[1] = req[1..]
        .iter()
        .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    if !dev.set_feature(&req) {
        return None;
    }

    for attempt in 0..3 {
        sleep_ms(if model.rk && attempt == 0 { 200 } else { 100 });
        let Some(reply) = dev.get_feature(REPORT_ID) else {
            continue;
        };
        if reply.len() < 8 || reply.get(0) != Some(&REPORT_ID) {
            continue;
        }
        if reply.get(2) != Some(&0) || reply.get(4) != Some(&sn) {
            continue;
        }
        if model.rk && reply.get(5) != Some(&1) {
            continue;
        }
        let Some(&len) = reply.get(3) else {
            continue;
        };
        let len = usize::from(len);
        if len == 0 {
            continue;
        }
        if let Some(data) = reply.get(6..6 + len) {
            return Some(data.to_vec());
        }
    }
    None
}

fn query_either(dev: &HidDev, model: &Model) -> Option<Vec<u8>> {
    let mut variant = *model;
    for _ in 0..2 {
        if let Some(data) = query(dev, &variant, 0x4F, 0x81) {
            if let Some(&first) = data.first() {
                let level = first & 0x7F;
                if (1..=100).contains(&level) {
                    return Some(data);
                }
            }
        }
        variant.rk = !variant.rk;
    }
    None
}

fn poll_vendor(ctx: &mut PollContext, vendor: u16) {
    for (vid, pid) in ctx.products(vendor) {
        let Some(model) = find_model(vid, pid) else {
            continue;
        };
        let colls = ctx
            .find(vid, pid, |c| {
                c.page == 0xFF00 && c.usage == 1 && c.feat_len == 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let key = if model.either {
                ctx.stable_key(&format!("beiying:{}:{}", hex4(vid), hex4(pid)))
            } else if model.rk {
                let prefix = if pid == 0x1019 || pid == 0x102A {
                    "rk:"
                } else {
                    "machenike:"
                };
                ctx.stable_key(&format!("{prefix}{}", hex4(pid)))
            } else {
                format!("eweadn:{}", coll.path_string())
            };
            let mut status =
                DeviceStatus::new(&key, model.name, model.via, DeviceKind::Mouse);
            status.grace_sec = 600;

            if model.link_check {
                let Some(data) = query(&dev, model, 0x47, 0x00) else {
                    continue;
                };
                if data.first() != Some(&1) {
                    status.connected = false;
                    ctx.add(status, vid, pid);
                    break;
                }
            }

            let data = if model.either {
                query_either(&dev, model)
            } else {
                query(&dev, model, 0x4F, 0x81)
            };
            let Some(data) = data else {
                continue;
            };
            let Some(&first) = data.first() else {
                continue;
            };
            let level = first & 0x7F;
            if level > 100 {
                continue;
            }
            status.percent = Some(level);
            status.charging = first & 0x80 != 0;
            ctx.add(status, vid, pid);
            break;
        }
    }
}

pub fn poll_eweadn(ctx: &mut PollContext) {
    for vid in VIDS {
        poll_vendor(ctx, vid);
    }
}
