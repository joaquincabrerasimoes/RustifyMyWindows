// Battery readers for XIBERIA 36F9 receivers in the DeSheng / ActHID family.
// Query and reply layouts: Voltide XiberiaT7Provider.cs, BrimDeck Xiberia.cs,
// myfinder-device-battery engine/families/builtin/xiberia.json, and
// sumyunq/CMAKE_K03 src/LoadLib.cpp.
// No charging flag is documented in either reply.

use crate::hid::{HidColl, HidDev};
use crate::util::tick_ms;

const REPORT_LENGTH: usize = 64;
// Two 500 ms queries keep a silent collection within the one-second poll budget.
const QUERY_BUDGET_MS: u32 = 500;

fn is_xiberia_collection(collection: &HidColl) -> bool {
    matches!(collection.page, 0xFF90 | 0xFF82 | 0xFF00)
        && collection.usage == 0x0001
        && usize::from(collection.in_len) == REPORT_LENGTH
        && usize::from(collection.out_len) == REPORT_LENGTH
}

fn read_acthid_battery(device: &HidDev) -> Option<u8> {
    device.flush();
    if !device.write(&[0x55, 0x65, 0x00, 0x00], 200) {
        return None;
    }

    let deadline = tick_ms().saturating_add(u64::from(QUERY_BUDGET_MS));
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }
        let reply = device.read(remaining.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() != REPORT_LENGTH
            || reply.get(0) != Some(&0x55)
            || reply.get(1) != Some(&0x65)
            || reply.get(2) != Some(&0x00)
        {
            continue;
        }
        // Zero is the request echo or offline value.
        if let Some(level @ 1..=100) = reply.get(3).copied() {
            return Some(level);
        }
    }
}

fn read_status_battery(device: &HidDev) -> Option<u8> {
    device.flush();
    if !device.write(&[0x55, 0x10, 0x01], 200) {
        return None;
    }

    let deadline = tick_ms().saturating_add(u64::from(QUERY_BUDGET_MS));
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }
        let reply = device.read(remaining.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() != REPORT_LENGTH
            || reply.get(0) != Some(&0x55)
            || reply.get(1) != Some(&0x10)
            || reply.get(2) != Some(&0x01)
        {
            continue;
        }
        // Link state 0 is offline and 2 is wired mode.
        if reply.get(4) != Some(&0x01) {
            continue;
        }
        if let Some(level) = reply.get(7).copied().map(|value| value & 0x7F) {
            if level <= 100 {
                return Some(level);
            }
        }
    }
}

pub fn xiberia_query_battery(collection: &HidColl) -> Option<(u8, bool)> {
    if !is_xiberia_collection(collection) {
        return None;
    }
    let device = HidDev::open(collection)?;
    read_acthid_battery(&device)
        .or_else(|| read_status_battery(&device))
        .map(|percent| (percent, false))
}
