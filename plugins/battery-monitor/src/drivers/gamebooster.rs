// GAMEBOOSTER GB-WM18W protocol read from Gamebooster_Inferno_Gaming_Mouse.exe 1.0
// and confirmed on hardware. FURYCUBE G11 uses selector 0x10, from an owner's
// USB capture. Command 0x81 reads status; the receiver's empty reply means the
// mouse is asleep or off, so the last battery level is kept.

use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, sleep_ms};

struct Model {
    vid: u16,
    pid: u16,
    name: &'static str,
    cable: bool,
    selector: u8,
}

const MODELS: &[Model] = &[
    Model { vid: 0x36A4, pid: 0x4001, name: "GAMEBOOSTER GB-WM18W", cable: false, selector: 0 },
    Model { vid: 0x36A4, pid: 0x4000, name: "GAMEBOOSTER GB-WM18W", cable: true, selector: 0 },
    Model { vid: 0xB6A4, pid: 0x4001, name: "GAMEBOOSTER GB-WM18W", cable: false, selector: 0 },
    Model { vid: 0xB6A4, pid: 0x4000, name: "GAMEBOOSTER GB-WM18W", cable: true, selector: 0 },
    // These share interface 2 and the 41-byte feature report; hardware untested.
    // Even product IDs are the mouse on its cable.
    Model { vid: 0xB6A4, pid: 0x40C1, name: "AULA SC580 EVO", cable: false, selector: 0 },
    Model { vid: 0xB6A4, pid: 0x40A1, name: "Fantech KANATA Wireless WG9RD", cable: false, selector: 0 },
    Model { vid: 0xB6A4, pid: 0x4091, name: "EWEADN G2 SE", cable: false, selector: 0 },
    Model { vid: 0xB6A4, pid: 0x4101, name: "SXS W909", cable: false, selector: 0 },
    Model { vid: 0xB6A4, pid: 0x4100, name: "W908 wireless mouse", cable: true, selector: 0 },
    Model { vid: 0x36A4, pid: 0x4081, name: "GPW-II wireless mouse", cable: false, selector: 0 },
    Model { vid: 0x36A4, pid: 0x4080, name: "EGA M15", cable: true, selector: 0 },
    Model { vid: 0xB832, pid: 0x0011, name: "FURYCUBE G11", cable: false, selector: 0x10 },
    Model { vid: 0xB832, pid: 0x0010, name: "FURYCUBE G11", cable: true, selector: 0x10 },
];

const REPORT: u8 = 0x06;
const CMD_STATUS: u8 = 0x81;
const FEAT_LEN: usize = 41;
static SEQ: Mutex<u8> = Mutex::new(0);

enum Reply {
    None,
    Silent,
    Status { link: u8, level: u8 },
}

fn query_status(dev: &HidDev, selector: u8) -> Reply {
    let (attempts, wait_ms) = if selector != 0 { (3, 310) } else { (5, 80) };
    let mut result = Reply::None;

    for _ in 0..attempts {
        let seq = {
            let mut guard = SEQ.lock().unwrap_or_else(|p| p.into_inner());
            *guard = (*guard).wrapping_add(1);
            if *guard == 0 {
                *guard = 1;
            }
            *guard
        };

        let mut request = vec![0u8; FEAT_LEN];
        request[0] = REPORT;
        request[2] = selector;
        request[3] = CMD_STATUS;
        request[4] = seq;
        request[8] = 3;
        if !dev.set_feature(&request) {
            return result;
        }

        sleep_ms(wait_ms);
        let Some(response) = dev.get_feature(REPORT) else {
            continue;
        };
        if response.len() < 12 || response.first() != Some(&REPORT) {
            continue;
        }

        if response.get(3) == Some(&0) && response.get(8) == Some(&0) {
            if response.iter().skip(1).all(|&byte| byte == 0) {
                result = Reply::Silent;
            }
            continue;
        }

        if response.get(2) != Some(&selector)
            || response.get(3) != Some(&CMD_STATUS)
            || response.get(4) != Some(&seq)
            || response.get(8) == Some(&0)
        {
            continue;
        }

        if let (Some(&link), Some(&level)) = (response.get(9), response.get(10)) {
            return Reply::Status { link, level };
        }
    }

    result
}

pub fn poll_gamebooster(ctx: &mut PollContext) {
    for model in MODELS {
        if ctx.is_claimed(model.vid, model.pid) {
            continue;
        }

        let collections = ctx
            .find(model.vid, model.pid, |coll| {
                coll.page == 0xFF01
                    && coll.usage == 0x0001
                    && usize::from(coll.feat_len) == FEAT_LEN
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let reply = query_status(&dev, model.selector);
            if matches!(reply, Reply::None) {
                continue;
            }

            let key = format!("gamebooster:{}:{}", hex4(model.vid), hex4(model.pid));
            let via = if model.cable { "USB cable" } else { "2.4 GHz receiver" };
            let mut status = DeviceStatus::new(&key, model.name, via, DeviceKind::Mouse);
            match reply {
                Reply::None => unreachable!(),
                Reply::Silent => status.asleep = true,
                Reply::Status { link: 0, .. } if !model.cable => status.connected = false,
                Reply::Status { level, .. } => {
                    status.percent = Some(clamp100(i32::from(level & 0x7F)));
                    status.charging = level & 0x80 != 0;
                }
            }
            ctx.add(status, model.vid, model.pid);
            break;
        }
    }
}
