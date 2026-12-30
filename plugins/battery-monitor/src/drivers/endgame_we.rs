// Endgame Gear XM2we on its original 2.4 GHz receiver.
// Ported from HaloBattery (github.com/HeyOkay/HaloBattery, MIT), itself from
// github.com/okms/xm2we-linux (PROTOCOL.md).

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x3367;
const PIDS: [u16; 2] = [0x1960, 0x1961];
const BATTERY: u8 = 0x04;
const LINK: u8 = 0x03;

fn frame(op: u8) -> [u8; 17] {
    let mut data = [0_u8; 17];
    data[0] = 0x08;
    data[1] = op;
    let sum = data[..16]
        .iter()
        .fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    data[16] = 0x55_u8.wrapping_sub(sum);
    data
}

fn payload(reply: &[u8], op: u8) -> Option<Vec<u8>> {
    let frame = reply.get(..17)?;
    if frame.first() != Some(&0x09)
        || frame.get(1) != Some(&op)
        || frame.get(2) != Some(&0)
        || frame.get(3) != Some(&0)
        || frame.get(4) != Some(&0)
    {
        return None;
    }

    let sum = frame
        .iter()
        .fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    if sum != 0x55 {
        return None;
    }

    let size = usize::from(*frame.get(5)?);
    if !(1..=10).contains(&size) {
        return None;
    }
    frame.get(6..6 + size).map(|bytes| bytes.to_vec())
}

fn query(feat: &HidDev, input: &HidDev, op: u8) -> Option<Vec<u8>> {
    input.flush();
    if !feat.set_feature(&frame(op)) {
        return None;
    }

    let end = tick_ms().saturating_add(400);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        if let Some(reply) = input.read(left.min(u64::from(u32::MAX)) as u32) {
            if let Some(data) = payload(&reply, op) {
                return Some(data);
            }
        }
    }
}

// The receiver's two collection paths differ in "&colNN" and the final
// "&NNNN" of the instance part.
fn receiver_key(path: &str) -> String {
    let lower = path.to_lowercase();
    let Some(a) = lower.find('#') else {
        return lower;
    };
    let Some(b_rel) = lower[a + 1..].find('#') else {
        return lower;
    };
    let b = a + 1 + b_rel;
    let Some(e_rel) = lower[b + 1..].find('#') else {
        return lower;
    };
    let e = b + 1 + e_rel;

    let mut hardware = lower[a + 1..b].to_string();
    let mut instance = lower[b + 1..e].to_string();

    if let Some(col) = hardware.find("&col") {
        let end = hardware[col..]
            .char_indices()
            .nth(6)
            .map_or(hardware.len(), |(offset, _)| col + offset);
        hardware.replace_range(col..end, "");
    }
    if let Some(amp) = instance.rfind('&') {
        instance.truncate(amp);
    }
    format!("{hardware}#{instance}")
}

pub fn poll_endgame_we(ctx: &mut PollContext) {
    for pid in PIDS {
        if ctx.is_claimed(VID, pid) {
            continue;
        }

        let inputs = ctx
            .find(VID, pid, |c| {
                c.page == 0xFF01 && c.usage == 0x0000 && c.in_len >= 17
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let features = ctx
            .find(VID, pid, |c| {
                c.page == 0xFF02 && c.usage == 0x0002 && c.feat_len >= 17
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for feature_coll in features {
            let feature_key = receiver_key(&feature_coll.path_string());
            let Some(input_coll) = inputs
                .iter()
                .rev()
                .find(|c| receiver_key(&c.path_string()) == feature_key)
            else {
                continue; // Without the reply collection, send nothing.
            };

            let Some(feat) = HidDev::open_feature_only(&feature_coll) else {
                continue;
            };
            let Some(input) = HidDev::open(input_coll) else {
                continue;
            };

            // Battery first: the link can drop as the charger goes in.
            let battery = query(&feat, &input, BATTERY);
            let link = query(&feat, &input, LINK);
            let Some(battery) = battery else {
                continue;
            };
            let Some(&percent) = battery.first() else {
                continue;
            };
            if percent > 100 {
                continue;
            }

            let mut device = DeviceStatus::new(
                &format!("endgame:{}", hex4(pid)),
                "Endgame Gear XM2we",
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            device.grace_sec = 1800;
            let charging = battery.get(1) == Some(&1);
            if charging || link.as_ref().and_then(|data| data.first()) == Some(&1) {
                device.percent = Some(percent);
                device.charging = charging;
            } else {
                device.asleep = true; // Receiver answered, but the mouse is not linked.
            }

            ctx.add(device, VID, pid);
            return;
        }
    }
}
