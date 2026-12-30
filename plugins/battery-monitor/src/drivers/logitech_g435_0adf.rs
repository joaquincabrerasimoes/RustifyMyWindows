// Logitech G435 LIGHTSPEED on the newer 046D:0ADF dongle.
// Protocol: github.com/portyporty/g435-battery-percentage (MIT), also used by
// github.com/deddroid/logitech-g435-battery.
//
// The vendor collection uses CRC-16 framed, unnumbered 64-byte reports.
// SET_MODE 01 only routes commands to the headset; it is not a persistent user setting.
// The fixed waits follow the captured session.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, tick_ms};

const VID: u16 = 0x046D;
const PID: u16 = 0x0ADF;
const CAT_OTA: u8 = 0x06;
const CAT_WIRELESS: u8 = 0x0E;
const GET_MODE: u8 = 0xE0;
const SET_MODE: u8 = 0xE1;

const SESSION_INIT: &[u8] = &[
    0x50, 0x41, 0x06, 0x01, 0x0D, 0x00, 0x25, 0x34, 0x12, 0x5A,
    0x5A, 0x01, 0x00, 0x00, 0x00, 0xF0, 0x00, 0x00, 0x00,
];

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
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

fn frame(cmd: u8, body: &[u8]) -> [u8; 64] {
    let mut result = [0u8; 64];
    result[0] = cmd;
    result[1] = body.len() as u8;
    let copied = body.len().min(60);
    result[4..4 + copied].copy_from_slice(&body[..copied]);
    let crc = crc16(&result);
    result[2] = crc as u8;
    result[3] = (crc >> 8) as u8;
    result
}

fn pa(category: u8, seq: u8, len: u8, payload: &[u8]) -> Vec<u8> {
    let mut command = vec![0x50, 0x41, category, seq, len];
    command.extend_from_slice(payload);
    command
}

fn parse_millivolts(data: &[u8]) -> Option<u16> {
    for bytes in data.windows(8) {
        if bytes[0] == 0x00
            && bytes[1] == 0x07
            && bytes[2] == 0x00
            && bytes[3] == 0x06
            && bytes[5] == 0x00
        {
            let mv = u16::from_le_bytes([bytes[6], bytes[7]]);
            if (2500..=4500).contains(&mv) {
                return Some(mv);
            }
        }
    }
    None
}

pub fn percent(mv: i32) -> u8 {
    const VOLTAGES: [i32; 16] = [
        4200, 4150, 4100, 4050, 4000, 3950, 3900, 3850,
        3800, 3750, 3700, 3650, 3600, 3550, 3500, 3400,
    ];
    const PERCENTS: [i32; 16] = [
        100, 95, 90, 85, 80, 75, 70, 62,
        55, 45, 35, 25, 15, 10, 5, 0,
    ];

    if mv >= VOLTAGES[0] {
        return 100;
    }
    for i in 1..VOLTAGES.len() {
        if mv >= VOLTAGES[i] {
            let span = VOLTAGES[i - 1] - VOLTAGES[i];
            let value = PERCENTS[i]
                + ((PERCENTS[i - 1] - PERCENTS[i]) * (mv - VOLTAGES[i])
                    + span / 2)
                    / span;
            return clamp100(value);
        }
    }
    0
}

// Sends report ID 0 followed by a 64-byte frame. A missing reply does not fail
// the transaction; only a failed write does.
fn transact(
    dev: &HidDev,
    cmd: u8,
    body: &[u8],
    wait_ms: u32,
    mut mv: Option<&mut Option<u16>>,
) -> bool {
    let mut output = Vec::with_capacity(65);
    output.push(0);
    output.extend_from_slice(&frame(cmd, body));

    dev.flush();
    if !dev.write(&output, 500) {
        return false;
    }

    let deadline = tick_ms().saturating_add(u64::from(wait_ms));
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return true;
        }
        if let Some(reply) = dev.read(remaining.min(u64::from(u32::MAX)) as u32) {
            if let Some(target) = mv.as_deref_mut() {
                if let Some(value) = parse_millivolts(&reply) {
                    *target = Some(value);
                    return true;
                }
            }
        }
    }
}

// Once opened, the captured session always sends its close command.
struct SessionGuard<'a> {
    dev: &'a HidDev,
}

impl Drop for SessionGuard<'_> {
    fn drop(&mut self) {
        transact(self.dev, 0x85, &[0x02], 50, None);
    }
}

fn read_millivolts(dev: &HidDev) -> Option<u16> {
    if !transact(dev, 0x84, &[0x01], 50, None) {
        return None;
    }
    let _guard = SessionGuard { dev };

    transact(dev, 0x85, &[0x01], 50, None);
    transact(dev, 0x80, SESSION_INIT, 450, None);

    let mut seq = 2u8;
    let mut next_pa = |category, len, payload: &[u8]| {
        let command = pa(category, seq, len, payload);
        seq = seq % 127 + 1;
        command
    };

    transact(
        dev, 0x80, &next_pa(CAT_WIRELESS, 1, &[GET_MODE]), 120, None,
    );
    transact(
        dev, 0x80, &next_pa(CAT_WIRELESS, 2, &[SET_MODE, 0x01]), 120, None,
    );
    transact(
        dev, 0x80, &next_pa(CAT_WIRELESS, 1, &[GET_MODE]), 120, None,
    );

    let mut mv = None;
    transact(
        dev, 0x80, &next_pa(CAT_OTA, 1, &[0x00, 0x31]), 250, Some(&mut mv),
    );
    mv
}

pub fn poll_logitech_g435(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let collection = ctx
        .find(VID, PID, |coll| {
            coll.page == 0xFF00
                && coll.usage == 0x0001
                && coll.in_len == 65
                && coll.out_len == 65
        })
        .into_iter()
        .next()
        .cloned();
    let Some(collection) = collection else {
        return;
    };
    let Some(dev) = HidDev::open(&collection) else {
        return;
    };

    let key = format!("g435:{}", hex4(PID));
    let mut status = DeviceStatus::new(
        &key,
        "Logitech G435",
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );

    if let Some(mv) = read_millivolts(&dev) {
        status.millivolts = mv;
        status.percent = Some(percent(i32::from(mv)));
    } else {
        // Dongle present but no reply: the headset is off or out of range.
        status.connected = false;
    }
    ctx.add(status, VID, PID);
}
