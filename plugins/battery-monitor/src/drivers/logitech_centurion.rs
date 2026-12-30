// Logitech G PRO X 2 LIGHTSPEED, G522 LIGHTSPEED, G325 LIGHTSPEED, and ASTRO A20 X
// over their 2.4 GHz receivers.
//
// Centurion protocol documented by HeadsetControl (GPL-3.0:
// lib/devices/logitech_gpro_x2_lightspeed.hpp, logitech_g522_lightspeed.hpp,
// logitech_astro_a20x.hpp, protocols/logitech_centurion_protocol.hpp), Solaar
// (PRO X 2 device dump), and HaloBattery (MIT: providers/logitech_centurion.py;
// confirmed on hardware in issue #103).
//
// G321 protocol from G321 Studio (MIT:
// github.com/gleyssonsc/g321-studio, LightspeedConnection.cs); tested on hardware.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{ask_hid, hex4, tick_ms};

const VID: u16 = 0x046D;
const WAIT_MS: u32 = 1500;

struct Model {
    pid: u16,
    prefix: &'static [u8],
    name: &'static str,
    legacy: bool,
    read_voltage: bool,
}

const MODELS: [Model; 4] = [
    Model {
        pid: 0x0AF7,
        prefix: &[0x51],
        name: "Logitech G PRO X 2 LIGHTSPEED",
        legacy: true,
        read_voltage: false,
    },
    Model {
        pid: 0x0B18,
        prefix: &[0x50, 0x23],
        name: "Logitech G522 LIGHTSPEED",
        legacy: false,
        read_voltage: false,
    },
    Model {
        pid: 0x0B21,
        prefix: &[0x50, 0x23],
        name: "Logitech G325 LIGHTSPEED",
        legacy: false,
        read_voltage: true,
    },
    Model {
        pid: 0x0B35,
        prefix: &[0x50, 0x23],
        name: "Logitech ASTRO A20 X",
        legacy: false,
        read_voltage: false,
    },
];

// Bridge and battery feature index per collection path; zero means look it up.
static INDEXES: Mutex<BTreeMap<Vec<u16>, (u8, u8)>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy, PartialEq, Eq)]
enum Err {
    None,
    Offline,
    NotSupported,
    Failed,
}

// Same discharge table and integer rounding as logitech.cpp LiIonPercent.
fn li_ion_percent(mv: i32) -> u8 {
    const V: [i32; 13] = [
        4186, 4067, 3989, 3922, 3859, 3811, 3778, 3751, 3717, 3671, 3646, 3579, 3500,
    ];
    const P: [i32; 13] = [100, 90, 80, 70, 60, 50, 40, 30, 20, 10, 5, 2, 0];

    if mv >= V[0] {
        return P[0] as u8;
    }
    for i in 1..V.len() {
        if mv >= V[i] {
            let span = V[i - 1] - V[i];
            return (P[i] + ((P[i - 1] - P[i]) * (mv - V[i]) + span / 2) / span) as u8;
        }
    }
    P[12] as u8
}

fn frame(prefix: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut result = vec![0; 64];
    let h = prefix.len();
    result[..h].copy_from_slice(prefix);
    result[h] = (payload.len() + 1) as u8;
    let n = payload.len().min(62 - h);
    result[h + 2..h + 2 + n].copy_from_slice(&payload[..n]);
    result
}

fn payload<'a>(prefix: &[u8], report: &'a [u8]) -> Option<&'a [u8]> {
    let h = prefix.len();
    if report.len() < h + 3 || !report.starts_with(prefix) {
        return None;
    }
    let len = usize::from(*report.get(h)?);
    if len <= 1 || len + h >= report.len() {
        return None;
    }
    report.get(h + 2..h + 1 + len)
}

fn ask_direct(dev: &HidDev, prefix: &[u8], index: u8, params: &[u8], data: &mut Vec<u8>) -> Err {
    let mut request = vec![index, 0x01];
    request.extend_from_slice(params);
    if ask_hid(dev, &frame(prefix, &request), WAIT_MS, true, |report| {
        let Some(reply) = payload(prefix, report) else {
            return false;
        };
        if reply.len() < 2 || reply.first() != Some(&index) {
            return false;
        }
        let Some(tail) = reply.get(2..) else {
            return false;
        };
        data.clear();
        data.extend_from_slice(tail);
        true
    }) {
        Err::None
    } else {
        Err::Failed
    }
}

