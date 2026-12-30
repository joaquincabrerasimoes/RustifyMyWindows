// ATK / VXE NearLink mice use BITMOUSE on FF05:0001. The 373B:1216 dongle
// has no 17-byte report 08 collection for the Kysona protocol.
// Protocol references: github.com/HeyOkay/HaloBattery PR #350 and
// github.com/qwr79/mouse-battery.
//
// ATK Zero uses the same framing, but its cable uses target 00 and its
// receivers use target 01. Only status 00 is a fresh Zero reply.
// Reference: github.com/Fan4Metal/mouse_tray/blob/master/mouse_tray/drivers/chipset/nordic54.py
//
// The 373B:1178 Holtek receiver uses GetConfigData (0x82) on FF10:0001.
// Reference: ATK HUB 3.2.33, v3-hub.atkgear.com.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x373B;
const NANO_DONGLE: u16 = 0x1216;
const R1_SE_PLUS_DONGLE: u16 = 0x133F;
const NK_CABLE: u16 = 0x124C;
const NANO_8K_DONGLE: u16 = 0x1178;
const ZERO_CABLE: u16 = 0x1154;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BitmouseLink {
    NearLink,
    ZeroCable,
    ZeroReceiver,
}

fn query(dev: &HidDev, command: u8, link: BitmouseLink) -> Option<u8> {
    let zero = link != BitmouseLink::NearLink;
    let mut request = [0_u8; 64];
    request[0] = 0x08;
    request[2] = 0x72;
    request[3] = 0x02;
    request[5] = if link == BitmouseLink::ZeroCable { 0x00 } else { 0x01 };
    request[6] = command;
    request[7] = 0x01;

    let checksum: u32 = request[2..].iter().map(|&byte| u32::from(byte)).sum();
    request[1] = if zero { 0x7D } else { checksum as u8 };

    dev.flush();
    let mut deadline = tick_ms().saturating_add(500);
    if !dev.write(&request, 500) {
        return None;
    }
    if !zero {
        // Retain the NearLink reply window after the write.
        deadline = tick_ms().saturating_add(700);
    }

    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }
        let reply = dev.read(remaining.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 8
            || reply.get(0) != Some(&0x08)
            || reply.get(1) != Some(&0x72)
        {
            continue;
        }
        if reply.get(5) != Some(&command)
            || (zero && reply.get(6) != Some(&0x01))
        {
            continue;
        }
        if (zero && reply.get(2) != Some(&0x00))
            || (!zero && reply.get(2) == Some(&0xFF))
        {
            return None;
        }
        return reply.get(7).copied();
    }
}

pub fn bitmouse_query(dev: &HidDev, command: u8) -> Option<u8> {
    query(dev, command, BitmouseLink::NearLink)
}

fn zero_collections(ctx: &PollContext, pid: u16) -> Vec<HidColl> {
    ctx.find(VID, pid, |coll| {
        coll.page == 0xFF05
            && coll.usage == 0x0001
            && coll.out_len == 64
            && coll.in_len == 64
    })
    .into_iter()
    .cloned()
    .collect()
}

fn poll_zero(ctx: &mut PollContext) {
    let mut reported = false;
    // Prefer the cable for a fresh reading while charging. Both links use
    // the same battery history.
    for pid in [ZERO_CABLE, 0x124F, 0x1155] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        for coll in zero_collections(ctx, pid) {
            // Keep older Kysona frames off this collection, even when asleep.
            ctx.claim(VID, pid);
            if reported {
                break;
            }
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };

            let wired = pid == ZERO_CABLE;
            let link = if wired {
                BitmouseLink::ZeroCable
            } else {
                BitmouseLink::ZeroReceiver
            };
            let Some(level) = query(&dev, 0x07, link).filter(|&level| level <= 100) else {
                continue;
            };

            let mut status = DeviceStatus::new(
                &format!("atkzero:{}", hex4(ZERO_CABLE)),
                "ATK Zero",
                if wired { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            status.grace_sec = 1800;
            status.percent = Some(level);
            status.charging = wired && query(&dev, 0x08, link) == Some(0x02);
            ctx.add(status, VID, pid);
            reported = true;
            break;
        }
    }
}

