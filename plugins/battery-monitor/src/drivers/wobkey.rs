// Wobkey Rainy75 V2 protocol captured from WOBHub (https://wob.mkbms.cn/),
// Wobkey's WebHID configurator.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, tick_ms};

const VID: u16 = 0x36B0;
const RECEIVER: u16 = 0x3071;
const CABLE: u16 = 0x3075;
const PAGE: u16 = 0xFF60;
const USAGE: u16 = 0x0061;
const POLL_BUDGET_MS: u64 = 4000;
const BUFFERED_READ_MS: u32 = 30;

static WOBKEY: OnceLock<Mutex<BTreeMap<Vec<u16>, HidDev>>> = OnceLock::new();

fn remaining_ms(deadline: u64) -> u32 {
    deadline.saturating_sub(tick_ms()).min(u32::MAX as u64) as u32
}

fn decode(report: &[u8]) -> Option<(u8, bool)> {
    if report.len() < 6
        || report.get(0) != Some(&0xBE)
        || report.get(1) != Some(&0xBB)
        || report.get(2) != Some(&0x06)
    {
        return None;
    }
    let percent = clamp100(i32::from(*report.get(3)?));
    let charging = *report.get(4)? != 0;
    Some((percent, charging))
}

// Retain the newest buffered report. A later poll can collect a push that
// arrives after this poll's deadline because the handle stays open.
fn read_battery(dev: &HidDev, deadline: u64) -> Option<(u8, bool)> {
    let mut newest = None;
    for _ in 0..64 {
        let left = remaining_ms(deadline);
        if left == 0 {
            return newest;
        }
        let Some(report) = dev.read(BUFFERED_READ_MS.min(left)) else {
            break;
        };
        if let Some(reading) = decode(&report) {
            newest = Some(reading);
        }
    }
    if newest.is_some() {
        return newest;
    }
    loop {
        let left = remaining_ms(deadline);
        if left == 0 {
            return None;
        }
        let report = dev.read(left)?;
        if let Some(reading) = decode(&report) {
            return Some(reading);
        }
    }
}

pub fn poll_wobkey(ctx: &mut PollContext) {
    let state = WOBKEY.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut handles = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    // Drop disconnected handles before an answering collection can return.
    handles.retain(|path, _| ctx.colls.iter().any(|coll| coll.path == *path));

    // The cable wins when both transports are connected.
    for pid in [CABLE, RECEIVER] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |coll| {
                coll.page == PAGE
                    && coll.usage == USAGE
                    && coll.in_len >= 256
                    && coll.out_len >= 256
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            let deadline = tick_ms().saturating_add(POLL_BUDGET_MS);
            if !handles.contains_key(&coll.path) {
                let Some(dev) = HidDev::open(&coll) else {
                    continue;
                };
                let left = remaining_ms(deadline);
                if left == 0
                    || !dev.write(&[0x00, 0xBE, 0x93, 0x05, 0x01, 0xED], 500.min(left))
                {
                    continue;
                }
                handles.insert(coll.path.clone(), dev);
            }

            let Some(dev) = handles.get(&coll.path) else {
                continue;
            };
            let Some((percent, charging)) = read_battery(dev, deadline) else {
                continue;
            };

            let via = if pid == CABLE { "USB cable" } else { "2.4 GHz receiver" };
            let mut status =
                DeviceStatus::new("wobkey:rainy75v2", "Rainy75 V2", via, DeviceKind::Keyboard);
            status.percent = Some(percent);
            status.charging = charging;
            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            if pid == CABLE {
                ctx.claim(VID, RECEIVER);
            }
            return;
        }
    }
}
