// Quantum 350 HIDV1 collection: https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/issues/259
// Quantum 610 model ID and protocol: https://github.com/sidmax7/QuantumEngine
// Quantum 610 packet capture: https://github.com/Tymon3310/jbl-quantum-linux/blob/main/docs/QUANTUM610_PACKETS.md
// Quantum 360 collection: https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/issues/183
// Quantum 810 protocol: https://github.com/sidmax7/QuantumEngine (MIT / Apache-2.0)
// Quantum 520 / 650 / 850 / 950 HIDV3 battery request and reply follow JBL QuantumENGINE 2.9.4.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x0ECB;
const BATTERY_FEATURE: u16 = 0x000D;

struct Model {
    pid: u16,
    name: &'static str,
    dongle: bool,
}

const MODELS: &[Model] = &[
    Model { pid: 0x2125, name: "JBL Quantum 650 Wireless", dongle: true },
    Model { pid: 0x2126, name: "JBL Quantum 650 Wireless", dongle: false },
    Model { pid: 0x213B, name: "JBL Quantum 650X Wireless", dongle: true },
    Model { pid: 0x213D, name: "JBL Quantum 650X Wireless", dongle: false },
    Model { pid: 0x2127, name: "JBL Quantum 950 Wireless", dongle: true },
    Model { pid: 0x2128, name: "JBL Quantum 950 Wireless", dongle: false },
    Model { pid: 0x213E, name: "JBL Quantum 950X Wireless", dongle: true },
    Model { pid: 0x2140, name: "JBL Quantum 950X Wireless", dongle: false },
    Model { pid: 0x218D, name: "JBL Quantum 520 Wireless", dongle: true },
    Model { pid: 0x218E, name: "JBL Quantum 520 Wireless", dongle: false },
    Model { pid: 0x21A7, name: "JBL Quantum 520X Wireless", dongle: true },
    Model { pid: 0x21A9, name: "JBL Quantum 520X Wireless", dongle: false },
    Model { pid: 0x219A, name: "JBL Quantum 850 Wireless", dongle: true },
    Model { pid: 0x219B, name: "JBL Quantum 850 Wireless", dongle: false },
];

struct Hidv1Model {
    pid: u16,
    iface: i32,
    page: u16,
    name: &'static str,
}

const HIDV1_MODELS: &[Hidv1Model] = &[
    Hidv1Model { pid: 0x206B, iface: 3, page: 0x0001, name: "JBL Quantum 350 Wireless" },
    Hidv1Model { pid: 0x205C, iface: 5, page: 0, name: "JBL Quantum 610 Wireless" },
    Hidv1Model { pid: 0x2115, iface: 5, page: 0x0001, name: "JBL Quantum 360 Wireless" },
    Hidv1Model { pid: 0x2069, iface: 5, page: 0, name: "JBL Quantum 810 Wireless" },
    Hidv1Model { pid: 0x2088, iface: 5, page: 0, name: "JBL Quantum 910 Wireless" },
    // Quantum 800 uses the same GET 68 / GET 49 on interface 5, FF00:0001. No charging state.
    Hidv1Model { pid: 0x203E, iface: 5, page: 0, name: "JBL Quantum 800" },
    Hidv1Model { pid: 0x203C, iface: 5, page: 0, name: "JBL Quantum 600 Wireless" },
];

fn get_hidv1_byte(dev: &HidDev, id: u8) -> Option<u8> {
    if let Some(value) = dev.get_feature_byte(id) {
        return Some(value);
    }

    // Quantum 800 declares 64-byte feature reports, so retry with a full-length GET.
    // Some firmware answers an unknown ID with the previous report: check the returned ID.
    let report = dev.get_feature(id)?;
    if report.first() != Some(&id) {
        return None;
    }
    report.get(1).copied()
}

fn poll_hidv1(ctx: &mut PollContext) {
    for model in HIDV1_MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }

        let colls: Vec<HidColl> = ctx
            .find(VID, model.pid, |coll| {
                coll.iface == model.iface
                    && coll.feat_len >= 2
                    && (model.page == 0 || (coll.page == model.page && coll.usage == 0))
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            let Some(dev) = HidDev::open_read_only(&coll) else {
                continue;
            };
            if get_hidv1_byte(&dev, 0x68) != Some(1) {
                continue;
            }
            let Some(percent) = get_hidv1_byte(&dev, 0x49) else {
                continue;
            };
            if percent > 100 {
                continue;
            }

            let mut status = DeviceStatus::new(
                &format!("jbl:{}", hex4(model.pid)),
                model.name,
                "2.4 GHz receiver",
                DeviceKind::Headset,
            );
            status.percent = Some(percent);
            ctx.add(status, VID, model.pid);
            break;
        }
    }
}

fn get_battery(dev: &HidDev) -> Option<u8> {
    dev.flush();
    if !dev.set_feature(&[
        0x88,
        0x00,
        0xDD,
        0x01,
        0x00,
        0x01,
        0x00,
        0x02,
        0x00,
        BATTERY_FEATURE as u8,
        (BATTERY_FEATURE >> 8) as u8,
    ]) {
        return None;
    }

    // An off headset does not answer through its dongle.
    let deadline = tick_ms().saturating_add(800);
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }

        let report = dev.read(remaining.min(u32::MAX as u64) as u32)?;
        if report.len() < 16 {
            return None;
        }

        // Accept only a get-device-info reply addressed to the device itself.
        if !report.starts_with(&[0x86, 0x00, 0xDD, 0x01, 0x00, 0x01]) {
            continue;
        }
        if report.get(10).is_some_and(|status| status & 0x80 != 0) {
            return None;
        }
        if report.get(11) != Some(&(BATTERY_FEATURE as u8))
            || report.get(12) != Some(&((BATTERY_FEATURE >> 8) as u8))
        {
            continue;
        }
        if report.get(13) == Some(&0) && report.get(14) == Some(&0) {
            continue;
        }

        let info = *report.get(15)?;
        return ((info & 0x7F) <= 100).then_some(info);
    }
}

pub fn poll_jbl(ctx: &mut PollContext) {
    poll_hidv1(ctx);

    for model in MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }

        let colls: Vec<HidColl> = ctx
            .find(VID, model.pid, |coll| {
                coll.page == 0xFF12 && coll.feat_len >= 11 && coll.in_len >= 16
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let Some(info) = get_battery(&dev) else {
                continue;
            };

            let mut status = DeviceStatus::new(
                &format!("jbl:{}", hex4(model.pid)),
                model.name,
                if model.dongle { "2.4 GHz receiver" } else { "USB cable" },
                DeviceKind::Headset,
            );
            status.percent = Some(info & 0x7F);
            status.charging = info & 0x80 != 0;
            ctx.add(status, VID, model.pid);
            break;
        }
    }
}
