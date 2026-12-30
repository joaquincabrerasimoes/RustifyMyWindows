// USB devices whose HID battery Windows exposes as a battery device.
// Only the listed IDs are read, so a UPS or laptop battery is never taken
// for a device. QCY H3 Pro USB mode is not confirmed on hardware.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use crate::devices::PollContext;
use crate::devprops::{interface_paths, GUID_DEVICE_BATTERY};
use crate::model::{DeviceKind, DeviceStatus};

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
const OPEN_EXISTING: u32 = 3;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const IOCTL_BATTERY_QUERY_TAG: u32 = 0x0029_4040;
const IOCTL_BATTERY_QUERY_INFORMATION: u32 = 0x0029_4044;
const IOCTL_BATTERY_QUERY_STATUS: u32 = 0x0029_404C;
const BATTERY_UNKNOWN_CAPACITY: u32 = u32::MAX;
const BATTERY_CHARGING: u32 = 0x0000_0004;

#[repr(C)]
#[derive(Default)]
struct BatteryQueryInformation {
    battery_tag: u32,
    information_level: u32,
    at_rate: i32,
}

#[repr(C)]
#[derive(Default)]
struct BatteryInformation {
    _capabilities: u32,
    _technology: u8,
    _reserved: [u8; 3],
    _chemistry: [u8; 4],
    _designed_capacity: u32,
    full_charged_capacity: u32,
    _default_alert1: u32,
    _default_alert2: u32,
    _critical_bias: u32,
    _cycle_count: u32,
}

#[repr(C)]
#[derive(Default)]
struct BatteryWaitStatus {
    battery_tag: u32,
    timeout: u32,
    power_state: u32,
    low_capacity: u32,
    high_capacity: u32,
}

#[repr(C)]
#[derive(Default)]
struct BatteryStatus {
    power_state: u32,
    capacity: u32,
    _voltage: u32,
    _rate: i32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    #[link_name = "CreateFileW"]
    fn create_file_w(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    #[link_name = "DeviceIoControl"]
    fn device_io_control(
        handle: isize,
        code: u32,
        input: *const c_void,
        input_size: u32,
        output: *mut c_void,
        output_size: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    #[link_name = "CloseHandle"]
    fn close_handle(handle: isize) -> i32;
}

fn ioctl<I, O>(handle: isize, code: u32, input: &I, output: &mut O) -> bool {
    let mut returned = 0u32;
    // SAFETY: Both buffers remain valid and fixed in size for this synchronous call.
    unsafe {
        device_io_control(
            handle,
            code,
            ptr::from_ref(input).cast(),
            size_of::<I>() as u32,
            ptr::from_mut(output).cast(),
            size_of::<O>() as u32,
            &mut returned,
            ptr::null_mut(),
        ) != 0
    }
}

fn read(path: &str) -> Option<(u8, bool)> {
    let wide = path.encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>();
    // SAFETY: wide is NUL terminated and remains alive through CreateFileW.
    let handle = unsafe {
        create_file_w(
            wide.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            0,
        )
    };
    if handle == -1 {
        return None;
    }

    let result = (|| {
        let wait = 0u32;
        let mut tag = 0u32;
        if !ioctl(handle, IOCTL_BATTERY_QUERY_TAG, &wait, &mut tag) || tag == 0 {
            return None;
        }

        let query = BatteryQueryInformation {
            battery_tag: tag,
            information_level: 0, // BatteryInformation
            at_rate: 0,
        };
        let mut info = BatteryInformation::default();
        let wait_status = BatteryWaitStatus {
            battery_tag: tag,
            ..BatteryWaitStatus::default()
        };
        let mut status = BatteryStatus::default();
        if !ioctl(handle, IOCTL_BATTERY_QUERY_INFORMATION, &query, &mut info)
            || !ioctl(handle, IOCTL_BATTERY_QUERY_STATUS, &wait_status, &mut status)
            || info.full_charged_capacity == 0
            || info.full_charged_capacity == BATTERY_UNKNOWN_CAPACITY
            || status.capacity == BATTERY_UNKNOWN_CAPACITY
        {
            return None;
        }

        let full = u64::from(info.full_charged_capacity);
        let percent = ((u64::from(status.capacity) * 100 + full / 2) / full).min(100) as u8;
        Some((percent, status.power_state & BATTERY_CHARGING != 0))
    })();

    // SAFETY: handle was returned by CreateFileW and has not been closed.
    unsafe {
        close_handle(handle);
    }
    result
}

pub fn poll_hid_battery_class(ctx: &mut PollContext) {
    let mut paths: Option<Vec<String>> = None;
    for (vid, pid, name, kind) in [(0x3654, 0x4A55, "QCY H3 Pro", DeviceKind::Headset)] {
        // The battery list is read only while the device is plugged in.
        if ctx.is_claimed(vid, pid) || ctx.find(vid, pid, |_| true).is_empty() {
            continue;
        }
        let paths = paths.get_or_insert_with(|| interface_paths(&GUID_DEVICE_BATTERY));
        let wanted = format!("vid_{vid:04x}&pid_{pid:04x}");
        for path in paths.iter() {
            if !path.to_ascii_lowercase().contains(&wanted) {
                continue;
            }
            let Some((percent, charging)) = read(path) else {
                continue;
            };
            let key = format!("hidbatt:{vid:04x}:{pid:04x}");
            let mut status = DeviceStatus::new(&key, name, "USB cable", kind);
            status.percent = Some(percent);
            status.charging = charging;
            ctx.add(status, vid, pid);
            break;
        }
    }
}
