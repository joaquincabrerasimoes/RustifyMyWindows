// VAXEE 4K and 8K receivers and ZYGEN NP-01S V2 USB cable. Protocol reference:
// https://github.com/stuffz/mouse-battery-monitor/blob/main/docs/VAXEE.md
// Only battery (0B) and charging (10) reads are sent; never configuration writes.
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

const VID: u16 = 0x3057;
const RECEIVER: u16 = 0x1002;
const RECEIVER_4K: u16 = 0x2001;
const RECEIVER_8K: u16 = 0x2002;
const CABLE: u16 = 0x1011;

static LAST_GOOD: OnceLock<Mutex<BTreeMap<Vec<u16>, DeviceStatus>>> = OnceLock::new();

fn is_cable(pid: u16) -> bool {
    matches!(pid, CABLE | 0x1013 | 0x1014 | 0x1015)
}

fn supported(pid: u16) -> bool {
    matches!(pid, RECEIVER | 0x1007 | RECEIVER_4K | RECEIVER_8K) || is_cable(pid)
}

fn query(dev: &HidDev, command: u8) -> Option<u8> {
    let mut request = vec![0; 64];
    request[0] = 0x0E;
    request[1] = 0xA5;
    request[2] = command;
    request[3] = 0x01; // READ, not WRITE (02).
    request[4] = 0x01;
    if !dev.set_feature(&request) {
        return None;
    }
    sleep_ms(100);

    let reply = dev.get_feature(0x0E)?;
    match reply.as_slice() {
        [0x0E, 0xA5, reply_command, _, 0x01, value, ..] if *reply_command == command => {
            Some(*value)
        }
        _ => None,
    }
}

pub fn poll_vaxee(ctx: &mut PollContext) {
    let last_good = LAST_GOOD.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut last_good = last_good.lock().unwrap_or_else(|p| p.into_inner());

    // End the sleeping-device grace period when the physical USB device disappears.
    last_good.retain(|path, previous| {
        if ctx.colls.iter().any(|coll| coll.path == *path) {
            true
        } else {
            let mut gone = previous.clone();
            gone.connected = false;
            gone.percent = None;
            gone.charging = false;
            ctx.out.push(gone);
            false
        }
    });

    for (_, pid) in ctx.products(VID) {
        if !supported(pid) {
            continue;
        }

        let collections: Vec<HidColl> = ctx
            .find(VID, pid, |coll| {
                coll.page == 0xFF05 && coll.usage == 1 && coll.feat_len == 64
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in collections {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };

            let mut battery = None;
            for _ in 0..2 {
                battery = query(&dev, 0x0B).filter(|value| *value <= 20);
                if battery.is_some() {
                    break;
                }
            }
            let Some(battery) = battery else {
                continue; // The UI keeps the last reading dimmed during the grace period.
            };

            let key = ctx.stable_key(&format!("vaxee:{}", hex4(pid)));
            // A gone entry for the old port is replaced when the mouse reappears.
            ctx.out.retain(|other| other.key != key || other.connected);

            let name = if pid == CABLE {
                "ZYGEN NP-01S V2 Wireless"
            } else if pid == RECEIVER_8K {
                "VAXEE 8K Wireless"
            } else {
                "VAXEE wireless mouse"
            };
            let via = if is_cable(pid) {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, name, via, DeviceKind::Mouse);
            status.percent = Some(battery * 5);
            status.grace_sec = 1800;
            if let Some(charging) = query(&dev, 0x10) {
                status.charging = charging != 0;
            }

            last_good.insert(coll.path.clone(), status.clone());
            ctx.add(status, VID, pid);
            break;
        }
    }
}
