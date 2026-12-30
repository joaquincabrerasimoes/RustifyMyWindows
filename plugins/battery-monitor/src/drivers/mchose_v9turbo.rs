// MCHOSE V9 Turbo family headsets on their 2.4 GHz dongle (VID 3837).
// V9 Turbo+ (0x600A) was tested; V9 Turbo Headset (0x6009) and V9 Turbo
// (0x600D) were not.
//
// Protocol: MCHOSE M HUB web driver (cdn.mchose.com.cn customPage bundle,
// audio.v9Turbo.readBattery and parseBatteryResponse). This family uses a
// bare 0x55 report, without the MC header used by V9 Pro 2 and R9.
// The dock (3837:6008) is a separate product.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x3837;
const PID_V9_TURBO_PLUS: u16 = 0x600A;
const PID_V9_TURBO_HEADSET: u16 = 0x6009;
const PID_V9_TURBO: u16 = 0x600D;

const REPORT_ID: u8 = 0x55;
const READ_BATTERY: u8 = 0x65;
const STATE_CHARGING: u8 = 3;
const STATE_FULL: u8 = 4;
const STATE_SLEEP: u8 = 26;

enum Reply {
    None,
    Off,
    Level {
        percent: u8,
        charging: bool,
        full: bool,
    },
}

// FF90:0001 and FF82:0001 carry battery reports. FF21:0001 has two-byte
// reports, and FF22:0001 is feature-only.
fn is_battery_collection(c: &HidColl) -> bool {
    (c.page == 0xFF90 || c.page == 0xFF82)
        && c.usage == 0x0001
        && c.out_len >= 64
        && c.in_len >= 64
}

// Accepts both a query reply and an unsolicited battery notification.
fn parse_battery(r: &[u8]) -> Reply {
    if r.get(0) != Some(&REPORT_ID) || r.get(1) != Some(&READ_BATTERY) {
        return Reply::None;
    }

    let (Some(&percent), Some(&state)) = (r.get(2), r.get(3)) else {
        return Reply::None;
    };

    if state == STATE_SLEEP {
        return Reply::Off;
    }
    if percent > 100 {
        return Reply::None;
    }

    Reply::Level {
        percent,
        charging: state == STATE_CHARGING,
        full: state == STATE_FULL,
    }
}

fn query_battery(c: &HidColl) -> Reply {
    let Some(dev) = HidDev::open(c) else {
        return Reply::None;
    };

    dev.flush();
    // HidDev pads the three-byte request to the collection's output length.
    if !dev.write(&[REPORT_ID, READ_BATTERY, 0x01], 500) {
        return Reply::None;
    }

    let end = tick_ms().saturating_add(1000);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            break;
        }

        let Some(report) = dev.read(left.min(u32::MAX as u64) as u32) else {
            break;
        };
        let reply = parse_battery(&report);
        if !matches!(reply, Reply::None) {
            return reply;
        }
    }

    Reply::None
}

pub fn poll_mchose_v9_turbo(ctx: &mut PollContext) {
    for pid in [PID_V9_TURBO_PLUS, PID_V9_TURBO_HEADSET, PID_V9_TURBO] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }

        let collections = ctx
            .find(VID, pid, is_battery_collection)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            let reply = query_battery(&coll);
            if matches!(reply, Reply::None) {
                continue;
            }

            let mut name = hid::hid_product(&coll);
            if name.is_empty() {
                name = if pid == PID_V9_TURBO_PLUS {
                    "MCHOSE V9 Turbo+"
                } else {
                    "MCHOSE V9 Turbo"
                }
                .to_owned();
            }

            let key = format!("mchose:{}", hex4(pid));
            let mut status =
                DeviceStatus::new(&key, &name, "2.4 GHz receiver", DeviceKind::Headset);

            match reply {
                Reply::Off => {
                    // The dongle answered, but the headset is off or asleep;
                    // retain the last battery value.
                    status.asleep = true;
                }
                Reply::Level {
                    percent,
                    charging,
                    full,
                } => {
                    status.percent = Some(percent);
                    status.charging = charging;
                    status.full = full;
                }
                Reply::None => continue,
            }

            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            break;
        }
    }
}
