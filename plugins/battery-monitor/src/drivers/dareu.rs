// DAREU EM901X protocol: official EM901X AIM-WL driver v1.0 (GetPower / SendCommand).
// Protocol analysis: github.com/wushuai0802/myfinder-device-battery/blob/main/engine/upstream-protocols.md
// Togran protocol: DAREU driver at dr.dareu.com, js/device/ohiddevice.js.
// A84 battery command: official DAREU A84 THREE MODE MECHANICAL KEYBOARD V1.6 driver.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

fn togran_query(dev: &HidDev, slot: u8, len: u8, class: u8, command: u8) -> Option<Vec<u8>> {
    let mut request = vec![0; 65];
    request[0] = 0x0A;
    request[1] = slot << 4;
    request[2] = len;
    request[3] = class;
    request[4] = command;
    if !dev.set_feature(&request) {
        return None;
    }
    for _ in 0..15 {
        sleep_ms(30);
        let reply = dev.get_feature(0x0A)?;
        if reply.len() < 11 {
            return None;
        }
        if reply[1] & 0x0F == 2 && reply[3] == class && reply[4] == command {
            return Some(reply);
        }
    }
    None
}

fn add_togran_battery(ctx: &mut PollContext, dev: &HidDev, slot: u8, pid: u16, device_pid: u16) {
    let Some(reply) = togran_query(dev, slot, 4, 0x07, 0x80) else {
        return;
    };
    let max_level = if reply[9] == 0 { 100 } else { reply[9] };
    if reply[8] > max_level {
        return;
    }
    let stable_pid = if device_pid == 0x0046 && pid == 0x0046 {
        0x0042
    } else {
        pid
    };
    let key = if stable_pid == device_pid {
        format!("dareu:260D:{}", hex4(stable_pid))
    } else {
        format!("dareu:260D:{}:{}", hex4(stable_pid), hex4(device_pid))
    };
    let name = match device_pid {
        0x1148 => "DAREU A980 Pro".to_string(),
        0x0046 => "DAREU EK75 Pro".to_string(),
        _ => format!("DAREU {}", hex4(device_pid)),
    };
    let kind = if device_pid == 0x0046 {
        DeviceKind::Keyboard
    } else {
        DeviceKind::Mouse
    };
    let via = if slot == 0 {
        "USB cable"
    } else {
        "2.4 GHz receiver"
    };
    let mut status = DeviceStatus::new(&key, &name, via, kind);
    status.percent = Some((u16::from(reply[8]) * 100 / u16::from(max_level)) as u8);
    status.charging = reply[7] == 1;
    ctx.add(status, 0x260D, pid);
    if device_pid == 0x0046 && pid == 0x0046 {
        ctx.claim(0x260D, 0x0042);
    }
}

fn poll_dareu_togran(ctx: &mut PollContext) {
    for pid in [0x1131, 0x0046, 0x0042, 0x1148] {
        if ctx.is_claimed(0x260D, pid) {
            continue;
        }
        let colls: Vec<_> = ctx
            .find(0x260D, pid, |c| c.page == 0x000C && c.usage == 1 && c.feat_len == 65)
            .into_iter()
            .cloned()
            .collect();
        if colls.len() != 1 {
            continue;
        }
        let Some(dev) = HidDev::open_feature_only(&colls[0]) else {
            continue;
        };
        if pid == 0x1148 || pid == 0x0046 {
            add_togran_battery(ctx, &dev, 0, pid, pid);
            continue;
        }
        let Some(reply) = togran_query(&dev, 0, 6, 0x00, 0xA0) else {
            continue;
        };
        for slot in 1..=usize::from(reply[7]).min(5) {
            let start = 8 + (slot - 1) * 3;
            let Some(entry) = reply.get(start..start + 3) else {
                break;
            };
            if entry[0] != 0 {
                let device_pid = u16::from_be_bytes([entry[1], entry[2]]);
                add_togran_battery(ctx, &dev, slot as u8, pid, device_pid);
            }
        }
    }
}

