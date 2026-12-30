//! USB serial port discovery and the serial settings used by battery drivers.

use crate::devprops::{self, GUID_DEVCLASS_PORTS};
use std::ffi::c_void;

type Handle = isize;
const INVALID_HANDLE_VALUE: Handle = -1;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
const PURGE_TXCLEAR: u32 = 0x0004;
const PURGE_RXCLEAR: u32 = 0x0008;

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
#[derive(Default)]
struct CommTimeouts {
    read_interval: u32,
    read_multiplier: u32,
    read_constant: u32,
    write_multiplier: u32,
    write_constant: u32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        creation: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetCommState(handle: Handle, dcb: *mut Dcb) -> i32;
    fn SetCommState(handle: Handle, dcb: *const Dcb) -> i32;
    fn SetCommTimeouts(handle: Handle, timeouts: *const CommTimeouts) -> i32;
    fn PurgeComm(handle: Handle, flags: u32) -> i32;
    fn WriteFile(
        handle: Handle,
        buffer: *const c_void,
        length: u32,
        written: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn ReadFile(
        handle: Handle,
        buffer: *mut c_void,
        length: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub baud_rate: u32,
    pub read_interval_ms: u32,
    pub read_multiplier_ms: u32,
    pub read_constant_ms: u32,
    pub write_constant_ms: u32,
    pub set_dtr_rts: bool,
}

/// Finds present COM ports whose instance ID contains the given USB VID and PID.
pub fn find_usb_ports(vid: u16, pid: u16) -> Vec<String> {
    let needle = format!("VID_{vid:04X}&PID_{pid:04X}");
    devprops::devices_of_class(&GUID_DEVCLASS_PORTS, true)
        .into_iter()
        .filter(|device| device.instance_id.to_uppercase().contains(&needle))
        .filter_map(|device| device.port_name)
        .collect()
}

pub struct Serial {
    handle: Handle,
}

impl Serial {
    /// Opens a COM port exclusively with the requested 8N1 settings and timeouts.
    pub fn open(port: &str, settings: Settings) -> Option<Self> {
        let path: Vec<u16> = format!(r"\\.\{port}").encode_utf16().chain(Some(0)).collect();
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                0,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let serial = Self { handle };
        let mut dcb: Dcb = unsafe { std::mem::zeroed() };
        dcb.length = std::mem::size_of::<Dcb>() as u32;
        if unsafe { GetCommState(handle, &mut dcb) } == 0 {
            return None;
        }
        dcb.baud_rate = settings.baud_rate;
        dcb.byte_size = 8;
        dcb.parity = 0;
        dcb.stop_bits = 0;
        // Preserve unrelated driver flags while setting binary 8N1 without flow control.
        dcb.flags |= 1;
        dcb.flags &= !((1 << 2) | (1 << 3) | (1 << 8) | (1 << 9));
        if settings.set_dtr_rts {
            dcb.flags = (dcb.flags & !(3 << 4)) | (1 << 4);
            dcb.flags = (dcb.flags & !(3 << 12)) | (1 << 12);
        }
        let timeouts = CommTimeouts {
            read_interval: settings.read_interval_ms,
            read_multiplier: settings.read_multiplier_ms,
            read_constant: settings.read_constant_ms,
            write_constant: settings.write_constant_ms,
            ..CommTimeouts::default()
        };
        if unsafe { SetCommState(handle, &dcb) } == 0
            || unsafe { SetCommTimeouts(handle, &timeouts) } == 0
        {
            return None;
        }
        unsafe {
            PurgeComm(handle, PURGE_RXCLEAR | PURGE_TXCLEAR);
        }
        Some(serial)
    }

    /// Writes one buffer and returns whether Windows wrote every byte.
    pub fn write_all(&self, bytes: &[u8]) -> bool {
        let Ok(length) = u32::try_from(bytes.len()) else {
            return false;
        };
        let mut written = 0;
        unsafe {
            WriteFile(
                self.handle,
                bytes.as_ptr().cast(),
                length,
                &mut written,
                std::ptr::null_mut(),
            ) != 0
                && written == length
        }
    }

    /// Reads up to the buffer length using the port's configured read timeout.
    pub fn read(&self, bytes: &mut [u8]) -> Option<usize> {
        let length = u32::try_from(bytes.len()).ok()?;
        let mut read = 0;
        if unsafe {
            ReadFile(
                self.handle,
                bytes.as_mut_ptr().cast(),
                length,
                &mut read,
                std::ptr::null_mut(),
            )
        } == 0
        {
            None
        } else {
            Some(read as usize)
        }
    }
}

impl Drop for Serial {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}
