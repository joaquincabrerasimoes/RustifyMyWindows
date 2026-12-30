// Keychron wireless mice and keyboards. Protocol details are from Keychron's web Launcher
// (launcher.keychron.com) and desktop app. The Nape Pro protocol sources are
// github.com/nvalis/nape_pro, github.com/gtun/KeychronNapeBatteryWidget, and
// github.com/ky0209/NapeBar. The M5 cable behavior is also described by HaloBattery
// (providers/keychron.py), after keychron-battery-dkms.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const VID: u16 = 0x3434;
const LINK_KM: u16 = 0xD026;
const NAPE_USB: u16 = 0x0440;
const NAPE_IN_SLOT: u16 = 0x4004;
const LEGACY_A: u16 = 0xD030;
const LEGACY_C: u16 = 0xD031;
const LEGACY_REPORT: u8 = 0x51;
const LEGACY_STATUS: u8 = 0x06;
const ULTRA_LINK_8K: u16 = 0xD028;
const LINK_KM_MOUSE: u16 = 0xD029;
const M5_CABLE: u16 = 0xD048;
const TURBO_LINK_8K: u16 = 0xD05A;
const G6_HE_8K_CABLE: u16 = 0xD09D;
const ULTRA_RECEIVER_REPORT: u8 = 0xB5;
const ULTRA_MOUSE_REPORT: u8 = 0xB3;
const BM25: u16 = 0xD062;
const M6_D060: u16 = 0xD060;
const M6_IN_SLOT: u16 = 0xD064;

fn ultra_keyboard_name(pid: u16) -> Option<&'static str> {
    match pid {
        0x1260 => Some("Keychron Q6 Ultra 8K"),
        _ => None,
    }
}

fn qmk_keyboard_name(pid: u16) -> &'static str {
    if (0x0A50..=0x0A58).contains(&pid) {
        "Keychron K5 Max"
    } else if (0x0A80..=0x0A85).contains(&pid) {
        "Keychron K8 Max"
    } else {
        "Keychron keyboard"
    }
}

fn le16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes([
        *bytes.get(offset)?,
        *bytes.get(offset + 1)?,
    ]))
}

fn link_query(dev: &HidDev, cmd: u8, timeout_ms: u32) -> Option<Vec<u8>> {
    let mut req = vec![0; 33]; // Report ID 0, then 32 unnumbered bytes.
    req[1] = cmd;
    dev.flush();
    if !dev.write(&req, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(u64::from(timeout_ms));
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 8 {
            return None;
        }
        if reply.first() == Some(&cmd) {
            return Some(reply);
        }
    }
}

fn poll_link_keyboard(ctx: &mut PollContext, vid: u16, pid: u16) {
    if pid == LINK_KM || pid == NAPE_USB || ultra_keyboard_name(pid).is_some() {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(vid, pid, is_raw_hid)
        .into_iter()
        .cloned()
        .collect();
    for coll in colls {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        let receiver_reply = link_query(&dev, 0xB2, 300);
        let via_link = receiver_reply.is_some();
        let kb_pid;
        let reply;
        if let Some(slots_reply) = receiver_reply {
            let slots = usize::from(*slots_reply.get(1).unwrap_or(&0)).min(5);
            let mut found = 0;
            for i in 0..slots {
                let offset = 2 + 5 * i;
                let Some(slot) = slots_reply.get(offset..offset + 5) else {
                    break;
                };
                if le16(slot, 0) == Some(VID) && slot.get(4).copied().unwrap_or(0) != 0 {
                    found = le16(slot, 2).unwrap_or(0);
                    break;
                }
            }
            if found == 0 || ultra_keyboard_name(found).is_some() {
                return;
            }
            kb_pid = found;
            // An idle link may lose the first request while waking; a stray reply can arrive.
            reply = link_query(&dev, 0xA4, 400).or_else(|| link_query(&dev, 0xA4, 400));
            if reply.is_none() {
                return; // Stock firmware has no KC_GET_BATTERY response.
            }
        } else {
            // A keyboard answers B2 with VIA's unhandled FF; ask A4 directly.
            kb_pid = pid;
            reply = link_query(&dev, 0xA4, 400);
        }

        let Some(reply) = reply else {
            continue;
        };
        let Some(percent) = reply.get(1).copied() else {
            return;
        };
        if percent > 100 {
            return;
        }
        let Some(millivolts) = le16(&reply, 2) else {
            return;
        };
        let mut status = DeviceStatus::new(
            &format!("keychron-kb:{}", hex4(kb_pid)),
            qmk_keyboard_name(kb_pid),
            if via_link { "2.4 GHz receiver" } else { "USB cable" },
            DeviceKind::Keyboard,
        );
        status.percent = Some(percent);
        status.millivolts = millivolts;
        status.charging = reply.get(4) == Some(&1); // 0 battery, 1 charging, 2 full.
        ctx.add(status, vid, pid);
        return;
    }
}

// The checksum is byte 63 of the 64-byte payload, excluding the report ID.
fn set_checksum(payload: &mut [u8; 64]) {
    let sum = payload[..63]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    payload[63] = 0xA1u8.wrapping_sub(sum);
}

fn clean_name(name: String) -> String {
    if name.is_empty() || name.contains("Link") || name.contains("Receiver") {
        "Keychron mouse".to_string()
    } else {
        name
    }
}

// Sends [cmd][00][81][sub] and accepts only a reply with matching cmd and sub.
fn query(dev: &HidDev, cmd: u8, sub: u8) -> Option<Vec<u8>> {
    let mut payload = [0u8; 64];
    payload[0] = cmd;
    payload[2] = 0x81;
    payload[3] = sub;
    set_checksum(&mut payload);
    let mut req = Vec::with_capacity(65);
    req.push(0);
    req.extend_from_slice(&payload);
    dev.flush();
    if !dev.write(&req, 500) {
        return None;
    }
    let end = tick_ms().saturating_add(600);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() < 13 {
            return None;
        }
        if reply.first() == Some(&cmd) && reply.get(3) == Some(&sub) {
            return Some(reply);
        }
    }
}

