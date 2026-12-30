// Logitech / ASTRO wireless headsets.
//
// A50 X and A50 Gen 5 protocol: Sapd/HeadsetControl logitech_astro_a50.hpp.
// Legacy A50 and A20 protocols: tdryer/eh-fifty, nichtlegacy/AstroBar, and
// Sapd/HeadsetControl logitech_astro_a50_gen4.hpp.
// Gen 3 current UI battery read: BenStein1/OpenAstroCC docs/A50-PROTOCOL.md.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID_ASTRO: u16 = 0x9886;
const VID_LOGITECH: u16 = 0x046D;

const LEGACY_MODELS: &[(u16, &str)] = &[
    // A50 Gen 4 (Mimas)
    (0x002C, "ASTRO A50 Gen 4"),
    (0x002D, "ASTRO A50 Gen 4"),
    (0x002A, "ASTRO A50 Gen 4"),
    // A50 Gen 3 (Europa)
    (0x0015, "ASTRO A50 Gen 3"),
    (0x0014, "ASTRO A50 Gen 3"),
    (0x0018, "ASTRO A50 Gen 3"),
    (0x001D, "ASTRO A50 Gen 3"),
    (0x0026, "ASTRO A50 Gen 3"),
    // A20 Wireless (Aquarius)
    (0x0037, "ASTRO A20 Wireless"),
    (0x0038, "ASTRO A20 Wireless"),
    (0x0039, "ASTRO A20 Wireless"),
    (0x0043, "ASTRO A20 Wireless"),
    (0x0044, "ASTRO A20 Wireless"),
    (0x0045, "ASTRO A20 Wireless"),
];

#[derive(Clone, Copy)]
struct CachedState {
    percent: u8,
    charging: bool,
    docked: bool,
}

static CACHE: OnceLock<Mutex<BTreeMap<u16, CachedState>>> = OnceLock::new();

fn cache() -> &'static Mutex<BTreeMap<u16, CachedState>> {
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

// Some Gen 3 firmware declares no report ID and requires the same frame
// behind a zero report-ID byte. Remember the proven framing for each PID.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Framing {
    Unknown,
    ReportId02,
    NoReportId,
}

static FRAMING: OnceLock<Mutex<BTreeMap<u16, Framing>>> = OnceLock::new();

fn framing() -> &'static Mutex<BTreeMap<u16, Framing>> {
    FRAMING.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueryResult {
    Ok,
    Error,
    NoReply,
    WriteFailed,
}

fn legacy_frame(framing: Framing, command: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(3 + payload.len());
    if framing == Framing::NoReportId {
        frame.push(0x00);
    }
    frame.push(0x02);
    frame.push(command);
    if !payload.is_empty() {
        frame.push(payload.len() as u8);
        frame.extend_from_slice(payload);
    }
    frame
}

fn query_once(
    dev: &HidDev,
    framing: Framing,
    command: u8,
    payload: &[u8],
) -> (QueryResult, Vec<u8>) {
    dev.flush();
    if !dev.write(&legacy_frame(framing, command, payload), 500) {
        return (QueryResult::WriteFailed, Vec::new());
    }

    let deadline = tick_ms().saturating_add(500);
    while let Some(remaining) = deadline.checked_sub(tick_ms()).filter(|&ms| ms > 0) {
        let timeout = remaining.min(u64::from(u32::MAX)) as u32;
        let Some(reply) = dev.read(timeout) else {
            break;
        };
        if reply.len() < 4 {
            break;
        }
        if reply.get(0) != Some(&0x02) {
            continue;
        }
        if reply.get(1) == Some(&0x01) {
            // Understood, but refused: unknown command or headset not linked.
            return (QueryResult::Error, Vec::new());
        }
        if reply.get(1) == Some(&0x02) {
            return (QueryResult::Ok, reply);
        }
    }
    (QueryResult::NoReply, Vec::new())
}

fn query_legacy(
    dev: &HidDev,
    pid: u16,
    command: u8,
    payload: &[u8],
) -> (QueryResult, Vec<u8>) {
    let known = {
        let states = framing().lock().unwrap_or_else(|p| p.into_inner());
        states.get(&pid).copied().unwrap_or(Framing::Unknown)
    };
    let order = if known == Framing::NoReportId {
        [Framing::NoReportId, Framing::ReportId02]
    } else {
        [Framing::ReportId02, Framing::NoReportId]
    };

    let mut last = (QueryResult::NoReply, Vec::new());
    for candidate in order {
        last = query_once(dev, candidate, command, payload);
        if last.0 == QueryResult::Ok || last.0 == QueryResult::Error {
            framing()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(pid, candidate);
            return last;
        }
        if known != Framing::Unknown {
            break;
        }
    }
    last
}

fn query_legacy_value(dev: &HidDev, pid: u16, command: u8) -> (QueryResult, Option<u8>) {
    let (result, reply) = query_legacy(dev, pid, command, &[]);
    let value = if result == QueryResult::Ok {
        reply.get(3).copied()
    } else {
        None
    };
    (result, value)
}

// Gen 3 battery from the 0x72 "current UI" read:
// data[12..15] = [02][04][battery][00].
fn query_gen3_battery(dev: &HidDev, pid: u16) -> Option<u8> {
    let (result, reply) = query_legacy(dev, pid, 0x72, &[0x01]);
    if result != QueryResult::Ok || reply.len() < 19 {
        return None;
    }
    let length = *reply.get(2)?;
    if length & 0x3F < 16 || reply.get(15) != Some(&0x02) || reply.get(16) != Some(&0x04) {
        return None;
    }
    let battery = *reply.get(17)?;
    if battery & 0x7F > 100 {
        return None;
    }
    Some(battery)
}

