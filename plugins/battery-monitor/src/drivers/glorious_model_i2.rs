// Glorious Model I 2 Wireless receiver protocol.
// Source: tvollstaedt/glorious-i2-battery, with notes from Glorious CORE captures.
// The receiver pushes an eight-byte input report on interface 1, FF00:FF00:
// 06 FB <percent> <toggle> 00 00 00 00
// Byte 3 is not a charging flag. The cable sends no frames. Bluetooth uses a
// different layout. A read-only receiver handle retains queued frames between polls.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x093A;
const RECEIVERS: [u16; 5] = [0x821D, 0x822D, 0x822A, 0x824D, 0x826D];
const CABLE: u16 = 0x821A;
const FRAME_FRESH_MS: u64 = 90_000; // Frames arrive every 20–40 seconds.

struct Listener {
    dev: HidDev,
    percent: Option<u8>,
    last_frame_at: u64,
}

static LISTENERS: OnceLock<Mutex<BTreeMap<Vec<u16>, Listener>>> = OnceLock::new();

fn receiver_name(pid: u16) -> &'static str {
    match pid {
        0x821D => "Glorious Model I 2 Wireless",
        0x822D | 0x822A => "Glorious Model O 2 Wireless",
        0x824D => "Glorious Model D 2 Wireless",
        0x826D => "Glorious Model O 2 Mini Wireless",
        _ => "Glorious wireless mouse",
    }
}

fn is_battery_collection(coll: &HidColl) -> bool {
    coll.iface == 1
        && coll.page == 0xFF00
        && coll.usage == 0xFF00
        && coll.in_len == 8
}

fn parse_battery_report(report: &[u8]) -> Option<u8> {
    if report.get(0) != Some(&0x06) || report.get(1) != Some(&0xFB) {
        return None;
    }
    report.get(2).copied().filter(|&percent| percent <= 100)
}

pub fn poll_glorious_model_i2(ctx: &mut PollContext) {
    let listeners = LISTENERS.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut listeners = listeners.lock().unwrap_or_else(|p| p.into_inner());
    let mut present = BTreeSet::new();

    for pid in RECEIVERS {
        if ctx.is_claimed(VID, pid) {
            continue;
        }

        let collections = ctx
            .find(VID, pid, is_battery_collection)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            present.insert(coll.path.clone());

            let fresh = !listeners.contains_key(&coll.path);
            if fresh {
                let Some(dev) = HidDev::open_read_only(&coll) else {
                    listeners.remove(&coll.path);
                    continue;
                };
                listeners.insert(
                    coll.path.clone(),
                    Listener {
                        dev,
                        percent: None,
                        last_frame_at: 0,
                    },
                );
            }

            let Some(listener) = listeners.get_mut(&coll.path) else {
                continue;
            };

            // Drain queued frames. A new listener waits up to five seconds for
            // its first frame; later polls use short reads.
            let until = tick_ms() + if fresh { 5_000 } else { 0 };
            loop {
                let now = tick_ms();
                if fresh && now >= until {
                    break;
                }
                let wait = if fresh {
                    (until - now).max(1) as u32
                } else {
                    30
                };
                let Some(report) = listener.dev.read(wait) else {
                    break;
                };
                if report.len() < 3 {
                    break;
                }
                if let Some(percent) = parse_battery_report(&report) {
                    listener.percent = Some(percent);
                    listener.last_frame_at = tick_ms();
                }
            }

            let Some(percent) = listener.percent else {
                continue;
            };
            let cable = !ctx.find(VID, CABLE, |_| true).is_empty();
            if !cable && tick_ms().saturating_sub(listener.last_frame_at) > FRAME_FRESH_MS {
                continue; // Off: the grace period keeps the last value.
            }

            let key = if pid == 0x821D {
                "glorious:model-i-2".to_string()
            } else {
                format!("glorious:{}", hex4(pid))
            };
            let mut status = DeviceStatus::new(
                &key,
                receiver_name(pid),
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = cable;
            status.grace_sec = 1_800;
            ctx.add(status, VID, pid);
            break;
        }
    }

    listeners.retain(|path, _| present.contains(path));
}
