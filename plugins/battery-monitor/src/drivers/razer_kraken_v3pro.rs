// Razer Kraken V3 Pro headset over its HyperSpeed dongle (1532:052C).
//
// The dongle's HID interface has media keys only. Its settings channel is the
// USB CDC serial port. Protocol documented by razer-peripherals-protocol
// (github.com/immortalbob/razer-peripherals-protocol,
// razer-kraken-v3-pro.md) and OmaKraken (MIT,
// github.com/Dankestrick/OmaKraken).
//
// Only the battery read command is sent. The port is left alone while Razer
// Synapse runs because the serial port can have only one owner.

use crate::devices::PollContext;
use crate::model::{DeviceKind, DeviceStatus};
use crate::serial::find_usb_ports;
use crate::util::tick_ms;
use std::ffi::c_void;
use std::ptr;

const VID: u16 = 0x1532;
const PID: u16 = 0x052C;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
const PURGE_TXCLEAR: u32 = 0x0004;
const PURGE_RXCLEAR: u32 = 0x0008;
const INVALID_HANDLE_VALUE: isize = -1;

#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    priority_class_base: i32,
    flags: u32,
    exe_file: [u16; 260],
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
    evt_char: i8,
    reserved1: u16,
}

#[repr(C)]
struct CommTimeouts {
    read_interval_timeout: u32,
    read_total_timeout_multiplier: u32,
    read_total_timeout_constant: u32,
    write_total_timeout_multiplier: u32,
    write_total_timeout_constant: u32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> isize;
    fn Process32FirstW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: isize, entry: *mut ProcessEntry32W) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share_mode: u32,
        security: *const c_void,
        creation: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn GetCommState(handle: isize, dcb: *mut Dcb) -> i32;
    fn SetCommState(handle: isize, dcb: *const Dcb) -> i32;
    fn SetCommTimeouts(handle: isize, timeouts: *const CommTimeouts) -> i32;
    fn PurgeComm(handle: isize, flags: u32) -> i32;
    fn WriteFile(
        handle: isize,
        buffer: *const c_void,
        length: u32,
        written: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn ReadFile(
        handle: isize,
        buffer: *mut c_void,
        length: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

struct Handle(isize);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn synapse_running() -> bool {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return true;
    }
    let snapshot = Handle(snapshot);
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.size = std::mem::size_of::<ProcessEntry32W>() as u32;

    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while more != 0 {
        let end = entry
            .exe_file
            .iter()
            .position(|&ch| ch == 0)
            .unwrap_or(entry.exe_file.len());
        let name = String::from_utf16_lossy(&entry.exe_file[..end]).to_lowercase();
        if name.starts_with("razer synapse") {
            return true;
        }
        more = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    false
}

// Scan complete HCI-style frames, including link events before the status reply.
fn find_status(buf: &[u8]) -> Option<(u8, bool)> {
    let mut i = 0;
    while i < buf.len() {
        if buf.get(i) != Some(&0x04) {
            i += 1;
            continue;
        }
        let Some(&payload_len) = buf.get(i + 2) else {
            return None;
        };
        let end = i + 3 + usize::from(payload_len);
        if end > buf.len() {
            return None;
        }
        let frame = &buf[i..end];
        if frame.len() >= 14
            && frame.get(1) == Some(&0x0E)
            && frame.get(2) == Some(&0x1C)
            && frame.get(3) == Some(&0x01)
            && frame.get(4) == Some(&0xF3)
            && frame.get(5) == Some(&0xFF)
            && frame.get(7) == Some(&0x02)
            && frame.get(8) == Some(&0x20)
            && frame.get(9) == Some(&0x24)
        {
            if let (Some(&level), Some(&state)) = (frame.get(13), frame.get(10)) {
                if level <= 100 {
                    return Some((level, state & 0x04 != 0));
                }
            }
        }
        i = end;
    }
    None
}

pub fn poll_razer_kraken_v3_pro(ctx: &mut PollContext) {
    // The HID collection establishes that the dongle is plugged in.
    if ctx.is_claimed(VID, PID)
        || ctx.find(VID, PID, |_| true).is_empty()
        || synapse_running()
    {
        return;
    }

    for port in find_usb_ports(VID, PID) {
        let path: Vec<u16> = format!(r"\\.\{port}").encode_utf16().chain(Some(0)).collect();
        let raw = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                0,
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            continue;
        }
        let handle = Handle(raw);

        let mut dcb: Dcb = unsafe { std::mem::zeroed() };
        dcb.length = std::mem::size_of::<Dcb>() as u32;
        unsafe {
            GetCommState(handle.0, &mut dcb);
        }
        dcb.baud_rate = 9600;
        dcb.byte_size = 8;
        dcb.parity = 0;
        dcb.stop_bits = 0;
        // fBinary=TRUE; disable CTS/DSR output flow and XON/XOFF flow.
        dcb.flags = (dcb.flags | 0x0001) & !(0x0004 | 0x0008 | 0x0100 | 0x0200);

        let timeouts = CommTimeouts {
            read_interval_timeout: 50,
            read_total_timeout_multiplier: 0,
            read_total_timeout_constant: 200,
            write_total_timeout_multiplier: 0,
            write_total_timeout_constant: 300,
        };
        let ok = unsafe {
            SetCommState(handle.0, &dcb) != 0 && SetCommTimeouts(handle.0, &timeouts) != 0
        };
        if ok {
            unsafe {
                PurgeComm(handle.0, PURGE_RXCLEAR | PURGE_TXCLEAR);
            }
        }

        let mut request = [0u8; 28];
        request[..7].copy_from_slice(&[0x01, 0xF3, 0xFF, 0x18, 0x02, 0x20, 0x24]);
        let mut count = 0u32;
        if !ok
            || unsafe {
                WriteFile(
                    handle.0,
                    request.as_ptr().cast(),
                    request.len() as u32,
                    &mut count,
                    ptr::null_mut(),
                )
            } == 0
            || count != request.len() as u32
        {
            continue;
        }

        let mut buf = Vec::new();
        let mut reading = None;
        let end = tick_ms().saturating_add(700);
        while reading.is_none() && end.saturating_sub(tick_ms()) > 0 && buf.len() < 4096 {
            let mut chunk = [0u8; 128];
            count = 0;
            let read_ok = unsafe {
                ReadFile(
                    handle.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut count,
                    ptr::null_mut(),
                )
            };
            if read_ok == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..(count as usize).min(chunk.len())]);
            reading = find_status(&buf);
        }
        drop(handle);

        let mut status = DeviceStatus::new(
            "razer:kraken-v3-pro",
            "Razer Kraken V3 Pro",
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        status.grace_sec = 300;
        if let Some((level, charging)) = reading {
            status.percent = Some(level);
            status.charging = charging;
        } else {
            status.connected = false; // No reply: the headset is off.
        }
        ctx.add(status, VID, PID);
        return;
    }
}
