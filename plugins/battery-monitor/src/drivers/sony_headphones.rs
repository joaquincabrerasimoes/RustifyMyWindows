// Sony Bluetooth headphones and earbuds, using the read-only MDR requests from
// the Sony Headphones Connect protocol.
// Service UUIDs and protocol details: Gadgetbridge
// (SonyHeadphonesCoordinator, SonyHeadphonesIoThread, Sony protocol implementations)
// and the sonymdr_open MDR v2 Table-1 specification.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::bt_gate::Gate;
use crate::devices::PollContext;
use crate::devprops::{self, DEVPKEY_DEVICE_FRIENDLY_NAME};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::rfcomm::{Guid, RfcommSocket};
use crate::util::tick_ms;

const MDR_V1: Guid = Guid {
    data1: 0x96CC203E,
    data2: 0x5068,
    data3: 0x46AD,
    data4: [0xB3, 0x2D, 0xE3, 0x16, 0xF5, 0xE0, 0x69, 0xBA],
};
const MDR_V2: Guid = Guid {
    data1: 0x956C7B26,
    data2: 0xD49A,
    data3: 0x4BA8,
    data4: [0xB0, 0x3F, 0xB1, 0x7D, 0x39, 0x3C, 0xB6, 0xE2],
};

const START: u8 = 0x3E;
const END: u8 = 0x3C;
const ESCAPE: u8 = 0x3D;
const TYPE_ACK: u8 = 0x01;
const TYPE_COMMAND: u8 = 0x0C;
const BATTERY_SINGLE: u8 = 0x00;
const BATTERY_DUAL: u8 = 0x01;
const BATTERY_CASE: u8 = 0x0A;
const BATTERY_CASE_PLAIN: u8 = 0x02;
const BATTERY_SINGLE_V2: u8 = 0x08;
const BATTERY_DUAL_V2: u8 = 0x09;

struct Headphones {
    name: String,
    addr_text: String,
    addr: u64,
}

fn find_connected_sony() -> Vec<Headphones> {
    let devices = devprops::all_present_devices();
    let mut sony = std::collections::HashSet::new();

    // Profile nodes carry Sony's vendor ID with source 2 (USB) or source 1
    // (Bluetooth SIG). Their final twelve address digits identify device nodes.
    for device in &devices {
        let id = device.instance_id.to_ascii_uppercase();
        if !id.starts_with("BTHENUM\\")
            || (!id.contains("_VID&0002054C_") && !id.contains("_VID&0001054C_"))
        {
            continue;
        }
        if let Some(tail) = id.rfind("_C00000000") {
            if tail >= 12 {
                sony.insert(id[tail - 12..tail].to_string());
            }
        }
    }

    let mut out = Vec::new();
    for device in &devices {
        let id = device.instance_id.to_ascii_uppercase();
        let Some(rest) = id.strip_prefix("BTHENUM\\DEV_") else {
            continue;
        };
        let Some(hex) = rest.get(..12) else {
            continue;
        };
        if !sony.contains(hex) {
            continue;
        }
        let Ok(addr) = u64::from_str_radix(hex, 16) else {
            continue;
        };
        if addr == 0 || device.connected != Some(true) {
            continue;
        }
        let Some(name) = device.string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME) else {
            continue;
        };
        // WH-1000XM6 can yield a spurious right-earbud level through MDR.
        if name.to_uppercase().contains("WH-1000XM6") {
            continue;
        }
        out.push(Headphones {
            name,
            addr_text: hex.to_string(),
            addr,
        });
    }
    out
}

struct Message {
    kind: u8,
    seq: u8,
    payload: Vec<u8>,
}

fn encode(kind: u8, seq: u8, payload: &[u8]) -> Vec<u8> {
    let mut raw = vec![kind, seq];
    raw.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    raw.extend_from_slice(payload);
    let checksum = raw.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    raw.push(checksum);

    let mut frame = vec![START];
    for byte in raw {
        if byte == START || byte == END || byte == ESCAPE {
            frame.push(ESCAPE);
            frame.push(byte & 0xEF);
        } else {
            frame.push(byte);
        }
    }
    frame.push(END);
    frame
}

