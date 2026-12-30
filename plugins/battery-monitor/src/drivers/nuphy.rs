// NuPhy WH80 over USB (19F5:A011), hardware-tested.
// Source: https://drive.nuphy.io/static/js/main.b3fb29e0.js, NuPhyIO SDK
// Only the getBatteryState(0) GET is sent on the USB collection.
// The 2.4 GHz dongle (19F5:8F01) uses the captured config GET at offset 0x40.
// Its battery byte has no identified charging flag.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x19F5;
const BATTERY_REQUEST: [u8; 9] = [0, 0x55, 0x05, 0, 0x21, 1, 0x20, 0, 0];
const DONGLE_REQUEST: [u8; 9] = [0, 0x55, 0x05, 0, 0x76, 0x36, 0x40, 0, 0];

fn checksum_valid(reply: &[u8]) -> bool {
    reply.len() == 64
        && reply.get(3).is_some_and(|&checksum| {
            reply[4..]
                .iter()
                .fold(0u8, |sum, &byte| sum.wrapping_add(byte))
                == checksum
        })
}

fn battery_reply(reply: &[u8]) -> Option<(u8, bool)> {
    if !checksum_valid(reply)
        || reply.get(0..3) != Some(&[0xAA, 0x05, 0][..])
        || reply.get(4..8) != Some(&[1, 0x20, 0, 0][..])
    {
        return None;
    }
    let value = *reply.get(8)?;
    let percent = value & 0x7F;
    (percent <= 100).then_some((percent, value & 0x80 != 0))
}

fn dongle_reply(reply: &[u8]) -> Option<u8> {
    if !checksum_valid(reply)
        || reply.get(0..3) != Some(&[0xAA, 0x05, 0][..])
        || reply.get(4..8) != Some(&[0x36, 0x40, 0, 0][..])
    {
        return None;
    }
    let percent = *reply.get(40)?;
    (percent <= 100).then_some(percent)
}

fn query<T>(
    collection: &HidColl,
    request: &[u8],
    parse: impl Fn(&[u8]) -> Option<T>,
) -> Option<T> {
    let device = HidDev::open(collection)?;
    device.flush();
    if !device.write(request, 400) {
        return None;
    }
    let deadline = tick_ms().saturating_add(400);
    loop {
        let left = deadline.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = device.read(left.min(u32::MAX as u64) as u32)?;
        if let Some(value) = parse(&reply) {
            return Some(value);
        }
    }
}

// The Kick75 IO dongle also exposes this collection, on interface 3.
pub fn nuphy_query_battery(collection: &HidColl) -> Option<(u8, bool)> {
    query(collection, &BATTERY_REQUEST, battery_reply)
}

fn poll_cable(ctx: &mut PollContext) {
    let pid = 0xA011;
    if ctx.is_claimed(VID, pid) {
        return;
    }
    let colls = ctx
        .find(VID, pid, |c| {
            c.iface == 1
                && c.page == 1
                && c.usage == 0
                && c.in_len == 65
                && c.out_len == 65
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    for coll in colls {
        if let Some((percent, charging)) = nuphy_query_battery(&coll) {
            let mut status =
                DeviceStatus::new("nuphy:WH80", "NuPhy WH80", "USB cable", DeviceKind::Keyboard);
            status.percent = Some(percent);
            status.charging = charging;
            ctx.add(status, VID, pid);
            return;
        }
    }
}

fn poll_dongle(ctx: &mut PollContext) {
    let pid = 0x8F01;
    if ctx.is_claimed(VID, pid) {
        return;
    }
    let colls = ctx
        .find(VID, pid, |c| {
            c.page == 1 && c.usage == 0 && c.in_len == 65 && c.out_len == 65
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    for coll in colls {
        if let Some(percent) = query(&coll, &DONGLE_REQUEST, dongle_reply) {
            let mut status = DeviceStatus::new(
                "nuphy:WH80:dongle",
                "NuPhy WH80",
                "2.4 GHz receiver",
                DeviceKind::Keyboard,
            );
            status.percent = Some(percent);
            ctx.add(status, VID, pid);
            return;
        }
    }
}

pub fn poll_nuphy(ctx: &mut PollContext) {
    poll_cable(ctx);
    poll_dongle(ctx);
}
