// Nothing / CMF audio battery status over the NT Link Bluetooth RFCOMM service.
// Protocol sources: radiance-project/ear-web, Vadim-Karpenko/ear-tray,
// and pedrordgs/nothing-ear. The query is the read-only 0xC007 command.
// Headphones, neckbands, and clips report one body battery (ID 0x06).

use std::mem::size_of;
use std::sync::{Mutex, OnceLock};

use crate::bt_gate::Gate;
use crate::devices::PollContext;
use crate::devprops::{
    all_present_devices, DEVPKEY_DEVICE_FRIENDLY_NAME, DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const AF_BTH: i32 = 32;
const SOCK_STREAM: i32 = 1;
const BTHPROTO_RFCOMM: i32 = 3;
const FIONBIO: i32 = 0x8004_667E_u32 as i32;
const WSAEWOULDBLOCK: i32 = 10035;
const INVALID_SOCKET: usize = usize::MAX;
const CMD_BATTERY: u16 = 0xC007;
const CMD_BATTERY_PUSH: u16 = 0xE001;
const DEVPROP_TYPE_BOOLEAN: u32 = 0x11;
const DEVPROP_TYPE_STRING: u32 = 0x12;

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const NT_LINK: Guid = Guid {
    data1: 0xAEAC4A03,
    data2: 0xDFF5,
    data3: 0x498F,
    data4: [0x84, 0x3A, 0x34, 0x48, 0x7C, 0xF1, 0x33, 0xEB],
};

/// (Without gaps, unlike the others: ws2bth.h packs it.)
#[repr(C, packed)]
struct SockAddrBth {
    address_family: u16,
    bt_addr: u64,
    service_class_id: Guid,
    port: u32,
}
const _: () = assert!(std::mem::offset_of!(SockAddrBth, bt_addr) == 2 && std::mem::size_of::<SockAddrBth>() == 30);

#[repr(C)]
struct WsaData {
    // (this order is the one of 64 bits)
    version: u16,
    high_version: u16,
    max_sockets: u16,
    max_udp_dg: u16,
    vendor_info: *mut u8,
    description: [u8; 257],
    system_status: [u8; 129],
}

#[repr(C)]
struct FdSet {
    count: u32,
    sockets: [usize; 64],
}

#[repr(C)]
struct TimeVal {
    seconds: i32,
    microseconds: i32,
}

#[link(name = "ws2_32", kind = "raw-dylib")]
unsafe extern "system" {
    fn WSAStartup(version: u16, data: *mut WsaData) -> i32;
    fn WSAGetLastError() -> i32;
    fn socket(af: i32, socket_type: i32, protocol: i32) -> usize;
    fn ioctlsocket(socket: usize, command: i32, argument: *mut u32) -> i32;
    fn connect(socket: usize, address: *const SockAddrBth, address_len: i32) -> i32;
    fn select(
        ignored: i32,
        read: *mut FdSet,
        write: *mut FdSet,
        error: *mut FdSet,
        timeout: *const TimeVal,
    ) -> i32;
    fn send(socket: usize, buffer: *const u8, length: i32, flags: i32) -> i32;
    fn recv(socket: usize, buffer: *mut u8, length: i32, flags: i32) -> i32;
    fn closesocket(socket: usize) -> i32;
}

struct Socket(usize);

impl Drop for Socket {
    fn drop(&mut self) {
        unsafe {
            closesocket(self.0);
        }
    }
}

struct Earbuds {
    name: String,
    addr_text: String,
    addr: u64,
}

#[derive(Default)]
struct Status {
    left: Option<u8>,
    right: Option<u8>,
    case_level: Option<u8>,
    left_charging: bool,
    right_charging: bool,
    case_charging: bool,
    body: Option<u8>,
    body_charging: bool,
}

fn looks_like_nothing_audio(name: &str) -> bool {
    let name = name.to_lowercase();
    let brand = name.contains("nothing") || name.contains("cmf");
    (brand
        && (name.contains("ear")
            || name.contains("buds")
            || name.contains("headphone")
            || name.contains("neckband")
            || name.contains("clip")))
        || name.contains("ear (")
        || name.contains("ear 3a")
}

fn find_connected_earbuds() -> Vec<Earbuds> {
    let mut out = Vec::new();
    for device in all_present_devices() {
        // The original reads the instance ID into a 512-wchar_t buffer.
        if device.instance_id.encode_utf16().count() >= 512 {
            continue;
        }
        let Some(prefix) = device.instance_id.get(..12) else {
            continue;
        };
        if !prefix.eq_ignore_ascii_case("BTHENUM\\DEV_") {
            continue;
        }
        let Some(hex) = device.instance_id.get(12..24) else {
            continue;
        };
        let Ok(addr) = u64::from_str_radix(hex, 16) else {
            continue;
        };
        if addr == 0 {
            continue;
        }

        let Some((connected_type, connected_data)) =
            device.property(&DEVPKEY_DEVICE_IS_CONNECTED)
        else {
            continue;
        };
        if connected_type != DEVPROP_TYPE_BOOLEAN
            || connected_data.first().copied().unwrap_or(0) == 0
        {
            continue;
        }

        let Some((name_type, name_data)) =
            device.property(&DEVPKEY_DEVICE_FRIENDLY_NAME)
        else {
            continue;
        };
        // The original supplies a 510-byte buffer for this property.
        if name_type != DEVPROP_TYPE_STRING || name_data.len() > 510 {
            continue;
        }
        let Some(name) = device.string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME) else {
            continue;
        };
        if !looks_like_nothing_audio(&name) {
            continue;
        }
        out.push(Earbuds {
            name,
            addr_text: hex.to_owned(),
            addr,
        });
    }
    out
}

