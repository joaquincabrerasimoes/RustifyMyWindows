// Machenike L7 Arctic / L7 Mix. Read-state protocol from the official L7 Mix
// app 1.0.0.8 (DeviceDriver.exe), verified on an L7 Arctic over receiver and cable.
// See docs/machenike.md for attribution, captured replies and field semantics.
// Feature report 51, command 06, 21 bytes: [10] mode/link, [11] %, [12] charging.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{sleep_ms, tick_ms};

const VENDOR: u16 = 0x248A;
const RECEIVER: u16 = 0xFF4C;
const CABLE: u16 = 0xFF4E;
const STATUS_LENGTH: usize = 21;

fn is_status_collection(coll: &HidColl, cable: bool) -> bool {
    coll.iface == (if cable { 2 } else { 1 })
        && coll.page == 0x008C
        && coll.usage == 1
        && coll.in_len == 33
        && coll.out_len == 33
        && coll.feat_len == 1001
}

fn decode_status(reply: &[u8], cable: bool, status: &mut DeviceStatus) -> bool {
    if reply.len() != STATUS_LENGTH
        || reply.get(0..2) != Some(&[0x51, 0x06][..])
        || reply.get(4..8) != Some(&[0x8A, 0x24, 0x4E, 0xFF][..])
    {
        return false;
    }

    let (Some(mode), Some(percent), Some(charging)) = (
        reply.get(10).copied(),
        reply.get(11).copied(),
        reply.get(12).copied(),
    ) else {
        return false;
    };
    if mode & 7 != (if cable { 0 } else { 1 }) {
        return false;
    }

    // The wireless link bit is clear on the cable too; USB is authoritative there.
    let connected = cable || mode & 8 != 0;
    if connected && (percent > 100 || charging > 1) {
        return false;
    }
    status.connected = connected;
    status.percent = connected.then_some(percent); // 0% is valid.
    status.charging = connected && charging == 1;
    true
}

fn query_status(dev: &HidDev, cable: bool, status: &mut DeviceStatus) -> bool {
    let mut request = [0u8; STATUS_LENGTH];
    request[0] = 0x51;
    request[1] = 0x06;
    let deadline = tick_ms().saturating_add(200);
    if !dev.set_feature(&request) {
        return false;
    }

    // An open vendor app can leave unrelated feature replies. Make at least
    // 12 attempts even if timer ticks or sleeps run long.
    let mut attempt = 0;
    while attempt < 12 || tick_ms() < deadline {
        sleep_ms(10);
        if let Some(reply) = dev.get_feature(0x51) {
            if decode_status(&reply, cable, status) {
                return true;
            }
        }
        attempt += 1;
    }
    false
}

// Feature 51 command 06, as the vendor's DeviceDriver.exe sends it.
// Bytes 4–5 identify the Telink vendor. Mode 0 is cable; mode 1 is the
// receiver, whose bit 3 indicates that the mouse is awake.
pub fn telink_status_read(coll: &HidColl, vendor_id: u16, status: &mut DeviceStatus) -> bool {
    let mut status_coll = coll.clone();
    status_coll.feat_len = STATUS_LENGTH as u16;
    let Some(dev) = HidDev::open_feature_only(&status_coll) else {
        return false;
    };

    let mut request = [0u8; STATUS_LENGTH];
    request[0] = 0x51;
    request[1] = 0x06;
    if !dev.set_feature(&request) {
        return false;
    }

    let deadline = tick_ms().saturating_add(200);
    loop {
        sleep_ms(10);
        if let Some(reply) = dev.get_feature(0x51) {
            if reply.len() >= 13 && reply.get(0..3) == Some(&[0x51, 0x06, 0x01][..]) {
                let reply_vendor = match (reply.get(4), reply.get(5)) {
                    (Some(lo), Some(hi)) => u16::from_le_bytes([*lo, *hi]),
                    _ => return false,
                };
                if reply_vendor == vendor_id {
                    if let (Some(mode_byte), Some(percent), Some(charging)) = (
                        reply.get(10).copied(),
                        reply.get(11).copied(),
                        reply.get(12).copied(),
                    ) {
                        let mode = mode_byte & 7;
                        if mode <= 1 {
                            let connected = mode == 0 || mode_byte & 8 != 0;
                            status.connected = connected;
                            if !connected {
                                return true;
                            }
                            if percent <= 100 && charging <= 1 {
                                status.percent = Some(percent);
                                status.charging = charging == 1;
                                return true;
                            }
                        }
                    }
                }
            }
        }
        if tick_ms() >= deadline {
            return false;
        }
    }
}

pub fn poll_machenike(ctx: &mut PollContext) {
    let mut have_cable = false;

    // A live cable reading takes precedence over the dongle's cached state.
    for pid in [CABLE, RECEIVER] {
        if ctx.is_claimed(VENDOR, pid) {
            continue;
        }
        let cable = pid == CABLE;
        let collections = ctx
            .find(VENDOR, pid, |coll| is_status_collection(coll, cable))
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            if hid::hid_product(&coll) != "L7 Mix" {
                continue;
            }

            // Reserve even on I/O failure: another poller shares this VID
            // and sends a different command to the cable collection.
            ctx.claim(VENDOR, pid);
            if have_cable {
                break;
            }

            // Report 51 is 21 bytes; 1001 is this collection's macro report.
            let mut status_coll = coll;
            status_coll.feat_len = STATUS_LENGTH as u16;
            let Some(dev) = HidDev::open_feature_only(&status_coll) else {
                break;
            };
            let mut status = DeviceStatus::new(
                "machenike:l7",
                "Machenike L7 Arctic / L7 Mix",
                if cable { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            if !query_status(&dev, cable, &mut status) {
                break;
            }

            status.grace_sec = if cable { 0 } else { 1800 };
            have_cable = cable;
            ctx.add(status, VENDOR, pid);
            break; // One exact collection and one bounded query per product.
        }
    }
}