// Raw FF60:0061 channel; unsolicited reports that do not echo the request are skipped.
fn raw_query(dev: &HidDev, cmd: &[u8]) -> Option<Vec<u8>> {
    let mut req = vec![0u8; 33];
    req.get_mut(1..1 + cmd.len())?.copy_from_slice(cmd);
    dev.flush();
    if !dev.write(&req, 500) {
        return None;
    }
    let end = tick_ms().saturating_add(600);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() >= cmd.len() + 2 && reply.get(..cmd.len()) == Some(cmd) {
            return Some(reply);
        }
    }
}

fn is_raw_hid(coll: &HidColl) -> bool {
    coll.page == 0xFF60 && coll.usage == 0x61 && coll.out_len == 33
}

fn poll_nape(ctx: &mut PollContext) {
    for pid in [LINK_KM, NAPE_USB] {
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, is_raw_hid)
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            if pid == LINK_KM {
                // Only query a connected Nape Pro in a receiver slot.
                let Some(slots) = raw_query(&dev, &[0xB2]) else {
                    continue;
                };
                if slots.len() < 17 {
                    continue;
                }
                let mut connected = false;
                for offset in [2, 7, 12] {
                    let slot_pid = slots
                        .get(offset + 2..offset + 4)
                        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]));
                    if slot_pid == Some(NAPE_IN_SLOT) {
                        connected = slots.get(offset + 4) == Some(&1);
                    }
                }
                if !connected {
                    continue;
                }
            }
            let Some(reply) = raw_query(&dev, &[0xA7, 0x31]) else {
                continue;
            };
            let Some(percent) = reply.get(2).copied() else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            let mut status = DeviceStatus::new(
                "keychron:nape",
                "Keychron Nape Pro",
                if pid == LINK_KM { "2.4 GHz receiver" } else { "USB cable" },
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = reply.get(3).copied().unwrap_or(0) != 0;
            ctx.add(status, VID, pid);
            return;
        }
    }
}

fn name_4k(pid: u16) -> Option<&'static str> {
    match pid {
        0x0620 | 0x0622 => Some("Keychron M3 mini 4K"),
        0x0621 => Some("Keychron M4 4K"),
        0x0624 => Some("Keychron M6 4K"),
        0x07A0 => Some("Keychron M3 4K"),
        _ => None,
    }
}

fn legacy_name(pid: u16) -> &'static str {
    match pid {
        0xD032 | 0xD033 => "Keychron M3",
        0xD035 => "Keychron M1",
        0xD036 | 0xD03E => "Keychron M3 mini",
        0xD03B => "Keychron M2",
        0xD03D => "Keychron M2 mini",
        0xD03F => "Keychron M6",
        0xD044 => "Keychron M7",
        _ => "Keychron mouse",
    }
}

