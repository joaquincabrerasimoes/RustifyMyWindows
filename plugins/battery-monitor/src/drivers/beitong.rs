// BEITONG KP20, KP40D, KP70, and KP40 battery reports.
// Protocol: reverse engineered from BEITONG iControl 1.0.5 (kp20.js, kp40d.js)
// and BTP-KP20 USB traffic. KP70 behavior was measured by a user and is also
// described in nekotail.moe's "betop-kp70-nte-protocol".
//
// The receiver answers without iControl's config mode. Do not send a ping or
// mode change. KP40B may answer only while the pad is awake.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x20BC;
const ALT_VID: u16 = 0x20DD;
const KP20_DONGLE: u16 = 0x5128;
const KP40D_DONGLE: u16 = 0x515C;
const KP70_DONGLE: u16 = 0x5130;
const KP40B_DONGLE: u16 = 0x5146;
const KP40B_CABLE: u16 = 0x5145;
const REPORT_ID: u8 = 0x02;
const GET_BASE_INFO: u8 = 0x15; // Command 5 (status), sub-command 1 (base info).
const NIBBLE: [u8; 16] = [
    0x0, 0xA, 0x6, 0xF, 0x1, 0xC, 0x2, 0x9,
    0xE, 0x3, 0x7, 0xD, 0x4, 0xB, 0x5, 0x8,
];

// Entries exist only for receivers whose pad answered during this session.
// An awake KP40B gets the long deadline; a switched-off one gets the short one.
static ANSWERING: OnceLock<Mutex<BTreeMap<u16, bool>>> = OnceLock::new();

fn answering() -> &'static Mutex<BTreeMap<u16, bool>> {
    ANSWERING.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn enc(value: u8) -> u8 {
    (NIBBLE[usize::from(value >> 4)] << 4) | ((value & 0x0F) ^ 0x08)
}

fn dec(value: u8) -> u8 {
    let mut high = 0;
    for index in 0..16u8 {
        if NIBBLE[usize::from(index)] == value >> 4 {
            high = index;
        }
    }
    (high << 4) | ((value & 0x0F) ^ 0x08)
}

fn receiver_name(pid: u16) -> Option<&'static str> {
    match pid {
        KP20_DONGLE => Some("BEITONG KP20"),
        KP40D_DONGLE => Some("BEITONG KP40D"),
        KP70_DONGLE => Some("BEITONG KP70"),
        KP40B_DONGLE | KP40B_CABLE => Some("BEITONG KP40"),
        _ => None,
    }
}

pub fn poll_beitong(ctx: &mut PollContext) {
    let mut products = ctx.products(VID);
    // 20DD:5130 is the KP70 dongle starting up and does not answer.
    products.extend(
        ctx.products(ALT_VID)
            .into_iter()
            .filter(|&(_, pid)| pid == KP40B_DONGLE || pid == KP40B_CABLE),
    );

    for (vid, pid) in products {
        let Some(name) = receiver_name(pid) else {
            continue;
        };

        let colls = ctx
            .find(vid, pid, |coll| {
                coll.page == 0x00FF
                    && coll.usage == 0x0003
                    && coll.out_len >= 3
                    && coll.in_len >= 5
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };

            let plain = pid == KP70_DONGLE;
            let kp40b = pid == KP40B_DONGLE || pid == KP40B_CABLE;
            let previous_answer = {
                let state = answering().lock().unwrap_or_else(|p| p.into_inner());
                state.get(&pid).copied()
            };

            // One absolute deadline. KP40B requests repeat within it;
            // unrelated frames never extend it.
            let deadline = tick_ms().saturating_add(
                if kp40b && previous_answer == Some(true) {
                    3000
                } else {
                    800
                },
            );
            let mut reply = Vec::new();
            let mut found = false;

            loop {
                dev.flush();
                let command = if plain {
                    GET_BASE_INFO
                } else {
                    enc(GET_BASE_INFO)
                };
                if !dev.write(&[REPORT_ID, command], 500) {
                    break;
                }

                let window = if kp40b {
                    deadline.min(tick_ms().saturating_add(700))
                } else {
                    deadline
                };

                while !found && window > tick_ms() {
                    let Some(frame) = dev.read(if kp40b { 150 } else { 200 }) else {
                        continue;
                    };
                    if frame.len() < 5 {
                        continue;
                    }

                    let command_matches = frame.get(1).copied().is_some_and(|byte| {
                        (if plain { byte } else { dec(byte) }) == GET_BASE_INFO
                    });
                    let not_request_echo = !plain
                        || frame
                            .get(2..)
                            .is_some_and(|payload| payload.iter().any(|&byte| byte != 0));

                    if frame.first().copied() == Some(REPORT_ID)
                        && command_matches
                        && not_request_echo
                    {
                        reply = frame;
                        found = true;
                    }
                }

                if found || deadline <= tick_ms() {
                    break;
                }
            }

            if found || previous_answer.is_some() {
                let mut state = answering().lock().unwrap_or_else(|p| p.into_inner());
                state.insert(pid, found);
            }

            let key = format!("beitong:{}", hex4(pid));
            let mut status = DeviceStatus::new(
                &key,
                name,
                if pid == KP40B_CABLE {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                },
                DeviceKind::Gamepad,
            );

            if !found {
                // The receiver stays enumerated while the pad is off. A pad
                // previously read stays listed at its last historical level.
                if previous_answer.is_none() && !ctx.seen_before(&key) {
                    continue;
                }
                status.asleep = true;
                status.show_last_battery_offline = true;
                ctx.add(status, vid, pid);
                break;
            }

            let Some(level_byte) = reply.get(2).copied() else {
                continue;
            };
            let level = if plain {
                level_byte
            } else {
                dec(level_byte)
            };
            if level > 100 {
                continue;
            }
            status.percent = Some(level);

            let Some(charge_byte) = reply.get(4).copied() else {
                continue;
            };
            let mut charge = if plain {
                charge_byte
            } else {
                dec(charge_byte)
            };
            if pid == KP40D_DONGLE || kp40b || plain {
                // kp40d.js and kp40b.js keep only the low nibble.
                charge &= 0x0F;
            }
            status.charging = charge == 1;

            ctx.add(status, vid, pid);
            break;
        }
    }
}