// Takes the first complete, valid frame and drops bytes preceding it.
fn take_message(buffer: &mut Vec<u8>) -> Option<Message> {
    loop {
        let start = buffer.iter().position(|byte| *byte == START);
        match start {
            Some(0) => {}
            Some(n) => {
                buffer.drain(..n);
            }
            None => {
                buffer.clear();
                return None;
            }
        }

        let Some(end) = buffer
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, byte)| **byte == END || **byte == START)
            .map(|(index, _)| index)
        else {
            return None;
        };
        if buffer[end] == START {
            buffer.drain(..end);
            continue;
        }

        let mut raw = Vec::new();
        let mut index = 1;
        let mut bad = false;
        while index < end {
            if buffer[index] == ESCAPE {
                index += 1;
                if index >= end {
                    bad = true;
                    break;
                }
                raw.push(buffer[index] | 0x10);
            } else {
                raw.push(buffer[index]);
            }
            index += 1;
        }
        buffer.drain(..=end);
        if bad || raw.len() < 7 {
            continue;
        }
        let length = u32::from_be_bytes([raw[2], raw[3], raw[4], raw[5]]) as usize;
        if length != raw.len() - 7 {
            continue;
        }
        let checksum = raw[..raw.len() - 1]
            .iter()
            .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
        if Some(&checksum) != raw.last() {
            continue;
        }
        return Some(Message {
            kind: raw[0],
            seq: raw[1],
            payload: raw[6..raw.len() - 1].to_vec(),
        });
    }
}

#[derive(Default)]
struct Battery {
    level: Option<u8>,
    left: Option<u8>,
    right: Option<u8>,
    case_level: Option<u8>,
    charging: bool,
    left_charging: bool,
    right_charging: bool,
    dual: bool,
}

struct BatteryCaps {
    known: bool,
    has_single: bool,
    single_type: u8,
    has_dual: bool,
    dual_type: u8,
    has_case: bool,
    case_type: u8,
}

impl Default for BatteryCaps {
    fn default() -> Self {
        Self {
            known: false,
            has_single: false,
            single_type: BATTERY_SINGLE,
            has_dual: false,
            dual_type: BATTERY_DUAL,
            has_case: false,
            case_type: BATTERY_CASE,
        }
    }
}

fn parse_support_functions(payload: &[u8], caps: &mut BatteryCaps) -> bool {
    if payload.len() < 3 || payload[0] != 0x07 || payload[1] != 0x00 {
        return false;
    }
    let count = usize::from(payload[2]);
    if payload.len() < 3 + 2 * count {
        return false;
    }
    *caps = BatteryCaps::default();
    for index in 0..count {
        match payload[3 + 2 * index] {
            0x20 => {
                caps.has_single = true;
                caps.single_type = BATTERY_SINGLE;
            }
            0x28 => {
                caps.has_single = true;
                caps.single_type = BATTERY_SINGLE_V2;
            }
            0x21 => {
                caps.has_dual = true;
                caps.dual_type = BATTERY_DUAL;
            }
            0x29 => {
                caps.has_dual = true;
                caps.dual_type = BATTERY_DUAL_V2;
            }
            0x22 => {
                caps.has_case = true;
                caps.case_type = BATTERY_CASE_PLAIN;
            }
            0x2A => {
                caps.has_case = true;
                caps.case_type = BATTERY_CASE;
            }
            _ => {}
        }
    }
    caps.known = caps.has_single || caps.has_dual;
    true
}

fn level(value: u8) -> Option<u8> {
    (value <= 100).then_some(value)
}

fn parse_battery(payload: &[u8], battery: &mut Battery) -> bool {
    if payload.len() < 4 {
        return false;
    }
    let (reply, kind) = if payload[0] == 0x23 || payload[0] == 0x25 {
        let kind = match payload[1] {
            BATTERY_SINGLE_V2 => BATTERY_SINGLE,
            BATTERY_DUAL_V2 => BATTERY_DUAL,
            BATTERY_CASE_PLAIN => BATTERY_CASE,
            other => other,
        };
        (0x11, kind)
    } else {
        (payload[0], payload[1])
    };
    if reply != 0x11 {
        return false;
    }

    match kind {
        BATTERY_SINGLE => {
            battery.level = level(payload[2]);
            battery.charging = payload[3] == 1;
            battery.level.is_some()
        }
        BATTERY_DUAL if payload.len() >= 6 => {
            battery.dual = true;
            battery.left = (payload[2] >= 1).then(|| level(payload[2])).flatten();
            battery.right = (payload[4] >= 1).then(|| level(payload[4])).flatten();
            battery.left_charging = payload[3] == 1;
            battery.right_charging = payload[5] == 1;
            battery.charging = battery.left_charging || battery.right_charging;
            battery.level = match (battery.left, battery.right) {
                (Some(left), Some(right)) => Some(left.min(right)),
                (left, right) => left.or(right),
            };
            battery.level.is_some()
        }
        BATTERY_CASE => {
            battery.case_level = (payload[2] >= 1).then(|| level(payload[2])).flatten();
            true
        }
        _ => false,
    }
}

