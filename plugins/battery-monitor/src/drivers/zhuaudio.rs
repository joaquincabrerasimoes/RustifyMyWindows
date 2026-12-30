// ZhuAudio ZG4 / DaiLing G3 headsets on receiver 3654:5055 (issue #5026).
// Protocol from an owner's USB capture of the maker's app (qian-sts, issue 516
// of github.com/ferloom/Wireless-Device-Battery-Monitor).
// The two vendor collections are both tried because the report-bearing one is
// not settled. A headset is listed only after a level frame arrives.

use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x3654;
const PID: u16 = 0x5055;
const ASK_INTERVAL_MS: u64 = 5 * 60 * 1000;
const SILENT_INTERVAL_MS: u64 = 10 * 60 * 1000;
const FIRST_TRIES: u32 = 5;

fn crc16_arc(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

fn hello(step: u8) -> Vec<u8> {
    let crc = crc16_arc(&[0x01, step]);
    let mut frame = vec![
        0xCD,
        0x07,
        0xAA,
        0x5A,
        0xCC,
        crc as u8,
        (crc >> 8) as u8,
        0x01,
        step,
    ];
    frame.resize(64, 0);
    frame
}

fn subscribe(side: u8) -> Vec<u8> {
    let mut frame = vec![
        0xCD, 0xEE, 0x80, 0x00, 0x13, 0x00, 0xFF, side, 0x0F, 0xFE, 0x05, 0x07,
        0x04, 0x06, 0x24, 0x1B, 0x22, 0x2C, 0x1C, 0x2D, 0x26, 0x27, 0x1F,
        0x2E, 0xAA,
    ];
    frame.resize(64, 0);
    frame
}

fn parse_level(reply: &[u8]) -> Option<u8> {
    if reply.len() < 14
        || reply.get(0) != Some(&0xCE)
        || reply.get(1) != Some(&0xEE)
        || reply.get(2) != Some(&0x80)
        || reply.get(3) != Some(&0x00)
        || reply.get(4) != Some(&0x08)
        || reply.get(5) != Some(&0x00)
        || reply.get(6) != Some(&0xFF)
        || !matches!(reply.get(7), Some(&0x07) | Some(&0x08))
        || reply.get(8) != Some(&0x04)
        || reply.get(9) != Some(&0x07)
        || reply.get(13) != Some(&0xAA)
    {
        return None;
    }
    match reply.get(10).copied() {
        Some(percent @ 1..=100) => Some(percent),
        _ => None,
    }
}

fn read_level(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open(coll)?;
    dev.flush();

    for step in 2..=7 {
        if let Some(reply) = dev.set_output_and_read(&hello(step), 60) {
            if let Some(percent) = parse_level(&reply) {
                return Some(percent);
            }
        }
    }
    for side in [0x07, 0x08] {
        if let Some(reply) = dev.set_output_and_read(&subscribe(side), 60) {
            if let Some(percent) = parse_level(&reply) {
                return Some(percent);
            }
        }
    }

    let end = tick_ms().saturating_add(1200);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u32::MAX as u64) as u32)?;
        if let Some(percent) = parse_level(&reply) {
            return Some(percent);
        }
    }
}

#[derive(Default)]
struct State {
    next_ask: u64,
    misses: u32,
    last: Option<DeviceStatus>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

pub fn poll_zhu_audio(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls = ctx
        .find(VID, PID, |c| {
            c.iface == 4
                && c.in_len == 64
                && c.out_len == 64
                && ((c.page == 0xFF05 && c.usage == 0x0001)
                    || (c.page == 0xFF02 && c.usage == 0x0002))
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    let mut state = STATE
        .get_or_init(|| Mutex::new(State::default()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    if colls.is_empty() {
        *state = State::default();
        return;
    }

    let now = tick_ms();
    if now < state.next_ask {
        if let Some(last) = &state.last {
            ctx.add(last.clone(), VID, PID);
        }
        return;
    }

    let percent = colls.iter().find_map(read_level);
    let Some(percent) = percent else {
        // Silent can mean off, asleep, or a receiver that wants something else.
        state.misses = state.misses.saturating_add(1);
        if state.misses >= FIRST_TRIES {
            state.next_ask = now.saturating_add(SILENT_INTERVAL_MS);
        }
        if let Some(last) = &state.last {
            let mut status = last.clone();
            status.percent = None;
            status.asleep = true;
            ctx.add(status, VID, PID);
        }
        return;
    };

    let mut name = hid::hid_product(&colls[0]);
    if name.is_empty() {
        name = "ZhuAudio headset".to_string();
    }
    let mut status = DeviceStatus::new(
        "zhuaudio:3654:5055",
        &name,
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );
    status.grace_sec = 1800;
    status.percent = Some(percent);
    state.misses = 0;
    state.next_ask = now.saturating_add(ASK_INTERVAL_MS);
    state.last = Some(status.clone());
    ctx.add(status, VID, PID);
}
