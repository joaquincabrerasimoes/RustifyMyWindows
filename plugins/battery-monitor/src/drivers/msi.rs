// MSI wireless mice on their 2.4 GHz dongles.
//
// Query protocol from MSI Center's Gaming Gear module, checked against real mice.
// GM41 passive report information: DARL0K/Wireless-Device-Battery-Monitor PR #1
// and liamgibsonn/mouse-protocol PR #1.
//
// MSI Center also sends 41 80 first, but that switches the mouse into software
// control mode. The battery query works without it, so it is not sent here.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, tick_ms};

const MSI_VID: u16 = 0x0DB0;

#[derive(Clone, Copy)]
enum Mode {
    Query,
    Passive,
}

struct Model {
    pid: u16,
    cable: bool,
    mode: Mode,
    page: u16,
    usage: u16,
    name: &'static str,
}

const MODELS: [Model; 5] = [
    Model {
        pid: 0x9E22,
        cable: false,
        mode: Mode::Query,
        page: 0xFF0D,
        usage: 0x00B0,
        name: "MSI VERSA 300 ELITE WIRELESS",
    },
    Model {
        pid: 0x0D3C,
        cable: false,
        mode: Mode::Query,
        page: 0xFF00,
        usage: 0x0001,
        name: "MSI Clutch GM31 Lightweight Wireless",
    },
    Model {
        pid: 0x0D3B,
        cable: true,
        mode: Mode::Query,
        page: 0xFF00,
        usage: 0x0001,
        name: "MSI Clutch GM31 Lightweight Wireless",
    },
    Model {
        pid: 0x0D4C,
        cable: false,
        mode: Mode::Passive,
        page: 0xFF10,
        usage: 0x0006,
        name: "MSI Clutch GM41 Lightweight Wireless",
    },
    Model {
        pid: 0x0D4B,
        cable: true,
        mode: Mode::Passive,
        page: 0xFF10,
        usage: 0x0006,
        name: "MSI Clutch GM41 Lightweight Wireless",
    },
];

fn matches(model: &Model, coll: &HidColl) -> bool {
    coll.iface == 1
        && coll.page == model.page
        && coll.usage == model.usage
        && match model.mode {
            Mode::Query => coll.out_len >= 65 && coll.in_len >= 65,
            Mode::Passive => coll.in_len >= 7,
        }
}

fn query_status(coll: &HidColl) -> Option<(u8, bool)> {
    let dev = HidDev::open(coll)?;
    dev.flush();
    if !dev.write(&[0x00, 0x0F, 0x20], 500) {
        return None;
    }

    let end = tick_ms().saturating_add(1000);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let report = dev.read(left.min(u32::MAX as u64) as u32)?;
        if report.len() >= 15
            && report.get(0) == Some(&0x0F)
            && report.get(1) == Some(&0x20)
        {
            let battery = *report.get(14)?;
            let percent = battery & 0x7F;
            if percent > 100 {
                return None;
            }
            return Some((percent, battery & 0x80 != 0));
        }
    }
}

fn gm41_raw_to_percent(raw: u8) -> u8 {
    clamp100((i32::from(raw) * 51 + 1760 + 50) / 100)
}

fn listen_gm41(coll: &HidColl) -> Option<(u8, u8, u8)> {
    let dev = HidDev::open_read_only(coll)?;

    // GM41 reports only while moving; a sleeping mouse yields no report.
    let end = tick_ms().saturating_add(2000);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let report = dev.read(left.min(u32::MAX as u64) as u32)?;
        if report.len() < 7
            || report.get(0) != Some(&0xA0)
            || report.get(2) != Some(&0x07)
        {
            continue;
        }
        let raw = *report.get(1)?;
        let flags = *report.get(3)?;
        return Some((gm41_raw_to_percent(raw), raw, flags));
    }
}

pub fn poll_msi(ctx: &mut PollContext) {
    if ctx.is_claimed(MSI_VID, 0x9E22) {
        return;
    }

    for model in &MODELS {
        if ctx.is_claimed(MSI_VID, model.pid) {
            continue;
        }
        let colls = ctx
            .find(MSI_VID, model.pid, |coll| matches(model, coll))
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let (percent, charging, detail) = match model.mode {
                Mode::Query => {
                    let Some((percent, charging)) = query_status(&coll) else {
                        break;
                    };
                    (percent, charging, String::new())
                }
                Mode::Passive => {
                    let Some((percent, raw, flags)) = listen_gm41(&coll) else {
                        break;
                    };
                    (
                        percent,
                        false,
                        tf!("approximate (raw 0x{0:02X}, flags 0x{1:02X})", raw, flags),
                    )
                }
            };

            let key = format!("msi:{}", hex4(model.pid));
            let via = if model.cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, model.name, via, DeviceKind::Mouse);
            status.detail = detail;
            if percent == 0 && !charging {
                status.asleep = true;
            } else {
                status.percent = Some(percent);
                status.charging = charging;
            }
            status.grace_sec = 1800;
            ctx.add(status, MSI_VID, model.pid);
            break;
        }
    }
}