fn ask_bridged(
    dev: &HidDev,
    prefix: &[u8],
    bridge: u8,
    index: u8,
    function: u8,
    params: &[u8],
    data: &mut Vec<u8>,
) -> Err {
    let size = 3 + params.len();
    let mut request = vec![
        bridge,
        0x11,
        ((size >> 8) & 0x0F) as u8,
        size as u8,
        0x00,
        index,
        (function << 4) | 0x01,
    ];
    request.extend_from_slice(params);

    let mut acknowledged = false;
    let mut result = Err::Failed;
    ask_hid(dev, &frame(prefix, &request), WAIT_MS, true, |report| {
        let Some(reply) = payload(prefix, report) else {
            return false;
        };
        if reply.len() >= 4
            && reply.first() == Some(&0xFF)
            && reply.get(1) == Some(&bridge)
            && reply.get(2) == Some(&0x11)
        {
            result = Err::Offline;
            return true;
        }
        if reply.len() < 2 || reply.first() != Some(&bridge) {
            return false;
        }
        let Some(&reply_function) = reply.get(1) else {
            return false;
        };
        if reply_function == 0x00 {
            if reply.len() >= 4 && reply.get(3) == Some(&0x00) {
                result = Err::Offline;
                return true;
            }
            return false;
        }
        if reply_function >> 4 != 0x01 {
            return false;
        }
        if reply_function & 0x0F == 0x01 {
            acknowledged = true;
            return false;
        }
        if reply_function & 0x0F != 0x00 || reply.len() < 7 || reply.get(4) != Some(&0x00) {
            return false;
        }
        if reply.get(5) == Some(&index) {
            let Some(tail) = reply.get(7..) else {
                return false;
            };
            data.clear();
            data.extend_from_slice(tail);
            result = Err::None;
            return true;
        }
        if reply.get(5) == Some(&0xFF) && reply.get(6) == Some(&index) {
            result = Err::Offline;
            return true;
        }
        false
    });

    // Receiver acknowledged, but the headset never answered: off or out of range.
    if result == Err::Failed && acknowledged {
        Err::Offline
    } else {
        result
    }
}

fn ask_legacy(dev: &HidDev, level: &mut u8, charging: &mut bool) -> Err {
    let mut skips = 0;
    let mut result = Err::Failed;
    ask_hid(
        dev,
        &[0x51, 0x08, 0x00, 0x03, 0x1A, 0x00, 0x03, 0x00, 0x04, 0x0A],
        WAIT_MS,
        true,
        |report| {
            if report.len() < 2 || report.first() != Some(&0x51) {
                return false;
            }
            if report.get(1) == Some(&0x05)
                && report.len() >= 7
                && report.get(6) == Some(&0x00)
            {
                result = Err::Offline;
                return true;
            }
            if report.get(1) == Some(&0x03) || report.get(1) == Some(&0x05) {
                skips += 1;
                return skips >= 4;
            }
            if report.get(1) == Some(&0x0B)
                && report.len() >= 13
                && report.get(8) == Some(&0x04)
            {
                if let Some(&value) = report.get(10) {
                    if value <= 100 {
                        *level = value;
                        *charging = report.get(12) == Some(&0x02);
                        result = Err::None;
                        return true;
                    }
                }
            }
            false
        },
    );
    result
}

