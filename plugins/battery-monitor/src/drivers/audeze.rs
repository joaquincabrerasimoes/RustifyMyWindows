// Audeze Maxwell protocol ported from HaloBattery
// (github.com/HeyOkay/HaloBattery, providers/audeze.py, MIT), whose packets
// come from HeadsetControl (lib/devices/audeze_maxwell.hpp).
// The reply is a rolling buffer. Its length byte is zero when nothing is new.
// A dongle without a linked headset keeps a stale value and is not queried.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{sleep_ms, tick_ms};

const VID: u16 = 0x3329;
const READS: usize = 3;
const MAX_READS: usize = 10;
const STUCK_POLLS: u32 = 2;

struct Model {
    pid: u16,
    cable: bool,
    name: &'static str,
}

const MODELS: [Model; 8] = [
    Model { pid: 0x4B1A, cable: true, name: "Audeze Maxwell" },
    Model { pid: 0x4B1E, cable: true, name: "Audeze Maxwell" },
    Model { pid: 0x4B19, cable: false, name: "Audeze Maxwell" },
    Model { pid: 0x4B18, cable: false, name: "Audeze Maxwell" },
    Model { pid: 0x4B29, cable: false, name: "Audeze Maxwell 2" },
    Model { pid: 0x4B28, cable: false, name: "Audeze Maxwell 2" },
    Model { pid: 0x4BA9, cable: false, name: "Audeze Maxwell 2" },
    Model { pid: 0x4BA8, cable: false, name: "Audeze Maxwell 2" },
];

#[derive(Default)]
struct State {
    first_seen: HashMap<u16, u64>,
    silent_polls: HashMap<u16, u32>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

fn clear_state(pid: u16) {
    let mut guard = state().lock().unwrap_or_else(|p| p.into_inner());
    guard.first_seen.remove(&pid);
    guard.silent_polls.remove(&pid);
}

// An acknowledgement can resemble a zero-percent marker when padding follows.
fn find_level(bytes: &[u8]) -> Option<u8> {
    for (index, window) in bytes.windows(5).enumerate() {
        if window.get(0) == Some(&0xD6)
            && window.get(1) == Some(&0x0C)
            && window.get(2) == Some(&0x00)
            && window.get(3) == Some(&0x00)
            && window.get(4).is_some_and(|level| *level <= 100)
        {
            let acknowledgement = index >= 3
                && bytes.get(index - 3..index) == Some(&[0x5B, 0x03, 0x00][..]);
            if !acknowledgement {
                return window.get(4).copied();
            }
        }
    }
    None
}

fn is_empty_frame(report: &[u8]) -> bool {
    report.len() >= 3 && report.get(0) == Some(&0x07) && report.get(1) == Some(&0x00)
}

#[derive(Default)]
struct Reading {
    level: Option<u8>,
    silent: bool,
}

fn read_level(coll: &HidColl) -> Reading {
    let mut result = Reading::default();
    let Some(dev) = HidDev::open(coll) else {
        return result;
    };

    let mut request = [0u8; 62];
    request[..9].copy_from_slice(&[0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C]);
    if !dev.write(&request, 500) {
        return result;
    }

    let mut frames = 0usize;
    let mut empty = 0usize;
    for index in 0..MAX_READS {
        if index >= READS && (result.level.is_some() || frames == 0) {
            break;
        }
        sleep_ms(60);
        let Some(report) = dev.get_input(0x07) else {
            continue;
        };
        frames += 1;
        if is_empty_frame(&report) {
            empty += 1;
        }
        if let Some(level) = find_level(&report) {
            result.level = Some(level);
        }
    }
    result.silent = result.level.is_none() && frames > 0 && empty == frames;
    result
}

pub fn poll_audeze(ctx: &mut PollContext) {
    for model in &MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }

        let colls = ctx
            .find(VID, model.pid, |coll| {
                coll.page == 0xFF13 && coll.usage == 0x0001 && coll.in_len > 0
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(coll) = colls.first() else {
            clear_state(model.pid);
            continue;
        };

        let product = hid::hid_product(coll);
        if !model.cable && product.to_lowercase().ends_with("dongle") {
            ctx.claim(VID, model.pid);
            clear_state(model.pid);
            continue;
        }

        let reading = read_level(coll);
        let now = tick_ms();
        let (silent_polls, first_seen) = {
            let mut guard = state().lock().unwrap_or_else(|p| p.into_inner());
            let silent = guard.silent_polls.entry(model.pid).or_default();
            *silent = if reading.silent { silent.saturating_add(1) } else { 0 };
            let silent_polls = *silent;
            let first_seen = *guard.first_seen.entry(model.pid).or_insert(now);
            (silent_polls, first_seen)
        };

        let via = if model.cable { "USB cable" } else { "2.4 GHz dongle" };
        let mut status = DeviceStatus::new("audeze:maxwell", model.name, via, DeviceKind::Headset);
        status.grace_sec = 300;
        if !model.cable && silent_polls >= STUCK_POLLS {
            status.note = tr!("unplug the dongle and plug it back in").to_string();
        } else if reading.level.is_none()
            || (reading.level == Some(0) && now.saturating_sub(first_seen) < 90_000)
        {
            status.asleep = true;
        } else {
            status.percent = reading.level;
            status.charging = model.cable;
        }

        ctx.add(status, VID, model.pid);
        for other in &MODELS {
            ctx.claim(VID, other.pid);
        }
        return;
    }
}
