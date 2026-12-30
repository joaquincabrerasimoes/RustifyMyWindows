// FNATIC BOLT protocol from USBPcap captures.
// EWEADN X23 Pro protocol from eweadn-battery-tray
// (MIT, github.com/17iii/eweadn-battery-tray, EweadnBattery.cs),
// verified on real 04F3:026F hardware.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{ask_hid, tick_ms};

static FNATIC_LAST: Mutex<(Option<u8>, u64)> = Mutex::new((None, 0));
static EWEADN_OPEN: OnceLock<Mutex<HashMap<Vec<u16>, HidDev>>> = OnceLock::new();

pub fn poll_fnatic(ctx: &mut PollContext) {
    const VID: u16 = 0x2F0E;
    const RECEIVER: u16 = 0x0203;
    const CABLE: u16 = 0x0204;

    let cable = !ctx.find(VID, CABLE, |_| true).is_empty();
    let dongle = !ctx.find(VID, RECEIVER, |_| true).is_empty();
    if !cable && !dongle {
        return;
    }
    if (cable && ctx.is_claimed(VID, CABLE))
        || (dongle && ctx.is_claimed(VID, RECEIVER))
    {
        return;
    }

    let mut level = None;
    if dongle {
        let colls = ctx
            .find(VID, RECEIVER, |coll| {
                coll.iface == 1
                    && coll.page == 0x00FF
                    && coll.usage == 0x0001
                    && coll.in_len == 65
                    && coll.out_len == 65
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            if ask_hid(&dev, &[0x00, 0x0C], 1200, true, |response| {
                if response.len() != 64 || response.get(0) != Some(&0x0C) {
                    return false;
                }
                let Some(&reported) = response.get(1) else {
                    return false;
                };
                if reported > 100 {
                    return false;
                }
                level = Some(reported);
                true
            }) {
                break;
            }
        }
    }

    let now = tick_ms();
    {
        let mut last = FNATIC_LAST.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(reported) = level {
            *last = (Some(reported), now);
        } else if last.0.is_some() && now.saturating_sub(last.1) <= 15 * 60 * 1000 {
            level = last.0;
        } else {
            last.0 = None;
        }
    }

    let mut status = DeviceStatus::new(
        "fnatic:bolt",
        "FNATIC BOLT",
        if cable { "USB cable" } else { "2.4 GHz receiver" },
        DeviceKind::Mouse,
    );
    status.grace_sec = 60;
    status.percent = level;
    status.charging = cable && level != Some(100);
    if !cable && level.is_none() {
        status.connected = false;
    }
    ctx.add(status, VID, if cable { CABLE } else { RECEIVER });
    if cable {
        ctx.claim(VID, CABLE);
    }
    if dongle {
        ctx.claim(VID, RECEIVER);
    }
}

fn eweadn_level(response: &[u8]) -> Option<u8> {
    if response.len() < 5 || response.get(0) != Some(&0x04) {
        return None;
    }
    let (&a, &b, &c, &level) = (
        response.get(1)?,
        response.get(2)?,
        response.get(3)?,
        response.get(4)?,
    );
    if (a | b | c) != 0 && level <= 100 {
        Some(level)
    } else {
        None
    }
}

pub fn poll_eweadn_x23(ctx: &mut PollContext) {
    const VID: u16 = 0x04F3;
    const PID: u16 = 0x026F;

    if ctx.is_claimed(VID, PID) {
        return;
    }

    let colls = ctx
        .find(VID, PID, |coll| coll.page == 0x000A && coll.in_len == 32)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let open = EWEADN_OPEN.get_or_init(|| Mutex::new(HashMap::new()));
    if colls.is_empty() {
        open.lock().unwrap_or_else(|p| p.into_inner()).clear();
        return;
    }

    let mut status = DeviceStatus::new(
        "eweadn:026f",
        "EWEADN X23 Pro",
        "2.4 GHz receiver",
        DeviceKind::Mouse,
    );
    status.grace_sec = 1800;
    status.connected = false;

    {
        let mut handles = open.lock().unwrap_or_else(|p| p.into_inner());
        for coll in colls {
            let fresh = !handles.contains_key(&coll.path);
            if fresh {
                let Some(dev) = HidDev::open_read_only(&coll) else {
                    continue;
                };
                handles.insert(coll.path.clone(), dev);
            }
            let Some(dev) = handles.get(&coll.path) else {
                continue;
            };

            // A handle open since the last poll has queued every report.
            let end = tick_ms().saturating_add(if fresh { 6000 } else { 0 });
            let mut level = None;

            // Drain queued reports; the newest valid reading counts.
            while let Some(response) = dev.read(30) {
                if let Some(reported) = eweadn_level(&response) {
                    level = Some(reported);
                }
            }
            while level.is_none() {
                let left = end.saturating_sub(tick_ms());
                if left == 0 {
                    break;
                }
                let Some(response) = dev.read(left.min(u32::MAX as u64) as u32) else {
                    break;
                };
                level = eweadn_level(&response);
            }

            if let Some(reported) = level {
                status.percent = Some(reported);
                status.connected = true;
                break;
            }
        }
    }

    ctx.add(status, VID, PID);
}
