// SCUF Nemesis Pro / Nemesis Pro 8K controllers (Corsair vendor ID 1B1C).
// Blitzwave framing follows the SCUF Nemesis Pro Companion App
// (gambit-hid-pool.js), confirmed on 1B1C:3A42.
// Runs before the generic Corsair probe, which otherwise tries this collection.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x1B1C;
const DONGLE_UNLINKED: u16 = 0x3A42;
const DONGLE_LINKED: u16 = 0x3A41;
const ROGUE_CABLE: u16 = 0x3A3F;
const GAMBIT_CABLE: u16 = 0x3A40;

const HOST_CABLE: u8 = 2;
const HOST_DONGLE: u8 = 3;
const CONTROLLER: u8 = 4;
const PIPE_COMMAND: u8 = 1;
const PIPE_REPLY: u8 = 2;

const REQUEST_SESSION: u16 = 0;
const RELEASE_SESSION: u16 = 1;
const BATTERY: u16 = 29;
const STATUS_OK: u8 = 0;
const STATUS_NOT_CONNECTED: u8 = 5;

#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    #[link_name = "SystemFunction036"]
    fn rtl_gen_random(buffer: *mut u8, length: u32) -> u8;
}

fn random_token() -> [u8; 4] {
    let mut token = [0u8; 4];
    let generated = unsafe { rtl_gen_random(token.as_mut_ptr(), token.len() as u32) };
    if generated == 0 {
        token = (tick_ms() as u32).to_le_bytes();
    }
    token
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn cobs_encode(input: &[u8]) -> Vec<u8> {
    let mut output = vec![0];
    let mut code = 0usize;
    let mut distance = 1u8;
    for &byte in input {
        if byte == 0 {
            output[code] = distance;
            code = output.len();
            output.push(0);
            distance = 1;
            continue;
        }
        output.push(byte);
        distance = distance.wrapping_add(1);
        if distance == 0xFF {
            output[code] = distance;
            code = output.len();
            output.push(0);
            distance = 1;
        }
    }
    output[code] = distance;
    output
}

fn cobs_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    let mut index = 0usize;
    while index < input.len() {
        let code = *input.get(index)?;
        index += 1;
        if code == 0 {
            break;
        }
        for _ in 1..code {
            output.push(*input.get(index)?);
            index += 1;
        }
        if code < 0xFF && index < input.len() {
            output.push(0);
        }
    }
    Some(output)
}

fn build_frame(source: u8, dest: u8, pipe: u8, session: u8, cmd: u16, payload: &[u8]) -> Vec<u8> {
    let h0 = ((source & 7) << 2) | ((dest & 7) << 5);
    let h1 = (pipe & 15) | ((session & 15) << 4);
    let mut crc_input = vec![h0, h1];
    crc_input.extend_from_slice(&cmd.to_le_bytes());
    crc_input.extend_from_slice(payload);
    let crc = crc16(&crc_input);
    let mut body = crc_input[2..].to_vec();
    body.extend_from_slice(&crc.to_le_bytes());
    let mut frame = vec![h0, h1];
    frame.extend_from_slice(&cobs_encode(&body));
    frame.push(0);
    frame
}

fn looks_like_header(data: &[u8]) -> bool {
    let (Some(&h0), Some(&h1)) = (data.first(), data.get(1)) else {
        return false;
    };
    let source = (h0 >> 2) & 7;
    let dest = (h0 >> 5) & 7;
    let pipe = h1 & 15;
    h0 & 3 == 0
        && (1..=5).contains(&source)
        && (1..=5).contains(&dest)
        && (1..=3).contains(&pipe)
}

struct Reply {
    source: u8,
    pipe: u8,
    cmd: u16,
    status: u8,
    data: Vec<u8>,
}

fn parse_frame(report: &[u8]) -> Option<Reply> {
    let data = if matches!(report.first(), Some(0x01 | 0x03))
        && report.len() >= 3
        && looks_like_header(&report[1..])
    {
        &report[1..]
    } else {
        report
    };
    if !looks_like_header(data) {
        return None;
    }
    let end = data.iter().enumerate().skip(2).find(|(_, byte)| **byte == 0)?.0;
    let decoded = cobs_decode(data.get(2..end)?)?;
    if decoded.len() < 4 {
        return None;
    }
    let length = decoded.len() - 2;
    let got = u16::from_le_bytes([*decoded.get(length)?, *decoded.get(length + 1)?]);
    let mut check = vec![*data.first()?, *data.get(1)?];
    check.extend_from_slice(decoded.get(..length)?);
    if crc16(&check) != got {
        return None;
    }
    let payload_start = if length >= 3 { 3 } else { length };
    Some(Reply {
        source: (data.first()? >> 2) & 7,
        pipe: data.get(1)? & 15,
        cmd: u16::from_le_bytes([*decoded.first()?, *decoded.get(1)?]),
        status: if length >= 3 { *decoded.get(2)? } else { 0xFF },
        data: decoded.get(payload_start..length)?.to_vec(),
    })
}

