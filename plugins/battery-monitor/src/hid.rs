//! Thin Windows HID layer. Report buffers keep the report ID in byte zero.

use crate::model::DeviceKind;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::ptr;

type Handle = isize;
const BAD_HANDLE: Handle = -1;
const SHARE_READ_WRITE: u32 = 3;
const OPEN_EXISTING: u32 = 3;
const PRESENT_INTERFACE: u32 = 0x12;
const PRESENT_ALL_CLASSES: u32 = 0x06;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const ERROR_IO_PENDING: u32 = 997;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_SHARING_VIOLATION: u32 = 32;
const DEVPROP_TYPE_GUID: u32 = 0x0000_000d;
const DEVPROP_TYPE_BOOLEAN: u32 = 0x0000_0011;
const IOCTL_HID_GET_FEATURE: u32 = 0x000b_0192;
const HIDP_INPUT: u32 = 0;
const HIDP_OUTPUT: u32 = 1;
const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DevPropKey {
    fmtid: Guid,
    pid: u32,
}

const CONTAINER_ID_KEY: DevPropKey = DevPropKey {
    fmtid: Guid {
        a: 0x8c7e_d206,
        b: 0x3f8a,
        c: 0x4827,
        d: [0xb3, 0xab, 0xae, 0x9e, 0x1f, 0xae, 0xfc, 0x6c],
    },
    pid: 2,
};
const IS_CONNECTED_KEY: DevPropKey = DevPropKey {
    fmtid: Guid {
        a: 0x83da_6326,
        b: 0x97a6,
        c: 0x4088,
        d: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29],
    },
    pid: 15,
};

#[repr(C)]
struct InterfaceData {
    size: u32,
    class: Guid,
    flags: u32,
    reserved: usize,
}

#[repr(C)]
struct DevInfoData {
    size: u32,
    class: Guid,
    dev_inst: u32,
    reserved: usize,
}

impl DevInfoData {
    fn new() -> Self {
        Self {
            size: std::mem::size_of::<Self>() as u32,
            class: Guid::default(),
            dev_inst: 0,
            reserved: 0,
        }
    }
}

#[repr(C)]
struct Attributes {
    size: u32,
    vid: u16,
    pid: u16,
    version: u16,
}

#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: Handle,
}

#[repr(C)]
#[derive(Default)]
struct Caps {
    usage: u16, // (before the page, unlike in every other structure of HID)
    page: u16,
    in_len: u16,
    out_len: u16,
    feat_len: u16,
    reserved: [u16; 17],
    links: u16,
    in_buttons: u16,
    in_values: u16,
    in_indices: u16,
    out_buttons: u16,
    out_values: u16,
    out_indices: u16,
    feat_buttons: u16,
    feat_values: u16,
    feat_indices: u16,
}
const _: () = assert!(std::mem::offset_of!(Caps, usage) == 0 && std::mem::offset_of!(Caps, page) == 2 && std::mem::size_of::<Caps>() == 64);

#[link(name = "hid", kind = "raw-dylib")]
extern "system" {
    fn HidD_GetHidGuid(guid: *mut Guid);
    fn HidD_GetAttributes(device: Handle, attributes: *mut Attributes) -> u8;
    fn HidD_GetPreparsedData(device: Handle, data: *mut *mut c_void) -> u8;
    fn HidD_FreePreparsedData(data: *mut c_void) -> u8;
    fn HidD_SetFeature(device: Handle, data: *mut c_void, len: u32) -> u8;
    fn HidD_GetFeature(device: Handle, data: *mut c_void, len: u32) -> u8;
    fn HidD_GetProductString(device: Handle, data: *mut c_void, len: u32) -> u8;
    fn HidD_SetOutputReport(device: Handle, data: *mut c_void, len: u32) -> u8;
    fn HidD_GetInputReport(device: Handle, data: *mut c_void, len: u32) -> u8;
    fn HidD_FlushQueue(device: Handle) -> u8;
}