fn poll_dareu_a84(ctx: &mut PollContext) {
    const VID: u16 = 0x260D;
    const PID: u16 = 0x0022;
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<_> = ctx
        .find(VID, PID, |c| {
            c.iface == 0 && c.page == 0x01 && c.usage == 0x06 && c.feat_len == 65
        })
        .into_iter()
        .cloned()
        .collect();
    if colls.len() != 1 {
        return;
    }
    let Some(dev) = HidDev::open_feature_only(&colls[0]) else {
        return;
    };
    let mut request = vec![0; 65];
    request[1] = 0x04;
    request[2] = 0xF6;
    if !dev.set_feature(&request) {
        return;
    }
    sleep_ms(10);
    for _ in 0..3 {
        // The official driver discards these reads.
        let _ = dev.get_feature(0);
        sleep_ms(10);
    }
    for attempt in 0..3 {
        if attempt != 0 {
            sleep_ms(10);
        }
        let Some(reply) = dev.get_feature(0) else {
            continue;
        };
        if reply.len() < 16 || reply[15] == 0 {
            continue;
        }
        if reply[5] > 100 {
            return;
        }
        let mut status =
            DeviceStatus::new("dareu:260D:0022", "DAREU A84", "HID", DeviceKind::Keyboard);
        status.percent = Some(reply[5]);
        ctx.add(status, VID, PID);
        return;
    }
}

fn poll_dareu_a950_wing(ctx: &mut PollContext) {
    const VID: u16 = 0x260D;
    const CABLE_PID: u16 = 0x1196;
    const RECEIVER_PID: u16 = 0x1154;
    // An answering cable claims the receiver so the mouse is listed once.
    for pid in [CABLE_PID, RECEIVER_PID] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<_> = ctx
            .find(VID, pid, |c| {
                c.iface == 1
                    && c.page == 0xFF02
                    && c.usage == 2
                    && c.in_len == 17
                    && c.out_len == 17
            })
            .into_iter()
            .cloned()
            .collect();
        if colls.len() != 1 {
            continue;
        }
        let Some(dev) = HidDev::open(&colls[0]) else {
            continue;
        };
        let mut request = vec![0; 17];
        request[0] = 0x08;
        request[1] = 0x04;
        request[16] = 0x49;
        dev.flush();
        if !dev.write(&request, 500) {
            continue;
        }
        let end = tick_ms().saturating_add(1000);
        for _ in 0..32 {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(reply) = dev.read(left as u32) else {
                break;
            };
            if reply.len() != 17 || reply[0] != 0x08 || reply[1] != 0x04 || reply[6] > 100 {
                continue;
            }
            if reply.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte)) != 0x55 {
                continue;
            }
            let via = if pid == CABLE_PID {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status =
                DeviceStatus::new("dareu:260D:1154", "DAREU A950 Wing", via, DeviceKind::Mouse);
            status.percent = Some(reply[6]);
            status.charging = reply[7] != 0;
            status.millivolts = u16::from_be_bytes([reply[8], reply[9]]);
            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            if pid == CABLE_PID {
                ctx.claim(VID, RECEIVER_PID);
            }
            break;
        }
    }
}

struct Compx {
    vid: u16,
    pid: u16,
    name: &'static str,
    cable: bool,
    any_interface: bool,
    tens_possible: bool,
}