// GetConfigData is a feature report 0 request. Other input reports, such as
// DPI and rate notifications, are skipped.
fn query_nano_8k_config(dev: &HidDev) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.set_feature(&[0x00, 0x82]) {
        return None;
    }
    let deadline = tick_ms().saturating_add(700);
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }
        let reply = dev.read(remaining.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 10 {
            return None;
        }
        if reply.first() == Some(&0x82) {
            return Some(reply);
        }
    }
}

fn poll_nano_8k(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, NANO_8K_DONGLE) {
        return;
    }
    let collections: Vec<HidColl> = ctx
        .find(VID, NANO_8K_DONGLE, |coll| {
            coll.page == 0xFF10
                && coll.usage == 0x0001
                && coll.feat_len >= 9
                && coll.in_len >= 11
        })
        .into_iter()
        .cloned()
        .collect();

    for coll in collections {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        let Some(reply) = query_nano_8k_config(&dev) else {
            continue;
        };
        let Some((&battery, &link)) = reply.get(8).zip(reply.get(9)) else {
            continue;
        };

        // This reply identifies the protocol even when no mouse is linked.
        if link == 0 {
            ctx.claim(VID, NANO_8K_DONGLE);
            return;
        }
        let level = battery & 0x7F;
        if !(1..=100).contains(&level) {
            ctx.claim(VID, NANO_8K_DONGLE);
            return;
        }

        let mut status = DeviceStatus::new(
            &format!("atknano8k:{}", hex4(NANO_8K_DONGLE)),
            "ATK 8K Nano mouse",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        status.grace_sec = 1800;
        status.percent = Some(level);
        status.charging = battery & 0x80 != 0;
        ctx.add(status, VID, NANO_8K_DONGLE);
        return;
    }
}

// True when the receiver answered, including when its mouse is asleep or
// unpaired. The caller can retain the last value when `asleep` is set.
pub fn holtek_query_battery(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    let Some(reply) = query_nano_8k_config(dev) else {
        return false;
    };
    let Some((&battery, &link)) = reply.get(8).zip(reply.get(9)) else {
        return false;
    };
    if link == 0 {
        status.asleep = true;
        return true;
    }
    let level = battery & 0x7F;
    if !(1..=100).contains(&level) {
        return false;
    }
    status.percent = Some(level);
    status.charging = battery & 0x80 != 0;
    true
}

pub fn poll_atk_bitmouse(ctx: &mut PollContext) {
    poll_zero(ctx);
    poll_nano_8k(ctx);

    // Try the cable first so an idle dongle cannot provide a stale reading.
    // Cable and dongle readings share the dongle's key.
    for pid in [NK_CABLE, NANO_DONGLE, R1_SE_PLUS_DONGLE] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let wired = pid == NK_CABLE;
        let collections: Vec<HidColl> = ctx
            .find(VID, pid, |coll| {
                coll.page == 0xFF05
                    && coll.usage == 0x0001
                    && coll.out_len >= 64
                    && coll.in_len >= 8
            })
            .into_iter()
            .cloned()
            .collect();

        let mut added = false;
        for coll in collections {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let Some(level) = bitmouse_query(&dev, 0x07)
                .filter(|&level| (1..=100).contains(&level))
            else {
                continue;
            };

            let product = if wired {
                hid::hid_product(&coll)
            } else if pid == R1_SE_PLUS_DONGLE {
                "VXE R1 SE Plus".to_string()
            } else {
                String::new()
            };
            let name = if product.is_empty() {
                "ATK / VXE NK mouse"
            } else {
                &product
            };
            let mut status = DeviceStatus::new(
                &format!("atknk:{}", hex4(if wired { NANO_DONGLE } else { pid })),
                name,
                if wired { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            // The dongle stops answering while the mouse sleeps.
            status.grace_sec = 1800;
            status.percent = Some(level);
            status.charging = wired || bitmouse_query(&dev, 0x0F) == Some(1);
            ctx.add(status, VID, pid);
            added = true;
            break;
        }
        if added && wired {
            ctx.claim(VID, NANO_DONGLE);
        }
    }
}
