// MCHOSE GLW keyboards on the common 2.4 GHz receiver and listed USB cables.
// Protocol from MCHOSE's M HUB web driver (cdn.mchose.com.cn customPage bundle,
// "Channel:Keyboard" GLW class), confirmed on a G75 V2 receiver.
// QHW receivers do not answer these frames and stay hidden. Battery pushes were
// not observed on the tested receiver, so the battery is polled.
// Ask at most every ten minutes: the keyboard decides when to sleep.

use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, sleep_ms, tick_ms};

const VID: u16 = 0x3837;
const FLAG: u8 = 0x55;
const CMD_FUNC_CONFIG: u8 = 0x05;
const PAYLOAD: usize = 8;
const BATTERY: usize = 32;
const ASK_INTERVAL_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Copy)]
struct Target {
    pid: u16,
    fallback_name: &'static str,
    cable: bool,
}

const TARGETS: [Target; 5] = [
    Target {
        pid: 0x3033,
        fallback_name: "MCHOSE keyboard",
        cable: false,
    },
    Target {
        pid: 0x300D,
        fallback_name: "MCHOSE Mix 87-III",
        cable: false,
    },
    Target {
        pid: 0x2015,
        fallback_name: "MCHOSE G87 V2",
        cable: true,
    },
    Target {
        pid: 0x2020,
        fallback_name: "MCHOSE K99 V3",
        cable: true,
    },
    Target {
        pid: 0x2021,
        fallback_name: "MCHOSE G75 V2",
        cable: true,
    },
];

#[derive(Clone, Copy)]
struct State {
    last_ask: u64,
    last_percent: i32,
    last_charging: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            last_ask: 0,
            last_percent: -1,
            last_charging: false,
        }
    }
}

static STATES: OnceLock<Mutex<[State; TARGETS.len()]>> = OnceLock::new();

fn display_name(coll: &HidColl, fallback: &str) -> String {
    let mut name = hid::hid_product(coll);
    if name.len() > " 2.4G".len() && name.ends_with(" 2.4G") {
        name.truncate(name.len() - " 2.4G".len());
    }
    if name.is_empty() {
        fallback.to_string()
    } else {
        name
    }
}

fn parse_func_config(report: &[u8]) -> Option<(u8, bool)> {
    if report.len() < PAYLOAD + BATTERY + 1
        || report.first().copied() != Some(0xAA)
        || report.get(1).copied() != Some(CMD_FUNC_CONFIG)
        || report.get(5).copied() != Some(0)
        || report.get(6).copied() != Some(0)
    {
        return None;
    }

    let size = usize::from(*report.get(4)?);
    if size < BATTERY + 1 || PAYLOAD + size > report.len() {
        return None;
    }
    let mut sum = u32::from(*report.get(4)?)
        + u32::from(*report.get(5)?)
        + u32::from(*report.get(6)?)
        + u32::from(*report.get(7)?);
    for byte in report.get(PAYLOAD..PAYLOAD + size)? {
        sum += u32::from(*byte);
    }
    if (sum & 0xFF) as u8 != *report.get(3)? {
        return None;
    }

    let value = *report.get(PAYLOAD + BATTERY)?;
    let percent = value & 0x7F;
    if percent > 100 {
        return None;
    }
    Some((percent, value & 0x80 != 0))
}

fn query_battery(coll: &HidColl) -> Option<(u8, bool)> {
    let dev = HidDev::open(coll)?;
    dev.flush();
    for attempt in 0..2 {
        if attempt != 0 {
            sleep_ms(150);
        }
        // Read 56 bytes at offset 0. The leading byte is report ID 0.
        if !dev.write(&[0, FLAG, CMD_FUNC_CONFIG, 0, 56, 56, 0, 0, 0], 500) {
            continue;
        }
        let end = tick_ms().saturating_add(500);
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(report) = dev.read(left.min(u64::from(u32::MAX)) as u32) else {
                break;
            };
            if let Some(reading) = parse_func_config(&report) {
                return Some(reading);
            }
        }
    }
    None
}

fn poll_target(ctx: &mut PollContext, target: Target, state: &mut State) {
    if ctx.is_claimed(VID, target.pid) {
        return;
    }
    let colls = ctx
        .find(VID, target.pid, |coll| {
            coll.in_len == 65
                && coll.out_len == 65
                && ((coll.page == 0x0001 && coll.usage == 0x0000)
                    || (coll.page == 0xFF31 && coll.usage == 0x0074))
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    if colls.is_empty() {
        // Unplugged: ask immediately when the receiver comes back.
        *state = State::default();
        return;
    }

    let now = tick_ms();
    let ask = state.last_ask == 0 || now.wrapping_sub(state.last_ask) >= ASK_INTERVAL_MS;
    let mut percent = -1;
    let mut charging = false;
    if ask {
        state.last_ask = now;
        for coll in &colls {
            if let Some((level, is_charging)) = query_battery(coll) {
                percent = i32::from(level);
                charging = is_charging;
                break;
            }
        }
    }
    if percent < 0 && !ask {
        // Between asks, keep showing the previous reading.
        percent = state.last_percent;
        charging = state.last_charging;
    }
    if percent < 0 && state.last_percent < 0 {
        return;
    }
    if percent >= 0 {
        state.last_percent = percent;
        state.last_charging = charging;
    }

    let key = format!("mchose:3837:{}", hex4(target.pid));
    let name = display_name(&colls[0], target.fallback_name);
    let via = if target.cable {
        "USB cable"
    } else {
        "2.4 GHz receiver"
    };
    let mut status = DeviceStatus::new(&key, &name, via, DeviceKind::Keyboard);
    status.grace_sec = 1800;
    if percent >= 0 {
        status.percent = Some(clamp100(percent));
        status.charging = charging;
    } else {
        // Asked but got no reply: keyboard off, asleep or busy; keep its last value.
        status.asleep = true;
    }
    ctx.add(status, VID, target.pid);
}

pub fn poll_mchose_keyboard(ctx: &mut PollContext) {
    let states = STATES.get_or_init(|| Mutex::new([State::default(); TARGETS.len()]));
    let mut states = states.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for (target, state) in TARGETS.into_iter().zip(states.iter_mut()) {
        poll_target(ctx, target, state);
    }
}
