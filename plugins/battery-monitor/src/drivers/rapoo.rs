// Rapoo VT gaming mice. Battery is pushed periodically; no commands or handshake are needed.
// Sources:
//  * Official Rapoo Hub (https://hub.rapoo.cn/), VT_nrf54L input-report decoder
//    and hardware manifests.
//  * https://github.com/PyFlat/Device-Battery-Info (RapooProtocol.cs):
//    older BB B0 reports.
//  * VT1 Pro Max USBPcap captures from the owner in issue #136.
//  * VT3 Pro Max receiver captures in issue #2258:
//    https://github.com/zbndev/rapoo_battery
//  * VT9 Air reports documented by mouse_tool:
//    https://github.com/wjyugutou/mouse_tool
// Legacy BB semantics are restricted to known product IDs; other Telink firmware differs.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Connection {
    Unknown,
    Receiver,
    Bluetooth,
    Cable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Nordic54L,
    LegacyVT3Pro,
}

struct Battery {
    percent: Option<u8>,
    charging: bool,
    connection: Connection,
    mouse_pid: u16,
}

fn decode_battery(data: &[u8], profile: Profile) -> Option<Battery> {
    let report_id = *data.first()?;
    let (state, percent, connection, mouse_pid) = match (profile, report_id) {
        (Profile::Nordic54L, 0x07) => {
            // Nordic 54L: mode, DPI gear, X/Y DPI, battery state, percentage.
            if data.len() < 9 {
                return None;
            }
            let connection = match *data.get(1)? & 0x0F {
                0 => Connection::Receiver,
                1 => Connection::Bluetooth,
                2 => Connection::Cable,
                _ => return None,
            };
            let mouse_pid = match (data.get(13), data.get(14)) {
                (Some(lo), Some(hi)) => u16::from(*lo) | (u16::from(*hi) << 8),
                _ => 0,
            };
            (*data.get(7)?, *data.get(8)?, connection, mouse_pid)
        }
        (Profile::LegacyVT3Pro, 0xBB) => {
            // VT3 Pro firmware: BB B0 mode DPI-lo DPI-hi battery-state percentage.
            if data.len() < 7 || *data.get(1)? != 0xB0 {
                return None;
            }
            (*data.get(5)?, *data.get(6)?, Connection::Unknown, 0)
        }
        _ => return None,
    };

    // State 0 is invalid or transitional. Some older firmware reports 7F
    // instead of a level while charging.
    if state != 1 && state != 2 {
        return None;
    }
    if percent > 100
        && !(profile == Profile::LegacyVT3Pro && state == 2 && percent == 0x7F)
    {
        return None;
    }

    Some(Battery {
        percent: (percent <= 100).then_some(percent),
        charging: state == 2,
        connection,
        mouse_pid,
    })
}

struct Model {
    cable: u16,
    receiver: u16,
    name: &'static str,
}

// Selected names from Rapoo's manifests. A valid collection and status frame
// also allow models that are absent from this table.
const MODELS: &[Model] = &[
    Model { cable: 0x4610, receiver: 0x1410, name: "Rapoo VT0" },
    Model { cable: 0x4620, receiver: 0x1420, name: "Rapoo VT0 Max" },
    Model { cable: 0x4615, receiver: 0x1415, name: "Rapoo VT1" },
    Model { cable: 0x4644, receiver: 0x1444, name: "Rapoo VT1 Max" },
    Model { cable: 0x4622, receiver: 0x1422, name: "Rapoo VT2" },
    Model { cable: 0x4623, receiver: 0x1423, name: "Rapoo VT2 Max" },
    Model { cable: 0x4612, receiver: 0x1412, name: "Rapoo VT3" },
    Model { cable: 0x4617, receiver: 0x1417, name: "Rapoo VT3 Max (Gen 2)" },
    Model { cable: 0x4B06, receiver: 0x1B06, name: "Rapoo VT3 Max V2" },
    Model { cable: 0x4611, receiver: 0x1411, name: "Rapoo VT3S" },
    Model { cable: 0x4621, receiver: 0x1421, name: "Rapoo VT3S Max" },
    Model { cable: 0x4613, receiver: 0x1413, name: "Rapoo VT7" },
    Model { cable: 0x4616, receiver: 0x1416, name: "Rapoo VT7 Max" },
    Model { cable: 0x4614, receiver: 0x1414, name: "Rapoo VT9 (Gen 2)" },
    Model { cable: 0x4618, receiver: 0x1418, name: "Rapoo VT9 Max" },
    Model { cable: 0x4415, receiver: 0x1215, name: "Rapoo VT3 Pro" },
    Model { cable: 0x4433, receiver: 0x1233, name: "Rapoo VT1 Pro Max" },
    // Receivers without a known cable ID use the receiver as their identity.
    Model { cable: 0x185A, receiver: 0x185A, name: "Rapoo VT9 PRO" },
    Model { cable: 0x1200, receiver: 0x1200, name: "Rapoo VT9 Air" },
    Model { cable: 0x1205, receiver: 0x1205, name: "Rapoo VT9 PRO" },
    Model { cable: 0x1211, receiver: 0x1211, name: "Rapoo VT9 PRO" },
];