fn command(
    dev: &HidDev,
    host: u8,
    session: u8,
    cmd: u16,
    payload: &[u8],
    timeout_ms: u32,
) -> Option<Reply> {
    let frame = build_frame(host, CONTROLLER, PIPE_COMMAND, session, cmd, payload);
    let mut report = vec![0x02];
    report.extend_from_slice(&frame);
    dev.flush();
    if !dev.write(&report, 500) {
        return None;
    }
    let deadline = tick_ms().saturating_add(u64::from(timeout_ms));
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }
        let input = dev.read(remaining.min(u64::from(u32::MAX)) as u32)?;
        let Some(reply) = parse_frame(&input) else {
            continue;
        };
        // Skip notifications and replies intended for another app's session.
        if reply.pipe == PIPE_REPLY && reply.cmd == cmd && reply.source == CONTROLLER {
            return Some(reply);
        }
    }
}

enum Read {
    NoAnswer,
    NotConnected,
    Ok(u8, u8),
}

fn read_battery(dev: &HidDev, host: u8, timeout_ms: u32) -> Read {
    let token = random_token();
    let Some(session_reply) = command(dev, host, 0, REQUEST_SESSION, &token, timeout_ms) else {
        return Read::NoAnswer;
    };
    if session_reply.status == STATUS_NOT_CONNECTED {
        return Read::NotConnected;
    }
    if session_reply.status != STATUS_OK
        || session_reply.data.len() < 5
        || session_reply.data.get(1..5) != Some(token.as_slice())
    {
        return Read::NoAnswer;
    }
    let Some(&session) = session_reply.data.first() else {
        return Read::NoAnswer;
    };
    let result = match command(dev, host, session, BATTERY, &[], timeout_ms) {
        Some(reply) if reply.status == STATUS_OK => {
            match (reply.data.first(), reply.data.get(1)) {
                (Some(&level), Some(&charge)) if level <= 100 => Read::Ok(level, charge),
                _ => Read::NoAnswer,
            }
        }
        _ => Read::NoAnswer,
    };

    // Return the session so the SCUF app and later polls are not short of sessions.
    for _ in 0..2 {
        if let Some(reply) = command(
            dev,
            host,
            session,
            RELEASE_SESSION,
            &[session],
            timeout_ms,
        ) {
            if reply.status != 4 && reply.status != 6 {
                break;
            }
        }
    }
    result
}

pub fn poll_scuf(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        let dongle = pid == DONGLE_LINKED || pid == DONGLE_UNLINKED;
        let cable = pid == ROGUE_CABLE || pid == GAMBIT_CABLE;
        if !dongle && !cable {
            continue;
        }
        // An unlinked dongle has no controller battery to report.
        if pid == DONGLE_UNLINKED {
            ctx.claim(vid, pid);
            continue;
        }
        let colls = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF42
                    && coll.usage == 0x0001
                    && coll.out_len >= 64
                    && coll.in_len >= 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let result = read_battery(
                &dev,
                if dongle { HOST_DONGLE } else { HOST_CABLE },
                if dongle { 3000 } else { 1000 },
            );
            let key = format!(
                "scuf:{}",
                hex4(if pid == GAMBIT_CABLE {
                    GAMBIT_CABLE
                } else {
                    ROGUE_CABLE
                })
            );
            if matches!(result, Read::NotConnected)
                || (matches!(result, Read::NoAnswer) && !ctx.seen_before(&key))
            {
                ctx.claim(vid, pid);
                break;
            }
            let mut status = DeviceStatus::new(
                &key,
                "SCUF Nemesis Pro",
                if dongle {
                    "2.4 GHz receiver"
                } else {
                    "USB cable"
                },
                DeviceKind::Gamepad,
            );
            status.grace_sec = 1800;
            match result {
                Read::Ok(level, charge) => {
                    status.percent = Some(level);
                    status.charging = charge == 1 || charge == 2;
                    status.full = charge == 2;
                }
                Read::NoAnswer => status.asleep = true,
                Read::NotConnected => unreachable!(),
            }
            ctx.add(status, vid, pid);
            break;
        }
    }
}
