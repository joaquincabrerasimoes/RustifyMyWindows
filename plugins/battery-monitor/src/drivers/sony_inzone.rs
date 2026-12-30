// Sony INZONE HCI protocol and battery replies.
// Protocol sources: github.com/Sapd/HeadsetControl (sony_inzone_protocol.hpp,
// sony_inzone_buds.hpp) and INZONE Hub 1.0.20.
// Buds reply layout and left-first order:
// github.com/kinako19/inzone-buds-battery-tray and
// github.com/takamachi66/inzone-buds-battery-tray (docs/protocol*.md).

use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x054C;
const BATTERY_INFO: u8 = 0x04;
const GET: u8 = 0x01;
const RET: u8 = 0x10;
const NOTIFY_ACTIVE: u8 = 0xA0;

static NEXT_TID: Mutex<u16> = Mutex::new(1);

struct Event {
    id: u8,
    kind: u8,
    tid: u16,
    payload: Vec<u8>,
}

enum Reply {
    Ok(Vec<u8>),
    NoReply,
    Failed,
}

fn next_tid() -> u16 {
    let mut tid = NEXT_TID.lock().unwrap_or_else(|p| p.into_inner());
    *tid = tid.wrapping_add(1);
    if *tid <= 1 {
        *tid = 2; // TID 1 is used by the dongle's own notifications.
    }
    *tid
}

fn battery_get(tid: u16) -> [u8; 12] {
    let mut packet = [
        0x01,
        0x00,
        0xFC,
        8,
        0x96,
        0xC3,
        0x41,
        BATTERY_INFO,
        GET,
        tid as u8,
        (tid >> 8) as u8,
        0,
    ];
    packet[11] = packet[4..11]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    packet
}

fn parse_event(frame: &[u8]) -> Option<Event> {
    if frame.len() < 12
        || frame.get(0) != Some(&0x04)
        || frame.get(1) != Some(&0xFF)
        || frame.get(3) != Some(&0x00)
        || frame.get(4) != Some(&0x96)
        || frame.get(5) != Some(&0xC3)
        || frame.get(6).map(|byte| byte >> 4) != Some(1)
    {
        return None;
    }

    let checksum = frame[3..frame.len() - 1]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    if frame.last().copied() != Some(checksum) {
        return None;
    }

    Some(Event {
        id: *frame.get(7)?,
        kind: *frame.get(8)?,
        tid: u16::from_le_bytes([*frame.get(9)?, *frame.get(10)?]),
        payload: frame.get(11..frame.len() - 1)?.to_vec(),
    })
}

fn parse_hid_event(report: &[u8]) -> Option<Event> {
    if report.len() < 15 || report.first() != Some(&0x02) {
        return None;
    }
    let len = usize::from(*report.get(1)?);
    if !(12..=62).contains(&len) || report.len() < len + 2 {
        return None;
    }
    parse_event(report.get(2..len + 2)?)
}

fn next_serial_event(buffer: &mut Vec<u8>) -> Option<Event> {
    while let Some(first) = buffer.first().copied() {
        let total = match first {
            0x04 => {
                if buffer.len() < 3 {
                    return None;
                }
                3 + usize::from(buffer[2])
            }
            0x01 => {
                if buffer.len() < 4 {
                    return None;
                }
                4 + usize::from(buffer[3])
            }
            _ => {
                buffer.remove(0);
                continue;
            }
        };
        if buffer.len() < total {
            return None;
        }
        let event = if first == 0x04 {
            parse_event(&buffer[..total])
        } else {
            None
        };
        buffer.drain(..total);
        if event.is_some() {
            return event;
        }
    }
    None
}

fn is_battery_reply(event: &Event, tid: u16, min_payload: usize) -> bool {
    event.id == BATTERY_INFO
        && event.tid == tid
        && event.payload.len() >= min_payload
        && (event.kind == RET || event.kind == NOTIFY_ACTIVE)
}