#[link(name = "hid", kind = "raw-dylib")]
extern "system" {
    fn HidP_GetCaps(data: *mut c_void, caps: *mut Caps) -> i32;
    fn HidP_InitializeReportForID(
        report_type: u32,
        report_id: u8,
        data: *mut c_void,
        report: *mut i8,
        report_len: u32,
    ) -> i32;
}

#[link(name = "setupapi", kind = "raw-dylib")]
extern "system" {
    fn SetupDiGetClassDevsW(
        guid: *const Guid,
        enumerator: *const u16,
        parent: Handle,
        flags: u32,
    ) -> Handle;
    fn SetupDiEnumDeviceInterfaces(
        devices: Handle,
        info: *const c_void,
        guid: *const Guid,
        index: u32,
        data: *mut InterfaceData,
    ) -> i32;
    fn SetupDiGetDeviceInterfaceDetailW(
        devices: Handle,
        data: *const InterfaceData,
        detail: *mut c_void,
        size: u32,
        required: *mut u32,
        info: *mut DevInfoData,
    ) -> i32;
    fn SetupDiEnumDeviceInfo(devices: Handle, index: u32, data: *mut DevInfoData) -> i32;
    fn SetupDiGetDeviceInstanceIdW(
        devices: Handle,
        data: *mut DevInfoData,
        id: *mut u16,
        len: u32,
        required: *mut u32,
    ) -> i32;
    fn SetupDiGetDevicePropertyW(
        devices: Handle,
        data: *mut DevInfoData,
        key: *const DevPropKey,
        property_type: *mut u32,
        buffer: *mut u8,
        len: u32,
        required: *mut u32,
        flags: u32,
    ) -> i32;
    fn SetupDiDestroyDeviceInfoList(devices: Handle) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn StringFromGUID2(guid: *const Guid, text: *mut u16, len: i32) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateFileW(
        path: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        creation: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn CreateEventW(
        security: *const c_void,
        manual_reset: i32,
        initial: i32,
        name: *const u16,
    ) -> Handle;
    fn ReadFile(
        handle: Handle,
        buffer: *mut c_void,
        count: u32,
        read: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn WriteFile(
        handle: Handle,
        buffer: *const c_void,
        count: u32,
        written: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn DeviceIoControl(
        handle: Handle,
        code: u32,
        input: *const c_void,
        input_len: u32,
        output: *mut c_void,
        output_len: u32,
        returned: *mut u32,
        ov: *mut Overlapped,
    ) -> i32;
    fn GetLastError() -> u32;
    fn WaitForSingleObject(handle: Handle, timeout: u32) -> u32;
    fn GetOverlappedResult(
        handle: Handle,
        ov: *mut Overlapped,
        transferred: *mut u32,
        wait: i32,
    ) -> i32;
    fn CancelIoEx(handle: Handle, ov: *mut Overlapped) -> i32;
    fn GetTickCount64() -> u64;
}

#[derive(Clone)]
pub struct HidColl {
    pub path: Vec<u16>,
    pub vid: u16,
    pub pid: u16,
    pub version: u16,
    pub iface: i32,
    pub bt_disconnected: bool,
    pub transport_id: String,
    pub page: u16,
    pub usage: u16,
    pub in_len: u16,
    pub out_len: u16,
    pub feat_len: u16,
}

impl HidColl {
    /// Returns the collection's Windows device path as text.
    pub fn path_string(&self) -> String {
        String::from_utf16_lossy(&self.path)
    }
}

/// HID presence evidence, including collections whose handles could not be opened.
pub struct HidInventory {
    pub colls: Vec<HidColl>,
    pub present_transports: BTreeSet<String>,
    pub complete: bool,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_text(chars: &[u16]) -> String {
    let end = chars.iter().position(|&ch| ch == 0).unwrap_or(chars.len());
    String::from_utf16_lossy(&chars[..end])
}

fn guid_bytes(guid: &Guid) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&guid.a.to_ne_bytes());
    bytes[4..6].copy_from_slice(&guid.b.to_ne_bytes());
    bytes[6..8].copy_from_slice(&guid.c.to_ne_bytes());
    bytes[8..].copy_from_slice(&guid.d);
    bytes
}

fn property_guid(devices: Handle, info: &mut DevInfoData, key: &DevPropKey) -> Option<Guid> {
    let mut value = Guid::default();
    let mut kind = 0;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            devices,
            info,
            key,
            &mut kind,
            (&mut value as *mut Guid).cast(),
            std::mem::size_of::<Guid>() as u32,
            ptr::null_mut(),
            0,
        )
    };
    (ok != 0 && kind == DEVPROP_TYPE_GUID).then_some(value)
}