fn start_winsock() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let mut data = std::mem::MaybeUninit::<WsaData>::uninit();
        unsafe { WSAStartup(0x0202, data.as_mut_ptr()) == 0 }
    })
}

fn wait_socket(socket: usize, for_write: bool, timeout_ms: i32) -> bool {
    let mut ready = FdSet {
        count: 1,
        sockets: [0; 64],
    };
    ready.sockets[0] = socket;
    let mut error = FdSet {
        count: 1,
        sockets: [0; 64],
    };
    error.sockets[0] = socket;
    let timeout = TimeVal {
        seconds: timeout_ms / 1000,
        microseconds: (timeout_ms % 1000) * 1000,
    };
    let ready_ptr: *mut FdSet = &mut ready;
    let selected = unsafe {
        select(
            0,
            if for_write {
                std::ptr::null_mut()
            } else {
                ready_ptr
            },
            if for_write {
                ready_ptr
            } else {
                std::ptr::null_mut()
            },
            &mut error,
            &timeout,
        )
    };
    selected > 0
        && ready.sockets[..ready.count.min(64) as usize].contains(&socket)
        && !error.sockets[..error.count.min(64) as usize].contains(&socket)
}

fn crc16_modbus(data: &[u8]) -> u16 {
    let mut crc = 0xFFFF_u16;
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

fn build_battery_query(seq: u8) -> [u8; 10] {
    let mut frame = [0x55, 0x60, 0x01, 0x07, 0xC0, 0x00, 0x00, seq, 0, 0];
    let crc = crc16_modbus(&frame[..8]).to_le_bytes();
    frame[8..10].copy_from_slice(&crc);
    frame
}

fn find_status(data: &[u8], out: &mut Status) -> bool {
    let mut found = false;
    let mut i = 0_usize;
    while i.checked_add(10).is_some_and(|end| end <= data.len()) {
        if data.get(i) != Some(&0x55)
            || data.get(i + 1) != Some(&0x60)
            || data.get(i + 2) != Some(&0x01)
        {
            i += 1;
            continue;
        }
        let Some(plen) = data.get(i + 5).map(|&v| usize::from(v)) else {
            break;
        };
        let total = 10 + plen;
        let Some(frame) = data.get(i..i + total) else {
            i += 1;
            continue;
        };
        let Some(&crc_lo) = frame.get(8 + plen) else {
            i += 1;
            continue;
        };
        let Some(&crc_hi) = frame.get(9 + plen) else {
            i += 1;
            continue;
        };
        let crc = u16::from_le_bytes([crc_lo, crc_hi]);
        if crc16_modbus(&frame[..8 + plen]) != crc {
            i += 1;
            continue;
        }
        let cmd = u16::from_le_bytes([
            frame.get(3).copied().unwrap_or(0),
            frame.get(4).copied().unwrap_or(0),
        ]);
        if cmd != CMD_BATTERY && cmd != CMD_BATTERY_PUSH {
            i += total;
            continue;
        }
        if plen < 1 {
            i += 1;
            continue;
        }
        let Some(&count_byte) = frame.get(8) else {
            i += 1;
            continue;
        };
        let count = usize::from(count_byte);
        if 1 + count * 2 > plen {
            i += 1;
            continue;
        }

        let mut status = Status::default();
        let mut any = false;
        for k in 0..count {
            let Some(&id) = frame.get(9 + k * 2) else {
                break;
            };
            let Some(&raw) = frame.get(10 + k * 2) else {
                break;
            };
            let percent = raw & 0x7F;
            if percent > 100 {
                continue;
            }
            let charging = raw & 0x80 != 0;
            match id {
                0x02 => {
                    status.left = Some(percent);
                    status.left_charging = charging;
                    any = true;
                }
                0x03 => {
                    status.right = Some(percent);
                    status.right_charging = charging;
                    any = true;
                }
                0x04 => {
                    status.case_level = Some(percent);
                    status.case_charging = charging;
                    any = true;
                }
                0x06 => {
                    status.body = Some(percent);
                    status.body_charging = charging;
                    any = true;
                }
                _ => {}
            }
        }
        if any {
            *out = status;
            found = true;
        }
        i += total;
    }
    found
}

fn read_status(addr: u64) -> Option<Status> {
    let raw = unsafe { socket(AF_BTH, SOCK_STREAM, BTHPROTO_RFCOMM) };
    if raw == INVALID_SOCKET {
        return None;
    }
    let socket = Socket(raw);
    let mut nonblocking = 1_u32;
    unsafe {
        ioctlsocket(socket.0, FIONBIO, &mut nonblocking);
    }
    let address = SockAddrBth {
        address_family: AF_BTH as u16,
        bt_addr: addr,
        service_class_id: NT_LINK,
        port: 0,
    };
    let connected = unsafe {
        connect(socket.0, &address, size_of::<SockAddrBth>() as i32) == 0
            || (WSAGetLastError() == WSAEWOULDBLOCK
                && wait_socket(socket.0, true, 3000))
    };
    if !connected {
        return None;
    }

    let query = build_battery_query(1);
    if unsafe { send(socket.0, query.as_ptr(), query.len() as i32, 0) } != query.len() as i32 {
        return None;
    }

    let deadline = tick_ms().saturating_add(2000);
    let mut buffer = Vec::new();
    let mut status = Status::default();
    while buffer.len() < 4096 {
        let now = tick_ms();
        if now >= deadline || !wait_socket(socket.0, false, (deadline - now) as i32) {
            break;
        }
        let mut chunk = [0_u8; 512];
        let received = unsafe { recv(socket.0, chunk.as_mut_ptr(), chunk.len() as i32, 0) };
        if received <= 0 {
            break;
        }
        let Some(bytes) = chunk.get(..received as usize) else {
            break;
        };
        buffer.extend_from_slice(bytes);
        if find_status(&buffer, &mut status) {
            return Some(status);
        }
    }
    None
}

fn pct(value: Option<u8>) -> String {
    value.map_or_else(|| "-".to_owned(), |v| format!("{v}%"))
}

fn component(name: &str, percent: u8, charging: bool) -> BatteryComponent {
    BatteryComponent {
        name: name.to_owned(),
        percent: Some(percent),
        charging,
        full: percent >= 100 && charging,
    }
}

pub fn poll_nothing_ear(ctx: &mut PollContext) {
    static GATE: OnceLock<Mutex<Gate<DeviceStatus>>> = OnceLock::new();

    let list = find_connected_earbuds();
    let connected: Vec<u64> = list.iter().map(|b| b.addr).collect();
    let mut gate = GATE
        .get_or_init(|| Mutex::new(Gate::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    gate.keep(&connected);
    if list.is_empty() || !start_winsock() {
        return;
    }

    for earbuds in list {
        let now = tick_ms();
        if !gate.may_open(earbuds.addr, now) {
            if let Some(last) = gate.last(earbuds.addr) {
                ctx.out.push(last.clone());
            }
            continue;
        }
        let Some(status) = read_status(earbuds.addr) else {
            gate.failed(earbuds.addr, now);
            continue;
        };

        let key = format!("nothingear:{}", earbuds.addr_text);
        let mut device =
            DeviceStatus::new(&key, &earbuds.name, "Bluetooth", DeviceKind::Headset);
        if let Some(body) = status.body {
            device.percent = Some(body);
            device.charging = status.body_charging;
            device.full = body >= 100 && status.body_charging;
            device.grace_sec = 180;
            gate.succeeded(earbuds.addr, now, &device);
            ctx.out.push(device);
            continue;
        }

        device.percent = match (status.left, status.right) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (Some(left), None) => Some(left),
            (None, right) => right,
        };
        device.charging = status.left_charging || status.right_charging;
        device.detail = tf!("L {0}, R {1}", pct(status.left), pct(status.right));
        if status.case_level.is_some() {
            device
                .detail
                .push_str(&tf!(", case {0}", pct(status.case_level)));
        }
        if let Some(left) = status.left {
            device
                .batteries
                .push(component(&tr!("Left"), left, status.left_charging));
        }
        if let Some(right) = status.right {
            device
                .batteries
                .push(component(&tr!("Right"), right, status.right_charging));
        }
        if let Some(case_level) = status.case_level {
            device.batteries.push(component(
                &tr!("Case"),
                case_level,
                status.case_charging,
            ));
        }
        device.grace_sec = 180;
        gate.succeeded(earbuds.addr, now, &device);
        ctx.out.push(device);
    }
}
