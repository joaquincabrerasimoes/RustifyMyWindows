// Semico (VID 1A2C) tri-mode keyboards use the AA 55 CC 33 protocol.
// Sources: https://github.com/shrey715/openajazz (PROTOCOL.md, openajazz/protocol.py);
// https://github.com/AkashPanja/Kraber (Battery/KeyboardBattery.cs);
// live Attack Shark X98 captures (issue #265).
// State 1 was observed both while charging and while unplugged, so it does not indicate charging.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x1A2C;
const DONGLE: u16 = 0x8FFF;
const X98_CABLE: u16 = 0xA034;
const AK820_CABLE: u16 = 0xA036;

fn known_pid(pid: u16) -> bool {
    matches!(pid, DONGLE | X98_CABLE | AK820_CABLE)
}

fn cable_pid(pid: u16) -> bool {
    matches!(pid, X98_CABLE | AK820_CABLE)
}

fn known_model_name(pid: u16) -> Option<&'static str> {
    match pid {
        X98_CABLE => Some("Attack Shark X98"),
        AK820_CABLE => Some("AJAZZ AK820 Max Plus"),
        _ => None,
    }
}

#[derive(Default)]
struct QueryResult {
    answered: bool,
    online: bool,
    percent: Option<u8>,
}

fn query_status(dev: &HidDev) -> QueryResult {
    let mut request = vec![0; 65];
    request[1..6].copy_from_slice(&[0xAA, 0x55, 0xCC, 0x33, 0x0E]);
    dev.flush();
    if !dev.write(&request, 500) {
        return QueryResult::default();
    }

    let end = tick_ms().saturating_add(600);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return QueryResult::default();
        }
        let Some(reply) = dev.read(left.min(u32::MAX as u64) as u32) else {
            return QueryResult::default();
        };
        if reply.len() < 7 || !reply.starts_with(&[0xAA, 0x55, 0xCC, 0x33, 0x0E]) {
            continue;
        }
        let (Some(&percent), Some(&state)) = (reply.get(5), reply.get(6)) else {
            continue;
        };
        if state == 0 {
            return QueryResult {
                answered: true,
                online: false,
                percent: None,
            };
        }
        if state > 3 || percent > 100 {
            return QueryResult::default();
        }
        return QueryResult {
            answered: true,
            online: true,
            percent: Some(percent),
        };
    }
}

fn keyboard_name(coll: &HidColl, known_cable_pid: u16) -> String {
    if let Some(name) = known_model_name(coll.pid).or_else(|| known_model_name(known_cable_pid)) {
        return name.to_owned();
    }
    let name = hid::hid_product(coll);
    if name.is_empty() || name == "2.4 Wireless Device" || name == "USB Gaming Keyboard" {
        "Wireless keyboard".to_owned()
    } else {
        name
    }
}

pub fn semico_query(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    let result = query_status(dev);
    status.connected = result.online;
    status.percent = result.percent;
    status.asleep = result.answered && !result.online;
    result.answered
}

pub fn poll_semico(ctx: &mut PollContext) {
    let mut products = ctx.products(VID);
    let mut known_cable_pid = 0;
    for &(_, pid) in &products {
        if cable_pid(pid) {
            known_cable_pid = pid;
        }
    }

    // Query the dongle first: a connected cable can time out while the keyboard uses 2.4 GHz.
    products.sort_by_key(|&(_, pid)| pid != DONGLE);

    let mut found_online = false;
    let mut answered_offline = Vec::new();

    for &(vid, pid) in &products {
        if !known_pid(pid) {
            continue;
        }
        let colls = ctx
            .find(vid, pid, |c| {
                c.iface == 0
                    && c.page == 0xFF02
                    && c.usage == 0x0002
                    && c.in_len == 65
                    && c.out_len == 65
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let result = query_status(&dev);
            if !result.answered {
                continue;
            }
            if !result.online {
                answered_offline.push(pid);
                break;
            }

            let mut status = DeviceStatus::new(
                "semico:1A2C",
                &keyboard_name(&coll, known_cable_pid),
                if cable_pid(pid) {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                },
                DeviceKind::Keyboard,
            );
            status.percent = result.percent;
            status.connected = true;
            status.grace_sec = 1800;
            ctx.add(status, vid, pid);
            found_online = true;
            break;
        }
        if found_online {
            break;
        }
    }

    if found_online {
        for &(vid, pid) in &products {
            if known_pid(pid) {
                ctx.claim(vid, pid);
            }
        }
    } else if !answered_offline.is_empty() {
        let name = known_model_name(known_cable_pid).unwrap_or("Wireless keyboard");
        let mut status = DeviceStatus::new(
            "semico:1A2C",
            name,
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        status.connected = false;
        ctx.out.push(status);
        for pid in answered_offline {
            ctx.claim(VID, pid);
        }
    }
}
