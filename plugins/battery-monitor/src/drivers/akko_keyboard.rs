// Akko 25A7:2420 receiver: feature reports on its interface 0 keyboard collection.
// The 0x83 query comes from s0ng1v/Octans (GPL-3.0); its reply layout is
// documented in wushuai0802/myfinder-device-battery. The FD/FB exchanges come
// from Akko's web driver, as recorded in battery-hub/battery-hub (MIT).
// No keyboard input report is read.
use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::sleep_ms;

const VID: u16 = 0x25A7;
const PID: u16 = 0x2420;
const PAGE: u16 = 0x0001;
const USAGE: u16 = 0x0006;
const LEN: usize = 65;
const CMD_STATUS: u8 = 0x83;
const CMD_LINK: u8 = 0xFD;
const CMD_BATTERY: u8 = 0xFB;
const READS: usize = 4;
const READ_WAIT_MS: u64 = 20;

static AKKO_READS: Mutex<bool> = Mutex::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultKind {
    Answered,
    Silent,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    Level,
    Asleep,
    None,
}

struct Outcome {
    result: ResultKind,
    answer: Answer,
}

impl Default for Outcome {
    fn default() -> Self {
        Self {
            result: ResultKind::Failed,
            answer: Answer::None,
        }
    }
}

#[derive(Default)]
struct Reading {
    percent: Option<u8>,
    charging: bool,
}

fn is_channel(coll: &HidColl) -> bool {
    coll.iface == 0
        && coll.page == PAGE
        && coll.usage == USAGE
        && usize::from(coll.feat_len) == LEN
}

fn is_level(value: u8) -> bool {
    (1..=100).contains(&value)
}

// A reply is the 64-byte payload after report ID zero. All-zero and exact
// request echoes are silent; a failed set or read ends the exchange.
fn exchange(dev: &HidDev, payload: &[u8; LEN - 1], reply: &mut Vec<u8>) -> ResultKind {
    let mut request = [0u8; LEN];
    request[1..].copy_from_slice(payload);
    if !dev.set_feature(&request) {
        return ResultKind::Failed;
    }
    for _ in 0..READS {
        sleep_ms(READ_WAIT_MS);
        let Some(report) = dev.get_feature(0x00) else {
            return ResultKind::Failed;
        };
        if report.len() != LEN {
            return ResultKind::Failed;
        }
        reply.clear();
        reply.extend_from_slice(&report[1..]);
        if reply.iter().any(|&byte| byte != 0) && reply.as_slice() != &payload[..] {
            return ResultKind::Answered;
        }
    }
    ResultKind::Silent
}

// An answered frame of another shape stops further queries to this keyboard.
fn read_status(dev: &HidDev, reading: &mut Reading) -> Outcome {
    let mut payload = [0u8; LEN - 1];
    payload[0] = CMD_STATUS;
    payload[7] = !CMD_STATUS;
    let mut reply = Vec::new();
    let result = exchange(dev, &payload, &mut reply);
    if result != ResultKind::Answered {
        return Outcome {
            result,
            answer: Answer::None,
        };
    }
    let Some(&level) = reply.get(1) else {
        return Outcome {
            result,
            answer: Answer::None,
        };
    };
    if !is_level(level) {
        return Outcome {
            result,
            answer: Answer::None,
        };
    }
    if reply.get(3) == Some(&1)
        && reply.get(4) == Some(&0)
        && reply.get(5) == Some(&1)
    {
        reading.percent = Some(level);
        reading.charging = reply.get(2).is_some_and(|&value| value != 0);
        return Outcome {
            result,
            answer: Answer::Level,
        };
    }
    if reply.get(0) == Some(&0)
        && reply.get(3) == Some(&0)
        && reply.get(4) == Some(&0)
        && reply.get(5) == Some(&0)
    {
        return Outcome {
            result,
            answer: Answer::Asleep,
        };
    }
    Outcome {
        result,
        answer: Answer::None,
    }
}

// FB is sent only after FD confirms that a keyboard is linked.
fn read_battery(dev: &HidDev, linked: &mut bool, reading: &mut Reading) -> Outcome {
    *linked = false;
    let mut payload = [0u8; LEN - 1];
    let mut reply = Vec::new();
    payload[0] = CMD_LINK;
    if exchange(dev, &payload, &mut reply) != ResultKind::Answered
        || reply.get(0) != Some(&0xAA)
        || reply.get(1) != Some(&0x55)
    {
        return Outcome::default();
    }
    *linked = true;
    payload.fill(0);
    payload[0] = CMD_BATTERY;
    let result = exchange(dev, &payload, &mut reply);
    if result == ResultKind::Failed {
        return Outcome::default();
    }
    if result == ResultKind::Silent {
        return Outcome {
            result,
            answer: Answer::Asleep,
        };
    }

    let (Some(&first), Some(&level), Some(&third), Some(&fourth)) =
        (reply.get(0), reply.get(1), reply.get(2), reply.get(3))
    else {
        return Outcome {
            result,
            answer: Answer::None,
        };
    };
    if first > 1 || third > 1 || fourth > 1 || !is_level(level) {
        return Outcome {
            result,
            answer: Answer::None,
        };
    }
    reading.percent = Some(level);
    Outcome {
        result,
        answer: if first == 1 && third == 0 {
            Answer::Level
        } else {
            Answer::Asleep
        },
    }
}

fn display_name(coll: &HidColl) -> String {
    let name = hid::hid_product(coll);
    if name.to_lowercase().contains("keyboard") {
        name
    } else {
        "Akko wireless keyboard".to_owned()
    }
}

pub fn poll_akko_keyboard(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, PID, is_channel)
        .into_iter()
        .cloned()
        .collect();

    for coll in colls {
        let Some(dev) = HidDev::open_feature_only(&coll) else {
            continue;
        };
        let mut reading = Reading::default();
        let skip_status = *AKKO_READS.lock().unwrap_or_else(|p| p.into_inner());
        let mut outcome = if skip_status {
            Outcome::default()
        } else {
            read_status(&dev, &mut reading)
        };

        if outcome.result != ResultKind::Answered {
            let mut linked = false;
            outcome = read_battery(&dev, &mut linked, &mut reading);
            if !linked {
                *AKKO_READS.lock().unwrap_or_else(|p| p.into_inner()) = false;
                break;
            }
            *AKKO_READS.lock().unwrap_or_else(|p| p.into_inner()) = true;
        }
        if outcome.answer == Answer::None {
            break;
        }

        let mut status = DeviceStatus::new(
            "akko:25a7:2420",
            &display_name(&coll),
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        status.charging = reading.charging;
        status.asleep = outcome.answer != Answer::Level;
        status.grace_sec = 1800;
        status.percent = reading.percent;
        ctx.add(status, VID, PID);
        break;
    }
}