pub fn poll_dareu(ctx: &mut PollContext) {
    poll_dareu_togran(ctx);
    poll_dareu_a84(ctx);
    poll_dareu_a950_wing(ctx);

    let models = [
        Compx { vid: 0x260D, pid: 0x1090, name: "DAREU EM901X", cable: true, any_interface: false, tens_possible: false },
        Compx { vid: 0x260D, pid: 0x1074, name: "DAREU EM901X", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x260D, pid: 0x1125, name: "Sharkoon Skiller SGM50W", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x14A5, pid: 0xC009, name: "iRocks M31R", cable: false, any_interface: true, tens_possible: false },
        Compx { vid: 0x047D, pid: 0x80D6, name: "Kensington SlimBlade Pro", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x3299, pid: 0x006A, name: "Endorfy Lix Plus", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x3299, pid: 0x006C, name: "Endorfy LIX Plus Onix", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x3299, pid: 0x006E, name: "Endorfy 2.4G receiver", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x260D, pid: 0x1062, name: "DAREU 260D receiver", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x260D, pid: 0x1079, name: "DAREU 260D receiver", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x260D, pid: 0x2017, name: "DAREU 260D receiver", cable: false, any_interface: true, tens_possible: false },
        // Device requests with the same two 17-byte collections; hardware untested.
        Compx { vid: 0x260D, pid: 0x1026, name: "DAREU 260D receiver", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x260D, pid: 0x2013, name: "DAREU EH755", cable: false, any_interface: true, tens_possible: false },
        Compx { vid: 0x3299, pid: 0x0074, name: "Endorfy 2.4G receiver", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x3299, pid: 0x5406, name: "SPC Gear LIX Plus Wireless", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x33E4, pid: 0x00AA, name: "G-Wolves Hati S", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x33E4, pid: 0x001A, name: "G-Wolves HSK Plus ACE", cable: false, any_interface: false, tens_possible: false },
        Compx { vid: 0x292B, pid: 0xF112, name: "Studio Pro WHG03P", cable: false, any_interface: true, tens_possible: false },
        Compx { vid: 0x3554, pid: 0xFD01, name: "Lenovo Legion R360", cable: false, any_interface: true, tens_possible: false },
        Compx { vid: 0x3554, pid: 0xFD13, name: "Carbon Wireless", cable: false, any_interface: true, tens_possible: false },
        Compx { vid: 0x25A7, pid: 0xFA92, name: "Xtrfy MZ1 Wireless", cable: false, any_interface: false, tens_possible: true },
        Compx { vid: 0x25A7, pid: 0xFA93, name: "2.4 GHz wireless mouse", cable: false, any_interface: false, tens_possible: true },
    ];

    // Prefer a valid cable reading over potentially cached receiver telemetry.
    let mut em901x_read = false;
    for model in &models {
        let vid = model.vid;
        let pid = model.pid;
        if ctx.is_claimed(vid, pid) || (em901x_read && pid == 0x1074) {
            continue;
        }
        let inputs: Vec<_> = ctx
            .find(vid, pid, |c| {
                (model.any_interface || c.iface == 1)
                    && c.page == 0xFF01
                    && c.usage == 0
                    && c.in_len == 17
            })
            .into_iter()
            .cloned()
            .collect();
        let features: Vec<_> = ctx
            .find(vid, pid, |c| {
                (model.any_interface || c.iface == 1)
                    && c.page == 0xFF02
                    && c.usage == 2
                    && c.feat_len == 17
            })
            .into_iter()
            .cloned()
            .collect();
        // Do not pair arbitrary collections when multiple devices share a product ID.
        if inputs.len() != 1 || features.len() != 1 {
            continue;
        }
        let Some(input) = HidDev::open(&inputs[0]) else {
            continue;
        };
        let Some(feature) = HidDev::open_feature_only(&features[0]) else {
            continue;
        };
        let mut request = vec![0; 17];
        request[0] = 0x08;
        request[1] = 0x04;
        request[16] = 0x49; // 0x55 minus the sum of bytes 0..15.
        input.flush();
        if !feature.set_feature(&request) {
            continue;
        }
        let end = tick_ms().saturating_add(1000);
        for _ in 0..32 {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(reply) = input.read(left as u32) else {
                break;
            };
            if reply.len() != 17
                || reply[0] != 0x09
                || reply[1] != 0x04
                || reply[2] != 0
                || reply[6] > 100
            {
                continue;
            }
            // Areson's own mice send 0..10 here; such a level is not shown.
            if model.tens_possible && reply[6] <= 10 {
                break;
            }
            let key = format!("dareu:{}:{}", hex4(vid), hex4(pid));
            let via = if model.cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, model.name, via, DeviceKind::Mouse);
            status.percent = Some(reply[6]);
            status.charging = reply[7] != 0;
            ctx.add(status, vid, pid);
            em901x_read =
                vid == 0x260D && pid != 0x1125 && pid != 0x1026 && pid != 0x2013;
            break;
        }
    }
}