fn guid_string(guid: &Guid) -> Option<String> {
    let mut text = [0u16; 64];
    let count = unsafe { StringFromGUID2(guid, text.as_mut_ptr(), text.len() as i32) };
    (count > 0).then(|| wide_text(&text))
}

fn bluetooth_connected() -> BTreeMap<[u8; 16], bool> {
    let mut result = BTreeMap::new();
    for enumerator in ["BTHENUM", "BTHLE"] {
        let enumerator = wide(enumerator);
        let devices = unsafe {
            SetupDiGetClassDevsW(
                ptr::null(),
                enumerator.as_ptr(),
                0,
                PRESENT_ALL_CLASSES,
            )
        };
        if devices == BAD_HANDLE {
            continue;
        }
        for index in 0.. {
            let mut info = DevInfoData::new();
            if unsafe { SetupDiEnumDeviceInfo(devices, index, &mut info) } == 0 {
                break;
            }
            let mut instance = [0u16; 512];
            if unsafe {
                SetupDiGetDeviceInstanceIdW(
                    devices,
                    &mut info,
                    instance.as_mut_ptr(),
                    instance.len() as u32,
                    ptr::null_mut(),
                )
            } == 0
            {
                continue;
            }
            let instance = wide_text(&instance).to_ascii_lowercase();
            if !instance.starts_with("bthenum\\dev_") && !instance.starts_with("bthle\\dev_") {
                continue;
            }
            let Some(container) = property_guid(devices, &mut info, &CONTAINER_ID_KEY) else {
                continue;
            };
            let mut connected = 0u8;
            let mut kind = 0;
            let ok = unsafe {
                SetupDiGetDevicePropertyW(
                    devices,
                    &mut info,
                    &IS_CONNECTED_KEY,
                    &mut kind,
                    &mut connected,
                    1,
                    ptr::null_mut(),
                    0,
                )
            };
            if ok == 0 || kind != DEVPROP_TYPE_BOOLEAN {
                continue;
            }
            let entry = result.entry(guid_bytes(&container)).or_insert(false);
            *entry |= connected != 0;
        }
        unsafe {
            SetupDiDestroyDeviceInfoList(devices);
        }
    }
    result
}

fn hex_after(path: &str, marker: &str, digits: usize) -> Option<u16> {
    let at = path.find(marker)? + marker.len();
    let end = at.checked_add(digits)?;
    u16::from_str_radix(path.get(at..end)?, 16).ok()
}

fn path_from_detail(detail: &[u8]) -> Vec<u16> {
    if detail.len() < 6 {
        return Vec::new();
    }
    detail[4..]
        .chunks_exact(2)
        .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
        .take_while(|&ch| ch != 0)
        .collect()
}