fn find_model(pid: u16) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|model| pid == model.cable || pid == model.receiver)
}

fn is_legacy_vt3_pro(pid: u16) -> bool {
    matches!(
        pid,
        0x1215 | 0x4415 // VT3 Pro
            | 0x1233 | 0x4433 // VT1 Pro Max
            | 0x1244 // VT3 Pro Max receiver
            | 0x185A | 0x1200 | 0x1205 // VT9 PRO and VT9 Air
            // Device requests with the same collection; untested.
            | 0x1211 | 0x1214 | 0x1227 | 0x1230 | 0x1231 | 0x1235
            | 0x1213 | 0x1845 | 0x184B | 0x1861
            | 0x1601 | 0x1844 | 0x1846 | 0x1847 | 0x1849 | 0x1851
            | 0x1870 | 0x1871
    )
}

// Keep handles between polls so Windows buffers passive reports arriving
// during the refresh interval.
static RAPOO_HANDLES: OnceLock<Mutex<BTreeMap<Vec<u16>, HidDev>>> = OnceLock::new();

fn drain_queued(dev: &HidDev, battery: &mut Option<Battery>, profile: Profile) -> bool {
    let mut got = false;
    for _ in 0..64 {
        let Some(report) = dev.read(30) else {
            break;
        };
        if let Some(decoded) = decode_battery(&report, profile) {
            *battery = Some(decoded);
            got = true;
        }
    }
    got
}

fn wait_battery(dev: &HidDev, profile: Profile, end: u64) -> Option<Battery> {
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let report = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if let Some(battery) = decode_battery(&report, profile) {
            return Some(battery);
        }
        if tick_ms() >= end {
            return None;
        }
    }
}

fn read_battery(
    slot: &mut HidDev,
    coll: &HidColl,
    profile: Profile,
    fresh: bool,
) -> Option<Battery> {
    if !fresh {
        let mut queued = None;
        if drain_queued(slot, &mut queued, profile) {
            return queued;
        }
    }

    // One five-second deadline covers unrelated packets. Reopen once if a
    // persistent handle fails immediately, as can happen after a receiver reset.
    let start = tick_ms();
    let end = start.saturating_add(5000);
    if let Some(battery) = wait_battery(slot, profile, end) {
        return Some(battery);
    }
    if !fresh && tick_ms().saturating_sub(start) < 50 {
        if let Some(reopened) = HidDev::open(coll) {
            *slot = reopened;
            return wait_battery(slot, profile, end);
        }
    }
    None
}

fn passive_collection(coll: &HidColl, pid: u16) -> bool {
    coll.page == 0xFF00
        && coll.usage == 0x0002
        && (coll.in_len == 16
            || coll.in_len == 19
            || (coll.in_len == 13
                && matches!(pid, 0x1417 | 0x1214 | 0x1423 | 0x4616))
            || (coll.in_len == 7 && is_legacy_vt3_pro(pid)))
}

struct Asked {
    vid: u16,
    pid: u16,
    key: &'static str,
    name: &'static str,
}

const ASKED: &[Asked] = &[
    Asked { vid: 0x24AE, pid: 0x189F, key: "rapoo:vt3se", name: "Rapoo VT3SE" },
    Asked { vid: 0x24AE, pid: 0x189E, key: "rapoo:189E", name: "Rapoo VT9SE PLUS" },
    Asked { vid: 0x24AE, pid: 0x1856, key: "rapoo:1856", name: "Rapoo wireless mouse" },
    Asked { vid: 0x24AE, pid: 0x1869, key: "rapoo:1869", name: "Rapoo wireless mouse" },
    Asked { vid: 0x1956, pid: 0x3001, key: "rapoo:1956:3001", name: "Wireless gaming mouse" },
];

