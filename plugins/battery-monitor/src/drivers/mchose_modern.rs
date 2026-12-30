// MCHOSE modern mouse and keyboard protocol. Frame details come from MCHOSE's
// M HUB web driver (cdn.mchose.com.cn) and MchoseBatteryTray's PROTOCOL.md
// (github.com/HifumiDaisuki01/MchoseBatteryTray).
// The G3 V2 uses a different protocol on FF01:0010.
// Keyboard queries are spaced three minutes apart to avoid waking an idle keyboard.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{hid_product, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const VID: u16 = 0x3837;
const REPORT: u8 = 0x4D;
const CMD_DEVICE_INFO: u16 = 0x0900;
const DATA_OFFSET: usize = 8;

#[derive(Clone, Copy)]
struct Target {
    pid: u16,
    via: &'static str,
    keyboard: bool,
}

const TARGETS: [Target; 9] = [
    Target { pid: 0x1014, via: "2.4 GHz receiver", keyboard: false },
    Target { pid: 0x1018, via: "2.4 GHz receiver", keyboard: false },
    Target { pid: 0x1016, via: "2.4 GHz receiver", keyboard: false },
    Target { pid: 0x102C, via: "2.4 GHz receiver", keyboard: false },
    Target { pid: 0x102D, via: "2.4 GHz receiver", keyboard: false },
    Target { pid: 0x101D, via: "2.4 GHz receiver", keyboard: false }, // V7 Pro; hardware untested
    Target { pid: 0x4028, via: "USB cable", keyboard: false },
    Target { pid: 0x4031, via: "USB cable", keyboard: false }, // A7 V3 Pro
    Target { pid: 0x1015, via: "2.4 GHz receiver", keyboard: true },
];

#[derive(Clone)]
struct KeyboardPoll {
    next_ask: u64,
    status: DeviceStatus,
}

static KEYBOARDS: OnceLock<Mutex<HashMap<Vec<u16>, KeyboardPoll>>> = OnceLock::new();

fn keyboards() -> &'static Mutex<HashMap<Vec<u16>, KeyboardPoll>> {
    KEYBOARDS.get_or_init(|| Mutex::new(HashMap::new()))
}

enum Info {
    Invalid,
    Off,
    Level(u8, bool),
}

fn parse_info(r: &[u8], keyboard: bool) -> Info {
    let (Some(&report), Some(&len_byte), Some(&cmd_lo), Some(&cmd_hi)) =
        (r.get(0), r.get(3), r.get(4), r.get(5))
    else {
        return Info::Invalid;
    };
    if r.len() < DATA_OFFSET + 2
        || report != REPORT
        || u16::from_le_bytes([cmd_lo, cmd_hi]) != CMD_DEVICE_INFO
    {
        return Info::Invalid;
    }

    let len = usize::from(len_byte);
    let Some(&checksum) = r.get(DATA_OFFSET + len) else {
        return Info::Invalid;
    };
    let Some(data) = r.get(DATA_OFFSET..DATA_OFFSET + len) else {
        return Info::Invalid;
    };

    // A short receiver answer means the mouse is asleep. For keyboards, only
    // the single-byte FF answer has that meaning.
    if len < 14 {
        return if keyboard {
            if data == [0xFF] { Info::Off } else { Info::Invalid }
        } else {
            Info::Off
        };
    }

    let Some(checksummed) = r.get(2..DATA_OFFSET + len) else {
        return Info::Invalid;
    };
    if checksum != checksummed.iter().fold(0u8, |xor, byte| xor ^ byte) {
        return Info::Invalid;
    }

    if data.get(0..2) != Some(&VID.to_le_bytes()[..]) {
        return Info::Invalid;
    }
    if keyboard
        && (len < 20
            || !matches!(data.get(2), Some(&0x23) | Some(&0x25))
            || data.get(3) != Some(&0x20))
    {
        return Info::Invalid; // K87 V3 (2023) and G98 V3 (2025).
    }
    if data.get(10) == Some(&0) {
        return Info::Off;
    }

    match (data.get(12), data.get(11)) {
        (Some(&percent @ 0..=100), Some(&charge_state)) => {
            Info::Level(percent, charge_state == 1)
        }
        _ => Info::Invalid,
    }
}

