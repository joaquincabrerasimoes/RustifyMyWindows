// ATK Mercury I / M1 receiver protocol and addresses come from Joule PR #79:
// https://github.com/DillanCidral/Joule/pull/79

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::sleep_ms;

const VID: u16 = 0x373B;
const PID: u16 = 0x107C;
const RECEIVER_VERSION: u16 = 0x0005;
const POWER_POINTER_ADDRESS: u32 = 0x0100_FE94;
const EXPECTED_POWER_POINTER: u32 = 0x0100_FE5C;
const CAPACITY_ADDRESS: u32 = 0x0100_FE78;

fn is_mercury_collection(coll: &HidColl) -> bool {
    coll.version == RECEIVER_VERSION
        && coll.page == 0xFF22
        && coll.usage == 0x0001
        && coll.feat_len == 64
        && coll.path_string().to_lowercase().contains("&mi_00&col02")
}

fn query(dev: &HidDev, request: &[u8]) -> Option<Vec<u8>> {
    if request.len() != 64 || !dev.set_feature(request) {
        return None;
    }
    sleep_ms(300);
    let reply = dev.get_feature(*request.first()?)?;
    (reply.len() == 64).then_some(reply)
}

fn known_firmware_reply(reply: &[u8]) -> bool {
    const JOULE: &[u8] = &[0xAA, 0x01, 0x00, 0x00, 0x00, 0x07];
    const MERCURY_M1: &[u8] = &[
        0xAA, 0x01, 0x00, 0x00, 0x01, 0x03, 0xFF, 0x25, 0x05, 0x08, 0x11, 0x34,
    ];
    reply.len() == 64 && (reply.starts_with(JOULE) || reply.starts_with(MERCURY_M1))
}

fn memory_request(address: u32) -> [u8; 64] {
    let mut request = [0u8; 64];
    request[0] = 0xAA;
    request[1] = 0x03;
    request[3] = 0x01;
    request[4] = 0x04;
    request[5] = (address >> 24) as u8;
    request[6] = (address >> 16) as u8;
    request[7] = (address >> 8) as u8;
    request[8] = address as u8;
    request
}

fn parse_memory_reply(reply: &[u8]) -> Option<u32> {
    if reply.len() != 64
        || reply.get(0) != Some(&0xAA)
        || reply.get(1) != Some(&0x03)
        || reply.get(2) != Some(&0x04)
    {
        return None;
    }
    let bytes: [u8; 4] = reply.get(3..7)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_battery(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open_feature_only(coll)?;

    let mut request = [0u8; 64];
    request[0] = 0xAA;
    request[1] = 0x01;
    let reply = query(&dev, &request)?;
    if !known_firmware_reply(&reply) {
        return None;
    }

    let reply = query(&dev, &memory_request(POWER_POINTER_ADDRESS))?;
    if parse_memory_reply(&reply)? != EXPECTED_POWER_POINTER {
        return None;
    }

    let reply = query(&dev, &memory_request(CAPACITY_ADDRESS))?;
    let value = parse_memory_reply(&reply)?;
    (value <= 100).then_some(value as u8)
}

pub fn poll_atk_mercury(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    if !ctx.colls.iter().any(|coll| coll.vid == VID && coll.pid == PID) {
        return;
    }

    // This VID:PID belongs to the headset receiver even if its firmware or
    // collection layout is unknown. Block unrelated ATK mouse queries.
    ctx.claim(VID, PID);
    let collections = ctx
        .find(VID, PID, is_mercury_collection)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        let Some(percent) = read_battery(&coll) else {
            continue;
        };
        let mut status = DeviceStatus::new(
            "atk_mercury:107C",
            "ATK Mercury I / M1",
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        status.percent = Some(percent);
        ctx.add(status, VID, PID);
        return;
    }
}
