// SONiX 2.4 GHz keyboard receivers. Protocol details from
// github.com/donglover69/sonix-keyboard-studio (README, "2.4G dongles"),
// github.com/deddroid/ak820-rs (src/device.rs, src/protocol.rs), and
// github.com/usharik/ak820-studio (Sources/AK820Kit/Keyboard.swift).
// Lofree Flow2 LF2-v1 custom firmware: github.com/softerist/lofree.
// No license is specified in the supplied source.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{BatteryBand, BatteryOutcome, DeviceKind, DeviceStatus};
use crate::util::{hex4, stamp_battery_report, tick_ms};

const LEN: usize = 32;

struct Dongle {
    vid: u16,
    pid: u16,
    iface: i32,
}

// iface < 0 matches the vendor collection on any interface.
const DONGLES: &[Dongle] = &[
    Dongle { vid: 0x05AC, pid: 0x024F, iface: 3 },
    Dongle { vid: 0x0C45, pid: 0xFEFE, iface: 3 },
    Dongle { vid: 0x0C45, pid: 0xFDFD, iface: 3 },
    Dongle { vid: 0x0C45, pid: 0xFEF9, iface: 3 },
    Dongle { vid: 0x0C45, pid: 0xFEFA, iface: 3 },
    Dongle { vid: 0x0C45, pid: 0xFEFD, iface: 3 },
    Dongle { vid: 0x342D, pid: 0xE479, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE411, iface: 1 },
    Dongle { vid: 0x342D, pid: 0xE489, iface: 2 },
    Dongle { vid: 0x342D, pid: 0xE485, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE4BC, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE4C2, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE407, iface: -1 },
    Dongle { vid: 0x388D, pid: 0x0003, iface: -1 },
    Dongle { vid: 0x0DB0, pid: 0x0CA0, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x30BD, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE51A, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE487, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE537, iface: -1 },
    Dongle { vid: 0x19F5, pid: 0x3245, iface: -1 },
    Dongle { vid: 0x362D, pid: 0xD028, iface: -1 },
    Dongle { vid: 0x362D, pid: 0xD030, iface: -1 },
    Dongle { vid: 0x362D, pid: 0xD101, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE49F, iface: -1 },
    Dongle { vid: 0x0DB0, pid: 0x8A8F, iface: -1 },
    Dongle { vid: 0x373B, pid: 0x111F, iface: -1 },
    Dongle { vid: 0x55D4, pid: 0x0664, iface: -1 },
    Dongle { vid: 0xFFFE, pid: 0x003D, iface: -1 },
    Dongle { vid: 0xFFFE, pid: 0x0047, iface: -1 },
    Dongle { vid: 0x373B, pid: 0x1053, iface: -1 },
    Dongle { vid: 0x6D66, pid: 0x8888, iface: -1 },
    Dongle { vid: 0x373B, pid: 0x1151, iface: -1 },
    Dongle { vid: 0x373B, pid: 0x1193, iface: -1 },
    Dongle { vid: 0x373B, pid: 0x11FF, iface: -1 },
    Dongle { vid: 0x6D66, pid: 0x8572, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x3122, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE4C5, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE471, iface: -1 },
    Dongle { vid: 0x19F5, pid: 0x32F5, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x3035, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x3005, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xEA80, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x2003, iface: -1 },
    Dongle { vid: 0x362D, pid: 0xD107, iface: -1 },
    Dongle { vid: 0x362D, pid: 0x1310, iface: -1 },
    Dongle { vid: 0x362D, pid: 0x1313, iface: -1 },
    Dongle { vid: 0x362D, pid: 0x1316, iface: -1 },
    Dongle { vid: 0x362D, pid: 0x1329, iface: -1 },
    Dongle { vid: 0x362D, pid: 0x132B, iface: -1 },
    Dongle { vid: 0x362D, pid: 0x150C, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x300E, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x30A9, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x30C3, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x30CC, iface: -1 },
    Dongle { vid: 0x36B0, pid: 0x30DB, iface: -1 },
    Dongle { vid: 0x19F5, pid: 0x3265, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE40B, iface: -1 },
    Dongle { vid: 0x1EA7, pid: 0xCED3, iface: -1 },
    Dongle { vid: 0x222C, pid: 0x111C, iface: -1 },
    Dongle { vid: 0x28E9, pid: 0x3199, iface: -1 },
    Dongle { vid: 0x28E9, pid: 0xCB0C, iface: -1 },
    Dongle { vid: 0x28E9, pid: 0xCB66, iface: -1 },
    Dongle { vid: 0x3869, pid: 0x63E1, iface: -1 },
    Dongle { vid: 0x3869, pid: 0x7C18, iface: -1 },
    Dongle { vid: 0x379A, pid: 0x0303, iface: -1 },
    Dongle { vid: 0x514B, pid: 0x4D02, iface: -1 },
    Dongle { vid: 0xA1C3, pid: 0xB0BB, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE406, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE421, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE453, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE494, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE4D2, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE4D3, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE4E3, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE50A, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE538, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE543, iface: -1 },
    Dongle { vid: 0x342D, pid: 0xE554, iface: -1 },
];