fn get_hid_battery(dev: &HidDev, min_payload: usize) -> Reply {
    let tid = next_tid();
    let mut request = [0u8; 64];
    request[0] = 0x02;
    request[1] = 12;
    request[2..14].copy_from_slice(&battery_get(tid));

    dev.flush();
    if !dev.write(&request, 500) {
        return Reply::Failed;
    }

    let end = tick_ms().saturating_add(1500);
    while tick_ms() < end {
        let left = end.saturating_sub(tick_ms()).min(u32::MAX as u64) as u32;
        let Some(report) = dev.read(left) else {
            return Reply::NoReply;
        };
        if report.len() < 15 {
            return Reply::NoReply;
        }
        let Some(event) = parse_hid_event(&report) else {
            continue;
        };
        if is_battery_reply(&event, tid, min_payload) {
            return Reply::Ok(event.payload);
        }
    }
    Reply::NoReply
}

fn level(value: u8) -> Option<u8> {
    (value <= 100).then_some(value)
}

fn pct(value: Option<u8>) -> String {
    value.map_or_else(|| "-".to_string(), |percent| format!("{percent}%"))
}

fn set_headset_battery(status: &mut DeviceStatus, payload: &[u8]) {
    let Some((&charging, &percent)) = payload.first().zip(payload.get(1)) else {
        return;
    };
    status.connected = percent != 0xFF;
    status.percent = if status.connected { level(percent) } else { None };
    status.charging = charging != 0;
}

fn status(pid: u16, name: &str) -> DeviceStatus {
    DeviceStatus::new(
        &format!("inzone:{}", hex4(pid)),
        name,
        "2.4 GHz receiver",
        DeviceKind::Headset,
    )
}

#[repr(C)]
struct Dcb {
    length: u32,
    baud_rate: u32,
    flags: u32,
    reserved: u16,
    xon_limit: u16,
    xoff_limit: u16,
    byte_size: u8,
    parity: u8,
    stop_bits: u8,
    xon_char: i8,
    xoff_char: i8,
    error_char: i8,
    eof_char: i8,
    event_char: i8,
    reserved1: u16,
}

#[repr(C)]
struct CommTimeouts {
    read_interval: u32,
    read_multiplier: u32,
    read_constant: u32,
    write_multiplier: u32,
    write_constant: u32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const core::ffi::c_void,
        creation: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn CloseHandle(handle: isize) -> i32;
    fn GetCommState(handle: isize, dcb: *mut Dcb) -> i32;
    fn SetCommState(handle: isize, dcb: *const Dcb) -> i32;
    fn SetCommTimeouts(handle: isize, timeouts: *const CommTimeouts) -> i32;
    fn PurgeComm(handle: isize, flags: u32) -> i32;
    fn WriteFile(
        handle: isize,
        buffer: *const core::ffi::c_void,
        length: u32,
        written: *mut u32,
        overlapped: *mut core::ffi::c_void,
    ) -> i32;
    fn ReadFile(
        handle: isize,
        buffer: *mut core::ffi::c_void,
        length: u32,
        read: *mut u32,
        overlapped: *mut core::ffi::c_void,
    ) -> i32;
}

struct SerialHandle(isize);

impl Drop for SerialHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

