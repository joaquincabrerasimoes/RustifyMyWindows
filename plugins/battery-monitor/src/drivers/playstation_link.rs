// PlayStation PULSE Explore earbuds on the PlayStation Link USB adapter.
// Read-only feature reports on vendor collection FF01:0020:
// 82 gives link state; A0 gives the connected device name; B0 gives status.
// B0 byte 55 contains left and right levels as nibbles on a 0–15 scale.
// Decoded from USB captures of the PlayStation Link Windows app, November 2026,
// and checked against one pair of PULSE Explore earbuds. Other device status
// layouts are unverified.
use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::util::hex4;

const VID: u16 = 0x054C;
const PID: u16 = 0x0ECC;
const LEVELS_BYTE: usize = 55;

fn nibble_to_percent(n: u8) -> u8 {
    (u16::from(n) * 100 + 7).div_euclid(15) as u8
}

fn ascii_name(r: &[u8]) -> String {
    r.iter()
        .skip(1)
        .take_while(|&&byte| (0x20..0x7F).contains(&byte))
        .map(|&byte| char::from(byte))
        .collect()
}

pub fn poll_playstation_link(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, PID, |c| {
            c.page == 0xFF01 && c.usage == 0x0020 && c.feat_len >= 64
        })
        .into_iter()
        .cloned()
        .collect();

    for c in colls {
        let Some(d) = HidDev::open_feature_only(&c) else {
            continue;
        };
        let mut s = DeviceStatus::new(
            &format!("pslink:{}", hex4(PID)),
            "PULSE Explore",
            "PlayStation Link adapter",
            DeviceKind::Headset,
        );

        let Some(link) = d.get_feature(0x82) else {
            continue;
        };
        let Some(&link_state) = link.get(1) else {
            continue;
        };

        if link_state == 0 {
            s.connected = false; // Adapter present; earbuds off or in the case.
            ctx.add(s, VID, PID);
            return;
        }

        let Some(name) = d.get_feature(0xA0) else {
            s.connected = false;
            ctx.add(s, VID, PID);
            return;
        };
        let Some(status) = d.get_feature(0xB0) else {
            s.connected = false;
            ctx.add(s, VID, PID);
            return;
        };
        let Some(&levels) = status.get(LEVELS_BYTE) else {
            s.connected = false;
            ctx.add(s, VID, PID);
            return;
        };
        if status.first() != Some(&0xB0) {
            s.connected = false;
            ctx.add(s, VID, PID);
            return;
        }
        if ascii_name(&name) != "PULSE Explore" {
            return; // Another Link device has an unknown status layout.
        }

        let left = nibble_to_percent(levels & 0x0F);
        let right = nibble_to_percent(levels >> 4);
        s.percent = Some(left.min(right));
        s.detail = tf!("L {0}%, R {1}%", left, right).to_string();
        s.batteries.push(BatteryComponent {
            name: tr!("Left").to_string(),
            percent: Some(left),
            charging: false,
            full: false,
        });
        s.batteries.push(BatteryComponent {
            name: tr!("Right").to_string(),
            percent: Some(right),
            charging: false,
            full: false,
        });
        ctx.add(s, VID, PID);
        return;
    }
}
