// MCHOSE wireless headsets on the MC protocol.
// Protocol from MCHOSE's M HUB driver (cdn.mchose.com.cn customPage bundle:
// buildMCFrame, createReadBatteryCommand, parseBatteryResponse), verified on a V9 Pro 2.
// The R9 uses the same protocol and collection; hardware untested.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x3837;
const V9_PRO_2_PID: u16 = 0x6011;
const R9_PID: u16 = 0x6013;
const REPORT_ID: u8 = 0x55;
const START: u8 = 0xAA;
const VERSION: u8 = 0x01;
const READ_BATTERY: u8 = 0x0B;
const NOTIFY_BATTERY: u8 = 0x22;

enum Reply {
    None,
    Off,
    Level(u8, bool),
}

fn parse_battery(report: &[u8]) -> Reply {
    if report.len() < 9 || report.first().copied() != Some(REPORT_ID) {
        return Reply::None;
    }
    let frame = &report[1..];
    if frame.first().copied() != Some(START)
        || frame.get(1).copied() != Some(VERSION)
        || frame.get(4).copied() != Some(0)
    {
        return Reply::None;
    }

    let reply = frame.get(5).copied() == Some(0x01)
        && frame.get(6).copied() == Some(READ_BATTERY);
    let notify = frame.get(5).copied() == Some(0x04)
        && frame.get(6).copied() == Some(NOTIFY_BATTERY);
    if !reply && !notify {
        return Reply::None;
    }

    let Some(len) = frame.get(3).copied().map(usize::from) else {
        return Reply::None;
    };
    if len < 3 || 6 + len >= frame.len() {
        return Reply::None;
    }

    let mut check = 0u8;
    if frame.get(2).copied() == Some(1) {
        for byte in frame.get(2..6).unwrap_or(&[]) {
            check ^= *byte;
        }
        for byte in frame.get(6..6 + len).unwrap_or(&[]) {
            check ^= *byte;
        }
    }
    if frame.get(6 + len).copied() != Some(check) {
        return Reply::None;
    }

    if frame.get(7).copied() == Some(0) {
        return Reply::Off;
    }
    let Some(value) = frame.get(8).copied() else {
        return Reply::None;
    };
    let percent = value & 0x7F;
    if percent > 100 {
        return Reply::None;
    }
    Reply::Level(percent, value & 0x80 != 0)
}

fn query_v9_pro_2(coll: &HidColl) -> Reply {
    let Some(dev) = HidDev::open(coll) else {
        return Reply::None;
    };
    dev.flush();
    // Read-only request: start, version, flags 0, length 1, type 00 01,
    // sub-command, checksum 0.
    if !dev.write(
        &[REPORT_ID, START, VERSION, 0, 1, 0, 1, READ_BATTERY, 0],
        500,
    ) {
        return Reply::None;
    }

    let end = tick_ms().saturating_add(1000);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            break;
        }
        let Some(report) = dev.read(left.min(u64::from(u32::MAX)) as u32) else {
            break;
        };
        let reply = parse_battery(&report);
        if !matches!(reply, Reply::None) {
            return reply;
        }
    }
    Reply::None
}

pub fn poll_mchose_headset(ctx: &mut PollContext) {
    for pid in [V9_PRO_2_PID, R9_PID] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |coll| {
                coll.page == 0xFF07
                    && coll.usage == 0x0222
                    && coll.out_len >= 64
                    && coll.in_len >= 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in &colls {
            let reply = query_v9_pro_2(coll);
            if matches!(reply, Reply::None) {
                continue;
            }

            let (key, fallback) = if pid == R9_PID {
                ("mchose:r9", "MCHOSE R9")
            } else {
                ("mchose:v9pro2", "MCHOSE V9 Pro 2")
            };
            let mut name = hid::hid_product(coll);
            if name.is_empty() {
                name = fallback.to_string();
            }
            let mut status = DeviceStatus::new(key, &name, "2.4 GHz receiver", DeviceKind::Headset);
            match reply {
                Reply::Off => {
                    // The dongle answered, but the headset is off or asleep: keep its last value.
                    status.asleep = true;
                }
                Reply::Level(percent, charging) => {
                    status.percent = Some(percent);
                    status.charging = charging;
                }
                Reply::None => continue,
            }
            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            break;
        }
    }
}