fn read(coll: &HidColl, model: &Model, status: &mut DeviceStatus) -> Err {
    let Some(dev) = HidDev::open(coll) else {
        return Err::Failed;
    };
    let mut indexes = INDEXES.lock().unwrap_or_else(|p| p.into_inner());
    let index = indexes.entry(coll.path.clone()).or_insert((0, 0));
    let mut data = Vec::new();

    if index.0 == 0 {
        if ask_direct(&dev, model.prefix, 0x00, &[0x00, 0x03], &mut data) != Err::None
            || data.first().copied().unwrap_or(0) == 0
        {
            return Err::Failed;
        }
        if let Some(&bridge) = data.first() {
            index.0 = bridge;
        }
    }

    if index.1 == 0 {
        let mut result = ask_bridged(
            &dev,
            model.prefix,
            index.0,
            0x00,
            0,
            &[0x01, 0x04],
            &mut data,
        );
        if result == Err::None {
            result = if data.first().copied().unwrap_or(0) != 0 {
                Err::None
            } else {
                Err::NotSupported
            };
        }
        if result == Err::NotSupported && model.legacy {
            let mut level = 0;
            let mut charging = false;
            result = ask_legacy(&dev, &mut level, &mut charging);
            if result == Err::None {
                status.percent = Some(level);
                status.charging = charging;
            }
            return result;
        }
        if result != Err::None {
            return result;
        }
        if let Some(&feature) = data.first() {
            index.1 = feature;
        }
    }

    let result = ask_bridged(&dev, model.prefix, index.0, index.1, 0, &[], &mut data);
    if result != Err::None {
        index.1 = 0; // Look the feature up again next time.
        return result;
    }
    let Some(&level) = data.first() else {
        return Err::Failed;
    };
    if level > 100 {
        return Err::Failed;
    }

    let state = data.get(2).copied().unwrap_or(0);
    status.percent = Some(level);
    status.charging = state == 1 || state == 2;
    status.full = state == 3;

    if model.read_voltage {
        let mut voltage_data = Vec::new();
        if ask_bridged(
            &dev,
            model.prefix,
            index.0,
            index.1,
            1,
            &[],
            &mut voltage_data,
        ) == Err::None
        {
            if let (Some(&hi), Some(&lo)) = (voltage_data.first(), voltage_data.get(1)) {
                let mv = (i32::from(hi) << 8) | i32::from(lo);
                if (2500..=4500).contains(&mv) {
                    status.millivolts = mv as u16;
                    if !status.charging && !status.full {
                        status.percent = Some(li_ion_percent(mv));
                    }
                }
            }
        }
    }
    Err::None
}

pub fn poll_logitech_centurion(ctx: &mut PollContext) {
    for model in &MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }
        let colls = ctx
            .find(VID, model.pid, |coll| {
                coll.page == 0xFFA0
                    && coll.usage == 0x0001
                    && coll.in_len >= 64
                    && coll.out_len >= 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        if colls.is_empty() {
            continue;
        }

        let mut status = DeviceStatus::new(
            &format!("logi-centurion:{}", hex4(model.pid)),
            model.name,
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        status.grace_sec = 60;
        let mut answered = false;
        for coll in &colls {
            if read(coll, model, &mut status) == Err::None {
                answered = true;
                break;
            }
        }
        if !answered {
            status.connected = false;
            status.percent = None;
        }
        ctx.add(status, VID, model.pid);
    }
}

// G321 receiver: FF00:0212 on interface 3. No reply means off or out of range.
pub fn poll_logitech_g321(ctx: &mut PollContext) {
    const PID: u16 = 0x0B39;
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls = ctx
        .find(VID, PID, |coll| {
            coll.iface == 3
                && coll.page == 0xFF00
                && coll.usage == 0x0212
                && coll.feat_len >= 3
                && coll.in_len > 14
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    if colls.is_empty() {
        return;
    }

    let mut status = DeviceStatus::new(
        &format!("logi-g321:{}", hex4(PID)),
        "Logitech G321 LIGHTSPEED",
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );
    status.grace_sec = 60;
    status.connected = false;

    for coll in &colls {
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        dev.flush();
        if !dev.set_feature(&[0x24, 0x2B, 0x00]) {
            continue;
        }

        let end = tick_ms() + 800;
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(report) = dev.read(left as u32) else {
                break;
            };
            if report.len() > 14
                && report.first() == Some(&0x27)
                && report.get(1) == Some(&0x2B)
                && report.get(2) == Some(&0x00)
                && report.get(3) == Some(&0x0B)
            {
                if let Some(&level) = report.get(14) {
                    if level <= 100 {
                        status.percent = Some(level);
                        status.connected = true;
                        break;
                    }
                }
            }
        }
        if status.connected {
            break;
        }
    }

    ctx.add(status, VID, PID);
}
