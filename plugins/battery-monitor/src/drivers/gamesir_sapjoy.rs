// GameSir Tarantula Pro / NovaPro (Super Nova, T4NPro) battery over the SAPJoy
// device info frame.
//
// Protocol from captured traffic of GameSir's client on a NovaPro and its
// main.js decoder. Confirmed on hardware against GameSir's displayed level.
//
// 3537:103E is shared by the Tarantula Pro and NovaPro receivers, so use the
// product string for the name. 3537:100E is the NovaPro on a cable.

use crate::devices::PollContext;
use crate::drivers::gamesir_sapjoy_protocol::{
    build_device_info_request, decode_device_info, Reading, OUTPUT_REPORT_LEN,
};
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const GAMESIR_VID: u16 = 0x3537;

fn identity(reading: &Reading, pid: u16) -> String {
    // Deduplicate links only when they report the same concrete address.
    if reading.address.iter().all(|&byte| byte == 0)
        || reading.address.iter().all(|&byte| byte == 0xFF)
    {
        return format!("gamesir:{}", hex4(pid));
    }

    let mut key = String::from("gamesir:sapjoy:");
    for byte in reading.address {
        key.push_str(&format!("{byte:02X}"));
    }
    key
}

pub fn poll_gamesir_sapjoy(ctx: &mut PollContext) {
    let first = ctx.out.len();

    // Nova / Nova 2 / Nova 2 Lite and Cyclone 2 use other drivers.
    for pid in [0x100E_u16, 0x103E, 0x1050] {
        if ctx.is_claimed(GAMESIR_VID, pid) {
            continue;
        }

        // The vendor library requires page 0xFFA0. Other pages time out or
        // refuse the write.
        let collections = ctx
            .find(GAMESIR_VID, pid, |coll| {
                coll.page == 0xFFA0
                    && coll.out_len == 32
                    && coll.in_len == 64
                    && coll.feat_len == 0
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();

            let mut request = [0_u8; OUTPUT_REPORT_LEN];
            if !build_device_info_request(&mut request) {
                continue;
            }
            if !dev.write(&request, 500) {
                continue;
            }

            let end = tick_ms().saturating_add(900);
            let mut reading = Reading::default();
            loop {
                let left = end.saturating_sub(tick_ms());
                if left == 0 {
                    break;
                }
                let Some(reply) = dev.read(left.min(200) as u32) else {
                    continue;
                };
                if reply.len() < 15 {
                    continue;
                }
                reading = decode_device_info(&reply);
                if reading.answered {
                    break;
                }
            }
            if !reading.answered {
                continue;
            }

            let key = identity(&reading, pid);
            let product = hid::hid_product(&coll);
            let name = if product.is_empty() {
                "GameSir controller"
            } else {
                &product
            };
            let via = if pid == 0x100E {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, name, via, DeviceKind::Gamepad);
            status.charging = reading.charging;
            if !reading.charging {
                status.percent = reading.percent;
            }

            // Cable is visited first when both links report the same address.
            if ctx.out[first..].iter().any(|other| other.key == status.key) {
                ctx.claim(GAMESIR_VID, pid);
            } else {
                ctx.add(status, GAMESIR_VID, pid);
            }
            break;
        }
    }
}
