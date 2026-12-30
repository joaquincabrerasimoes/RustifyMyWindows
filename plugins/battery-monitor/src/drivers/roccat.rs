// ROCCAT Syn Max Air protocol captured with USBPcap from ROCCAT Swarm (firmware 1.08).
// Kone Pro Air request from eruption (roccat_kone_pro_air.rs) and OpenMouse
// (docs/roccat-kone-pro-air-testing.md); not confirmed on hardware.
// Kone XP Air protocol from konexp docs/PROTOCOL-XP-AIR.md, confirmed on hardware.
// The Turtle Beach dongle variant was confirmed on hardware (issue #4984).

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const VID: u16 = 0x1E7D;
const SYN_MAX_AIR: u16 = 0x3A3F;

const XP_REPORT_ID: u8 = 0x06;
const XP_CMD_BATTERY: u8 = 0x44;
const XP_OP_READ: u8 = 0x07;
const XP_STATUS_OK: u8 = 0x08;

// Discharging under load: voltage (mV) -> percent, measured on hardware.
const DISCHARGE: [(i32, i32); 20] = [
    (4080, 100),
    (4040, 97),
    (4000, 92),
    (3960, 86),
    (3920, 78),
    (3900, 74),
    (3880, 70),
    (3840, 66),
    (3820, 63),
    (3800, 60),
    (3780, 53),
    (3760, 45),
    (3740, 34),
    (3720, 26),
    (3700, 20),
    (3680, 15),
    (3660, 11),
    (3640, 7),
    (3600, 3),
    (3500, 0),
];

pub fn roccat_syn_percent_from_millivolts(mv: i32) -> u8 {
    if mv >= DISCHARGE[0].0 {
        return DISCHARGE[0].1 as u8;
    }
    if mv <= DISCHARGE[DISCHARGE.len() - 1].0 {
        return DISCHARGE[DISCHARGE.len() - 1].1 as u8;
    }
    for pair in DISCHARGE.windows(2) {
        let (a_mv, a_pct) = pair[0];
        let (b_mv, b_pct) = pair[1];
        if mv <= a_mv && mv >= b_mv {
            return (b_pct + (mv - b_mv) * (a_pct - b_pct) / (a_mv - b_mv)) as u8;
        }
    }
    0
}

// Decodes the tagged status reply, excluding unsolicited E0..E6 event reports.
pub fn roccat_syn_decode(reply: &[u8], status: &mut DeviceStatus) -> bool {
    if reply.len() < 10
        || reply.get(0) != Some(&0x8A)
        || reply.get(1) != Some(&0x83)
        || reply.get(2) != Some(&0x06)
    {
        return false;
    }

    let Some(&level) = reply.get(4) else {
        return false;
    };
    let (Some(&mv_lo), Some(&mv_hi)) = (reply.get(6), reply.get(7)) else {
        return false;
    };
    let level = i32::from(level);
    let mv = i32::from(mv_lo) | (i32::from(mv_hi) << 8);
    let charging = reply.get(10) == Some(&0x01);

    status.kind = DeviceKind::Headset;
    status.millivolts = mv as u16;
    status.charging = charging;
    status.connected = true;
    status.detail = tf!("{0} mV, level {1}/5", mv, level.min(5));

    if charging {
        // Terminal voltage says little while charging: show the device's own coarse level.
        status.percent = None;
        status.full = mv >= 4180;
        status.level_text = if status.full {
            tr!("Full").to_string()
        } else {
            tr!("Charging").to_string()
        };
    } else {
        status.percent = Some(roccat_syn_percent_from_millivolts(mv));
    }
    true
}

// Flushes queued events, sends Swarm's read-only status request, and waits for its tag.
fn query_syn(dev: &HidDev) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(&[0x00, 0x8A, 0x07, 0x06, 0x01], 500) {
        return None;
    }

    let deadline = tick_ms().saturating_add(1500);
    loop {
        let now = tick_ms();
        if now >= deadline {
            return None;
        }
        let reply = dev.read((deadline - now) as u32)?;
        if reply.first() == Some(&0x8A) {
            return Some(reply);
        }
    }
}

