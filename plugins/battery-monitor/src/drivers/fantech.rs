// Fantech Helios Go XD5 protocol: github.com/jarjut/xd5-go-web,
// reverse engineered from Fantech's OemDrv.exe. Reply layout was also
// checked against github.com/libratbag/libratbag issue #1893.
// The feature command and input reply can use different HID collections.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, tick_ms};

const VID: u16 = 0x25A7;
const PID_WIRED: u16 = 0xFA7B;
const PID_DONGLE: u16 = 0xFA7C;
const PID_REDRAGON: u16 = 0xFA7E;
const REPORT_ID: u8 = 0x08;
const PACKET_LEN: usize = 17;

fn make_packet(command: u8) -> [u8; PACKET_LEN] {
    let mut packet = [0u8; PACKET_LEN];
    packet[0] = REPORT_ID;
    packet[1] = command;
    let sum = packet[..PACKET_LEN - 1]
        .iter()
        .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    packet[PACKET_LEN - 1] = 0x55u8.wrapping_sub(sum);
    packet
}

#[derive(Default)]
struct BatteryReply {
    percent: Option<u8>,
    charging: bool,
    checksum_ok: bool,
}

fn parse_battery(reply: &[u8]) -> Option<BatteryReply> {
    let checksum_ok = reply.len() >= PACKET_LEN
        && reply[..PACKET_LEN]
            .iter()
            .fold(0u8, |sum, &byte| sum.wrapping_add(byte))
            == 0x55;

    let plausible = |power: usize, charge: usize| {
        let percent = *reply.get(power)?;
        let charging = *reply.get(charge)?;
        if !(1..=100).contains(&percent) || charging > 1 {
            return None;
        }
        Some(BatteryReply {
            percent: Some(percent),
            charging: charging != 0,
            checksum_ok,
        })
    };

    if reply.len() >= 7 && reply[0] == 0x04 {
        if let Some(found) = plausible(5, 6).or_else(|| plausible(4, 5)) {
            return Some(found);
        }
    }
    if reply.len() >= 8 && reply[1] == 0x04 {
        return plausible(6, 7);
    }
    None
}

fn remember(candidate: BatteryReply, found: &mut BatteryReply) {
    if found.percent.is_none() || (candidate.checksum_ok && !found.checksum_ok) {
        *found = candidate;
    }
}

fn query_battery(command: &HidDev, readers: &[&HidDev]) -> Option<(u8, bool)> {
    command.flush();
    if !command.set_feature(&make_packet(0x04)) {
        return None;
    }

    let mut found = BatteryReply::default();
    let end = tick_ms().saturating_add(500);
    while tick_ms() < end {
        for reader in readers {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                continue;
            }
            if let Some(reply) = reader.read(left.min(40) as u32) {
                if reply.len() >= 6 {
                    if let Some(candidate) = parse_battery(&reply) {
                        remember(candidate, &mut found);
                    }
                }
            }
        }
        if found.checksum_ok {
            break;
        }
    }

    // Some firmware answers through the feature report instead.
    if let Some(reply) = command.get_feature(REPORT_ID) {
        if let Some(candidate) = parse_battery(&reply) {
            remember(candidate, &mut found);
        }
    }

    found.percent.map(|percent| (percent, found.charging))
}

pub fn poll_fantech(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        if pid != PID_WIRED && pid != PID_DONGLE && pid != PID_REDRAGON {
            continue;
        }

        let collections: Vec<HidColl> = ctx
            .find(vid, pid, |_| true)
            .into_iter()
            .cloned()
            .collect();
        let Some(feature_index) = collections
            .iter()
            .position(|coll| usize::from(coll.feat_len) >= PACKET_LEN)
        else {
            continue;
        };
        let feature = &collections[feature_index];
        let Some(command) =
            HidDev::open(feature).or_else(|| HidDev::open_feature_only(feature))
        else {
            continue;
        };

        let mut opened = Vec::new();
        for (index, coll) in collections.iter().enumerate() {
            if index != feature_index && coll.in_len >= 6 {
                if let Some(reader) = HidDev::open(coll) {
                    opened.push(reader);
                }
            }
        }
        let mut readers: Vec<&HidDev> = Vec::new();
        if feature.in_len >= 6 {
            readers.push(&command);
        }
        readers.extend(opened.iter());

        let Some((mut percent, charging)) = query_battery(&command, &readers) else {
            continue;
        };
        if pid == PID_REDRAGON {
            percent = clamp100(i32::from(percent) * 10);
        }

        let redragon = pid == PID_REDRAGON;
        let mut status = DeviceStatus::new(
            &format!(
                "{}{}",
                if redragon { "redragon:" } else { "fantech:" },
                hex4(pid)
            ),
            if redragon {
                "Redragon Invader Pro"
            } else {
                "Fantech Helios Go XD5"
            },
            if pid == PID_WIRED {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            },
            DeviceKind::Mouse,
        );
        status.percent = Some(percent);
        status.charging = charging;
        status.grace_sec = 1800;
        ctx.add(status, vid, pid);
        break;
    }
}
