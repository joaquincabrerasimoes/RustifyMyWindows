// Arbiter Studio Akitsu wireless mice on the shared DriverCore vendor ID 373E.
// Protocol and model IDs: Arbiter Web HUB,
// webapp.arbiterstudio.com/Config/env-models.json, and its DriverCore bundle.
// Run before the general 373E DriverCore poller so these mice keep their own names.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

const VID: u16 = 0x373E;

struct Model {
    pid: u16,
    receiver: bool,
    name: &'static str,
    receiver_pid: u16,
}

// Cables come first. An answering cable claims its paired receiver.
const MODELS: [Model; 6] = [
    Model { pid: 0x0009, receiver: false, name: "Arbiter Studio Akitsu", receiver_pid: 0x000A },
    Model { pid: 0x0038, receiver: false, name: "Arbiter Studio Akitsu 3950", receiver_pid: 0x0039 },
    Model { pid: 0x0066, receiver: false, name: "Arbiter Studio Akitsu Medium", receiver_pid: 0x0067 },
    Model { pid: 0x000A, receiver: true, name: "Arbiter Studio Akitsu", receiver_pid: 0 },
    Model { pid: 0x0039, receiver: true, name: "Arbiter Studio Akitsu 3950", receiver_pid: 0 },
    Model { pid: 0x0067, receiver: true, name: "Arbiter Studio Akitsu Medium", receiver_pid: 0 },
];

enum Reply {
    Battery(u8, bool),
    Asleep,
    None,
}

fn decode(report: &[u8]) -> Reply {
    let fields = if report.len() >= 9
        && report.get(4) == Some(&0x02)
        && report.get(6) == Some(&0x83)
    {
        Some((report[1], report[7], report[8]))
    } else if report.len() >= 8
        && report.get(3) == Some(&0x02)
        && report.get(5) == Some(&0x83)
    {
        Some((report[0], report[6], report[7]))
    } else {
        None
    };

    let Some((status, charging, level)) = fields else {
        return Reply::None;
    };
    if status == 0xA0 {
        return Reply::Asleep;
    }
    if (status != 0xA1 && status != 0xA2) || level > 100 {
        return Reply::None;
    }
    Reply::Battery(level, charging == 0x01)
}

fn query(dev: &HidDev) -> Reply {
    let mut request = vec![0u8; 65];
    request[3] = 0x02;
    request[4] = 0x02;
    request[6] = 0x83;

    for _ in 0..2 {
        if !dev.set_feature(&request) {
            return Reply::None;
        }
        for read in 0..3 {
            sleep_ms(if read == 0 { 100 } else { 60 });
            let Some(report) = dev.get_feature(0x00) else {
                return Reply::None;
            };
            let reply = decode(&report);
            if !matches!(reply, Reply::None) {
                return reply;
            }
        }
    }
    Reply::None
}

pub fn poll_arbiter(ctx: &mut PollContext) {
    for model in &MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }
        let mut colls = ctx
            .find(VID, model.pid, |coll| coll.page == 0xFFFF && coll.feat_len == 65)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        if colls.is_empty() {
            continue;
        }
        colls.sort_by_key(|coll| coll.usage != 0);

        let mut handled = false;
        for coll in &colls {
            let Some(dev) = HidDev::open_feature_only(coll) else {
                continue;
            };
            let reply = query(&dev);
            if matches!(reply, Reply::None) {
                continue;
            }

            // Cable and receiver share a key so a cable reading updates the same entry.
            let key_pid = if model.receiver_pid != 0 {
                model.receiver_pid
            } else {
                model.pid
            };
            let key = format!("arbiter:{}:{}", hex4(VID), hex4(key_pid));
            let mut status = DeviceStatus::new(
                &key,
                model.name,
                if model.receiver { "2.4 GHz receiver" } else { "USB cable" },
                DeviceKind::Mouse,
            );

            if model.receiver
                || !ctx
                    .find(VID, model.receiver_pid, |other| {
                        other.page == 0xFFFF && other.feat_len == 65
                    })
                    .is_empty()
            {
                status.grace_sec = 1800;
            }

            match reply {
                Reply::Asleep => status.asleep = true,
                Reply::Battery(percent, charging) => {
                    // Zero from a receiver means the mouse is off or out of range.
                    status.connected = percent > 0 || !model.receiver;
                    if status.connected {
                        status.percent = Some(percent);
                    }
                    status.charging = charging;
                }
                Reply::None => continue,
            }

            ctx.add(status, VID, model.pid);
            if model.receiver_pid != 0 {
                ctx.claim(VID, model.receiver_pid);
            }
            handled = true;
            break;
        }

        // Present Akitsu hardware stays claimed while silent, preserving its last reading.
        if !handled {
            ctx.claim(VID, model.pid);
        }
    }
}