fn poll_legacy_device(ctx: &mut PollContext, pid: u16, wired: bool) -> bool {
    let colls: Vec<HidColl> = ctx
        .find(VID, pid, |coll| coll.page == 0x8C && coll.feat_len >= 16)
        .into_iter()
        .cloned()
        .collect();
    for coll in colls {
        let Some(dev) = HidDev::open(&coll).or_else(|| HidDev::open_feature_only(&coll)) else {
            continue;
        };
        if !dev.set_feature(&[LEGACY_REPORT, LEGACY_STATUS]) {
            continue;
        }
        let mut reply = None;
        for _ in 0..5 {
            // Usually immediate; allow approximately 200 ms for the mouse.
            sleep_ms(40);
            let candidate = dev.get_feature(LEGACY_REPORT);
            if let Some(candidate) = candidate {
                if candidate.len() >= 13
                    && candidate.first() == Some(&LEGACY_REPORT)
                    && candidate.get(1) == Some(&LEGACY_STATUS)
                {
                    reply = Some(candidate);
                    break;
                }
            }
        }
        let Some(reply) = reply else {
            continue;
        };
        if reply.get(2) != Some(&1)
            || le16(&reply, 4) != Some(VID)
            || reply.get(11).is_none_or(|percent| *percent > 100)
        {
            continue;
        }
        let mouse_pid = if wired { pid } else { le16(&reply, 6).unwrap_or(0) };
        let key = format!("keychron:{}", hex4(mouse_pid));
        // The cable is queried first. Its reading wins if the receiver still answers.
        if ctx.out.iter().any(|status| status.key == key) {
            ctx.claim(VID, pid);
            return true;
        }
        let mut status = DeviceStatus::new(
            &key,
            legacy_name(mouse_pid),
            if wired { "USB cable" } else { "2.4 GHz receiver" },
            DeviceKind::Mouse,
        );
        status.percent = reply.get(11).copied();
        status.charging = reply.get(12) == Some(&1);
        ctx.add(status, VID, pid);
        return true;
    }
    false
}

fn poll_legacy(ctx: &mut PollContext) {
    // Query cable product IDs before the two 1K receiver product IDs.
    for pid in [
        0xD032, 0xD033, 0xD035, 0xD036, 0xD03B, 0xD03D, 0xD03E, 0xD03F, 0xD044,
    ] {
        poll_legacy_device(ctx, pid, true);
    }
    for pid in [LEGACY_A, LEGACY_C] {
        poll_legacy_device(ctx, pid, false);
    }
}

// Numbered FFC1 reports: skip other reports until the matching payload command arrives.
fn ultra_query(dev: &HidDev, id: u8, cmd: u8, reply_id: u8) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(&[id, cmd], 500) {
        return None;
    }
    let end = tick_ms().saturating_add(600);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() >= 21
            && reply.get(1) == Some(&cmd)
            && (reply_id == 0 || reply.first() == Some(&reply_id))
        {
            return Some(reply);
        }
    }
}

