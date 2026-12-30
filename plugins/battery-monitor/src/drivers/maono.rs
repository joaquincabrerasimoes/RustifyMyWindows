// MAONO PD200W battery reporting over its 2.4 GHz receiver.
// Hardware-tested by the device owner: 352F:040E, interface 3, usage
// 000C:0001, 64-byte input/output reports, and no feature reports.
// The receiver must remain claimed when the microphone stops answering.
//
// PD200W transport reference, documented for a different PID:
// https://github.com/iamsh4/maomao/blob/main/protocol-pd200w.md
// Battery register reference from the related PD100W:
// https://github.com/shahriyardx/maono/blob/main/src/mic.rs
//
// Only GET (0x04) is sent. Charging status is not implemented.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x352F;
const PID: u16 = 0x040E;
const REPORT_ID: u8 = 0xC4;
const GET: u8 = 0x04;
const BATTERY_REGISTER: u16 = 0x0042;
const INTERFACE: i32 = 3;
const REPORT_LENGTH: usize = 64;
const TIMEOUT_MS: u64 = 1000;

fn read_le16(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes([
        *data.get(offset)?,
        *data.get(offset.checked_add(1)?)?,
    ]))
}

fn checksum(data: &[u8]) -> u16 {
    let sum: u32 = data.iter().map(|&byte| u32::from(byte)).sum();
    (0u32.wrapping_sub(sum & 0xFFFF) & 0xFFFF) as u16
}

fn battery_request() -> [u8; REPORT_LENGTH] {
    // Candidate GET frame: C4 09 00 00 04 42 00 ED FE.
    // C4 is the report ID; the rest of the 64-byte report is padding.
    let mut request = [0u8; REPORT_LENGTH];
    request[0] = REPORT_ID;
    request[1] = 9;
    request[4] = GET;
    request[5] = BATTERY_REGISTER as u8;
    request[6] = (BATTERY_REGISTER >> 8) as u8;

    let check = checksum(&request[..7]).to_le_bytes();
    request[7] = check[0];
    request[8] = check[1];
    request
}

fn parse_battery(reply: &[u8]) -> Option<u8> {
    // Expected body: little-endian (register, value) pairs. This
    // interpretation comes from the related PD100W implementation.
    if reply.len() < 11 || reply.get(0).copied() != Some(REPORT_ID) {
        return None;
    }

    let length = usize::from(*reply.get(1)?);
    if length < 11 || length > reply.len() {
        return None;
    }
    if reply.get(2..5) != Some(&[0, 0, GET][..]) {
        return None;
    }

    let body_end = length - 2;
    if (body_end - 5) % 4 != 0
        || read_le16(reply, body_end)? != checksum(reply.get(..body_end)?)
    {
        return None;
    }

    for offset in (5..body_end).step_by(4) {
        if read_le16(reply, offset)? != BATTERY_REGISTER {
            continue;
        }
        let value = read_le16(reply, offset + 2)?;
        return (value <= 100).then_some(value as u8);
    }
    None
}

fn read_battery(dev: &HidDev) -> Option<u8> {
    // Sending and receiving share one absolute deadline.
    let deadline = tick_ms().saturating_add(TIMEOUT_MS);
    let request = battery_request();
    dev.flush();

    let before_write = tick_ms();
    if before_write >= deadline {
        return None;
    }
    let write_timeout = deadline.saturating_sub(before_write).min(250) as u32;

    // USB output transfer carrying a register GET.
    if !dev.write(&request, write_timeout) {
        return None;
    }

    // Ignore unrelated reports without restarting the deadline.
    for _ in 0..128 {
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        let remaining = deadline.saturating_sub(now) as u32;
        let Some(reply) = dev.read(remaining) else {
            break;
        };
        if tick_ms() >= deadline {
            break;
        }
        if let Some(percent) = parse_battery(&reply) {
            return Some(percent);
        }
    }
    None
}

pub fn poll_maono(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let collections = ctx
        .find(VID, PID, |coll: &HidColl| {
            coll.iface == INTERFACE
                && coll.page == 0x000C
                && coll.usage == 0x0001
                && usize::from(coll.in_len) == REPORT_LENGTH
                && usize::from(coll.out_len) == REPORT_LENGTH
                && coll.feat_len == 0
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    if collections.is_empty() {
        return;
    }

    // The receiver stays enumerated when the microphone is off. Reserve it
    // even on failure so generic HID cannot report a spurious connected 0%.
    ctx.claim(VID, PID);

    for coll in collections {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        let Some(percent) = read_battery(&dev) else {
            continue;
        };

        let key = ctx.stable_key("maono:pd200w");
        let mut status = DeviceStatus::new(
            &key,
            "MAONO PD200W",
            "2.4 GHz receiver",
            DeviceKind::Microphone,
        );
        status.percent = Some(percent);

        // Charging and link-state registers are not established.
        ctx.add(status, VID, PID);
        return;
    }
}