fn query_info(dev: &HidDev, coll: &HidColl, keyboard: bool) -> Info {
    // One deadline covers writes, retry delays and unrelated input reports.
    let deadline = tick_ms().saturating_add(1000);
    for attempt in 0..3 {
        let mut left = deadline.saturating_sub(tick_ms());
        if attempt != 0 {
            if left <= 150 {
                break;
            }
            sleep_ms(150);
            left = deadline.saturating_sub(tick_ms());
        }
        if left == 0 {
            break;
        }

        let mut req = vec![0u8; usize::from(coll.out_len)];
        let Some(header) = req.get_mut(..=DATA_OFFSET) else {
            break;
        };
        header[0] = REPORT;
        header[1] = 0x01;
        header[2] = 0x01;
        header[4] = CMD_DEVICE_INFO as u8;
        header[5] = (CMD_DEVICE_INFO >> 8) as u8;
        header[DATA_OFFSET] = header[2..DATA_OFFSET]
            .iter()
            .fold(0u8, |xor, byte| xor ^ byte);

        if !dev.write(&req, left.min(250) as u32) {
            continue;
        }
        let end = deadline.min(tick_ms().saturating_add(250));
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(reply) = dev.read(left as u32) else {
                break;
            };
            match parse_info(&reply, keyboard) {
                Info::Invalid => {}
                result => return result,
            }
        }
    }
    Info::Invalid
}

pub fn poll_mchose_modern(ctx: &mut PollContext) {
    let present: HashSet<Vec<u16>> = ctx.colls.iter()
        .filter(|coll| coll.vid == VID && coll.pid == 0x1015)
        .map(|coll| coll.path.clone())
        .collect();
    keyboards()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|path, _| present.contains(path));

    for target in TARGETS {
        if ctx.is_claimed(VID, target.pid) {
            continue;
        }
        let collections = ctx.find(VID, target.pid, |coll| {
            if target.keyboard {
                coll.page == 0xFF80
                    && coll.usage == 1
                    && coll.out_len == 64
                    && coll.in_len == 64
            } else {
                (coll.page == 0xFF01 || coll.page == 0xFF0B)
                    && coll.out_len >= 64
                    && coll.in_len >= 21
            }
        }).into_iter().cloned().collect::<Vec<HidColl>>();

        for coll in collections {
            if target.keyboard {
                let cached = keyboards()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(&coll.path)
                    .filter(|poll| tick_ms() < poll.next_ask)
                    .map(|poll| poll.status.clone());
                if let Some(status) = cached {
                    ctx.add(status, VID, target.pid);
                    break;
                }
            }

            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();
            let info = query_info(&dev, &coll, target.keyboard);
            if matches!(info, Info::Invalid) && !target.keyboard {
                continue;
            }

            let key = format!("mchose:{}:{}", hex4(VID), hex4(target.pid));
            let mut name = hid_product(&coll);
            if name.is_empty() {
                name = if target.keyboard {
                    "MCHOSE keyboard".to_string()
                } else {
                    "MCHOSE mouse".to_string()
                };
            }
            if target.keyboard && name.len() > 5 && name.ends_with(" 2.4G") {
                name.truncate(name.len() - 5);
            }
            let kind = if target.keyboard {
                DeviceKind::Keyboard
            } else {
                DeviceKind::Mouse
            };
            let mut status = DeviceStatus::new(&key, &name, target.via, kind);
            status.grace_sec = 1800;
            match info {
                Info::Level(percent, charging) => {
                    status.percent = Some(percent);
                    status.charging = charging;
                }
                Info::Off | Info::Invalid => status.asleep = true,
            }

            if target.keyboard {
                keyboards()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(
                        coll.path.clone(),
                        KeyboardPoll {
                            next_ask: tick_ms().saturating_add(3 * 60 * 1000),
                            status: status.clone(),
                        },
                    );
            }
            ctx.add(status, VID, target.pid);
            break;
        }
    }
}
