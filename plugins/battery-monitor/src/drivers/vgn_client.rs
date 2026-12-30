// VGN mice and keyboards: battery levels, read-only.
//
// Protocol layouts and device IDs come from VGN VHUB 4.0.11, whose web client is
// served at drive.vgnlab.com.cn. Requests here are its matching "Get…" commands.
// The vendor page, usage and report ID matter: a product can expose several
// collections, and only the specified one answers.
//
// A sleeping 2.4 GHz keyboard may return 0xFF in place of a length. The protocol
// decoder handles that response. Cable IDs remain in the table so those products
// can be recognised.

use crate::devices::PollContext;
use crate::drivers::vgn_protocol::{self, Channel, DeviceEntry, Family, Reading};
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

fn wire_report_id(entry: &DeviceEntry) -> u8 {
    if entry.family == Family::Kc2 {
        179
    } else {
        entry.report_id
    }
}

fn reply_ids(entry: &DeviceEntry) -> (u8, u8) {
    match entry.family {
        Family::Kc2 => (179, 181),
        Family::Beiying if entry.channel == Channel::Feature => (6, 9),
        Family::Beiying => (19, 0),
        _ => (wire_report_id(entry), 0),
    }
}

fn build_request(entry: &DeviceEntry) -> Vec<u8> {
    match entry.family {
        Family::Da => vgn_protocol::build_da_request(4, wire_report_id(entry)),
        Family::King => vgn_protocol::build_king_request(8),
        Family::Kc2 => vgn_protocol::build_kc2_request(6),
        Family::LdMs => vgn_protocol::build_ld_ms_request(2, 37),
        Family::Yongjiaxin => vgn_protocol::build_yongjiaxin_request(0x30),
        Family::Tjx => vgn_protocol::build_tjx_request(0x30),
        Family::Weisheng => vgn_protocol::build_weisheng_request(26),
        Family::Beiying if entry.channel == Channel::Feature => {
            vgn_protocol::build_beiying_feature_request(135)
        }
        Family::Beiying => {
            vgn_protocol::build_beiying_output_request(0x4A, 0x01, wire_report_id(entry))
        }
        Family::Rongyuan => vgn_protocol::build_rongyuan_request(130),
        Family::ByKeyboard => {
            vgn_protocol::build_by_keyboard_request(0x87, wire_report_id(entry))
        }
    }
}

fn decode_with_id(entry: &DeviceEntry, reply: &[u8], report_id: u8) -> Reading {
    match entry.family {
        Family::Da => vgn_protocol::decode_da(reply, report_id),
        Family::King => vgn_protocol::decode_king(reply, report_id),
        Family::Kc2 => vgn_protocol::decode_kc2(reply, report_id),
        Family::LdMs => vgn_protocol::decode_ld_ms(reply, report_id),
        Family::Yongjiaxin => vgn_protocol::decode_yongjiaxin(reply, report_id),
        Family::Tjx => vgn_protocol::decode_tjx(reply, report_id),
        Family::Weisheng => vgn_protocol::decode_weisheng(reply, report_id),
        Family::Beiying if entry.channel == Channel::Feature => {
            vgn_protocol::decode_beiying_feature(reply, report_id)
        }
        Family::Beiying => vgn_protocol::decode_beiying_output(reply, report_id),
        Family::Rongyuan => vgn_protocol::decode_rongyuan(reply, report_id),
        Family::ByKeyboard => vgn_protocol::decode_by_keyboard(reply, report_id),
    }
}

fn decode(entry: &DeviceEntry, reply: &[u8]) -> Reading {
    let (first, second) = reply_ids(entry);
    let reading = decode_with_id(entry, reply, first);
    if !reading.answered && second != 0 {
        decode_with_id(entry, reply, second)
    } else {
        reading
    }
}

fn with_report_id(report_id: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(body.len() + 1);
    frame.push(report_id);
    frame.extend_from_slice(body);
    frame
}

// Mouse motion and key presses can arrive between the request and its answer.
fn read_reading(dev: &HidDev, entry: &DeviceEntry, timeout_ms: u32) -> Option<Reading> {
    let end = tick_ms().saturating_add(u64::from(timeout_ms));
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        let reading = decode(entry, &reply);
        if reading.answered {
            return Some(reading);
        }
    }
}

fn query_output(dev: &HidDev, entry: &DeviceEntry, timeout_ms: u32) -> Option<Reading> {
    let body = build_request(entry);
    if body.is_empty() {
        return None;
    }
    dev.flush();
    if !dev.write(&with_report_id(wire_report_id(entry), &body), 500) {
        return None;
    }
    read_reading(dev, entry, timeout_ms)
}

fn query_feature(dev: &HidDev, entry: &DeviceEntry, timeout_ms: u32) -> Option<Reading> {
    let body = build_request(entry);
    if body.is_empty() || !dev.set_feature(&with_report_id(wire_report_id(entry), &body)) {
        return None;
    }

    // The keyboard families assemble their answer after the request arrives.
    sleep_ms(u64::from(timeout_ms.min(400) / 4));
    for _ in 0..3 {
        let reply = dev.get_feature(wire_report_id(entry))?;
        let reading = decode(entry, &reply);
        if reading.answered {
            return Some(reading);
        }
        sleep_ms(60);
    }
    None
}

