// Turtle Beach Stealth 700 and 600 Gen 3 protocol ported from HaloBattery
// (github.com/HeyOkay/HaloBattery, providers/turtlebeach.py, MIT).
// The Stealth 700 Gen 3 path comes from @PaulRichez's reverse engineering
// (github.com/PaulRichez/halobattery-stealth700, docs/protocol.md, MIT).
// lykosapps/Neap FINDINGS.md (GPL-3.0) supplied catalogue findings only;
// no code from it is used. Only the original battery requests are sent.

use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{hid_product, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::sleep_ms;

const VID: u16 = 0x10F5;
static MESSAGE_ID: Mutex<u8> = Mutex::new(0);

#[derive(Clone, Copy)]
struct Model {
    pid: u16,
    cable: bool,
    gen600: bool,
}

// Transmitters first: whichever collection answers identifies the headset.
const MODELS: [Model; 12] = [
    Model { pid: 0x2251, cable: false, gen600: false },
    Model { pid: 0x2262, cable: false, gen600: false },
    Model { pid: 0x2267, cable: false, gen600: false },
    Model { pid: 0x226B, cable: false, gen600: false },
    Model { pid: 0x2253, cable: true, gen600: false },
    Model { pid: 0x2232, cable: false, gen600: true },
    Model { pid: 0x223C, cable: false, gen600: true },
    Model { pid: 0x2235, cable: true, gen600: true },
    Model { pid: 0x2238, cable: false, gen600: true },
    Model { pid: 0x2242, cable: false, gen600: true },
    Model { pid: 0x224C, cable: false, gen600: true },
    Model { pid: 0x224E, cable: false, gen600: true },
];

fn send(dev: &HidDev, race: &[u8]) -> bool {
    let mut frame = [0u8; 62];
    frame[0] = 0x06;
    frame[1] = race.len() as u8;
    let Some(payload) = frame.get_mut(3..3 + race.len()) else {
        return false;
    };
    payload.copy_from_slice(race);
    dev.write(&frame, 500)
}

fn drain(dev: &HidDev, count: usize) {
    for _ in 0..count {
        let _ = dev.get_input(0x07);
    }
}

// Return the newest valid "240" value in a GSI payload stream.
fn find_level(payload: &[u8]) -> Option<u8> {
    if !payload.windows(5).any(|part| part == b"\"GSI\"") {
        return None;
    }
    let key = b"\"240\":\"";
    let mut level = None;
    for (position, part) in payload.windows(key.len()).enumerate() {
        if part != key {
            continue;
        }
        let mut cursor = position + key.len();
        let mut value = 0u32;
        let mut digits = 0;
        while let Some(&ch) = payload.get(cursor) {
            if !ch.is_ascii_digit() || digits == 4 {
                break;
            }
            value = value * 10 + u32::from(ch - b'0');
            digits += 1;
            cursor += 1;
        }
        if digits > 0 && payload.get(cursor) == Some(&b'"') && value <= 100 {
            level = Some(value as u8);
        }
    }
    level
}

fn find_charging(payload: &[u8]) -> Option<bool> {
    let key = b"\"250\":\"";
    let position = payload.windows(key.len()).rposition(|part| part == key)?;
    match payload.get(position + key.len()) {
        Some(b'1') => Some(true),
        Some(b'0') => Some(false),
        _ => None,
    }
}

fn append_payload(payload: &mut Vec<u8>, report: &[u8]) -> bool {
    if report.len() < 3 || report.get(0) != Some(&0x07) {
        return false;
    }
    let Some(&length) = report.get(1) else {
        return false;
    };
    let count = usize::from(length).min(report.len() - 3);
    let Some(fragment) = report.get(3..3 + count) else {
        return false;
    };
    payload.extend_from_slice(fragment);
    true
}

fn read_level(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open(coll)?;
    drain(&dev, 5);
    if !send(&dev, &[0x05, 0x5A, 0x02, 0x00, 0x42, 0x99]) {
        return None;
    }
    sleep_ms(300); // The chip needs a moment after the client is enabled.
    drain(&dev, 5);
    if !send(
        &dev,
        &[0x05, 0x5A, 0x0A, 0x00, 0x02, 0x99, 0x40, 0x01, 0x00, 0x01, 0xB3, b'G', b'S', b'I'],
    ) {
        return None;
    }

    let mut payload = Vec::new();
    for _ in 0..30 {
        sleep_ms(30);
        if let Some(report) = dev.get_input(0x07) {
            if !append_payload(&mut payload, &report) {
                continue;
            }
            if let Some(level) = find_level(&payload) {
                return Some(level);
            }
        }
    }
    None
}

fn read_level_600(coll: &HidColl, charging: &mut bool) -> Option<u8> {
    let dev = HidDev::open(coll)?;
    let mut payload = Vec::new();

    // Swarm II can consume fragments; repeat the same request up to three times.
    for _ in 0..3 {
        let id = {
            let mut guard = MESSAGE_ID.lock().unwrap_or_else(|p| p.into_inner());
            *guard = guard.wrapping_add(1);
            *guard
        };
        drain(&dev, 3);
        payload.clear();
        if !send(
            &dev,
            &[
                0x05, 0x5A, 0x12, 0x00, 0x02, 0x99, 0x48, 0x01, 0x42, id,
                b'B', b'a', b't', b'H', b'u', b'b', 0x00, id, 0xB3, b'G', b'S', b'I',
            ],
        ) {
            return None;
        }

        let mut level = None;
        for _ in 0..20 {
            sleep_ms(30);
            if let Some(report) = dev.get_input(0x07) {
                if !append_payload(&mut payload, &report) {
                    continue;
                }
                level = find_level(&payload);
                if let (Some(value), Some(plugged)) = (level, find_charging(&payload)) {
                    *charging = plugged;
                    return Some(value);
                }
            }
        }
        if level.is_some() {
            return level;
        }
    }
    None
}

fn model_name(coll: &HidColl) -> String {
    let product = hid_product(coll);
    if product.is_empty() {
        return "Turtle Beach Stealth 700 Gen 3".to_owned();
    }
    if product.to_lowercase().starts_with("turtle beach") {
        product
    } else {
        format!("Turtle Beach {product}")
    }
}

fn poll_generation(ctx: &mut PollContext, gen600: bool) {
    let mut found: Option<(HidColl, Model)> = None;
    let mut level = None;
    let mut charging = false;

    for model in MODELS {
        if model.gen600 != gen600 || ctx.is_claimed(VID, model.pid) {
            continue;
        }
        let coll = ctx
            .find(VID, model.pid, |c| {
                c.page == 0xFF13 && c.usage == 0x0001 && c.in_len > 0 && c.out_len > 0
            })
            .into_iter()
            .next()
            .cloned();
        let Some(coll) = coll else {
            continue;
        };
        if found.is_none() {
            found = Some((coll.clone(), model));
        }
        level = if gen600 {
            read_level_600(&coll, &mut charging)
        } else {
            read_level(&coll)
        };
        if level.is_some() {
            found = Some((coll, model));
            break;
        }
    }

    let Some((coll, model)) = found else {
        return;
    };
    let mut status = DeviceStatus::new(
        if gen600 { "turtlebeach:stealth600" } else { "turtlebeach:stealth700" },
        &model_name(&coll),
        if model.cable { "USB cable" } else { "2.4 GHz transmitter" },
        DeviceKind::Headset,
    );
    status.grace_sec = 300;
    if let Some(value) = level {
        status.percent = Some(value);
        status.charging = charging;
    } else {
        status.asleep = true; // Headset off or Swarm II holding the channel.
    }
    ctx.add(status, VID, model.pid);
    for other in MODELS {
        if other.gen600 == gen600 {
            ctx.claim(VID, other.pid);
        }
    }
}

pub fn poll_turtle_beach(ctx: &mut PollContext) {
    poll_generation(ctx, false);
    poll_generation(ctx, true);
}
