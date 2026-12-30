// Sony DualShock 4, DualSense and DualSense Edge, over USB or Bluetooth.
// Bluetooth pads initially send reduced reports without battery data. Reading
// calibration feature report 05 switches them to full reports for every program;
// this is off by default because some programs expect the reduced reports.
// Nothing is written to the controller.
// Layout reference: Linux drivers/hid/hid-playstation.c.
use std::sync::atomic::{AtomicBool, Ordering};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, tick_ms};

static BT_FULL_REPORTS: AtomicBool = AtomicBool::new(false);

fn is_ds4(pid: u16) -> bool {
    matches!(pid, 0x05C4 | 0x09CC | 0x0BA0)
}

fn is_dualsense(pid: u16) -> bool {
    matches!(pid, 0x0CE6 | 0x0DF2)
}

// A zero-access handle avoids requiring write access or conflicting with apps.
fn enable_bt_full_reports(c: &HidColl) -> bool {
    HidDev::open_feature_only(c)
        .and_then(|feat| feat.get_feature(0x05))
        .is_some()
}

fn try_switch(c: &HidColl, d: &HidDev, allow: bool, switched: &mut bool) -> bool {
    if *switched || !allow {
        return false;
    }
    *switched = true;
    if !enable_bt_full_reports(c) {
        return false;
    }
    d.flush();
    true
}

pub fn poll_playstation(ctx: &mut PollContext) {
    let colls = ctx.colls.clone();
    for c in colls {
        if c.vid != 0x054C || !(is_ds4(c.pid) || is_dualsense(c.pid)) {
            continue;
        }
        if c.page != 0x01 || c.usage != 0x05 {
            continue; // Gamepad collection.
        }

        let bt = c.in_len > 64;
        let mut percent = None;
        let mut charging = false;
        let mut found = false;
        let connected = !(bt && c.bt_disconnected);

        if connected {
            let Some(d) = HidDev::open_read_only(&c) else {
                continue;
            };
            let allow_switch = bt && BT_FULL_REPORTS.load(Ordering::Relaxed);
            let mut switched = false;
            let mut end = tick_ms().saturating_add(if allow_switch { 200 } else { 500 });

            while !found {
                let left = end.saturating_sub(tick_ms());
                if left == 0 {
                    if try_switch(&c, &d, allow_switch, &mut switched) {
                        end = tick_ms().saturating_add(500);
                        continue;
                    }
                    break;
                }

                let Some(r) = d.read(left.min(100) as u32) else {
                    continue;
                };
                if r.len() < 10 {
                    continue;
                }
                let report = r[0];

                if is_ds4(c.pid) {
                    if report == 0x01 && bt {
                        if try_switch(&c, &d, allow_switch, &mut switched) {
                            end = tick_ms().saturating_add(500);
                        }
                        continue;
                    }
                    let at = match report {
                        0x01 => 30,
                        0x11 => 32,
                        _ => continue,
                    };
                    let Some(&battery) = r.get(at) else {
                        continue;
                    };
                    let level = i32::from(battery & 0x0F);
                    let cable = battery & 0x10 != 0;
                    if c.pid == 0x0BA0 && battery == 0 {
                        break; // Wireless adapter without a controller.
                    }
                    percent = Some(if cable {
                        if level >= 11 {
                            100
                        } else {
                            clamp100(level * 10)
                        }
                    } else {
                        clamp100(level * 10 + 5)
                    });
                    charging = cable && level < 11;

                    // A real USB DS4 sets the cable bit. Dongles emulating one
                    // can leave this entire byte zero, giving a false 5%.
                    if !bt && c.pid != 0x0BA0 && !cable {
                        percent = None;
                        charging = false;
                    }
                    found = true;
                } else {
                    if report == 0x01 && bt {
                        if try_switch(&c, &d, allow_switch, &mut switched) {
                            end = tick_ms().saturating_add(500);
                        }
                        continue;
                    }
                    let at = match report {
                        0x01 => 53,
                        0x31 => 54,
                        _ => continue,
                    };
                    let Some(&battery) = r.get(at) else {
                        continue;
                    };
                    let level = i32::from(battery & 0x0F);
                    let state = battery >> 4;
                    percent = Some(clamp100(level * 10 + 5));
                    charging = state == 0x1;
                    if state == 0x2 {
                        percent = Some(100);
                        charging = true;
                    }
                    found = true;
                }
            }
            if !found && !bt {
                continue;
            }
        }

        let mut hash = 2166136261u32;
        for &ch in &c.path {
            hash ^= u32::from(ch);
            hash = hash.wrapping_mul(16777619);
        }
        let name = if is_ds4(c.pid) {
            "DualShock 4"
        } else if c.pid == 0x0DF2 {
            "DualSense Edge"
        } else {
            "DualSense"
        };
        let via = if bt {
            "Bluetooth"
        } else if c.pid == 0x0BA0 {
            "Wireless adapter"
        } else {
            "USB cable"
        };
        let mut s = DeviceStatus::new(
            &format!("ps:{}:{hash}", hex4(c.pid)),
            name,
            via,
            DeviceKind::Gamepad,
        );
        s.percent = percent;
        s.charging = charging;
        s.connected = connected;
        if connected && !found {
            s.note = tr!("Battery level appears while Steam or a game uses the controller").to_string();
        }
        ctx.out.push(s);
        ctx.claim(c.vid, c.pid);
    }
}