struct Session {
    socket: RfcommSocket,
    deadline: u64,
    seq: u8,
    buffer: Vec<u8>,
}

impl Session {
    fn new(socket: RfcommSocket) -> Self {
        Self {
            socket,
            deadline: tick_ms().saturating_add(4000),
            seq: 0,
            buffer: Vec::new(),
        }
    }

    fn next(&mut self, until: u64) -> Option<Message> {
        loop {
            if let Some(message) = take_message(&mut self.buffer) {
                return Some(message);
            }
            let now = tick_ms();
            if now >= until || self.buffer.len() > 8192 {
                return None;
            }
            let mut chunk = [0u8; 512];
            let count = self.socket.recv_timeout(
                &mut chunk,
                Duration::from_millis(until.saturating_sub(now)),
            )?;
            if count == 0 {
                return None;
            }
            self.buffer.extend_from_slice(chunk.get(..count)?);
        }
    }

    fn ask(
        &mut self,
        payload: &[u8],
        reply_id: u8,
        timeout_ms: u64,
        match_sub_type: bool,
    ) -> Option<Message> {
        if !self.socket.send_all(
            &encode(TYPE_COMMAND, self.seq, payload),
            Duration::from_millis(1000),
        ) {
            return None;
        }
        let until = tick_ms().saturating_add(timeout_ms).min(self.deadline);
        while let Some(message) = self.next(until) {
            if message.kind == TYPE_ACK {
                self.seq = message.seq;
                continue;
            }
            if message.kind != TYPE_COMMAND {
                continue;
            }
            let _ = self.socket.send_all(
                &encode(TYPE_ACK, 1u8.wrapping_sub(message.seq), &[]),
                Duration::from_millis(1000),
            );
            if message.payload.first() == Some(&reply_id)
                && (!match_sub_type
                    || payload.len() < 2
                    || message.payload.get(1) == payload.get(1))
            {
                return Some(message);
            }
        }
        None
    }

    fn single(&mut self, request: u8, reply: u8, kind: u8, battery: &mut Battery) -> bool {
        let Some(message) = self.ask(&[request, kind], reply, 1200, true) else {
            return false;
        };
        let mut reading = Battery::default();
        if !parse_battery(&message.payload, &mut reading) || reading.dual {
            return false;
        }
        *battery = reading;
        true
    }

    fn dual(
        &mut self,
        request: u8,
        reply: u8,
        kind: u8,
        case_kind: u8,
        battery: &mut Battery,
    ) -> bool {
        let Some(message) = self.ask(&[request, kind], reply, 1200, true) else {
            return false;
        };
        let mut reading = Battery::default();
        if !parse_battery(&message.payload, &mut reading) || !reading.dual {
            return false;
        }
        if case_kind != 0xFF {
            if let Some(message) = self.ask(&[request, case_kind], reply, 800, true) {
                let _ = parse_battery(&message.payload, &mut reading);
            }
        }
        if reading.level.is_none() {
            return false;
        }
        *battery = reading;
        true
    }
}

