// Shared Windows Classic Bluetooth discovery and RFCOMM transport.

use std::ffi::{c_char, c_void};
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const AF_BTH: i32 = 32;
const SOCK_STREAM: i32 = 1;
const BTHPROTO_RFCOMM: i32 = 3;
const INVALID_SOCKET: usize = usize::MAX;
const FIONBIO: i32 = 0x8004_667e_u32 as i32;
const WSAEWOULDBLOCK: i32 = 10035;
const SOL_SOCKET: i32 = 0xffff;
const SO_ERROR: i32 = 0x1007;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// (Without gaps, unlike the others: ws2bth.h packs it.)
#[repr(C, packed)]
struct SockaddrBth {
    address_family: u16,
    bt_addr: u64,
    service_class_id: Guid,
    port: u32,
}
const _: () = assert!(std::mem::offset_of!(SockaddrBth, bt_addr) == 2 && std::mem::size_of::<SockaddrBth>() == 30);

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

#[repr(C)]
struct WsaData {
    // (this order is the one of 64 bits)
    version: u16,
    high_version: u16,
    max_sockets: u16,
    max_udp_dg: u16,
    vendor_info: *mut c_char,
    description: [u8; 257],
    system_status: [u8; 129],
}


#[link(name = "ws2_32", kind = "raw-dylib")]
unsafe extern "system" {
    fn WSAStartup(version: u16, data: *mut WsaData) -> i32;
    fn WSAGetLastError() -> i32;
    fn socket(family: i32, kind: i32, protocol: i32) -> usize;
    fn ioctlsocket(socket: usize, command: i32, value: *mut u32) -> i32;
    fn connect(socket: usize, address: *const c_void, address_len: i32) -> i32;
    fn select(
        ignored: i32,
        read: *mut FdSet,
        write: *mut FdSet,
        errors: *mut FdSet,
        timeout: *const TimeVal,
    ) -> i32;
    fn getsockopt(
        socket: usize,
        level: i32,
        option: i32,
        value: *mut c_char,
        value_len: *mut i32,
    ) -> i32;
    fn send(socket: usize, data: *const c_char, len: i32, flags: i32) -> i32;
    fn recv(socket: usize, data: *mut c_char, len: i32, flags: i32) -> i32;
    fn closesocket(socket: usize) -> i32;
}


fn winsock_ready() -> bool {
    static READY: OnceLock<bool> = OnceLock::new();
    *READY.get_or_init(|| {
        let mut data: WsaData = unsafe { zeroed() };
        unsafe { WSAStartup(0x0202, &mut data) == 0 }
    })
}

fn wait_socket(socket: usize, for_write: bool, timeout: Duration) -> bool {
    let mut ready = FdSet {
        count: 1,
        sockets: [0; 64],
    };
    ready.sockets[0] = socket;
    let mut errors = FdSet {
        count: 1,
        sockets: [0; 64],
    };
    errors.sockets[0] = socket;
    let micros = timeout.as_micros();
    let tv = TimeVal {
        seconds: (micros / 1_000_000).min(i32::MAX as u128) as i32,
        microseconds: (micros % 1_000_000) as i32,
    };
    let result = unsafe {
        select(
            0,
            if for_write { null_mut() } else { &mut ready },
            if for_write { &mut ready } else { null_mut() },
            &mut errors,
            &tv,
        )
    };
    result > 0 && ready.count != 0 && errors.count == 0
}

fn remaining(deadline: Instant) -> Option<Duration> {
    deadline.checked_duration_since(Instant::now())
}

/// An RFCOMM socket that closes when dropped.
pub struct RfcommSocket {
    socket: usize,
}

impl RfcommSocket {
    /// Connects to a service UUID, allowing Windows to find its RFCOMM channel over SDP.
    pub fn connect_uuid(address: u64, service: Guid, timeout: Duration) -> Option<Self> {
        Self::open(address, service, 0, timeout)
    }

    fn open(address: u64, service: Guid, channel: u32, timeout: Duration) -> Option<Self> {
        if !winsock_ready() {
            return None;
        }
        let raw = unsafe { socket(AF_BTH, SOCK_STREAM, BTHPROTO_RFCOMM) };
        if raw == INVALID_SOCKET {
            return None;
        }
        let result = Self { socket: raw };
        let mut nonblocking = 1u32;
        if unsafe { ioctlsocket(raw, FIONBIO, &mut nonblocking) } != 0 {
            return None;
        }
        let address = SockaddrBth {
            address_family: AF_BTH as u16,
            bt_addr: address,
            service_class_id: service,
            port: channel,
        };
        let connected = unsafe {
            connect(
                raw,
                (&address as *const SockaddrBth).cast(),
                size_of::<SockaddrBth>() as i32,
            )
        } == 0;
        if !connected {
            if unsafe { WSAGetLastError() } != WSAEWOULDBLOCK
                || !wait_socket(raw, true, timeout)
            {
                return None;
            }
            let mut error = 0i32;
            let mut len = size_of::<i32>() as i32;
            if unsafe {
                getsockopt(
                    raw,
                    SOL_SOCKET,
                    SO_ERROR,
                    (&mut error as *mut i32).cast(),
                    &mut len,
                )
            } != 0
                || error != 0
            {
                return None;
            }
        }
        Some(result)
    }

    /// Sends the complete buffer before the timeout expires.
    pub fn send_all(&mut self, bytes: &[u8], timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut sent = 0;
        while sent < bytes.len() {
            let Some(left) = remaining(deadline) else {
                return false;
            };
            if !wait_socket(self.socket, true, left) {
                return false;
            }
            let count = (bytes.len() - sent).min(i32::MAX as usize);
            let n = unsafe {
                send(
                    self.socket,
                    bytes[sent..].as_ptr().cast(),
                    count as i32,
                    0,
                )
            };
            if n > 0 {
                sent += n as usize;
            } else if n == 0 || unsafe { WSAGetLastError() } != WSAEWOULDBLOCK {
                return false;
            }
        }
        true
    }

    /// Receives into `buffer` before the timeout, returning the received byte count.
    pub fn recv_timeout(&mut self, buffer: &mut [u8], timeout: Duration) -> Option<usize> {
        if buffer.is_empty() {
            return Some(0);
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = remaining(deadline)?;
            if !wait_socket(self.socket, false, left) {
                return None;
            }
            let n = unsafe {
                recv(
                    self.socket,
                    buffer.as_mut_ptr().cast(),
                    buffer.len().min(i32::MAX as usize) as i32,
                    0,
                )
            };
            if n >= 0 {
                return Some(n as usize);
            }
            if unsafe { WSAGetLastError() } != WSAEWOULDBLOCK {
                return None;
            }
        }
    }
}

impl Drop for RfcommSocket {
    fn drop(&mut self) {
        unsafe { closesocket(self.socket) };
    }
}
