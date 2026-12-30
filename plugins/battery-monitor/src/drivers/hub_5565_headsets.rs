// Headsets whose 2.4 GHz dongle answers the "55 65" battery read on FF90:0001.
// MCHOSE X9 protocol: HeadsetControl (GPL-3.0), lib/devices/mchose_x9.hpp.
// V9 Turbo+ verification: HaloBattery (MIT), issue #193 / PR #215.
// ATK N9 V2 protocol: BrimDeck, Brands/AtkHeadsets.cs, after Voltide's MIT provider.
// VXE V1 and Havit H2039BG are experimental and require a valid reply.
// Dark Project HS5 V2 identifies itself as "DP-HS-1015" on the Havit dongle ID.
// Only the battery read is sent.

use crate::devices::PollContext;
use crate::hid::{hid_product, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::ask_hid;

struct Model {
    vid: u16,
    pid: u16,
    key: &'static str,
    name: &'static str,
    needs_reply: bool,
}

const MODELS: [Model; 7] = [
    Model { vid: 0x3837, pid: 0x6045, key: "mchose:x9", name: "MCHOSE X9", needs_reply: false },
    Model { vid: 0x3837, pid: 0x600a, key: "mchose:v9turbo", name: "MCHOSE V9 Turbo+", needs_reply: false },
    Model { vid: 0x373b, pid: 0x1262, key: "atkn9:1262", name: "ATK N9 V2 Ultimate", needs_reply: false },
    Model { vid: 0x373b, pid: 0x12d4, key: "atkn9:12d4", name: "ATK N9 V2 PRO", needs_reply: false },
    Model { vid: 0x373b, pid: 0x12d6, key: "atkn9:12d6", name: "ATK N9 V2 Ultra", needs_reply: false },
    Model { vid: 0x10d6, pid: 0x0016, key: "vxe:v1", name: "VXE V1", needs_reply: true },
    Model { vid: 0x10d6, pid: 0xb011, key: "havit:h2039bg", name: "Havit H2039BG", needs_reply: true },
];

pub fn poll_hub5565_headsets(ctx: &mut PollContext) {
    for model in &MODELS {
        if ctx.is_claimed(model.vid, model.pid) {
            continue;
        }
        let mut colls = ctx
            .find(model.vid, model.pid, |coll| {
                coll.page == 0xff90
                    && coll.usage == 0x0001
                    && coll.in_len == 64
                    && coll.out_len == 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        if colls.is_empty() {
            continue;
        }

        let mut dark_project = false;
        if model.vid == 0x10d6 && model.pid == 0xb011 {
            if let Some(receiver) = colls
                .iter()
                .find(|coll| hid_product(coll) == "DP-HS-1015")
                .cloned()
            {
                dark_project = true;
                colls = vec![receiver];
            }
        }

        let mut status = DeviceStatus::new(
            model.key,
            if dark_project { "Dark Project HS5 V2" } else { model.name },
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        status.grace_sec = 600;
        status.connected = false;
        status.show_last_battery_offline = dark_project;

        let mut answered = false;
        for coll in &colls {
            let Some(dev) = HidDev::open(coll) else {
                continue;
            };
            answered = ask_hid(
                &dev,
                &[0x55, 0x65, 0x01],
                if dark_project { 1000 } else { 1500 },
                true,
                |report| {
                    if report.len() < 2 || report.get(0) != Some(&0x55) {
                        return false;
                    }
                    if report.get(1) == Some(&0x0a) {
                        return true; // Headset off.
                    }
                    if report.get(1) != Some(&0x65) || report.len() < 4 {
                        return false;
                    }
                    if dark_project {
                        if report.len() != 64
                            || report.get(2) != Some(&0x01)
                            || !report.get(3).is_some_and(|level| (1..=100).contains(level))
                        {
                            return false;
                        }
                        status.connected = true;
                        status.percent = report.get(3).copied();
                        return true;
                    }

                    let Some(&level) = report.get(2) else {
                        return false;
                    };
                    let Some(&state) = report.get(3) else {
                        return false;
                    };
                    if state == 0x1a {
                        return true; // Headset gone.
                    }
                    if state == 0x04 {
                        status.connected = true;
                        status.full = true;
                        status.percent = Some(if level > 0 && level <= 100 { level } else { 100 });
                        return true;
                    }
                    if (state == 0x02 || state == 0x03) && level <= 100 {
                        status.connected = true;
                        status.percent = Some(level);
                        status.charging = state == 0x03;
                        return true;
                    }
                    false
                },
            );
            if answered {
                break;
            }
        }

        if model.needs_reply && !answered && !dark_project {
            continue;
        }
        ctx.add(status, model.vid, model.pid);
    }
}