fn read_battery(addr: u64, service: Guid, prefer_single: bool, battery: &mut Battery) -> bool {
    let Some(socket) = RfcommSocket::connect_uuid(addr, service, Duration::from_millis(4000))
    else {
        return false;
    };
    let mut session = Session::new(socket);
    // An eight-byte protocol-info reply selects v2; a shorter or absent reply selects v1.
    let v2 = session
        .ask(&[0x00, 0x00], 0x01, 1200, false)
        .is_some_and(|message| message.payload.len() >= 8);
    let request = if v2 { 0x22 } else { 0x10 };
    let reply = if v2 { 0x23 } else { 0x11 };

    if v2 {
        // Table-1 prevents probing an over-ear model with a dual-earbud request.
        let mut caps = BatteryCaps::default();
        if let Some(message) = session.ask(&[0x06, 0x00], 0x07, 1200, true) {
            let _ = parse_support_functions(&message.payload, &mut caps);
        }
        if caps.known {
            if caps.has_dual {
                return session.dual(
                    request,
                    reply,
                    caps.dual_type,
                    if caps.has_case { caps.case_type } else { 0xFF },
                    battery,
                );
            }
            if caps.has_single {
                return session.single(request, reply, caps.single_type, battery)
                    || (caps.single_type != BATTERY_SINGLE
                        && session.single(request, reply, BATTERY_SINGLE, battery));
            }
        } else if prefer_single {
            return session.single(request, reply, BATTERY_SINGLE, battery)
                || session.single(request, reply, BATTERY_SINGLE_V2, battery)
                || session.dual(request, reply, BATTERY_DUAL, BATTERY_CASE, battery)
                || session.dual(request, reply, BATTERY_DUAL_V2, BATTERY_CASE, battery);
        } else {
            return session.dual(request, reply, BATTERY_DUAL, BATTERY_CASE, battery)
                || session.dual(request, reply, BATTERY_DUAL_V2, BATTERY_CASE, battery)
                || session.single(request, reply, BATTERY_SINGLE, battery)
                || session.single(request, reply, BATTERY_SINGLE_V2, battery);
        }
        false
    } else {
        session.single(request, reply, BATTERY_SINGLE, battery)
            || session.dual(request, reply, BATTERY_DUAL, BATTERY_CASE, battery)
    }
}

fn pct(value: Option<u8>) -> String {
    value.map_or_else(|| "-".to_string(), |number| format!("{number}%"))
}

pub fn poll_sony_headphones(ctx: &mut PollContext) {
    static GATE: OnceLock<Mutex<Gate<DeviceStatus>>> = OnceLock::new();

    let list = find_connected_sony();
    let connected: Vec<u64> = list.iter().map(|headphones| headphones.addr).collect();
    let gate = GATE.get_or_init(|| Mutex::new(Gate::new()));
    let mut gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    gate.keep(&connected);

    for headphones in list {
        let now = tick_ms();
        if !gate.may_open(headphones.addr, now) {
            if let Some(last) = gate.last(headphones.addr) {
                ctx.out.push(last.clone());
            }
            continue;
        }

        let upper_name = headphones.name.to_uppercase();
        let prefer_single = upper_name.contains("WH-") || upper_name.contains("ULT");
        let mut battery = Battery::default();
        if !read_battery(headphones.addr, MDR_V1, prefer_single, &mut battery)
            && !read_battery(headphones.addr, MDR_V2, prefer_single, &mut battery)
        {
            gate.failed(headphones.addr, now);
            continue;
        }

        let mut status = DeviceStatus::new(
            &format!("sonymdr:{}", headphones.addr_text),
            &headphones.name,
            "Bluetooth",
            DeviceKind::Headset,
        );
        status.percent = battery.level;
        status.charging = battery.charging;
        if battery.dual {
            status.detail = tf!("L {0}, R {1}", pct(battery.left), pct(battery.right));
            if battery.case_level.is_some() {
                status.detail.push_str(&tf!(", case {0}", pct(battery.case_level)));
            }
            if let Some(percent) = battery.left {
                status.batteries.push(BatteryComponent {
                    name: String::from(tr!("Left")),
                    percent: Some(percent),
                    charging: battery.left_charging,
                    full: false,
                });
            }
            if let Some(percent) = battery.right {
                status.batteries.push(BatteryComponent {
                    name: String::from(tr!("Right")),
                    percent: Some(percent),
                    charging: battery.right_charging,
                    full: false,
                });
            }
            if let Some(percent) = battery.case_level {
                status.batteries.push(BatteryComponent {
                    name: String::from(tr!("Case")),
                    percent: Some(percent),
                    charging: false,
                    full: false,
                });
            }
        }
        // A busy link while Headphones Connect is open should not make them flicker.
        status.grace_sec = 180;
        gate.succeeded(headphones.addr, now, &status);
        ctx.out.push(status);
    }
}