fn is_65_byte(vid: u16, pid: u16) -> bool {
    vid == 0x0C45 && (pid == 0xFEF9 || pid == 0xFEFA)
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |total, byte| total.wrapping_add(*byte))
}

fn level_request() -> [u8; LEN + 1] {
    let mut request = [0u8; LEN + 1];
    request[1] = 0x20;
    request[2] = 0x01;
    request[LEN] = sum(&request[1..LEN]);
    request
}

// The report ID is stripped by HidDev::read.
fn query_level(dev: &HidDev) -> Option<u8> {
    let request = level_request();
    dev.flush();
    if !dev.write(&request, 500) {
        return None;
    }
    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u32::MAX as u64) as u32)?;
        if reply.get(0..3) == Some(&[0x20, 0x01, 0x00]) {
            if let Some(level) = reply.get(3) {
                return Some(*level);
            }
        }
    }
}

fn read_info_packet(dev: &HidDev, addr: u16, last: bool, out: &mut [u8; 24]) -> bool {
    let mut request = [0u8; LEN + 1];
    request[1] = 0xAA;
    request[2] = 0x10;
    request[3] = 24;
    request[4] = addr as u8;
    request[5] = (addr >> 8) as u8;
    request[7] = u8::from(last);
    dev.flush();
    if !dev.write(&request, 500) {
        return false;
    }
    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return false;
        }
        let Some(reply) = dev.read(left.min(u32::MAX as u64) as u32) else {
            return false;
        };
        if reply.len() < 32
            || reply.get(0..3) != Some(&[0x55, 0x10, 24])
            || reply.get(3) != Some(&request[4])
            || reply.get(4) != Some(&request[5])
        {
            continue;
        }
        if let Some(data) = reply.get(8..32) {
            out.copy_from_slice(data);
            return true;
        }
    }
}