// Battery answer: 90 0A 04 00 00 LL. A 90 0A 03 answer means asleep.
fn poll_kone_pro_air(ctx: &mut PollContext) {
    for (pid, page, iface, cable) in [
        (0x2C8E_u16, 0xFF00_u16, -1_i32, false),
        (0x2C92_u16, 0xFF13_u16, 1_i32, true),
    ] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |coll| {
                coll.page == page
                    && (iface < 0 || coll.iface == iface)
                    && coll.in_len == 65
                    && coll.out_len == 65
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(coll) = colls.first() else {
            continue;
        };
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };

        let mut status = DeviceStatus::new(
            "roccat:kone-pro-air",
            "ROCCAT Kone Pro Air",
            if cable { "USB cable" } else { "2.4 GHz receiver" },
            DeviceKind::Mouse,
        );
        status.grace_sec = 1800;
        status.connected = false;

        dev.flush();
        if dev.write(&[0x00, 0x90, 0x0A], 500) {
            let end = tick_ms().saturating_add(600);
            loop {
                let left = end.saturating_sub(tick_ms());
                if left == 0 {
                    break;
                }
                let Some(reply) = dev.read(left as u32) else {
                    break;
                };
                if reply.len() >= 6
                    && reply.get(0) == Some(&0x90)
                    && reply.get(1) == Some(&0x0A)
                    && reply.get(2) == Some(&0x04)
                {
                    if let Some(&level) = reply.get(5) {
                        if (1..=100).contains(&level) {
                            status.percent = Some(level);
                            status.connected = true;
                            status.charging = cable;
                            break;
                        }
                    }
                }
            }
        }

        if !status.connected && cable {
            continue;
        }

        // The mouse on its cable beside its dongle is one entry, shown as charging.
        let mut merged = false;
        for existing in &mut ctx.out {
            if existing.key == status.key {
                if status.connected {
                    *existing = status.clone();
                }
                merged = true;
            }
        }
        if merged {
            ctx.claim(VID, pid);
        } else {
            ctx.add(status, VID, pid);
        }
    }
}

// The 30-byte feature report has no request payload.
fn xp_air_read(dev: &HidDev, target: u8, cmd: u8, op: u8) -> Option<Vec<u8>> {
    let mut request = vec![0_u8; 30];
    request[0] = XP_REPORT_ID;
    request[1] = target;
    request[2] = cmd;
    request[3] = op;
    request[4] = 0;

    dev.flush();
    if !dev.set_feature(&request) {
        return None;
    }
    sleep_ms(90);
    let reply = dev.get_feature(XP_REPORT_ID)?;
    if reply.len() >= 5 && reply.first() == Some(&XP_REPORT_ID) {
        Some(reply)
    } else {
        None
    }
}

fn xp_air_battery(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 8
        || reply.get(0) != Some(&XP_REPORT_ID)
        || reply.get(2) != Some(&XP_CMD_BATTERY)
        || reply.get(3) != Some(&XP_STATUS_OK)
    {
        return None;
    }
    let wired = *reply.get(6)?;
    let level = *reply.get(7)?;
    if wired > 1 || level > 100 {
        return None;
    }
    Some((level, wired == 0))
}

// Read-only half of Swarm's open sequence. Status 00 means busy.
fn xp_air_link(dev: &HidDev) -> bool {
    let mut linked = false;
    for op in [0x04_u8, 0x05_u8] {
        let mut answer = None;
        for _ in 0..20 {
            let Some(reply) = xp_air_read(dev, 0, 0x00, op) else {
                return false;
            };
            if reply.get(3) != Some(&0) {
                answer = Some(reply);
                break;
            }
            sleep_ms(50);
        }
        let Some(reply) = answer else {
            return false;
        };
        if reply.get(3) != Some(&XP_STATUS_OK) {
            return false;
        }
        if op == 0x05 {
            linked = reply.get(13) == Some(&0x01);
        }
    }
    linked
}

// The Turtle Beach feature report may hold an older reply for up to a second.
fn xp_air_read_late(dev: &HidDev, target: u8, cmd: u8, op: u8) -> Option<Vec<u8>> {
    let mut reply = xp_air_read(dev, target, cmd, op)?;
    let end = tick_ms().saturating_add(1000);
    while reply.get(2) != Some(&cmd) || reply.get(3) == Some(&0) {
        if tick_ms() >= end {
            return None;
        }
        sleep_ms(25);
        reply = dev.get_feature(XP_REPORT_ID)?;
        if reply.len() < 5 {
            return None;
        }
    }
    Some(reply)
}

