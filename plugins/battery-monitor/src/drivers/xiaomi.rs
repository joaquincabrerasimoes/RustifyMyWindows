// Xiaomi Mi Mouse 4 Pro protocol captured from the owner's mouse through
// WebHID on 2026-12-16 and checked against Xiaomi's web driver.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x2717;
const PID: u16 = 0x50FC;
const FRESH_MS: u64 = 30 * 60 * 1000;

struct MiMouse {
    dev: Option<HidDev>,
    percent: Option<u8>,
    last_frame: u64,
}

impl Default for MiMouse {
    fn default() -> Self {
        Self { dev: None, percent: None, last_frame: 0 }
    }
}

static MI_MOUSE: OnceLock<Mutex<BTreeMap<Vec<u16>, MiMouse>>> = OnceLock::new();

fn decode(report: &[u8]) -> Option<u8> {
    let at = if report.len() >= 5
        && report.get(0) == Some(&0x00)
        && report.get(1) == Some(&0x16)
    {
        1
    } else {
        0
    };
    if report.len() < at + 4
        || report.get(at) != Some(&0x16)
        || report.get(at + 1) != Some(&0x02)
        || report.get(at + 2) != Some(&0x01)
    {
        return None;
    }
    let percent = *report.get(at + 3)?;
    (percent <= 100).then_some(percent)
}

fn drain_queued(dev: &HidDev, percent: &mut Option<u8>) -> bool {
    let mut got = false;
    for _ in 0..64 {
        let Some(report) = dev.read(30) else {
            break;
        };
        if let Some(value) = decode(&report) {
            *percent = Some(value);
            got = true;
        }
    }
    got
}

fn wait_frame(dev: &HidDev, percent: &mut Option<u8>, end: u64) -> bool {
    loop {
        let left = end.saturating_sub(tick_ms()).min(u32::MAX as u64) as u32;
        if left == 0 {
            return false;
        }
        let Some(report) = dev.read(left) else {
            return false;
        };
        if let Some(value) = decode(&report) {
            *percent = Some(value);
            return true;
        }
        if tick_ms() >= end {
            return false;
        }
    }
}

// A read-only handle can still collect pushed frames when another app owns output.
fn open_dev(coll: &HidColl) -> Option<HidDev> {
    HidDev::open(coll).or_else(|| HidDev::open_read_only(coll))
}

fn read_frame(slot: &mut MiMouse, coll: &HidColl, percent: &mut Option<u8>, fresh: bool) -> bool {
    let Some(dev) = slot.dev.as_ref() else {
        return false;
    };
    if !fresh && drain_queued(dev, percent) {
        return true;
    }

    // Write pads this exact report ID and payload to the collection's output length.
    let query = [0x00, 0x00, 0x16];
    let start = tick_ms();
    if dev.write(&query, 500) && wait_frame(dev, percent, start.saturating_add(2000)) {
        return true;
    }

    if !fresh && tick_ms().saturating_sub(start) < 50 {
        // A quickly failing old handle may belong to a replugged receiver.
        slot.dev = open_dev(coll);
        if let Some(reopened) = slot.dev.as_ref() {
            if reopened.write(&query, 500) {
                return wait_frame(reopened, percent, tick_ms().saturating_add(2000));
            }
        }
    }

    // On first open, briefly wait for a pushed frame, including on a read-only handle.
    if fresh {
        if let Some(dev) = slot.dev.as_ref() {
            return wait_frame(dev, percent, start.saturating_add(5000));
        }
    }
    false
}

pub fn poll_xiaomi(ctx: &mut PollContext) {
    let state = MI_MOUSE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut slots = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut present = BTreeSet::new();

    if !ctx.is_claimed(VID, PID) {
        let colls: Vec<HidColl> = ctx
            .find(VID, PID, |coll| {
                coll.page == 0xFF03 && coll.usage == 0x0000 && coll.in_len >= 32
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            present.insert(coll.path.clone());
            let slot = slots.entry(coll.path.clone()).or_default();
            let fresh = slot.dev.is_none();
            if fresh {
                slot.dev = open_dev(&coll);
                if slot.dev.is_none() {
                    slots.remove(&coll.path);
                    continue;
                }
            }

            let mut percent = None;
            if read_frame(slot, &coll, &mut percent, fresh) {
                slot.percent = percent;
                slot.last_frame = tick_ms();
            }

            let key = ctx.stable_key("xiaomi:2717:50fc");
            let mut status =
                DeviceStatus::new(&key, "Mi Mouse 4 Pro", "2.4 GHz receiver", DeviceKind::Mouse);
            status.grace_sec = 1800;
            if slot.percent.is_some() && tick_ms().saturating_sub(slot.last_frame) < FRESH_MS {
                status.percent = slot.percent;
            } else {
                status.asleep = true;
            }
            ctx.add(status, VID, PID);
            break;
        }
    }

    slots.retain(|path, _| present.contains(path));
}