/// Enumerates HID collections and records transport presence before opening handles.
pub fn enumerate_inventory() -> HidInventory {
    let mut result = HidInventory {
        colls: Vec::new(),
        present_transports: BTreeSet::new(),
        complete: false,
    };
    let mut guid = Guid::default();
    unsafe {
        HidD_GetHidGuid(&mut guid);
    }
    let devices = unsafe { SetupDiGetClassDevsW(&guid, ptr::null(), 0, PRESENT_INTERFACE) };
    if devices == BAD_HANDLE {
        return result;
    }
    result.complete = true;
    let mut bt_nodes = None;
    for index in 0.. {
        let mut interface = InterfaceData {
            size: std::mem::size_of::<InterfaceData>() as u32,
            class: Guid::default(),
            flags: 0,
            reserved: 0,
        };
        if unsafe {
            SetupDiEnumDeviceInterfaces(devices, ptr::null(), &guid, index, &mut interface)
        } == 0
        {
            if unsafe { GetLastError() } != ERROR_NO_MORE_ITEMS {
                result.complete = false;
            }
            break;
        }
        let mut required = 0;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                devices,
                &interface,
                ptr::null_mut(),
                0,
                &mut required,
                ptr::null_mut(),
            );
        }
        if required < 6 {
            result.complete = false;
            continue;
        }
        let mut detail = vec![0u8; required as usize];
        let cb_size: u32 = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
        detail[..4].copy_from_slice(&cb_size.to_ne_bytes());
        let mut info = DevInfoData::new();
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                devices,
                &interface,
                detail.as_mut_ptr().cast(),
                required,
                ptr::null_mut(),
                &mut info,
            )
        } == 0
        {
            result.complete = false;
            continue;
        }
        let path = path_from_detail(&detail);
        if path.is_empty() {
            result.complete = false;
            continue;
        }
        let lower = String::from_utf16_lossy(&path).to_lowercase();
        let mut coll = HidColl {
            path,
            vid: hex_after(&lower, "vid_", 4).unwrap_or(0),
            pid: hex_after(&lower, "pid_", 4).unwrap_or(0),
            version: 0,
            iface: hex_after(&lower, "&mi_", 2).map_or(-1, i32::from),
            bt_disconnected: false,
            transport_id: String::new(),
            page: 0,
            usage: 0,
            in_len: 0,
            out_len: 0,
            feat_len: 0,
        };
        let container = property_guid(devices, &mut info, &CONTAINER_ID_KEY);
        let container_text = container.as_ref().and_then(guid_string).unwrap_or_default();
        let container_lower = container_text.to_lowercase();
        let has_identity = !container_lower.is_empty()
            && container_lower != "{00000000-0000-0000-0000-000000000000}";
        let shared = container_lower == "{00000000-0000-0000-ffff-ffffffffffff}";
        if has_identity && !shared {
            coll.transport_id = format!("container:{container_lower}");
        } else {
            coll.transport_id = format!("path:{lower}");
            if !shared
                && (coll.vid == 0
                    || coll.vid == 0x046d
                    || (coll.vid == 0x388d && coll.pid == 0x0002))
            {
                result.complete = false;
            }
        }
        result.present_transports.insert(coll.transport_id.clone());
        if (lower.contains("{00001124-0000-1000-8000-00805f9b34fb}")
            || lower.contains("{00001812-0000-1000-8000-00805f9b34fb}"))
            && container.is_some()
        {
            let nodes = bt_nodes.get_or_insert_with(bluetooth_connected);
            if let Some(connected) =
                container.as_ref().and_then(|id| nodes.get(&guid_bytes(id)))
            {
                coll.bt_disconnected = !connected;
            }
        }

        let path = wide(&coll.path_string());
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                0,
                SHARE_READ_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                0,
            )
        };
        if handle == BAD_HANDLE {
            if unsafe { GetLastError() } == ERROR_SHARING_VIOLATION
                && coll.vid != 0
                && coll.pid != 0
            {
                result.colls.push(coll);
            }
            continue;
        }
        let mut attributes = Attributes {
            size: std::mem::size_of::<Attributes>() as u32,
            vid: 0,
            pid: 0,
            version: 0,
        };
        if unsafe { HidD_GetAttributes(handle, &mut attributes) } != 0 {
            coll.vid = attributes.vid;
            coll.pid = attributes.pid;
            coll.version = attributes.version;
        }
        let mut preparsed = ptr::null_mut();
        if unsafe { HidD_GetPreparsedData(handle, &mut preparsed) } != 0 {
            let mut caps = Caps::default();
            if unsafe { HidP_GetCaps(preparsed, &mut caps) } == HIDP_STATUS_SUCCESS {
                coll.page = caps.page;
                coll.usage = caps.usage;
                coll.in_len = caps.in_len;
                coll.out_len = caps.out_len;
                coll.feat_len = caps.feat_len;
            }
            unsafe {
                HidD_FreePreparsedData(preparsed);
            }
        }
        unsafe {
            CloseHandle(handle);
        }
        result.colls.push(coll);
    }
    unsafe {
        SetupDiDestroyDeviceInfoList(devices);
    }
    result
}

