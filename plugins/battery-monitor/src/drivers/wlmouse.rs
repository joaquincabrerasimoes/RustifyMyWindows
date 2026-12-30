// WLMouse battery protocol from github.com/djnawara/mouse-gauge and
// github.com/Waturus/HaloBattery (providers/wlmouse.py).
// Additional model IDs were recorded in owner device dumps and device requests.
// A887/A888 are excluded because the available sources disagree on their protocol.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

const VID: u16 = 0x36A7;

struct Model {
    pid: u16,
    receiver: bool,
    name: &'static str,
    receiver_pid: u16,
}

// Cables come first so an answering cable can claim its receiver.
const MODELS: &[Model] = &[
    Model { pid: 0xA879, receiver: false, name: "WLMouse Sword X 8K", receiver_pid: 0xA878 },
    Model { pid: 0xA884, receiver: false, name: "WLMouse Beast X 8K", receiver_pid: 0xA883 },
    Model { pid: 0xA861, receiver: false, name: "WLMouse Beast G", receiver_pid: 0xA860 },
    Model { pid: 0xA869, receiver: false, name: "WLMouse Beast X Mini Pro", receiver_pid: 0xA868 },
    Model { pid: 0xA866, receiver: false, name: "WLMouse mouse", receiver_pid: 0 },
    Model { pid: 0xA867, receiver: false, name: "WLMouse mouse", receiver_pid: 0 },
    Model { pid: 0xA871, receiver: false, name: "WLMouse Beast X Pro", receiver_pid: 0xA870 },
    Model { pid: 0xA886, receiver: false, name: "WLMouse Beast X Mini", receiver_pid: 0xA885 },
    Model { pid: 0xA864, receiver: false, name: "WLMouse HUAN", receiver_pid: 0xA863 },
    Model { pid: 0xA859, receiver: false, name: "WLMouse HUAN M", receiver_pid: 0 },
    Model { pid: 0xA873, receiver: false, name: "WLMouse STRIDER", receiver_pid: 0xA872 },
    Model { pid: 0xA881, receiver: false, name: "WLMouse Beast MAX", receiver_pid: 0xA880 },
    Model { pid: 0xA875, receiver: false, name: "WLMouse YING", receiver_pid: 0xA874 },
    Model { pid: 0xA863, receiver: true, name: "WLMouse HUAN", receiver_pid: 0 },
    Model { pid: 0xA872, receiver: true, name: "WLMouse STRIDER", receiver_pid: 0 },
    Model { pid: 0xA856, receiver: true, name: "WLMouse Beast X V2", receiver_pid: 0 },
    Model { pid: 0xA860, receiver: true, name: "WLMouse Beast G", receiver_pid: 0 },
    Model { pid: 0xA868, receiver: true, name: "WLMouse Beast X Mini Pro", receiver_pid: 0 },
    Model { pid: 0xA870, receiver: true, name: "WLMouse Beast X Pro", receiver_pid: 0 },
    Model { pid: 0xA878, receiver: true, name: "WLMouse Sword X 8K", receiver_pid: 0 },
    Model { pid: 0xA880, receiver: true, name: "WLMouse Beast MAX", receiver_pid: 0 },
    Model { pid: 0xA882, receiver: true, name: "WLMouse mouse", receiver_pid: 0 },
    Model { pid: 0xA883, receiver: true, name: "WLMouse Beast X 8K", receiver_pid: 0 },
    Model { pid: 0xA885, receiver: true, name: "WLMouse Beast X Mini", receiver_pid: 0 },
];

enum Reply {
    Battery(u8, bool),
    Asleep,
    None,
}

fn query(dev: &HidDev) -> Reply {
    let mut request = vec![0; 65];
    request[3] = 0x02;
    request[4] = 0x02;
    request[6] = 0x83;

    for _ in 0..2 {
        if !dev.set_feature(&request) {
            return Reply::None;
        }
        for _ in 0..6 {
            sleep_ms(60);
            let Some(reply) = dev.get_feature(0x00) else {
                return Reply::None;
            };
            if reply.len() < 9 {
                return Reply::None;
            }
            if reply.get(3) != Some(&0x02)
                || reply.get(4) != Some(&0x02)
                || reply.get(6) != Some(&0x83)
            {
                continue;
            }
            match reply.get(1).copied() {
                Some(0xA0) => return Reply::Asleep,
                Some(0xA1 | 0xA2) => {
                    let Some(percent) = reply.get(8).copied() else {
                        return Reply::None;
                    };
                    if percent > 100 {
                        return Reply::None;
                    }
                    return Reply::Battery(percent, reply.get(7) == Some(&0x01));
                }
                _ => continue,
            }
        }
    }
    Reply::None
}

pub fn poll_wlmouse(ctx: &mut PollContext) {
    for model in MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }
        let mut colls: Vec<HidColl> = ctx
            .find(VID, model.pid, |coll| coll.page == 0xFFFF && coll.feat_len >= 65)
            .into_iter()
            .cloned()
            .collect();
        // Usage zero is the answering collection in both protocol sources.
        colls.sort_by_key(|coll| coll.usage != 0);

        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let reply = query(&dev);
            if matches!(reply, Reply::None) {
                continue;
            }

            let key = format!("wlmouse:{}", hex4(model.pid));
            let via = if model.receiver { "2.4 GHz receiver" } else { "USB cable" };
            let mut status = DeviceStatus::new(&key, model.name, via, DeviceKind::Mouse);
            if model.receiver {
                status.grace_sec = 1800;
            }
            match reply {
                Reply::Battery(percent, charging) => {
                    status.percent = Some(percent);
                    status.charging = charging;
                }
                Reply::Asleep => status.asleep = true,
                Reply::None => continue,
            }
            ctx.add(status, VID, model.pid);
            if model.receiver_pid != 0 {
                ctx.claim(VID, model.receiver_pid);
            }
            break;
        }
    }
}