// INZONE Hub keeps this port open while it runs.
fn get_serial_battery(port: &str) -> Option<Vec<u8>> {
    let path: Vec<u16> = format!(r"\\.\{port}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let raw = unsafe {
        CreateFileW(
            path.as_ptr(),
            0x8000_0000 | 0x4000_0000,
            0,
            std::ptr::null(),
            3,
            0,
            0,
        )
    };
    if raw == -1 {
        return None;
    }
    let handle = SerialHandle(raw);

    let mut dcb: Dcb = unsafe { std::mem::zeroed() };
    dcb.length = std::mem::size_of::<Dcb>() as u32;
    let timeouts = CommTimeouts {
        read_interval: u32::MAX,
        read_multiplier: u32::MAX,
        read_constant: 300,
        write_multiplier: 0,
        write_constant: 1000,
    };
    let tid = next_tid();
    if unsafe { GetCommState(handle.0, &mut dcb) } == 0 {
        return None;
    }

    dcb.baud_rate = 460800;
    dcb.byte_size = 8;
    dcb.parity = 0;
    dcb.stop_bits = 0;
    const CONTROL_MASK: u32 =
        (1 << 0) | (1 << 2) | (1 << 3) | (3 << 4) | (1 << 8) | (1 << 9) | (3 << 12);
    dcb.flags = (dcb.flags & !CONTROL_MASK) | (1 << 0) | (1 << 4) | (1 << 12);
    if unsafe { SetCommState(handle.0, &dcb) } == 0
        || unsafe { SetCommTimeouts(handle.0, &timeouts) } == 0
    {
        return None;
    }

    unsafe {
        PurgeComm(handle.0, 0x0008 | 0x0004);
    }
    let request = battery_get(tid);
    let mut written = 0u32;
    if unsafe {
        WriteFile(
            handle.0,
            request.as_ptr().cast(),
            request.len() as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    } == 0
        || written as usize != request.len()
    {
        return None;
    }

    let mut buffer = Vec::new();
    let end = tick_ms().saturating_add(1500);
    while tick_ms() < end {
        let mut chunk = [0u8; 256];
        let mut count = 0u32;
        if unsafe {
            ReadFile(
                handle.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut count,
                std::ptr::null_mut(),
            )
        } == 0
        {
            break;
        }
        let Some(bytes) = chunk.get(..count as usize) else {
            break;
        };
        buffer.extend_from_slice(bytes);
        while let Some(event) = next_serial_event(&mut buffer) {
            if is_battery_reply(&event, tid, 2) {
                return Some(event.payload);
            }
        }
    }
    None
}

pub fn poll_sony_inzone(ctx: &mut PollContext) {
    // Headsets reply [charging][percent]; Buds reply three [status][percent] pairs.
    for (pid, name, buds, min_payload) in [
        (0x0FA8, "Sony INZONE H9 II", false, 2),
        (0x0EBF, "Sony INZONE H5", false, 2),
        (0x0EC2, "Sony INZONE Buds", true, 6),
    ] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let collections: Vec<_> = ctx
            .find(VID, pid, |coll| coll.page == 0xFF04 && coll.out_len >= 64)
            .into_iter()
            .cloned()
            .collect();
        let mut added = false;
        let mut no_reply = false;

        for coll in collections {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let payload = match get_hid_battery(&dev, min_payload) {
                Reply::Ok(payload) => payload,
                Reply::NoReply => {
                    no_reply = true;
                    continue;
                }
                Reply::Failed => continue,
            };
            let mut device = status(pid, name);
            if buds {
                let (Some(&left_raw), Some(&right_raw), Some(&case_raw)) =
                    (payload.get(1), payload.get(3), payload.get(5))
                else {
                    continue;
                };
                let left = level(left_raw);
                let right = level(right_raw);
                let case_level = level(case_raw);
                device.percent = match (left, right) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) | (None, Some(a)) => Some(a),
                    (None, None) => None,
                };
                device.connected = device.percent.is_some();
                if device.connected {
                    device.detail = tf!("L {0}, R {1}", pct(left), pct(right));
                    if case_level.is_some() {
                        device.detail.push_str(&tf!(", case {0}", pct(case_level)));
                    }
                    for (component_name, percent) in [
                        (tr!("Left"), left),
                        (tr!("Right"), right),
                        (tr!("Case"), case_level),
                    ] {
                        if let Some(percent) = percent {
                            device.batteries.push(BatteryComponent {
                                name: component_name.into(),
                                percent: Some(percent),
                                charging: false,
                                full: false,
                            });
                        }
                    }
                }
            } else {
                set_headset_battery(&mut device, &payload);
            }
            ctx.add(device, VID, pid);
            added = true;
            break;
        }

        // With both buds in the case, the dongle takes the request but does not answer.
        if buds && no_reply && !added {
            let mut device = status(pid, name);
            device.connected = false;
            ctx.add(device, VID, pid);
        }
    }

    // The first-generation H9 and H7 share the 054C:0E53 dongle and its serial port.
    if !ctx.is_claimed(VID, 0x0E53) {
        for port in crate::serial::find_usb_ports(VID, 0x0E53) {
            let Some(payload) = get_serial_battery(&port) else {
                continue;
            };
            if payload.len() < 2 {
                continue;
            }
            let mut device = status(0x0E53, "Sony INZONE H9 / H7");
            set_headset_battery(&mut device, &payload);
            // Keep the last level dimmed while INZONE Hub holds the port.
            device.grace_sec = 3600;
            ctx.add(device, VID, 0x0E53);
            break;
        }
    }
}
