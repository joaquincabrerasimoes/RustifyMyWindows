// Valve Steam Controller battery input reports. Layout reference: Linux hid-steam.

use crate::devices::PollContext;
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

fn steam_controller_transport(pid: u16) -> Option<&'static str> {
    match pid {
        0x1142 => Some("Wireless adapter"), // 2015 receiver.
        0x1302 => Some("USB cable"),
        0x1303 => Some("Bluetooth"),
        0x1304 => Some("Wireless adapter"), // 2026 puck.
        0x1305 => Some("Wireless adapter"), // Internal receiver.
        _ => None,
    }
}

fn read_steam_battery(
    dev: &HidDev,
    legacy: bool,
    puck: bool,
    status: &mut DeviceStatus,
) -> bool {
    // The puck exposes four slots even when fewer controllers are connected.
    let mut received_input = false;
    let deadline = tick_ms().wrapping_add(5000);
    while tick_ms() < deadline {
        // Windows pads numbered input reports to the collection's maximum size.
        let timeout = if puck && !received_input { 250 } else { 100 };
        let Some(report) = dev.read(timeout) else {
            continue;
        };
        if !report.is_empty() {
            received_input = true;
        }
        if report.len() < 15 {
            continue;
        }

        if legacy {
            if report.get(0) != Some(&0x01)
                || report.get(1) != Some(&0x00)
                || report.get(2) != Some(&0x04)
                || report.get(3) != Some(&11)
            {
                continue;
            }
            let Some(&percent) = report.get(14) else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            status.percent = Some(percent);
        } else {
            if report.get(0) != Some(&0x43) {
                continue;
            }
            let (Some(&charge_state), Some(&percent)) = (report.get(1), report.get(2)) else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            status.percent = Some(percent);
            status.charging = charge_state == 2;
        }
        return true;
    }
    false
}

pub fn poll_steam_controller(ctx: &mut PollContext) {
    let collections = ctx.colls.clone();
    for coll in collections {
        if coll.vid != 0x28DE || coll.page != 0xFF00 || coll.in_len < 15 {
            continue;
        }
        let Some(transport) = steam_controller_transport(coll.pid) else {
            continue;
        };
        let puck = coll.pid == 0x1304;
        if puck && coll.usage != 0x01 {
            continue; // Skip the charging contacts collection.
        }

        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        let mut status = DeviceStatus::new("", "", "", DeviceKind::Gamepad);
        let legacy = coll.pid == 0x1142;
        if !read_steam_battery(&dev, legacy, puck, &mut status) {
            continue;
        }

        let mut hash = 2166136261u32;
        for &ch in &coll.path {
            hash ^= u32::from(ch);
            hash = hash.wrapping_mul(16777619);
        }
        status.key = format!("steam:{}:{}", hex4(coll.pid), hash);
        status.name = hid::hid_product(&coll);
        if legacy || puck || coll.pid == 0x1305 || status.name.is_empty() {
            status.name = "Steam Controller".to_owned();
        }
        status.via = transport.to_owned();
        ctx.add(status, coll.vid, coll.pid);
    }
}