/// Returns the HID collections loaded by the Windows inventory scan.

/// Distinguishes a failed write from a successful write with no accepted answer.
pub struct WriteReadResult {
    pub write_succeeded: bool,
    pub response: Option<Vec<u8>>,
}

pub struct HidDev {
    handle: Handle,
    coll: HidColl,
    overlapped: bool,
}

impl HidDev {
    fn open_with(coll: &HidColl, access: u32, overlapped: bool) -> Option<Self> {
        let path = wide(&coll.path_string());
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                access,
                SHARE_READ_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                if overlapped { FILE_FLAG_OVERLAPPED } else { 0 },
                0,
            )
        };
        if handle == BAD_HANDLE {
            // (32: another program has it for itself)
            let error = unsafe { GetLastError() };
            crate::trace::opened(coll, error);
            crate::reader::info(&format!("open {:04X}:{:04X} {:04X}/{:04X} access {access:X}", coll.vid, coll.pid, coll.page, coll.usage), &format!("error {error}"));
        }
        if handle != BAD_HANDLE {
            crate::trace::opened(coll, 0);
        }
        (handle != BAD_HANDLE).then(|| Self {
            handle,
            coll: coll.clone(),
            overlapped,
        })
    }

    /// Opens a collection for overlapped input and output.
    pub fn open(coll: &HidColl) -> Option<Self> {
        Self::open_with(coll, GENERIC_READ | GENERIC_WRITE, true)
    }

    /// Opens a collection for overlapped input when another app holds its output.
    pub fn open_read_only(coll: &HidColl) -> Option<Self> {
        Self::open_with(coll, GENERIC_READ, true)
    }

    /// Opens a collection with zero access for control pipe feature reports.
    pub fn open_feature_only(coll: &HidColl) -> Option<Self> {
        Self::open_with(coll, 0, false)
    }

    /// Returns the collection used to open this handle.
    pub fn coll(&self) -> &HidColl {
        &self.coll
    }

    /// Checks the descriptor for matching input and output report IDs without sending data.
    pub fn has_input_output_report(&self, report_id: u8) -> bool {
        if self.coll.in_len == 0 || self.coll.out_len == 0 {
            return false;
        }
        let mut report = vec![0u8; usize::from(self.coll.in_len.max(self.coll.out_len))];
        let mut preparsed = ptr::null_mut();
        if unsafe { HidD_GetPreparsedData(self.handle, &mut preparsed) } == 0 {
            return false;
        }
        let supported = unsafe {
            HidP_InitializeReportForID(
                HIDP_INPUT,
                report_id,
                preparsed,
                report.as_mut_ptr().cast(),
                u32::from(self.coll.in_len),
            ) == HIDP_STATUS_SUCCESS
                && HidP_InitializeReportForID(
                    HIDP_OUTPUT,
                    report_id,
                    preparsed,
                    report.as_mut_ptr().cast(),
                    u32::from(self.coll.out_len),
                ) == HIDP_STATUS_SUCCESS
        };
        unsafe {
            HidD_FreePreparsedData(preparsed);
        }
        supported
    }

    /// Pads and writes one interrupt output report.
    pub fn write(&self, data: &[u8], timeout_ms: u32) -> bool {
        if !self.overlapped || self.coll.out_len == 0 || data.is_empty() {
            return false;
        }
        let mut report = vec![0u8; usize::from(self.coll.out_len)];
        let count = data.len().min(report.len());
        report[..count].copy_from_slice(&data[..count]);
        let mut ov = Overlapped::default();
        ov.event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if ov.event == 0 {
            return false;
        }
        let mut transferred = 0;
        let started = unsafe {
            WriteFile(
                self.handle,
                report.as_ptr().cast(),
                report.len() as u32,
                ptr::null_mut(),
                &mut ov,
            )
        } != 0;
        let pending = !started && unsafe { GetLastError() } == ERROR_IO_PENDING;
        let done = if started || pending {
            if unsafe { WaitForSingleObject(ov.event, timeout_ms) } == 0 {
                (unsafe { GetOverlappedResult(self.handle, &mut ov, &mut transferred, 0) }) != 0
            } else {
                unsafe {
                    CancelIoEx(self.handle, &mut ov);
                    GetOverlappedResult(self.handle, &mut ov, &mut transferred, 1) != 0
                }
            }
        } else {
            false
        };
        unsafe {
            CloseHandle(ov.event);
        }
        crate::trace::asked(&self.coll, data, done);
        done
    }

    /// Reads the current input report over the HID control pipe.
    pub fn get_input(&self, report_id: u8) -> Option<Vec<u8>> {
        if self.coll.in_len == 0 {
            return None;
        }
        let mut report = vec![0u8; usize::from(self.coll.in_len)];
        report[0] = report_id;
        let report = (unsafe {
            HidD_GetInputReport(self.handle, report.as_mut_ptr().cast(), report.len() as u32)
        } != 0)
            .then_some(report);
        crate::trace::answer(&self.coll, report.as_deref());
        report
    }

    fn finish_read(&self, mut report: Vec<u8>, got: u32) -> Option<Vec<u8>> {
        let got = usize::try_from(got).ok()?;
        if got == 0 || got > report.len() {
            return None;
        }
        let offset = usize::from(report[0] == 0);
        report.truncate(got);
        Some(report[offset..].to_vec())
    }

    /// Arms an input read before writing and reports whether the write succeeded.
    pub fn write_and_read_result(&self, data: &[u8], timeout_ms: u32) -> WriteReadResult {
        let mut result = WriteReadResult {
            write_succeeded: false,
            response: None,
        };
        if !self.overlapped
            || self.coll.in_len == 0
            || self.coll.out_len == 0
            || data.is_empty()
            || timeout_ms == 0
        {
            return result;
        }
        let mut report = vec![0u8; usize::from(self.coll.in_len)];
        let mut ov = Overlapped::default();
        ov.event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if ov.event == 0 {
            return result;
        }
        let mut got = 0;
        let started = unsafe {
            ReadFile(
                self.handle,
                report.as_mut_ptr().cast(),
                report.len() as u32,
                ptr::null_mut(),
                &mut ov,
            )
        } != 0;
        if !started && unsafe { GetLastError() } != ERROR_IO_PENDING {
            unsafe {
                CloseHandle(ov.event);
            }
            return result;
        }
        let deadline = unsafe { GetTickCount64() }.saturating_add(u64::from(timeout_ms));
        if !self.write(data, timeout_ms) {
            unsafe {
                CancelIoEx(self.handle, &mut ov);
                GetOverlappedResult(self.handle, &mut ov, &mut got, 1);
                CloseHandle(ov.event);
            }
            return result;
        }
        result.write_succeeded = true;
        let remaining = deadline.saturating_sub(unsafe { GetTickCount64() });
        let mut done = remaining > 0
            && unsafe {
                WaitForSingleObject(ov.event, remaining.min(u64::from(u32::MAX)) as u32)
            } == 0
            && (unsafe { GetOverlappedResult(self.handle, &mut ov, &mut got, 0) }) != 0;
        if !done {
            unsafe {
                CancelIoEx(self.handle, &mut ov);
            }
            done = unsafe { GetOverlappedResult(self.handle, &mut ov, &mut got, 1) } != 0;
        }
        unsafe {
            CloseHandle(ov.event);
        }
        if done {
            result.response = self.finish_read(report, got);
        }
        crate::trace::answer(&self.coll, result.response.as_deref());
        result
    }

    /// Arms an input read before writing and returns its first answer.
    pub fn write_and_read(&self, data: &[u8], timeout_ms: u32) -> Option<Vec<u8>> {
        self.write_and_read_result(data, timeout_ms).response
    }

    /// Arms a read, sends a control pipe output report, and returns its first answer.
    pub fn set_output_and_read(&self, data: &[u8], timeout_ms: u32) -> Option<Vec<u8>> {
        if !self.overlapped
            || self.coll.in_len == 0
            || self.coll.out_len == 0
            || data.is_empty()
        {
            return None;
        }
        let mut output = vec![0u8; usize::from(self.coll.out_len)];
        let count = data.len().min(output.len());
        output[..count].copy_from_slice(&data[..count]);
        let mut report = vec![0u8; usize::from(self.coll.in_len)];
        let mut ov = Overlapped::default();
        ov.event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if ov.event == 0 {
            return None;
        }
        let mut got = 0;
        let started = unsafe {
            ReadFile(
                self.handle,
                report.as_mut_ptr().cast(),
                report.len() as u32,
                ptr::null_mut(),
                &mut ov,
            )
        } != 0;
        let pending = !started && unsafe { GetLastError() } == ERROR_IO_PENDING;
        let mut done = false;
        if started || pending {
            let sent = unsafe {
                HidD_SetOutputReport(
                    self.handle,
                    output.as_mut_ptr().cast(),
                    output.len() as u32,
                )
            } != 0;
            crate::trace::asked(&self.coll, data, sent);
            if sent && timeout_ms > 0 && unsafe { WaitForSingleObject(ov.event, timeout_ms) } == 0 {
                done = unsafe { GetOverlappedResult(self.handle, &mut ov, &mut got, 0) } != 0;
            } else {
                unsafe {
                    CancelIoEx(self.handle, &mut ov);
                }
                done = unsafe { GetOverlappedResult(self.handle, &mut ov, &mut got, 1) } != 0
                    && sent;
            }
        }
        unsafe {
            CloseHandle(ov.event);
        }
        let answer = if done { self.finish_read(report, got) } else { None };
        crate::trace::answer(&self.coll, answer.as_deref());
        answer
    }

    /// Discards queued input reports using the HID queue operation.
    pub fn flush(&self) {
        unsafe {
            HidD_FlushQueue(self.handle);
        }
    }

    /// Pads and sends a feature report over the HID control pipe.
    pub fn set_feature(&self, data: &[u8]) -> bool {
        if self.coll.feat_len == 0 {
            return false;
        }
        let mut report = vec![0u8; usize::from(self.coll.feat_len)];
        let count = data.len().min(report.len());
        report[..count].copy_from_slice(&data[..count]);
        let sent = unsafe { HidD_SetFeature(self.handle, report.as_mut_ptr().cast(), report.len() as u32) != 0 };
        crate::trace::asked(&self.coll, data, sent);
        sent
    }

    /// Gets a feature report with its report ID in byte zero.
    pub fn get_feature(&self, report_id: u8) -> Option<Vec<u8>> {
        if self.coll.feat_len == 0 {
            return None;
        }
        let mut report = vec![0u8; usize::from(self.coll.feat_len)];
        report[0] = report_id;
        let report = (unsafe { HidD_GetFeature(self.handle, report.as_mut_ptr().cast(), report.len() as u32) }
            != 0)
            .then_some(report);
        crate::trace::answer(&self.coll, report.as_deref());
        report
    }

    /// Gets the value byte of a numbered two-byte feature report on a read handle.
    pub fn get_feature_byte(&self, report_id: u8) -> Option<u8> {
        if !self.overlapped || report_id == 0 || self.coll.feat_len < 2 {
            return None;
        }
        let mut report = [report_id, 0xff];
        let mut ov = Overlapped::default();
        ov.event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if ov.event == 0 {
            return None;
        }
        let mut received = 0;
        let mut done = unsafe {
            DeviceIoControl(
                self.handle,
                IOCTL_HID_GET_FEATURE,
                report.as_ptr().cast(),
                report.len() as u32,
                report.as_mut_ptr().cast(),
                report.len() as u32,
                &mut received,
                &mut ov,
            )
        } != 0;
        if !done && unsafe { GetLastError() } == ERROR_IO_PENDING {
            if unsafe { WaitForSingleObject(ov.event, 200) } != 0 {
                unsafe {
                    CancelIoEx(self.handle, &mut ov);
                }
            }
            done = unsafe { GetOverlappedResult(self.handle, &mut ov, &mut received, 1) } != 0;
        }
        unsafe {
            CloseHandle(ov.event);
        }
        let good = done && received == report.len() as u32 && report[0] == report_id;
        crate::trace::answer(&self.coll, good.then_some(&report[..]));
        good.then_some(report[1])
    }

    /// Reads and trims this handle's product string.
    pub fn product(&self) -> String {
        let mut text = [0u16; 128];
        if unsafe { HidD_GetProductString(self.handle, text.as_mut_ptr().cast(), 254) } == 0 {
            return String::new();
        }
        wide_text(&text).trim_end().to_string()
    }

    /// Reads one interrupt input report, dropping the leading zero ID when present.
    pub fn read(&self, timeout_ms: u32) -> Option<Vec<u8>> {
        if !self.overlapped || self.coll.in_len == 0 {
            return None;
        }
        let mut report = vec![0u8; usize::from(self.coll.in_len)];
        let mut ov = Overlapped::default();
        ov.event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if ov.event == 0 {
            return None;
        }
        let mut got = 0;
        let started = unsafe {
            ReadFile(
                self.handle,
                report.as_mut_ptr().cast(),
                report.len() as u32,
                ptr::null_mut(),
                &mut ov,
            )
        } != 0;
        let pending = !started && unsafe { GetLastError() } == ERROR_IO_PENDING;
        let done = if started || pending {
            if timeout_ms > 0 && unsafe { WaitForSingleObject(ov.event, timeout_ms) } == 0 {
                (unsafe { GetOverlappedResult(self.handle, &mut ov, &mut got, 0) }) != 0
            } else {
                unsafe {
                    CancelIoEx(self.handle, &mut ov);
                    GetOverlappedResult(self.handle, &mut ov, &mut got, 1) != 0
                }
            }
        } else {
            false
        };
        unsafe {
            CloseHandle(ov.event);
        }
        let answer = if done { self.finish_read(report, got) } else { None };
        crate::trace::answer(&self.coll, answer.as_deref());
        answer
    }
}

impl Drop for HidDev {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

/// Opens a collection briefly and returns its trimmed product string.
pub fn hid_product(coll: &HidColl) -> String {
    HidDev::open_feature_only(coll).map_or_else(String::new, |dev| dev.product())
}

/// Classifies a product from its top-level HID collections.
pub fn kind_from_collections(all: &[HidColl], vid: u16, pid: u16) -> DeviceKind {
    let mut touchpad = false;
    let mut mouse = false;
    let mut gamepad = false;
    let mut keyboard = false;
    for coll in all.iter().filter(|c| c.vid == vid && c.pid == pid) {
        if coll.page == 0x0d && coll.usage == 0x05 {
            touchpad = true;
            continue;
        }
        if coll.page != 0x01 {
            continue;
        }
        mouse |= coll.usage == 0x02;
        gamepad |= coll.usage == 0x04 || coll.usage == 0x05;
        keyboard |= coll.usage == 0x06;
    }
    if touchpad {
        DeviceKind::Touchpad
    } else if mouse {
        DeviceKind::Mouse
    } else if gamepad {
        DeviceKind::Gamepad
    } else if keyboard {
        DeviceKind::Keyboard
    } else {
        DeviceKind::Other
    }
}
