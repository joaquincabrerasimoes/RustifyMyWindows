// MCHOSE wireless mice on 5253 receivers and cables, selected 3837 Realtek ODM
// products, the A5 V2 Ultra cable, and the named A5 Ultra / G3 Mouse product.
// Protocol: github.com/alexfrih/mchose-linux, PROTOCOL.md, recovered from M HUB.
// Short report 11 is documented by HaloBattery (MIT) and MouseDock (MIT).
// The A5 Ultra variant is documented by battery-hub and myfinder captures.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, sleep_ms};

const VID: u16 = 0x5253;
const REALTEK_VID: u16 = 0x3837;
const REALTEK_PIDS: [u16; 9] = [
    0x100C, 0x100B, 0x100A, 0x1009, 0x1001, 0x1012, 0x4011, 0x4021, 0x4010,
];
const CABLE_VID: u16 = 0x41E4;
const CABLE_PIDS: [u16; 2] = [0x1101, 0x1102];
const A5_RECEIVER: u16 = 0x100C;
const A5_ULTRA_VID: u16 = 0x0BDA;
const A5_ULTRA_PID: u16 = 0x4762;
const CMD_STATUS: u8 = 0x06;
const REPORTS: [u8; 2] = [0x12, 0x11];

fn is_realtek_cable(vid: u16, pid: u16) -> bool {
    vid == REALTEK_VID && (pid & 0xFF00) == 0x4000
}

fn is_a5_ultra(vid: u16, pid: u16) -> bool {
    vid == A5_ULTRA_VID && pid == A5_ULTRA_PID
}

// 1: status; 0: valid empty echo from an asleep mouse; -1: invalid reply.
fn parse_status(
    reply: &[u8],
    report: u8,
    vid: u16,
    pid: u16,
    level: &mut u8,
    charging: &mut u8,
    flags: &mut u8,
) -> i8 {
    if reply.len() < 13
        || reply.first() != Some(&report)
        || reply.get(1) != Some(&(CMD_STATUS ^ 0xFF))
    {
        return -1;
    }

    let mut payload = [0u8; 11];
    for (dst, src) in payload.iter_mut().zip(reply[2..13].iter()) {
        *dst = *src ^ 0xFF;
    }
    if payload.iter().all(|&byte| byte == 0) {
        return 0;
    }

    let paired_vid = u16::from_le_bytes([payload[0], payload[1]]);
    let model = u16::from_le_bytes([payload[2], payload[3]]);
    if is_a5_ultra(vid, pid) {
        if (paired_vid != 0x0001 && paired_vid != 0x0BDA)
            || model != A5_ULTRA_PID
            || payload[9] > 100
        {
            return -1;
        }
        if payload[9] == 0 {
            return 0;
        }
    } else {
        // The L7 Ultra+ reports 3837:4016 through the shared 5253:1020 receiver.
        let l7_ultra_plus =
            vid == VID && pid == 0x1020 && paired_vid == REALTEK_VID && model == 0x4016;
        if paired_vid != vid
            && !(vid == REALTEK_VID && paired_vid == CABLE_VID)
            && !l7_ultra_plus
        {
            return -1;
        }
    }

    *level = payload[9];
    *charging = payload[10];
    *flags = payload[8];
    if *level <= 100 { 1 } else { -1 }
}

fn poll_product(ctx: &mut PollContext, vid: u16, pid: u16) {
    let colls: Vec<HidColl> = ctx
        .find(vid, pid, |c| {
            c.page == 0xFF01 && c.usage == 0x0001 && c.feat_len >= 65
        })
        .into_iter()
        .cloned()
        .collect();

    for coll in colls {
        let cable = vid == CABLE_VID;
        if cable && hid::hid_product(&coll) != "MCHOSE A5 V2 Ultra" {
            continue;
        }
        let Some(dev) = HidDev::open_feature_only(&coll) else {
            continue;
        };

        let mut state = -1i8;
        let mut level = 0u8;
        let mut charging = 0u8;
        let mut flags = 0u8;
        for report in REPORTS {
            if is_a5_ultra(vid, pid) && report != 0x11 {
                continue;
            }
            // Every payload byte, including zero padding, is inverted.
            let mut request = vec![0xFF; usize::from(coll.feat_len)];
            request[0] = report;
            request[1] = CMD_STATUS ^ 0xFF;
            for attempt in 0..5 {
                if state == 1 {
                    break;
                }
                if attempt != 0 {
                    sleep_ms(100);
                }
                if !dev.set_feature(&request) {
                    break;
                }
                sleep_ms(120);
                let Some(reply) = dev.get_feature(report) else {
                    continue;
                };
                let parsed = parse_status(
                    &reply,
                    report,
                    vid,
                    pid,
                    &mut level,
                    &mut charging,
                    &mut flags,
                );
                state = state.max(parsed);
            }
            if state == 1 || (!cable && state == 0) {
                break;
            }
        }
        if state < 0 || (cable && state == 0) {
            continue;
        }

        let name = hid::hid_product(&coll);
        let name = if name.is_empty() {
            "MCHOSE mouse".to_string()
        } else {
            name
        };
        let mut status = DeviceStatus::new(
            &format!("mchose:{}", hex4(if cable { A5_RECEIVER } else { pid })),
            &name,
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        if state == 1 {
            status.percent = Some(clamp100(i32::from(level)));
            status.charging = charging != 0;
            if cable || is_realtek_cable(vid, pid) || (flags == 0 && charging != 0) {
                status.via = "USB cable".to_string();
            }
        } else {
            status.asleep = true;
        }
        ctx.add(status, vid, pid);
        break;
    }
}

pub fn poll_mchose(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        poll_product(ctx, vid, pid);
    }

    for pid in CABLE_PIDS {
        if ctx.is_claimed(CABLE_VID, pid) {
            continue;
        }
        poll_product(ctx, CABLE_VID, pid);
        if ctx.is_claimed(CABLE_VID, pid) {
            ctx.claim(REALTEK_VID, A5_RECEIVER);
        }
    }

    for pid in REALTEK_PIDS {
        if !ctx.is_claimed(REALTEK_VID, pid) {
            poll_product(ctx, REALTEK_VID, pid);
        }
    }

    if !ctx.is_claimed(A5_ULTRA_VID, A5_ULTRA_PID) {
        let first = ctx
            .find(A5_ULTRA_VID, A5_ULTRA_PID, |_| true)
            .into_iter()
            .next()
            .cloned();
        if let Some(coll) = first {
            let name = hid::hid_product(&coll).to_lowercase();
            let name = name.trim_matches(' ');
            // "G3 Mouse" on this ID answers the same frames, confirmed on hardware.
            if matches!(name, "a5 ultra" | "mchose a5 ultra" | "g3 mouse") {
                poll_product(ctx, A5_ULTRA_VID, A5_ULTRA_PID);
            }
        }
    }
}