fn poll_legacy_collection(coll: &HidColl, name: &str, status: &mut DeviceStatus) -> bool {
    status.key = format!("astro:{}", hex4(coll.pid));
    status.name = name.to_owned();
    status.kind = DeviceKind::Headset;
    status.via = "USB base station".to_owned();
    status.grace_sec = 1800;

    if let Some(dev) = HidDev::open(coll) {
        // Dock and link status is optional; some Gen 3 firmware may not answer.
        let (status_result, status_value) = query_legacy_value(&dev, coll.pid, 0x54);
        let have_status = status_result == QueryResult::Ok;
        let docked = have_status && status_value.is_some_and(|value| value & 0x01 != 0);
        if have_status {
            status.connected = docked || status_value.is_some_and(|value| value & 0x02 != 0);
            if !status.connected {
                return true;
            }
        }

        let (mut battery_result, mut battery_value) = query_legacy_value(&dev, coll.pid, 0x7C);
        if battery_result == QueryResult::Error && have_status {
            if let Some(value) = query_gen3_battery(&dev, coll.pid) {
                battery_result = QueryResult::Ok;
                battery_value = Some(value);
            }
        }
        if battery_result == QueryResult::Ok {
            if let Some(battery) = battery_value.filter(|value| value & 0x7F <= 100) {
                let percent = battery & 0x7F;
                status.connected = true;
                status.percent = Some(percent);
                status.charging = battery & 0x80 != 0 || (docked && percent < 100);
                if docked {
                    status.detail = tr!("docked").into();
                }
                cache()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(
                        coll.pid,
                        CachedState {
                            percent,
                            charging: status.charging,
                            docked,
                        },
                    );
                return true;
            }
        }
        if battery_result == QueryResult::Error && !have_status {
            // The base answered, but the headset is off or out of range.
            status.connected = false;
            return true;
        }
        return have_status;
    }

    // Astro Command Center can hold an exclusive lock on this collection.
    status.connected = true;
    let cached = {
        let states = cache().lock().unwrap_or_else(|p| p.into_inner());
        states.get(&coll.pid).copied()
    };
    if let Some(cached) = cached {
        status.percent = Some(cached.percent);
        status.charging = cached.charging;
        status.detail = if cached.docked {
            tr!("docked, Astro Command Center").into()
        } else {
            tr!("Astro Command Center").into()
        };
    } else {
        status.detail = tr!("Astro Command Center").into();
    }
    true
}

fn is_legacy_vendor_coll(coll: &HidColl) -> bool {
    matches!(coll.page, 0xFF32 | 0xFF31 | 0xFF00)
        && coll.in_len >= 64
        && coll.out_len >= 64
}

pub fn poll_astro(ctx: &mut PollContext) {
    // ASTRO A50 X and A50 Gen 5.
    let modern_colls = ctx.colls.clone();
    for coll in modern_colls {
        if coll.vid != VID_LOGITECH
            || !matches!(coll.pid, 0x0B0B | 0x0B1C)
            || ctx.is_claimed(coll.vid, coll.pid)
            || coll.page != 0xFF32
            || coll.usage != 0x0074
            || coll.in_len != 64
            || coll.out_len != 64
        {
            continue;
        }

        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        dev.flush();

        // No payload: read battery only; never change audio or headset settings.
        let mut request = vec![0_u8; 64];
        request[0] = 0x02;
        request[1] = 0x0C;
        request[2] = 3;
        request[4] = 0x06;
        request[5] = 0x0C;
        if !dev.write(&request, 500) {
            continue;
        }

        let deadline = tick_ms().saturating_add(1000);
        for _ in 0..8 {
            let Some(remaining) = deadline.checked_sub(tick_ms()).filter(|&ms| ms > 0) else {
                break;
            };
            let Some(reply) = dev.read(remaining.min(u64::from(u32::MAX)) as u32) else {
                break;
            };

            // Ignore unsolicited volume and mix events, and malformed frames.
            let (
                Some(&report_id),
                Some(&command),
                Some(&length),
                Some(&reserved),
                Some(&field),
                Some(&handle),
                Some(&percent),
                Some(&charging),
            ) = (
                reply.get(0),
                reply.get(1),
                reply.get(2),
                reply.get(3),
                reply.get(4),
                reply.get(5),
                reply.get(6),
                reply.get(8),
            ) else {
                continue;
            };
            if report_id != 0x02
                || command != 0x0C
                || length < 6
                || usize::from(length) + 3 > reply.len()
                || reserved != 0
                || field != 0x06
                || (handle != 0 && handle != 0x0C)
                || percent > 100
            {
                continue;
            }

            let name = if coll.pid == 0x0B0B {
                "ASTRO A50 X"
            } else {
                "ASTRO A50 Gen 5"
            };
            let mut status = DeviceStatus::new(
                &ctx.stable_key(&format!("astro:{}", hex4(coll.pid))),
                name,
                "USB base station",
                DeviceKind::Headset,
            );
            status.connected = true;
            status.percent = Some(percent);
            status.charging = charging != 0;
            ctx.add(status, coll.vid, coll.pid);
            break;
        }
    }

    // ASTRO A50 Gen 4, A50 Gen 3, and A20 Wireless.
    for &(pid, name) in LEGACY_MODELS {
        if ctx.is_claimed(VID_ASTRO, pid) {
            continue;
        }
        let colls = ctx
            .find(VID_ASTRO, pid, |coll| {
                is_legacy_vendor_coll(coll)
                    || (coll.page == 0 && (coll.iface == 6 || coll.iface == -1))
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let mut status = DeviceStatus::new("", name, "USB base station", DeviceKind::Headset);
            if poll_legacy_collection(&coll, name, &mut status) {
                ctx.add(status, VID_ASTRO, pid);
                break;
            }
        }
    }
}
