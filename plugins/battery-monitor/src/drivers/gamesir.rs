// GameSir Nova protocol references: github.com/WWWyyy452/GamesirBatteryTray
// and github.com/AJAY0406/Gamesir-Nova-2-Lite-Battery-Detection (both MIT).
// Cyclone 2 protocol reference: github.com/vdemonchy/cyclone2-linux.
// The queries below are the read-only requests used by the original driver.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x3537;

fn is_nova(pid: u16) -> bool {
    matches!(pid, 0x1098 | 0x100F | 0x1040)
}

fn is_nova_bit7(pid: u16) -> bool {
    matches!(pid, 0x1141 | 0x10BD | 0x105A | 0x10BE)
}

fn is_nova_cable(pid: u16) -> bool {
    matches!(pid, 0x100F | 0x1141 | 0x105A)
}

fn nova_name(pid: u16) -> &'static str {
    if matches!(pid, 0x1141 | 0x10BD) {
        "GameSir Nova Vision"
    } else if matches!(pid, 0x105A | 0x10BE) {
        "GameSir T3XS"
    } else {
        "GameSir Nova"
    }
}

fn is_cyclone3(pid: u16) -> bool {
    matches!(pid, 0x10ED | 0x10EF | 0x10E8 | 0x10E9)
}

fn is_g7_pro_8k(pid: u16) -> bool {
    matches!(pid, 0x10C5 | 0x10C6 | 0x10B8)
}

fn is_g7_pro(pid: u16) -> bool {
    matches!(pid, 0x1022 | 0x6700 | 0x6701)
}

fn collections_for(
    ctx: &PollContext,
    vid: u16,
    pid: u16,
    predicate: impl Fn(&HidColl) -> bool,
) -> Vec<HidColl> {
    ctx.find(vid, pid, predicate)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>()
}

fn poll_cyclone3(ctx: &mut PollContext, vid: u16, pid: u16) {
    let collections = collections_for(ctx, vid, pid, |coll| {
        coll.page == 0xFF7A && coll.out_len >= 6 && coll.in_len >= 36
    });

    for coll in collections {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        dev.flush();
        if !dev.write(&[0x00, 0x20, 0x00, 0x04, 0x24], 500) {
            continue;
        }

        let end = tick_ms().saturating_add(800);
        let mut reading = None;
        while tick_ms() < end {
            let Some(response) = dev.read(200) else {
                continue;
            };
            if response.len() < 35 {
                continue;
            }
            if response.get(0) == Some(&0x20)
                && response.get(1) == Some(&0x00)
                && response.get(2) == Some(&0x23)
            {
                if let (Some(&percent), Some(&power)) = (response.get(21), response.get(22)) {
                    if percent <= 100 {
                        reading = Some((percent, power));
                        break;
                    }
                }
            }
        }

        let Some((percent, power)) = reading else {
            continue;
        };
        let key = format!("gamesir:{}", hex4(pid));
        let name = if matches!(pid, 0x10E8 | 0x10E9) {
            "GameSir N3S"
        } else {
            "GameSir Cyclone 3"
        };
        let mut status =
            DeviceStatus::new(&key, name, "2.4 GHz receiver or USB", DeviceKind::Gamepad);
        status.percent = Some(percent);
        status.charging = power == 1;
        ctx.add(status, vid, pid);
        break;
    }
}

pub fn poll_gamesir(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        let bit7 = is_nova_bit7(pid);
        if !is_nova(pid) && !bit7 {
            continue;
        }

        let collections = collections_for(ctx, vid, pid, |coll| {
            coll.page == 0xFF7A && coll.out_len >= 3
        });
        for coll in collections {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();
            if !dev.write(&[0x00, 0x01, 0x01], 500) {
                continue;
            }

            let end = tick_ms().saturating_add(800);
            let mut raw_level = None;
            while tick_ms() < end {
                let Some(response) = dev.read(200) else {
                    continue;
                };
                if response.len() < 19 || response.first() != Some(&0x01) {
                    continue; // Skip F4 00 state frames and other reports.
                }
                raw_level = response.get(18).copied();
                break;
            }

            let Some(raw_level) = raw_level else {
                continue;
            };
            let level = if bit7 { raw_level & 0x7F } else { raw_level };
            if level > 100 && (bit7 || level != 0xFF) {
                continue;
            }

            let key = format!("gamesir:{}", hex4(pid));
            let via = if is_nova_cable(pid) {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, nova_name(pid), via, DeviceKind::Gamepad);
            if bit7 {
                status.percent = Some(level);
                status.charging = raw_level & 0x80 != 0;
            } else if level == 0xFF {
                status.charging = true; // Keep the last known percentage.
            } else {
                status.percent = Some(level);
            }
            ctx.add(status, vid, pid);
            break;
        }
    }
}

pub fn poll_gamesir_cyclone(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        if is_cyclone3(pid) {
            poll_cyclone3(ctx, vid, pid);
            continue;
        }

        let g7 = is_g7_pro_8k(pid) || is_g7_pro(pid);
        if pid != 0x100B && !g7 {
            continue;
        }

        let collections = collections_for(ctx, vid, pid, |coll| {
            coll.page == 0xFFF0
                && coll.usage == 0x0040
                && coll.out_len >= 3
                && coll.in_len >= 37
        });
        for coll in collections {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();
            let command = if g7 { 0xF2 } else { 0x03 };
            if !dev.write(&[0x0F, command], 500) {
                continue;
            }

            let end = tick_ms().saturating_add(1500);
            let mut reading = None;
            while tick_ms() < end {
                let Some(response) = dev.read(200) else {
                    continue;
                };
                if response.len() < 37 || response.first() != Some(&0x12) {
                    continue; // Event reports with ID 0x10 carry no battery.
                }
                let (Some(&power), Some(&percent)) = (response.get(35), response.get(36))
                else {
                    continue;
                };
                if percent > 100 || (g7 && !response.iter().skip(1).any(|&byte| byte != 0)) {
                    continue;
                }
                reading = Some((percent, power));
                break;
            }

            let Some((percent, power)) = reading else {
                continue;
            };
            let key = format!("gamesir:{}", hex4(pid));
            let name = if is_g7_pro(pid) {
                "GameSir G7 Pro"
            } else if g7 {
                "GameSir G7 Pro 8K"
            } else {
                "GameSir Cyclone 2"
            };
            let via = if g7 && !is_g7_pro(pid) {
                if pid == 0x10C5 {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                }
            } else {
                "2.4 GHz receiver or USB"
            };
            let mut status = DeviceStatus::new(&key, name, via, DeviceKind::Gamepad);
            status.percent = Some(percent);
            status.charging = if g7 { power & 1 != 0 } else { power == 1 };
            ctx.add(status, vid, pid);
            break;
        }
    }
}