// Neon75 receiver replies are parked until these two read-only queue commands
// fetch the receiver's level and then queue the device payload.
fn rongyuan_fetch(dev: &HidDev) -> Option<Reading> {
    let mut frame = [0u8; 64];
    frame[0] = 0xF7;
    frame[7] = 255u8.wrapping_sub(frame[0]);
    if !dev.set_feature(&with_report_id(0, &frame)) {
        return None;
    }

    sleep_ms(150);
    let reply = dev.get_feature(0)?;
    let level = *reply.get(1)?;

    let mut reading = Reading::default();
    if level <= 100 {
        reading.answered = true;
        reading.percent = Some(level);
    }

    frame[0] = 0xFC;
    frame[7] = 255u8.wrapping_sub(frame[0]);
    let _ = dev.set_feature(&with_report_id(0, &frame));
    sleep_ms(30);

    reading.answered.then_some(reading)
}

fn candidates(ctx: &PollContext, entry: &DeviceEntry) -> Vec<HidColl> {
    ctx.find(entry.vid, entry.pid, |coll| {
        if coll.page != entry.usage_page || i32::from(coll.usage) != entry.usage {
            return false;
        }
        if entry.channel == Channel::Feature {
            coll.feat_len >= 9
        } else {
            coll.out_len >= 8 && coll.in_len >= 8
        }
    })
    .into_iter()
    .cloned()
    .collect()
}

fn kind_of(entry: &DeviceEntry) -> DeviceKind {
    match entry.family {
        Family::Tjx
        | Family::Weisheng
        | Family::Beiying
        | Family::Rongyuan
        | Family::ByKeyboard => DeviceKind::Keyboard,
        _ => DeviceKind::Mouse,
    }
}

fn kind_name(entry: &DeviceEntry, product: String) -> String {
    if !product.is_empty() {
        product
    } else if kind_of(entry) == DeviceKind::Keyboard {
        tr!("VGN wireless keyboard").to_string()
    } else {
        tr!("VGN wireless mouse").to_string()
    }
}

pub fn poll_vgn_client(ctx: &mut PollContext) {
    // One attempt per distinct product ID; the table includes cable and dongle IDs.
    let mut products = Vec::new();
    for coll in &ctx.colls {
        if vgn_protocol::find(coll.vid, coll.pid).is_none() {
            continue;
        }
        let product = (coll.vid, coll.pid);
        if !products.contains(&product) {
            products.push(product);
        }
    }

    for (vid, pid) in products {
        let Some(entry) = vgn_protocol::find(vid, pid) else {
            continue;
        };
        if ctx.is_claimed(vid, pid) {
            continue;
        }

        for coll in candidates(ctx, entry) {
            let feature = entry.channel == Channel::Feature;
            let dev = if feature {
                HidDev::open_feature_only(&coll)
            } else {
                HidDev::open(&coll)
            };
            let Some(dev) = dev else {
                continue;
            };

            let mut reading = if feature {
                query_feature(&dev, entry, 1000)
            } else {
                query_output(&dev, entry, 1000)
            };

            if reading.is_none() {
                match entry.family {
                    Family::Da => {
                        // A sleeping mouse can ignore the first level request. Send its
                        // online probe, consume any answer, then retry the level request.
                        let mut probe =
                            vgn_protocol::build_da_request(3, wire_report_id(entry));
                        if !probe.is_empty() {
                            probe.resize(16, 0);
                            probe.truncate(16);
                            let _ = dev.write(
                                &with_report_id(wire_report_id(entry), &probe),
                                500,
                            );
                        }
                        let _ = read_reading(&dev, entry, 300);
                    }
                    Family::Rongyuan => {
                        reading = rongyuan_fetch(&dev);
                    }
                    _ => {}
                }

                if reading.is_none() && entry.family != Family::Rongyuan {
                    reading = if feature {
                        query_feature(&dev, entry, 900)
                    } else {
                        query_output(&dev, entry, 900)
                    };
                }
            }

            let Some(reading) = reading else {
                continue;
            };

            let key = format!(
                "vgn:{}:{}:{}",
                hex4(vid),
                hex4(pid),
                vgn_protocol::family_key(entry.family)
            );
            let name = kind_name(entry, hid::hid_product(&coll));
            let via = if entry.receiver {
                "2.4 GHz receiver"
            } else if reading.wired {
                "USB cable"
            } else {
                "USB"
            };
            let mut status = DeviceStatus::new(&key, &name, via, kind_of(entry));
            status.percent = reading.percent;
            status.charging = reading.charging;
            status.millivolts = reading.millivolts.clamp(0, i32::from(u16::MAX)) as u16;
            // Levels refresh only every few seconds; retain the last value while it naps.
            status.grace_sec = 1800;
            ctx.add(status, vid, pid);
            break;
        }
    }
}