fn query_device_info(dev: &HidDev) -> Option<(u8, bool)> {
    let mut first = [0u8; 24];
    let mut second = [0u8; 24];
    if !read_info_packet(dev, 0, false, &mut first)
        || !read_info_packet(dev, 24, true, &mut second)
    {
        return None;
    }
    let mut info = [0u8; 48];
    info[..24].copy_from_slice(&first);
    info[24..].copy_from_slice(&second);
    if info[16] > 3 || !(1..=100).contains(&info[17]) {
        return None;
    }
    Some((info[17], info[18] != 0))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Flow2 {
    Level,
    NoReading,
    Stock,
    Silent,
    Failed,
    Invalid,
}

fn query_flow2(dev: &HidDev, status: &mut DeviceStatus, deadline: u64) -> Flow2 {
    let request = level_request();
    dev.flush();
    // Both attempts share the collection's absolute budget, including their writes.
    let end = deadline.min(tick_ms().saturating_add(2000));
    let write_ms = end.saturating_sub(tick_ms()).min(500) as u32;
    if write_ms == 0 {
        return Flow2::Silent;
    }
    if !dev.write(&request, write_ms) {
        return Flow2::Failed;
    }
    let mut missed = Flow2::Silent;
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return missed;
        }
        let Some(reply) = dev.read(left.min(u32::MAX as u64) as u32) else {
            return missed;
        };
        if reply.get(0..3) != Some(&[0x20, 0x01, 0x00]) || reply.len() < 4 {
            continue;
        }
        // A truncated LF2 reply or unsupported version remains retryable.
        if reply.len() == 4 {
            return Flow2::Stock;
        }
        missed = Flow2::Invalid;
        if reply.len() != LEN {
            continue;
        }
        if reply.get(5..8) != Some(&[b'L', b'F', b'2']) {
            if reply.as_slice() == &request[1..] {
                return Flow2::Stock;
            }
            continue;
        }
        if reply.get(8) != Some(&1) || reply.get(31).copied() != Some(sum(&reply[..31])) {
            continue;
        }
        let legacy = reply.get(9..31).is_some_and(|bytes| bytes.iter().all(|b| *b == 0));
        let (Some(&level), Some(&valid)) = (reply.get(3), reply.get(4)) else {
            continue;
        };
        if valid == 0 && level == 0xFF {
            if legacy {
                return Flow2::NoReading;
            }
            continue;
        }
        if valid != 1 || level > 100 {
            continue;
        }
        if !legacy {
            let (Some(&power), Some(&band)) = (reply.get(11), reply.get(12)) else {
                continue;
            };
            if reply.get(9) != Some(&0x50)
                || reply.get(10) != Some(&1)
                || !matches!(power, 0 | 0x64 | 0x65 | 0x66)
                || band != (if level <= 5 { 2 } else if level <= 20 { 1 } else { 0 })
                || !reply.get(13..31).is_some_and(|bytes| bytes.iter().all(|b| *b == 0))
            {
                continue;
            }
            status.battery_band = match band {
                2 => BatteryBand::Critical,
                1 => BatteryBand::Low,
                _ => BatteryBand::Normal,
            };
            status.charge_known = power != 0;
            status.charging = power == 0x64;
            status.full = power == 0x66;
        }
        status.percent = Some(level);
        return Flow2::Level;
    }
}

#[derive(Default)]
struct Flow2State {
    stock: BTreeSet<String>,
    keys: BTreeMap<String, String>,
}

static FLOW2_STATE: OnceLock<Mutex<Flow2State>> = OnceLock::new();

fn flow2_state() -> &'static Mutex<Flow2State> {
    FLOW2_STATE.get_or_init(|| Mutex::new(Flow2State::default()))
}

fn flow2_outcome(got: Flow2) -> BatteryOutcome {
    match got {
        Flow2::Level => BatteryOutcome::Reported,
        Flow2::NoReading => BatteryOutcome::Unavailable,
        Flow2::Invalid => BatteryOutcome::InvalidResponse,
        Flow2::Failed => BatteryOutcome::QueryFailed,
        Flow2::Stock | Flow2::Silent => BatteryOutcome::NoResponse,
    }
}

fn flow2_strength(got: Flow2) -> u8 {
    match got {
        Flow2::Level => 5,
        Flow2::NoReading => 4,
        Flow2::Invalid => 3,
        Flow2::Failed => 2,
        Flow2::Stock | Flow2::Silent => 1,
    }
}

