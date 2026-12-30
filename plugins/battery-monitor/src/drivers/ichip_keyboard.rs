// Protocol confirmed on a Yunzii B87 and matched to the MageGee Light87 receiver:
// https://github.com/jordan-lee-code/yunzii-applet/blob/main/battery_reader.py
// The 056D:C077 I-CHIP dongle caches the keyboard's last reported battery level.

use crate::devices::PollContext;
use crate::hid::{hid_product, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x056D;
const PID: u16 = 0xC077;
const REPORT_ID: u8 = 0x0A;
const BATTERY_COMMAND: u8 = 0x05;
const REPORT_LENGTH: u16 = 64;
const BATTERY_OFFSET: usize = 14;
const VOLTAGE_OFFSET: usize = 15;
const REPLY_TIMEOUT_MS: u64 = 500;

fn display_name(coll: &HidColl) -> String {
    let name = hid_product(coll);
    if name.is_empty() || name.to_lowercase().contains("receiver") {
        "I-CHIP wireless keyboard".to_owned()
    } else {
        name
    }
}

fn read_battery(coll: &HidColl) -> Option<(u8, u16)> {
    let dev = HidDev::open(coll)?;
    dev.flush();

    let mut request = [0u8; REPORT_LENGTH as usize];
    request[0] = REPORT_ID;
    request[1] = BATTERY_COMMAND;
    if !dev.write(&request, 500) {
        return None;
    }

    let deadline = tick_ms().saturating_add(REPLY_TIMEOUT_MS);
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }
        let reply = dev.read(remaining as u32)?;
        let (Some(&report_id), Some(&command), Some(&percent), Some(&voltage)) = (
            reply.first(),
            reply.get(1),
            reply.get(BATTERY_OFFSET),
            reply.get(VOLTAGE_OFFSET),
        ) else {
            continue;
        };
        if report_id != REPORT_ID || command != BATTERY_COMMAND || !(1..=100).contains(&percent) {
            continue;
        }
        return Some((percent, u16::from(voltage) * 100));
    }
}

pub fn poll_ichip_keyboard(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let colls: Vec<HidColl> = ctx
        .find(VID, PID, |coll| {
            coll.iface == 1
                && coll.page == 0xFF00
                && coll.usage == 0x0001
                && coll.in_len == REPORT_LENGTH
                && coll.out_len == REPORT_LENGTH
                && coll.feat_len == 0
        })
        .into_iter()
        .cloned()
        .collect();

    for coll in colls {
        let Some((percent, millivolts)) = read_battery(&coll) else {
            continue;
        };

        let mut status = DeviceStatus::new(
            "ichip:056D:C077",
            &display_name(&coll),
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        status.percent = Some(percent);
        status.millivolts = millivolts;
        ctx.add(status, VID, PID);
        break;
    }
}
