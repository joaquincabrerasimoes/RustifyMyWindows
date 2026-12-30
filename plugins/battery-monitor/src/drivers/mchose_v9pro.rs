// MCHOSE first-generation V9 / V9 PRO / S9 PRO / G9 PRO / X9 dongles.
// BLK battery frames come from MCHOSE's M HUB web driver
// (cdn.mchose.com.cn, AUDIO_PROTOCOL_PROFILE.BLK).
// Some V9 PRO firmware reports state 0 while discharging. Only this model
// accepts it; the shared BLK query accepts the documented states.

use crate::devices::PollContext;
use crate::hid::{hid_product, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x291D;
const PID: u16 = 0x385D;
const REPORT_ID: u8 = 0x55;
const READ_BATTERY: u8 = 0x65;
const HEADSET_OFF: u8 = 0x0A;

#[derive(Clone, Copy, Debug, Default)]
pub struct BlkReading {
    pub answered: bool,
    pub off: bool,
    pub percent: Option<u8>,
    pub charging: bool,
    pub full: bool,
}

enum Reply {
    None,
    Off,
    Level(u8, bool, bool),
}

fn parse_battery(report: &[u8], accept_unset: bool) -> Reply {
    if report.get(0) == Some(&REPORT_ID) && report.get(1) == Some(&HEADSET_OFF) {
        return Reply::Off;
    }
    if report.get(0) != Some(&REPORT_ID) || report.get(1) != Some(&READ_BATTERY) {
        return Reply::None;
    }
    let (Some(&level), Some(&state)) = (report.get(2), report.get(3)) else {
        return Reply::None;
    };
    if state == 26 {
        return Reply::Off;
    }
    let unset = accept_unset && state == 0 && level >= 1;
    if !unset && state != 2 && state != 3 && state != 4 {
        return Reply::None;
    }
    if level > 100 {
        return Reply::None;
    }
    Reply::Level(level, state == 3, state == 4)
}

// An opened dongle can return None when it does not answer either query.
fn query_battery(coll: &HidColl, accept_unset: bool) -> (Reply, bool) {
    let Some(dev) = HidDev::open(coll) else {
        return (Reply::None, false);
    };
    for _ in 0..2 {
        dev.flush();
        if !dev.write(&[REPORT_ID, READ_BATTERY, 0x01], 500) {
            return (Reply::None, true);
        }
        let end = tick_ms().saturating_add(1000);
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                break;
            }
            let Some(report) = dev.read(left as u32) else {
                break;
            };
            match parse_battery(&report, accept_unset) {
                Reply::None => {}
                answer => return (answer, true),
            }
        }
    }
    (Reply::None, true)
}

pub fn blk_query(coll: &HidColl) -> BlkReading {
    let (reply, _) = query_battery(coll, false);
    match reply {
        Reply::None => BlkReading::default(),
        Reply::Off => BlkReading {
            answered: true,
            off: true,
            ..BlkReading::default()
        },
        Reply::Level(percent, charging, full) => BlkReading {
            answered: true,
            percent: Some(percent),
            charging,
            full,
            ..BlkReading::default()
        },
    }
}

pub fn poll_mchose_v9_pro(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let collections = ctx.find(VID, PID, |coll| {
        coll.page == 0xFF90
            && coll.usage == 0x0001
            && coll.out_len >= 64
            && coll.in_len >= 64
    }).into_iter().cloned().collect::<Vec<HidColl>>();

    for coll in collections {
        let (reply, opened) = query_battery(&coll, true);
        if !opened {
            continue;
        }

        let mut name = hid_product(&coll);
        if name.is_empty() {
            name = "MCHOSE V9 PRO".to_string();
        }
        let mut status = DeviceStatus::new(
            "mchose:v9pro1",
            &name,
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        match reply {
            Reply::Level(percent, charging, full) => {
                status.percent = Some(percent);
                status.charging = charging;
                status.full = full;
            }
            Reply::None | Reply::Off => {
                // Keep the last value when the headset is off or misses a query.
                status.asleep = true;
            }
        }
        status.grace_sec = 1800;
        ctx.add(status, VID, PID);
        break;
    }
}