fn poll_flow2_receiver(ctx: &mut PollContext) {
    const VID: u16 = 0x388D;
    const PID: u16 = 0x0002;
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let receivers: Vec<HidColl> = ctx
        .find(VID, PID, |c| {
            c.iface == 0
                && c.page == 0x0001
                && c.usage == 0
                && c.in_len == 64
                && c.out_len == 64
                && c.feat_len == 0
        })
        .into_iter()
        .cloned()
        .collect();
    let via: Vec<HidColl> = ctx
        .find(VID, PID, |c| {
            c.iface == 2
                && c.page == 0xFF60
                && c.usage == 0x0061
                && c.in_len == 33
                && c.out_len == 33
        })
        .into_iter()
        .cloned()
        .collect();

    let mut present = BTreeSet::new();
    for coll in &via {
        let paired = receivers.iter().any(|rx| {
            // On a non-removable port the interfaces have no common container.
            rx.transport_id == coll.transport_id
                || (rx.transport_id.starts_with("path:")
                    && coll.transport_id.starts_with("path:"))
        });
        if paired {
            present.insert(format!("{}|{}", coll.transport_id, coll.path_string()));
        }
    }

    let mut state = flow2_state().lock().unwrap_or_else(|p| p.into_inner());
    state.stock.retain(|id| present.contains(id));
    state.keys.retain(|transport, _| via.iter().any(|c| &c.transport_id == transport));

    let mut handled = BTreeSet::new();
    for coll in &via {
        let collection_id = format!("{}|{}", coll.transport_id, coll.path_string());
        if !present.contains(&collection_id) || state.stock.contains(&collection_id) {
            continue;
        }
        let bound = !coll.transport_id.is_empty();
        if bound && handled.contains(&coll.transport_id) {
            continue;
        }

        let mut status = DeviceStatus::new(
            "sonix:388D:0002",
            "Lofree Flow 2",
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        status.pid = PID;
        if bound {
            if !state.keys.contains_key(&coll.transport_id) {
                // The first free key preserves a receiver's name and history across ports.
                let base = status.key.clone();
                let mut key = base.clone();
                let mut slot = 2usize;
                while state.keys.values().any(|used| used == &key) {
                    key = format!("{base}#{slot}");
                    slot += 1;
                }
                state.keys.insert(coll.transport_id.clone(), key);
            }
            if let Some(key) = state.keys.get(&coll.transport_id) {
                status.key = key.clone();
            }
            status.raw_report_policy = true;
            status.transport_id = coll.transport_id.clone();
            status.cache_identity = format!("flow2:{}", coll.transport_id);
            status.note = tr!("Battery unavailable").to_string();
        } else {
            status.grace_sec = 1800;
        }

        let deadline = tick_ms().saturating_add(4000);
        let mut got = Flow2::Failed;
        if let Some(dev) = HidDev::open(coll) {
            got = query_flow2(&dev, &mut status, deadline);
            if matches!(got, Flow2::Silent | Flow2::Invalid) {
                let retry = query_flow2(&dev, &mut status, deadline);
                if retry == Flow2::Stock || flow2_strength(retry) > flow2_strength(got) {
                    got = retry;
                }
            }
        }
        if got == Flow2::Stock {
            state.stock.insert(collection_id);
            continue;
        }
        if !bound && !matches!(got, Flow2::Level | Flow2::NoReading) {
            continue;
        }
        status.outcome = flow2_outcome(got);
        if got == Flow2::Level {
            stamp_battery_report(&mut status);
            status.note.clear();
        }
        ctx.add(status, VID, PID);
        if !bound {
            break;
        }
        handled.insert(coll.transport_id.clone());
    }
}

fn keyboard_name(coll: &HidColl) -> String {
    let mut name = hid::hid_product(coll);
    if name.len() > " 2.4G".len() && name.ends_with(" 2.4G") {
        name.truncate(name.len() - " 2.4G".len());
    }
    if name.is_empty() {
        "Wireless keyboard".to_string()
    } else {
        name
    }
}

pub fn poll_sonix(ctx: &mut PollContext) {
    for dongle in DONGLES {
        if ctx.is_claimed(dongle.vid, dongle.pid) {
            continue;
        }
        let collections: Vec<HidColl> = ctx
            .find(dongle.vid, dongle.pid, |c| {
                (dongle.iface < 0 || c.iface == dongle.iface)
                    && c.page == 0xFF60
                    && c.usage == 0x0061
                    && c.out_len == c.in_len
                    && (c.out_len == 33
                        || (is_65_byte(dongle.vid, dongle.pid) && c.out_len == 65))
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in &collections {
            let Some(dev) = HidDev::open(coll) else {
                continue;
            };
            // The first request can go unanswered while the 2.4 GHz link wakes up.
            let mut level = query_level(&dev).or_else(|| query_level(&dev));
            let mut charging = false;
            if dongle.vid == 0x0C45 && level.is_none_or(|value| value == 0) {
                if let Some((info_level, info_charging)) = query_device_info(&dev) {
                    level = Some(info_level);
                    charging = info_charging;
                }
            }
            let Some(level) = level else {
                continue;
            };
            let key = format!("sonix:{}:{}", hex4(dongle.vid), hex4(dongle.pid));
            let name = keyboard_name(coll);
            let mut status = DeviceStatus::new(
                &key,
                &name,
                "2.4 GHz receiver",
                DeviceKind::Keyboard,
            );
            status.connected = (1..=100).contains(&level);
            if status.connected {
                status.percent = Some(level);
            }
            status.charging = status.connected && charging;
            status.grace_sec = 1800;
            ctx.add(status, dongle.vid, dongle.pid);
            break;
        }
    }
    poll_flow2_receiver(ctx);
}