fn poll_kone_xp_air_turtle_beach(ctx: &mut PollContext) {
    const TB_VID: u16 = 0x10F5;
    const TB_PID: u16 = 0x5017;
    if ctx.is_claimed(TB_VID, TB_PID) {
        return;
    }
    let colls = ctx
        .find(TB_VID, TB_PID, |coll| {
            coll.page == 0xFF03 && coll.usage == 0xFF00 && coll.feat_len == 30
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let Some(coll) = colls.first() else {
        return;
    };
    let Some(dev) = HidDev::open(coll).or_else(|| HidDev::open_feature_only(coll)) else {
        return;
    };

    // Swarm's link check, as on the ROCCAT dongle; what it answers is not needed.
    for op in [0x04_u8, 0x05_u8] {
        let _ = xp_air_read_late(&dev, 0, 0x00, op);
    }

    for target in [1_u8, 0_u8] {
        let Some(reply) = xp_air_read_late(&dev, target, XP_CMD_BATTERY, XP_OP_READ) else {
            continue;
        };
        let Some((percent, charging)) = xp_air_battery(&reply) else {
            continue;
        };
        let mut status = DeviceStatus::new(
            "turtlebeach:kone-xp-air",
            "Turtle Beach Kone XP Air",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        status.percent = Some(percent);
        status.charging = charging;
        status.grace_sec = 1800;
        ctx.add(status, TB_VID, TB_PID);
        return;
    }
}

fn poll_kone_xp_air(ctx: &mut PollContext) {
    for (pid, target, cable) in [
        (0x2CB2_u16, 0_u8, true),
        (0x2CB6_u16, 1_u8, false),
    ] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |coll| {
                coll.iface == 2
                    && coll.page == 0xFF03
                    && coll.usage == 0xFF00
                    && coll.feat_len == 30
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(coll) = colls.first() else {
            continue;
        };
        let Some(dev) = HidDev::open(coll).or_else(|| HidDev::open_feature_only(coll)) else {
            continue;
        };
        if !cable && !xp_air_link(&dev) {
            continue;
        }
        let Some(reply) = xp_air_read(&dev, target, XP_CMD_BATTERY, XP_OP_READ) else {
            continue;
        };
        let Some((percent, charging)) = xp_air_battery(&reply) else {
            continue;
        };

        let mut status = DeviceStatus::new(
            "roccat:kone-xp-air",
            "ROCCAT Kone XP Air",
            if cable { "USB cable" } else { "2.4 GHz receiver" },
            DeviceKind::Mouse,
        );
        status.percent = Some(percent);
        status.charging = charging || cable;
        status.grace_sec = 1800;

        // The mouse on its cable beside its dongle is one entry, shown as charging.
        let mut merged = false;
        for existing in &mut ctx.out {
            if existing.key == status.key {
                if cable || !existing.charging {
                    *existing = status.clone();
                }
                merged = true;
            }
        }
        if merged {
            ctx.claim(VID, pid);
        } else {
            ctx.add(status, VID, pid);
        }
    }
}

pub fn poll_roccat(ctx: &mut PollContext) {
    poll_kone_pro_air(ctx);
    poll_kone_xp_air(ctx);
    poll_kone_xp_air_turtle_beach(ctx);

    if ctx.is_claimed(VID, SYN_MAX_AIR) {
        return;
    }
    let colls = ctx
        .find(VID, SYN_MAX_AIR, |coll| {
            coll.page == 0xFF00
                && coll.usage == 0x0001
                && coll.in_len >= 64
                && coll.out_len >= 64
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let Some(coll) = colls.first() else {
        return;
    };

    let mut status = DeviceStatus::new(
        &format!("roccat:{}", hex4(SYN_MAX_AIR)),
        "ROCCAT Syn Max Air",
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );
    status.grace_sec = 60;

    if let Some(dev) = HidDev::open(coll) {
        if let Some(reply) = query_syn(&dev) {
            if roccat_syn_decode(&reply, &mut status) {
                ctx.add(status, VID, SYN_MAX_AIR);
                return;
            }
        }
    }

    // Receiver present, headset switched off or asleep (or Swarm holding the collection).
    status.connected = false;
    ctx.add(status, VID, SYN_MAX_AIR);
}
