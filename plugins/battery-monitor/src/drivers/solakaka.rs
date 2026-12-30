// Solakaka SM809 Pro wireless mouse, ELAN controller.
// Source: captures from the owner's mouse, tested on receiver and cable.
// Battery frames are pushed; no command or handshake is sent.
// LL = 0 can carry a stale percentage and is never displayed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

#[derive(Default)]
struct Frame {
    percent: u8,
    charging: bool,
    active: bool,
}

fn decode(report: &[u8], frame: &mut Frame) -> bool {
    if report.len() < 12
        || report.get(0) != Some(&0x04)
        || report.get(2) != Some(&0x01)
        || report.get(3) != Some(&0x01)
    {
        return false;
    }
    let (Some(&link), Some(&percent), Some(&charge)) =
        (report.get(1), report.get(4), report.get(5))
    else {
        return false;
    };
    if link > 1 || percent > 100 || charge > 1 {
        return false;
    }
    frame.active = link == 1;
    frame.percent = percent;
    frame.charging = charge == 1;
    true
}

// Keep handles open so Windows queues frames pushed between polls.
static HANDLES: OnceLock<Mutex<BTreeMap<Vec<u16>, Option<HidDev>>>> = OnceLock::new();

fn handles() -> &'static Mutex<BTreeMap<Vec<u16>, Option<HidDev>>> {
    HANDLES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn drain_queued(dev: &HidDev, frame: &mut Frame) -> bool {
    let mut got = false;
    for _ in 0..64 {
        let Some(report) = dev.read(30) else {
            break;
        };
        if decode(&report, frame) {
            got = true;
        }
    }
    got
}

fn wait_frame(dev: &HidDev, frame: &mut Frame, end: u64) -> bool {
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return false;
        }
        let Some(report) = dev.read(left.min(u32::MAX as u64) as u32) else {
            return false;
        };
        if decode(&report, frame) {
            return true;
        }
        if tick_ms() >= end {
            return false;
        }
    }
}

fn read_frame(slot: &mut Option<HidDev>, coll: &HidColl, frame: &mut Frame, fresh: bool) -> bool {
    if !fresh {
        if let Some(dev) = slot.as_ref() {
            if drain_queued(dev, frame) {
                return true;
            }
        }
    }

    // One five-second deadline covers unrelated reports and a possible reopen.
    let start = tick_ms();
    let end = start.saturating_add(5000);
    if let Some(dev) = slot.as_ref() {
        if wait_frame(dev, frame, end) {
            return true;
        }
    }

    // Close a failed persistent handle before trying to reopen it once.
    if !fresh && tick_ms().saturating_sub(start) < 50 {
        drop(slot.take());
        if let Some(reopened) = HidDev::open_read_only(coll) {
            *slot = Some(reopened);
            if let Some(dev) = slot.as_ref() {
                return wait_frame(dev, frame, end);
            }
        }
    }
    false
}

pub fn poll_solakaka(ctx: &mut PollContext) {
    let mut present = BTreeSet::new();
    let mut slots = handles().lock().unwrap_or_else(|p| p.into_inner());

    for (vid, pid) in ctx.products(0x04F3) {
        if pid != 0x026E && pid != 0x026F {
            continue;
        }
        let cable = pid == 0x026E;
        let colls = ctx
            .find(vid, pid, |c| {
                c.page == 0x000A && c.usage == 0x0000 && c.in_len == 32
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            present.insert(coll.path.clone());
            let fresh = !slots.contains_key(&coll.path);
            if fresh {
                let Some(dev) = HidDev::open_read_only(&coll) else {
                    continue;
                };
                slots.insert(coll.path.clone(), Some(dev));
            }

            let mut frame = Frame::default();
            let Some(slot) = slots.get_mut(&coll.path) else {
                continue;
            };
            if !read_frame(slot, &coll, &mut frame, fresh) {
                continue;
            }
            ctx.claim(vid, pid);
            if !frame.active {
                break;
            }

            let mut status = DeviceStatus::new(
                "solakaka:sm809pro",
                "Solakaka SM809 Pro",
                if cable {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                },
                DeviceKind::Mouse,
            );
            status.percent = Some(frame.percent);
            status.charging = frame.charging;
            status.grace_sec = 1800;

            if let Some(existing) = ctx.out.iter_mut().find(|s| s.key == status.key) {
                if cable {
                    *existing = status;
                }
            } else {
                ctx.add(status, vid, pid);
            }
            break;
        }
    }

    slots.retain(|path, _| present.contains(path));
}
