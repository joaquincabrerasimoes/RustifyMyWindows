// SteelSeries Arctis Nova Elite protocol ported from HaloBattery
// (github.com/HeyOkay/HaloBattery, providers/steelseries_elite.py, MIT),
// elegos/Linux-Arctis-Manager, and loteran/Arctis-Sound-Manager
// (nova_elite.yaml, based on a SteelSeries GG USB capture).
// Only the status request is sent.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x1038;

pub fn poll_steelseries_elite(ctx: &mut PollContext) {
    const PID: u16 = 0x2244;
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let mut colls = ctx
        .find(VID, PID, |c| c.iface == 3 && (c.in_len > 0 || c.out_len > 0))
        .into_iter()
        .cloned()
        .collect::<Vec<HidColl>>();
    if colls.is_empty() {
        return;
    }

    // FFC0 first; interface 3 is split into two collections.
    colls.sort_by_key(|c| {
        if c.page == 0xFFC0 {
            0
        } else if c.page >= 0xFF00 {
            1
        } else {
            2
        }
    });

    let mut handles = Vec::new();
    for coll in &colls {
        if let Some(dev) = HidDev::open(coll) {
            dev.flush();
            handles.push(dev);
        }
    }

    let mut sent = false;
    for dev in &handles {
        if dev.coll().page >= 0xFF00 && dev.coll().out_len > 0 {
            let mut request = [0u8; 64];
            request[0] = 0x01;
            request[1] = 0xB0;
            if dev.write(&request, 500) {
                sent = true;
                break;
            }
        }
    }
    if !sent {
        return;
    }

    let mut level = None;
    let mut power = None;
    let mut charging = false;
    let deadline = tick_ms().saturating_add(1000);
    while tick_ms() < deadline && (level.is_none() || power.is_none()) {
        for dev in &handles {
            let Some(report) = dev.read(30) else {
                continue;
            };
            if report.len() < 5 {
                continue;
            }
            if report.len() > 15
                && report.get(0) == Some(&0x01)
                && report.get(1) == Some(&0xB0)
            {
                if let Some(&value) = report.get(6) {
                    if value <= 100 {
                        level = Some(value);
                    }
                }
                charging = report.get(15) == Some(&0x02);
                power = report.get(14).copied();
            } else if report.get(0) == Some(&0x07)
                && report.get(1) == Some(&0xB7)
                && report.get(2).is_some_and(|&value| value <= 100)
            {
                level = report.get(2).copied();
                charging = report.get(4) == Some(&0x02);
            } else if report.get(0) == Some(&0x07) && report.get(1) == Some(&0xB5) {
                power = report.get(4).copied();
            }
        }
        if power == Some(0x01) {
            break; // Headset off.
        }
    }

    if power == Some(0x01) {
        return;
    }
    let Some(level) = level else {
        return;
    };

    let mut status = DeviceStatus::new(
        "steelseries:2244",
        "SteelSeries Arctis Nova Elite",
        "Base station",
        DeviceKind::Headset,
    );
    status.percent = Some(level);
    status.charging = charging || power == Some(0x02);
    ctx.add(status, VID, PID);
}

// Arctis Nova Pro Omni uses the same request but interprets the status block
// differently. The original hardware path was untested.
pub fn poll_steelseries_omni(ctx: &mut PollContext) {
    for pid in [0x2290u16, 0x2270u16] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |c| {
                c.page == 0xFFC0 && c.usage == 0x0001 && c.out_len > 0
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();
            let mut request = [0u8; 64];
            request[0] = 0x01;
            request[1] = 0xB0;
            if !dev.write(&request, 500) {
                continue;
            }

            let deadline = tick_ms().saturating_add(1000);
            let mut answer = None;
            loop {
                let remaining = deadline.saturating_sub(tick_ms());
                if remaining == 0 {
                    break;
                }
                let Some(report) = dev.read(remaining.min(u32::MAX as u64) as u32) else {
                    break;
                };
                if report.len() >= 17
                    && report.get(0) == Some(&0x01)
                    && report.get(1) == Some(&0xB0)
                {
                    answer = Some(report);
                    break;
                }
            }
            let Some(report) = answer else {
                continue;
            };

            let mut status = DeviceStatus::new(
                &format!("steelseries:{}", hex4(pid)),
                "SteelSeries Arctis Nova Pro Omni",
                "Base station",
                DeviceKind::Headset,
            );
            status.connected =
                report.get(14) == Some(&0x08) && report.get(15) != Some(&0x01);
            status.charging = report.get(15) == Some(&0x02);
            if status.connected {
                status.percent = report
                    .get(6)
                    .map(|&value| if value >= 99 { 100 } else { value });
            }
            ctx.add(status, VID, pid);
            break;
        }
    }
}