fn poll_ultra_link(ctx: &mut PollContext) {
    for pid in [
        ULTRA_LINK_8K,
        LINK_KM_MOUSE,
        TURBO_LINK_8K,
        M5_CABLE,
        G6_HE_8K_CABLE,
    ] {
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |coll| {
                coll.page == 0xFFC1
                    && coll.usage == 1
                    && coll.out_len >= 21
                    && coll.in_len >= 21
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let cable = pid == M5_CABLE || pid == G6_HE_8K_CABLE;
            let mut mouse_pid = 0;
            if !cable {
                let Some(slots) = ultra_query(&dev, ULTRA_RECEIVER_REPORT, 0x03, 0) else {
                    continue;
                };
                let mut connected = false;
                for offset in [3, 8, 13] {
                    let slot_pid = le16(&slots, offset + 2).unwrap_or(0);
                    // A keyboard in the slot never answers B3 06.
                    let here = ultra_keyboard_name(slot_pid).is_none()
                        && (slots.get(offset).copied().unwrap_or(0)
                            | slots.get(offset + 1).copied().unwrap_or(0))
                            != 0
                        && slots.get(offset + 4).copied().unwrap_or(0) != 0;
                    if here && mouse_pid == 0 {
                        mouse_pid = slot_pid;
                    }
                    connected |= here;
                }
                if !connected {
                    continue;
                }
            }
            let Some(reply) = ultra_query(&dev, ULTRA_MOUSE_REPORT, 0x06, 0) else {
                continue;
            };
            let Some(power) = reply.get(20).copied() else {
                continue;
            };
            let percent = power & 0x7F;
            if !(1..=100).contains(&percent) {
                continue;
            }
            let name = if pid == LINK_KM_MOUSE {
                if mouse_pid == M6_IN_SLOT {
                    "Keychron M6".to_string()
                } else {
                    "Keychron mouse".to_string()
                }
            } else if pid == M5_CABLE {
                "Keychron M5".to_string()
            } else if pid == G6_HE_8K_CABLE {
                "Keychron G6 HE 8K".to_string()
            } else {
                clean_name(hid::hid_product(&coll))
            };
            let mut status = DeviceStatus::new(
                &format!("keychron:{}", hex4(pid)),
                &name,
                if cable { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = power & 0x80 != 0;
            ctx.add(status, VID, pid);
            break;
        }
    }
}

fn poll_bm25(ctx: &mut PollContext) {
    // Prefer the cable while charging; both transports use the same mouse key.
    for pid in [BM25, LINK_KM] {
        let wired = pid == BM25;
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |coll| {
                coll.page == 0xFFC1
                    && coll.usage == 1
                    && coll.in_len == 64
                    && coll.out_len == 64
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let mut mouse = BM25;
            if !wired {
                let Some(slots) = ultra_query(&dev, ULTRA_RECEIVER_REPORT, 0x03, 0xB6) else {
                    continue;
                };
                mouse = 0;
                for offset in [3, 8, 13] {
                    let slot_vid = le16(&slots, offset);
                    let model = le16(&slots, offset + 2);
                    if slot_vid == Some(VID)
                        && model.is_some_and(|model| {
                            model == BM25 || model == M6_IN_SLOT || model == M6_D060
                        })
                        && slots.get(offset + 4) == Some(&1)
                        && mouse == 0
                    {
                        mouse = model.unwrap_or(0);
                    }
                }
                if mouse == 0 {
                    continue;
                }
            }
            let Some(reply) = ultra_query(&dev, ULTRA_MOUSE_REPORT, 0x06, 0xB4) else {
                continue;
            };
            let Some(power) = reply.get(20).copied() else {
                continue;
            };
            let percent = power & 0x7F;
            if power == 0 || percent > 100 {
                continue;
            }
            let mut status = DeviceStatus::new(
                &format!("keychron:{}", hex4(mouse)),
                if mouse == BM25 { "Keychron BM25" } else { "Keychron M6" },
                if wired { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = power & 0x80 != 0;
            ctx.add(status, VID, pid);
            return;
        }
    }
}

// Stock firmware echoes A7 31 with zeros; accept only a populated battery reply.
fn query_ultra_battery(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    let Some(reply) = raw_query(dev, &[0xA7, 0x31]) else {
        return false;
    };
    let Some(percent) = reply.get(2).copied() else {
        return false;
    };
    let Some(charging) = reply.get(3).copied() else {
        return false;
    };
    if !(1..=100).contains(&percent) || charging > 1 {
        return false;
    }
    status.kind = DeviceKind::Keyboard;
    status.percent = Some(percent);
    status.charging = charging != 0;
    true
}

fn poll_ultra_keyboard(ctx: &mut PollContext) {
    let receiver_colls: Vec<HidColl> = ctx
        .find(VID, ULTRA_LINK_8K, is_raw_hid)
        .into_iter()
        .cloned()
        .collect();
    for coll in receiver_colls {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        let Some(slots) = raw_query(&dev, &[0xB2]) else {
            continue;
        };
        if slots.len() < 17 {
            continue;
        }
        for offset in [2, 7, 12] {
            let Some(kb_pid) = le16(&slots, offset + 2) else {
                continue;
            };
            let Some(name) = ultra_keyboard_name(kb_pid) else {
                continue;
            };
            // A sleeping or switched-off keyboard is not queried.
            if le16(&slots, offset) != Some(VID) || slots.get(offset + 4) != Some(&1) {
                continue;
            }
            let mut status = DeviceStatus::new(
                &format!("keychron-kb:{}", hex4(kb_pid)),
                name,
                "2.4 GHz receiver",
                DeviceKind::Keyboard,
            );
            if !query_ultra_battery(&dev, &mut status) {
                break;
            }
            status.grace_sec = 1800; // The slot reads disconnected while the keyboard sleeps.
            ctx.out.push(status); // Leave the receiver unclaimed: another slot may hold a mouse.
            return;
        }
    }

    for (vid, pid) in ctx.products(VID) {
        let Some(name) = ultra_keyboard_name(pid) else {
            continue;
        };
        let cable_colls: Vec<HidColl> = ctx
            .find(vid, pid, is_raw_hid)
            .into_iter()
            .cloned()
            .collect();
        for coll in cable_colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let mut status = DeviceStatus::new(
                &format!("keychron-kb:{}", hex4(pid)),
                name,
                "USB cable",
                DeviceKind::Keyboard,
            );
            if !query_ultra_battery(&dev, &mut status) {
                continue;
            }
            ctx.add(status, vid, pid);
            break;
        }
    }
}

pub fn poll_keychron(ctx: &mut PollContext) {
    poll_nape(ctx);
    poll_legacy(ctx);
    poll_ultra_link(ctx);
    poll_bm25(ctx);
    poll_ultra_keyboard(ctx);

    for (vid, pid) in ctx.products(VID) {
        let colls: Vec<HidColl> = ctx
            .find(vid, pid, |coll| {
                coll.page >= 0xFF00 && coll.out_len == 65 && coll.in_len == 65
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let first = query(&dev, 0x01, 0x01);
            let tag = first.as_ref().and_then(|reply| le16(reply, 6)).unwrap_or(0);
            if first.is_some()
                && coll.page == 0xFF0A
                && coll.usage == 1
                && tag != 0x3434
                && tag != 0x362D
            {
                // The Launcher distinguishes 4K from 8k_nordic by the first reply's tag.
                let Some(reply) = query(&dev, 0x41, 0x01) else {
                    continue;
                };
                let Some(percent) = reply.get(6).copied() else {
                    continue;
                };
                if !(1..=100).contains(&percent) {
                    continue;
                }
                let mut name = clean_name(hid::hid_product(&coll));
                if let Some(slot_reply) = query(&dev, 0x40, 0x00) {
                    if let Some(product_id) = le16(&slot_reply, 4) {
                        if let Some(model) = name_4k(product_id) {
                            name = model.to_string();
                        }
                    }
                }
                let mut status = DeviceStatus::new(
                    &format!("keychron:{}", hex4(pid)),
                    &name,
                    "2.4 GHz receiver",
                    DeviceKind::Mouse,
                );
                status.percent = Some(percent);
                status.charging = reply.get(5).copied().unwrap_or(0) != 0;
                ctx.add(status, vid, pid);
                break;
            }

            let mut reading = None;
            if let Some(reply) = first.as_ref() {
                if tag == VID && reply.get(11).is_some_and(|percent| *percent <= 100) {
                    reading = Some((
                        reply.get(11).copied().unwrap_or(0),
                        reply.get(10).copied().unwrap_or(0) != 0,
                        true,
                    ));
                }
            }
            if reading.is_none() {
                if let Some(reply) = query(&dev, 0x41, 0x01) {
                    if reply.get(10).is_some_and(|state| *state <= 3)
                        && reply.get(11).is_some_and(|percent| *percent <= 100)
                    {
                        reading = Some((
                            reply.get(11).copied().unwrap_or(0),
                            reply.get(10) == Some(&1),
                            true,
                        ));
                    }
                }
            }
            if reading.is_none() {
                if let Some(reply) = first.as_ref() {
                    if reply.get(10).is_some_and(|state| *state <= 3)
                        && reply.get(11).is_some_and(|percent| (1..=100).contains(percent))
                        && reply.get(5).is_some_and(|rate| (1..=8).contains(rate))
                    {
                        reading = Some((
                            reply.get(11).copied().unwrap_or(0),
                            reply.get(10) == Some(&1),
                            false,
                        ));
                    }
                }
            }
            let Some((percent, charging, wireless)) = reading else {
                continue;
            };
            let name = clean_name(hid::hid_product(&coll));
            let mut status = DeviceStatus::new(
                &format!("keychron:{}", hex4(pid)),
                &name,
                if wireless { "2.4 GHz receiver" } else { "USB cable" },
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = charging;
            ctx.add(status, vid, pid);
            break;
        }
        poll_link_keyboard(ctx, vid, pid);
    }
}