pub fn poll_rapoo(ctx: &mut PollContext) {
    let handles = RAPOO_HANDLES.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut handles = handles.lock().unwrap_or_else(|p| p.into_inner());
    let mut present = BTreeSet::new();

    for (vid, pid) in ctx.products(0x24AE) {
        let collections = ctx
            .find(vid, pid, |coll| passive_collection(coll, pid))
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            present.insert(coll.path.clone());

            let fresh = !handles.contains_key(&coll.path);
            if fresh {
                let Some(dev) = HidDev::open(&coll) else {
                    continue;
                };
                handles.insert(coll.path.clone(), dev);
            }

            let profile = if coll.in_len == 7 {
                Profile::LegacyVT3Pro
            } else {
                Profile::Nordic54L
            };
            let battery = match handles.get_mut(&coll.path) {
                Some(slot) => read_battery(slot, &coll, profile, fresh),
                None => None,
            };
            let Some(battery) = battery else {
                continue;
            };

            let reported_pid = if battery.mouse_pid != 0 {
                battery.mouse_pid
            } else {
                pid
            };
            let model = find_model(reported_pid);
            let identity = model.map_or(reported_pid, |model| {
                if model.cable != 0 {
                    model.cable
                } else {
                    model.receiver
                }
            });
            let key = format!("rapoo:{}", hex4(identity));
            let mut name = model
                .map(|model| model.name.to_owned())
                .unwrap_or_else(|| hid::hid_product(&coll));

            // No confirmed cable PID for the 1244 receiver.
            if pid == 0x1244 {
                name = "Rapoo VT3 Pro Max".to_owned();
            }
            if name.is_empty() || name == "Rapoo Gaming Device" {
                name = "Rapoo wireless mouse".to_owned();
            }

            let via = if battery.connection == Connection::Cable
                || (battery.connection == Connection::Unknown
                    && model.is_some_and(|model| pid == model.cable))
            {
                "USB cable"
            } else if battery.connection == Connection::Bluetooth {
                "Bluetooth"
            } else {
                "2.4 GHz receiver"
            };

            let mut status = DeviceStatus::new(&key, &name, via, DeviceKind::Mouse);
            status.percent = battery.percent;
            status.charging = battery.charging;
            status.grace_sec = 1800; // Keep the last reading dimmed while the mouse sleeps.

            // A charging mouse may report through cable and receiver. Prefer
            // cable state while retaining an available percentage.
            if let Some(existing) = ctx.out.iter_mut().find(|other| other.key == status.key) {
                if status.via == "USB cable" {
                    let receiver_percent = existing.percent;
                    *existing = status;
                    if existing.percent.is_none() {
                        existing.percent = receiver_percent;
                    }
                } else if existing.percent.is_none() {
                    existing.percent = status.percent;
                }
                ctx.claim(vid, pid);
            } else {
                ctx.add(status, vid, pid);
            }
            break;
        }
    }

    handles.retain(|path, _| present.contains(path));
    drop(handles);

    // VT3SE on its 2.4 GHz dongle is asked instead of pushing:
    // SetFeature 00 | 80 01 00 00 00 00 00 7E on FF02:0001;
    // Input      06 56 PP 00 00 00 00 00 on FF01:0001.
    // The other listed IDs have the same collections but are untested.
    for asked in ASKED {
        let (vid, pid) = (asked.vid, asked.pid);
        if ctx.is_claimed(vid, pid) {
            continue;
        }
        let inputs = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF01 && coll.usage == 0x0001 && coll.in_len >= 8
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let triggers = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF02 && coll.usage == 0x0001 && coll.feat_len == 9
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        let mut percent = None;
        for input in &inputs {
            for trigger in &triggers {
                let Some(rx) =
                    HidDev::open_read_only(input).or_else(|| HidDev::open(input))
                else {
                    continue;
                };
                let Some(tx) =
                    HidDev::open_feature_only(trigger).or_else(|| HidDev::open(trigger))
                else {
                    continue;
                };

                rx.flush();
                if !tx.set_feature(&[0x00, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E]) {
                    continue;
                }

                let end = tick_ms().saturating_add(2000);
                loop {
                    let left = end.saturating_sub(tick_ms());
                    if left == 0 {
                        break;
                    }
                    let Some(report) = rx.read(left.min(u64::from(u32::MAX)) as u32)
                    else {
                        break;
                    };
                    if let (Some(&0x06), Some(&0x56), Some(&level)) =
                        (report.first(), report.get(1), report.get(2))
                    {
                        if level <= 100 {
                            percent = Some(level);
                            break;
                        }
                    }
                }
                if percent.is_some() {
                    break;
                }
            }
            if percent.is_some() {
                break;
            }
        }

        if let Some(percent) = percent {
            let mut status = DeviceStatus::new(
                asked.key,
                asked.name,
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.grace_sec = 1800;
            ctx.add(status, vid, pid);
        }
    }
}
