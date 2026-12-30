// VGN headsets on the "ZHOU" protocol (VID 372E). Supports the VGN OMNISOUND (ZHOUTING)
// 2.4 GHz dongle (372E:10BB) on control collection 000C:0001 (32-byte input,
// 64-byte output, 16-byte feature reports; report ID 0x55). The wired variant and
// Siren V2 use the same frame shape in V HUB but are untested and are not enabled.
//
// Protocol from VGN's own V HUB 4.0.8 renderer bundle (HdServe.getBattery, pid 4283 branch of
// ReadHidBuffer), verified on a ZHOUTING dongle. V HUB forces charging = false.
use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, tick_ms};

const VGN_VID: u16 = 0x372E;
const ZHOU_WIRELESS_PID: u16 = 0x10BB;
const REPORT_ID: u8 = 0x55;
const READ_BATTERY: u8 = 0x65;

fn parse_battery(report: &[u8]) -> Option<u8> {
    // Numbered reports carry 0x55 first; an unnumbered reply starts with 0x65.
    let percent = match report {
        [REPORT_ID, READ_BATTERY, percent, ..] => *percent,
        [READ_BATTERY, percent, ..] => *percent,
        _ => return None,
    };
    (percent <= 100).then_some(percent)
}

fn query_zhou(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open(coll)?;
    dev.flush();

    // No interrupt OUT pipe: send the read request as a HID output report.
    let reply = dev.set_output_and_read(&[REPORT_ID, READ_BATTERY, 0x01], 500)?;
    if let Some(percent) = parse_battery(&reply) {
        return Some(percent);
    }

    // The battery frame can arrive behind other notifications.
    let end = tick_ms().saturating_add(300);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            break;
        }
        let Some(report) = dev.read(left.min(u32::MAX as u64) as u32) else {
            break;
        };
        if let Some(percent) = parse_battery(&report) {
            return Some(percent);
        }
    }
    None
}

pub fn poll_vgn(ctx: &mut PollContext) {
    if ctx.is_claimed(VGN_VID, ZHOU_WIRELESS_PID) {
        return;
    }

    let collections: Vec<HidColl> = ctx
        .find(VGN_VID, ZHOU_WIRELESS_PID, |coll| {
            coll.page == 0x000C
                && coll.usage == 0x0001
                && coll.out_len >= 63
                && coll.in_len >= 3
        })
        .into_iter()
        .cloned()
        .collect();

    for coll in collections {
        let Some(percent) = query_zhou(&coll) else {
            continue;
        };

        let mut name = hid::hid_product(&coll);
        if name.is_empty() {
            name = "VGN OMNISOUND (ZHOUTING)".to_string();
        }

        let mut status =
            DeviceStatus::new("vgn:zhou", &name, "2.4 GHz receiver", DeviceKind::Headset);
        status.percent = Some(clamp100(i32::from(percent)));
        status.grace_sec = 1800;
        ctx.add(status, VGN_VID, ZHOU_WIRELESS_PID);
        break;
    }
}
