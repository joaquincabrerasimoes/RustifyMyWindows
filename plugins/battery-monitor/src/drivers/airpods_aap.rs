// Windows Apple Accessory Protocol session manager for AirPods and Beats.
// Bridge interface and IOCTL contracts: NTPodsAAP (arctumn/ntpods),
// PodPilotAap (kylianxdev/Earlo), and MagicAAP (MagicPods / aap-head-tracker).

use std::os::windows::io::AsRawHandle;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use crate::drivers::airpods_protocol::{
    extract_battery_packets, merge_battery, parse_battery_packet, BatteryReading, AAP_HANDSHAKE,
    AAP_HOST_CAPABILITIES, AAP_PSM, AAP_REQUEST_NOTIFICATIONS,
};
use crate::util::tick_ms;

type Handle = isize;
type Bool = i32;
type Dword = u32;

const INVALID_HANDLE_VALUE: Handle = -1;
const WAIT_OBJECT_0: Dword = 0;
const WAIT_TIMEOUT: Dword = 258;
const ERROR_IO_PENDING: Dword = 997;
const ERROR_SEM_TIMEOUT: Dword = 121;
const ERROR_TIMEOUT: Dword = 1460;
const RETRY_BACKOFF_MS: u64 = 15_000;

const GENERIC_READ: Dword = 0x8000_0000;
const GENERIC_WRITE: Dword = 0x4000_0000;
const FILE_SHARE_READ: Dword = 1;
const FILE_SHARE_WRITE: Dword = 2;
const OPEN_EXISTING: Dword = 3;
const FILE_FLAG_OVERLAPPED: Dword = 0x4000_0000;
const DIGCF_PRESENT: Dword = 2;
const DIGCF_DEVICEINTERFACE: Dword = 0x10;

const fn ctl_code(device: u32, function: u32, access: u32) -> u32 {
    (device << 16) | (access << 14) | (function << 2)
}

const NT_CONNECT: Dword = ctl_code(0x8000, 0x800, 0);
const NT_DISCONNECT: Dword = ctl_code(0x8000, 0x801, 0);
const NT_SEND: Dword = ctl_code(0x8000, 0x802, 0);
const NT_RECEIVE: Dword = ctl_code(0x8000, 0x803, 0);
const NT_GET_STATUS: Dword = ctl_code(0x8000, 0x804, 0);

const POD_GET_INFO: Dword = ctl_code(0x22, 0x800, 1);
const POD_CONNECT: Dword = ctl_code(0x22, 0x801, 3);
const POD_DISCONNECT: Dword = ctl_code(0x22, 0x802, 3);
const POD_SEND: Dword = ctl_code(0x22, 0x803, 2);
const POD_RECEIVE: Dword = ctl_code(0x22, 0x804, 1);

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const NT_GUID: Guid = Guid {
    data1: 0xC0FFEE00,
    data2: 0x1337,
    data3: 0x4A5B,
    data4: [0x9E, 0x6F, 0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6],
};
const POD_GUID: Guid = Guid {
    data1: 0x1E9FA4AC,
    data2: 0xDD4C,
    data3: 0x4D83,
    data4: [0xA2, 0xA0, 0xA5, 0x76, 0x78, 0x09, 0xCC, 0xBA],
};
const MAGIC_GUID: Guid = Guid {
    data1: 0x9EEC98BB,
    data2: 0x3C54,
    data3: 0x45D4,
    data4: [0xA8, 0x43, 0x79, 0x00, 0xC4, 0x63, 0x5E, 0x08],
};

#[repr(C)]
struct InterfaceData {
    cb_size: Dword,
    interface_class_guid: Guid,
    flags: Dword,
    reserved: usize,
}

#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    pointer: usize,
    event: Handle,
}

#[link(name = "setupapi", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetupDiGetClassDevsW(
        class_guid: *const Guid,
        enumerator: *const u16,
        parent: Handle,
        flags: Dword,
    ) -> Handle;
    fn SetupDiEnumDeviceInterfaces(
        info: Handle,
        device: *const c_void,
        class_guid: *const Guid,
        index: Dword,
        data: *mut InterfaceData,
    ) -> Bool;
    fn SetupDiGetDeviceInterfaceDetailW(
        info: Handle,
        data: *mut InterfaceData,
        detail: *mut c_void,
        detail_size: Dword,
        required_size: *mut Dword,
        device_info: *mut c_void,
    ) -> Bool;
    fn SetupDiDestroyDeviceInfoList(info: Handle) -> Bool;
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: Dword,
        share: Dword,
        security: *const c_void,
        disposition: Dword,
        flags: Dword,
        template: Handle,
    ) -> Handle;
    fn CloseHandle(handle: Handle) -> Bool;
    fn CreateEventW(
        attributes: *const c_void,
        manual_reset: Bool,
        initial_state: Bool,
        name: *const u16,
    ) -> Handle;
    fn SetEvent(event: Handle) -> Bool;
    fn ResetEvent(event: Handle) -> Bool;
    fn WaitForSingleObject(handle: Handle, milliseconds: Dword) -> Dword;
    fn WaitForMultipleObjects(
        count: Dword,
        handles: *const Handle,
        wait_all: Bool,
        milliseconds: Dword,
    ) -> Dword;
    fn DeviceIoControl(
        device: Handle,
        code: Dword,
        input: *const c_void,
        input_size: Dword,
        output: *mut c_void,
        output_size: Dword,
        returned: *mut Dword,
        overlapped: *mut Overlapped,
    ) -> Bool;
    fn GetOverlappedResult(
        device: Handle,
        overlapped: *mut Overlapped,
        transferred: *mut Dword,
        wait: Bool,
    ) -> Bool;
    fn CancelIoEx(device: Handle, overlapped: *mut Overlapped) -> Bool;
    fn WriteFile(
        file: Handle,
        buffer: *const c_void,
        length: Dword,
        written: *mut Dword,
        overlapped: *mut Overlapped,
    ) -> Bool;
    fn ReadFile(
        file: Handle,
        buffer: *mut c_void,
        length: Dword,
        read: *mut Dword,
        overlapped: *mut Overlapped,
    ) -> Bool;
    fn GetLastError() -> Dword;
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub battery: BatteryReading,
    pub updated_tick: u64,
    pub connected: bool,
    pub backend: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BackendKind {
    NtPods,
    PodPilot,
    MagicAap,
}

impl BackendKind {
    fn name(self) -> &'static str {
        match self {
            Self::NtPods => "NTPodsAAP",
            Self::PodPilot => "PodPilotAap",
            Self::MagicAap => "MagicAAP",
        }
    }
}

struct InterfaceEntry {
    kind: BackendKind,
    path: Vec<u16>,
    path_mac: u64,
}

struct Session {
    bt_addr: u64,
    thread: Option<thread::JoinHandle<()>>,
    stop_evt: Handle,
    running: bool,
    starting: bool,
    last_attempt_tick: u64,
    snap: Snapshot,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            bt_addr: 0,
            thread: None,
            stop_evt: 0,
            running: false,
            starting: false,
            last_attempt_tick: 0,
            snap: Snapshot::default(),
        }
    }
}

type SharedSession = Arc<Mutex<Session>>;
static SESSIONS: OnceLock<Mutex<BTreeMap<u64, SharedSession>>> = OnceLock::new();

fn sessions() -> &'static Mutex<BTreeMap<u64, SharedSession>> {
    SESSIONS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|p| p.into_inner())
}

fn extract_mac_from_path(path: &[u16]) -> u64 {
    fn token_mac(token: &[u16]) -> u64 {
        if token.len() != 12 {
            return 0;
        }
        let mut value = 0_u64;
        for &ch in token {
            let nibble = match ch {
                0x30..=0x39 => u64::from(ch - 0x30),
                0x41..=0x46 => u64::from(ch - 0x41 + 10),
                0x61..=0x66 => u64::from(ch - 0x61 + 10),
                _ => return 0,
            };
            value = (value << 4) | nibble;
        }
        value
    }

    let mut in_braces = false;
    let mut token = Vec::new();
    for &ch in path {
        if ch == b'{' as u16 {
            let mac = token_mac(&token);
            if mac != 0 {
                return mac;
            }
            token.clear();
            in_braces = true;
        } else if ch == b'}' as u16 {
            in_braces = false;
            token.clear();
        } else if !in_braces {
            if matches!(ch, 0x23 | 0x26 | 0x5F | 0x5C | 0x2F) {
                let mac = token_mac(&token);
                if mac != 0 {
                    return mac;
                }
                token.clear();
            } else {
                token.push(ch);
            }
        }
    }
    token_mac(&token)
}

fn enumerate_guid(guid: &Guid, kind: BackendKind, out: &mut Vec<InterfaceEntry>) {
    // SAFETY: SetupAPI receives live structures and an aligned detail buffer.
    unsafe {
        let info = SetupDiGetClassDevsW(
            guid,
            ptr::null(),
            0,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if info == INVALID_HANDLE_VALUE {
            return;
        }

        let mut index = 0;
        loop {
            let mut data = InterfaceData {
                cb_size: size_of::<InterfaceData>() as Dword,
                interface_class_guid: Guid {
                    data1: 0,
                    data2: 0,
                    data3: 0,
                    data4: [0; 8],
                },
                flags: 0,
                reserved: 0,
            };
            if SetupDiEnumDeviceInterfaces(info, ptr::null(), guid, index, &mut data) == 0 {
                break;
            }
            index += 1;

            let mut required = 0;
            SetupDiGetDeviceInterfaceDetailW(
                info,
                &mut data,
                ptr::null_mut(),
                0,
                &mut required,
                ptr::null_mut(),
            );

            let detail_cb_size: Dword = if size_of::<usize>() == 8 { 8 } else { 6 };
            if required < detail_cb_size {
                continue;
            }
            let words = (required as usize).div_ceil(size_of::<usize>());
            let mut buffer = vec![0_usize; words];
            let bytes = buffer.as_mut_ptr().cast::<u8>();
            ptr::write_unaligned(bytes.cast::<Dword>(), detail_cb_size);
            if SetupDiGetDeviceInterfaceDetailW(
                info,
                &mut data,
                bytes.cast(),
                required,
                ptr::null_mut(),
                ptr::null_mut(),
            ) != 0
            {
                let units = (required as usize - 4) / 2;
                let raw = std::slice::from_raw_parts(bytes.add(4).cast::<u16>(), units);
                let end = raw.iter().position(|&unit| unit == 0).unwrap_or(units);
                let path = raw[..end].to_vec();
                out.push(InterfaceEntry {
                    kind,
                    path_mac: extract_mac_from_path(&path),
                    path,
                });
            }
        }
        SetupDiDestroyDeviceInfoList(info);
    }
}

fn matching_interfaces(bt_addr: u64) -> Vec<InterfaceEntry> {
    let mut all = Vec::new();
    enumerate_guid(&NT_GUID, BackendKind::NtPods, &mut all);
    enumerate_guid(&POD_GUID, BackendKind::PodPilot, &mut all);
    enumerate_guid(&MAGIC_GUID, BackendKind::MagicAap, &mut all);

    let counts = [
        all.iter().filter(|e| e.kind == BackendKind::NtPods).count(),
        all.iter().filter(|e| e.kind == BackendKind::PodPilot).count(),
        all.iter().filter(|e| e.kind == BackendKind::MagicAap).count(),
    ];
    all.into_iter()
        .filter(|entry| {
            if entry.path_mac == bt_addr {
                return true;
            }
            let count = match entry.kind {
                BackendKind::NtPods => counts[0],
                BackendKind::PodPilot => counts[1],
                BackendKind::MagicAap => counts[2],
            };
            entry.path_mac == 0 && count == 1
        })
        .collect()
}

fn record_battery(sess: &SharedSession, kind: BackendKind, parsed: &BatteryReading) {
    let mut session = lock(sess);
    merge_battery(&mut session.snap.battery, parsed);
    session.snap.updated_tick = tick_ms();
    session.snap.connected = true;
    session.snap.backend = kind.name().to_owned();
    session.starting = false;
}

fn set_connected(sess: &SharedSession, kind: BackendKind, connected: bool) {
    let mut session = lock(sess);
    session.snap.connected = connected;
    session.snap.backend = kind.name().to_owned();
}

fn wait_stop(stop_evt: Handle, ms: Dword) -> bool {
    // SAFETY: The event remains open while its worker uses it.
    unsafe { WaitForSingleObject(stop_evt, ms) == WAIT_OBJECT_0 }
}

fn ioctl(
    handle: Handle,
    code: Dword,
    input: &[u8],
    output: &mut [u8],
    returned: &mut Dword,
) -> bool {
    // SAFETY: The slices remain live through synchronous I/O.
    unsafe {
        DeviceIoControl(
            handle,
            code,
            input.as_ptr().cast(),
            input.len() as Dword,
            output.as_mut_ptr().cast(),
            output.len() as Dword,
            returned,
            ptr::null_mut(),
        ) != 0
    }
}

fn overlapped_ioctl(
    handle: Handle,
    code: Dword,
    input: &[u8],
    output: &mut [u8],
    io_evt: Handle,
    stop_evt: Handle,
    timeout_ms: Dword,
) -> Option<Dword> {
    let mut returned = 0;
    let mut ov = Overlapped {
        event: io_evt,
        ..Overlapped::default()
    };
    // SAFETY: The event and buffers remain live until completion or cancellation is drained.
    unsafe {
        ResetEvent(io_evt);
        let ok = DeviceIoControl(
            handle,
            code,
            input.as_ptr().cast(),
            input.len() as Dword,
            output.as_mut_ptr().cast(),
            output.len() as Dword,
            &mut returned,
            &mut ov,
        );
        if ok != 0 {
            return (GetOverlappedResult(handle, &mut ov, &mut returned, 0) != 0)
                .then_some(returned);
        }
        if GetLastError() != ERROR_IO_PENDING {
            return None;
        }
        let waits = [stop_evt, io_evt];
        if WaitForMultipleObjects(2, waits.as_ptr(), 0, timeout_ms) == WAIT_OBJECT_0 + 1 {
            return (GetOverlappedResult(handle, &mut ov, &mut returned, 0) != 0)
                .then_some(returned);
        }
        CancelIoEx(handle, &mut ov);
        GetOverlappedResult(handle, &mut ov, &mut returned, 1);
    }
    None
}

fn overlapped_write(
    handle: Handle,
    data: &[u8],
    io_evt: Handle,
    stop_evt: Handle,
    timeout_ms: Dword,
) -> bool {
    let mut written = 0;
    let mut ov = Overlapped {
        event: io_evt,
        ..Overlapped::default()
    };
    // SAFETY: The buffer and event remain live until completion or cancellation is drained.
    unsafe {
        ResetEvent(io_evt);
        let ok = WriteFile(
            handle,
            data.as_ptr().cast(),
            data.len() as Dword,
            &mut written,
            &mut ov,
        );
        if ok != 0 {
            return GetOverlappedResult(handle, &mut ov, &mut written, 0) != 0
                && written as usize == data.len();
        }
        if GetLastError() != ERROR_IO_PENDING {
            return false;
        }
        let waits = [stop_evt, io_evt];
        if WaitForMultipleObjects(2, waits.as_ptr(), 0, timeout_ms) == WAIT_OBJECT_0 + 1 {
            return GetOverlappedResult(handle, &mut ov, &mut written, 0) != 0
                && written as usize == data.len();
        }
        CancelIoEx(handle, &mut ov);
        GetOverlappedResult(handle, &mut ov, &mut written, 1);
    }
    false
}

fn handshake(mut send: impl FnMut(&[u8]) -> bool, stop_evt: Handle) -> bool {
    send(&AAP_HANDSHAKE)
        && !wait_stop(stop_evt, 150)
        && send(&AAP_HOST_CAPABILITIES)
        && !wait_stop(stop_evt, 150)
        && send(&AAP_REQUEST_NOTIFICATIONS)
}

fn open_interface(path: &[u16], overlapped: bool) -> Handle {
    let mut terminated = path.to_vec();
    terminated.push(0);
    // SAFETY: The UTF-16 path is NUL-terminated and live during CreateFileW.
    unsafe {
        CreateFileW(
            terminated.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            if overlapped { FILE_FLAG_OVERLAPPED } else { 0 },
            0,
        )
    }
}

fn new_event() -> Handle {
    // SAFETY: Null security and name request an unnamed manual-reset event.
    unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) }
}

fn close(handle: Handle) {
    if handle != 0 && handle != INVALID_HANDLE_VALUE {
        // SAFETY: The caller owns this handle.
        unsafe {
            CloseHandle(handle);
        }
    }
}

fn run_ntpods(sess: &SharedSession, iface: &InterfaceEntry, stop_evt: Handle) -> bool {
    let handle = open_interface(&iface.path, false);
    if handle == INVALID_HANDLE_VALUE {
        set_connected(sess, iface.kind, false);
        return false;
    }

    let addr = lock(sess).bt_addr;
    let mut conn_in = [0_u8; 10];
    conn_in[..8].copy_from_slice(&addr.to_le_bytes());
    conn_in[8..].copy_from_slice(&AAP_PSM.to_le_bytes());
    let mut conn_out = [0_u8; 8];
    let mut returned = 0;
    if !ioctl(handle, NT_CONNECT, &conn_in, &mut conn_out, &mut returned) || returned < 8 {
        set_connected(sess, iface.kind, false);
        close(handle);
        return false;
    }
    if u32::from_le_bytes(conn_out[..4].try_into().unwrap_or_default()) == 0 {
        set_connected(sess, iface.kind, false);
        close(handle);
        return false;
    }

    let mut send = |data: &[u8]| ioctl(handle, NT_SEND, data, &mut [], &mut returned);
    if !handshake(&mut send, stop_evt) {
        set_connected(sess, iface.kind, false);
        ioctl(handle, NT_DISCONNECT, &[], &mut [], &mut returned);
        close(handle);
        return wait_stop(stop_evt, 0);
    }
    set_connected(sess, iface.kind, true);

    let mut buffer = [0_u8; 1024];
    let timeout = 1000_u32.to_le_bytes();
    while !wait_stop(stop_evt, 0) {
        let mut count = 0;
        if ioctl(handle, NT_RECEIVE, &timeout, &mut buffer, &mut count) {
            let data = buffer.get(..count as usize).unwrap_or(&[]);
            if let Some(parsed) = parse_battery_packet(data) {
                record_battery(sess, iface.kind, &parsed);
            }
            continue;
        }
        // SAFETY: GetLastError reads the immediately preceding I/O error on this thread.
        let error = unsafe { GetLastError() };
        if error == ERROR_SEM_TIMEOUT || error == ERROR_TIMEOUT || error == WAIT_TIMEOUT {
            let mut status = [0_u8; 32];
            let mut status_bytes = 0;
            if ioctl(handle, NT_GET_STATUS, &[], &mut status, &mut status_bytes)
                && status_bytes >= 4
            {
                let state = u32::from_le_bytes(status[..4].try_into().unwrap_or_default());
                if state == 2 {
                    continue;
                }
            }
        }
        break;
    }
    set_connected(sess, iface.kind, false);
    ioctl(handle, NT_DISCONNECT, &[], &mut [], &mut returned);
    close(handle);
    true
}

fn pod_disconnect(handle: Handle) {
    let event = new_event();
    if event == 0 {
        return;
    }
    let mut ov = Overlapped {
        event,
        ..Overlapped::default()
    };
    let mut returned = 0;
    // SAFETY: The overlapped structure and event remain live until pending I/O is drained.
    unsafe {
        if DeviceIoControl(
            handle,
            POD_DISCONNECT,
            ptr::null(),
            0,
            ptr::null_mut(),
            0,
            &mut returned,
            &mut ov,
        ) == 0
            && GetLastError() == ERROR_IO_PENDING
        {
            if WaitForSingleObject(event, 1000) != WAIT_OBJECT_0 {
                CancelIoEx(handle, &mut ov);
            }
            GetOverlappedResult(handle, &mut ov, &mut returned, 1);
        }
    }
    close(event);
}

fn receive_overlapped(
    handle: Handle,
    code: Option<Dword>,
    buffer: &mut [u8],
    io_evt: Handle,
    stop_evt: Handle,
) -> Option<usize> {
    let mut ov = Overlapped {
        event: io_evt,
        ..Overlapped::default()
    };
    let mut count = 0;
    // SAFETY: The buffer, event and OVERLAPPED remain live until completion or cancellation
    // is drained. A one-second wait is repeated while a receive remains pending.
    unsafe {
        ResetEvent(io_evt);
        let ok = if let Some(code) = code {
            DeviceIoControl(
                handle,
                code,
                ptr::null(),
                0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as Dword,
                &mut count,
                &mut ov,
            )
        } else {
            ReadFile(
                handle,
                buffer.as_mut_ptr().cast(),
                buffer.len() as Dword,
                &mut count,
                &mut ov,
            )
        };
        if ok != 0 {
            return (GetOverlappedResult(handle, &mut ov, &mut count, 0) != 0)
                .then_some((count as usize).min(buffer.len()));
        }
        if GetLastError() != ERROR_IO_PENDING {
            return None;
        }
        let waits = [stop_evt, io_evt];
        loop {
            match WaitForMultipleObjects(2, waits.as_ptr(), 0, 1000) {
                WAIT_TIMEOUT => continue,
                value if value == WAIT_OBJECT_0 + 1 => {
                    return (GetOverlappedResult(handle, &mut ov, &mut count, 0) != 0)
                        .then_some((count as usize).min(buffer.len()));
                }
                _ => {
                    CancelIoEx(handle, &mut ov);
                    GetOverlappedResult(handle, &mut ov, &mut count, 1);
                    return None;
                }
            }
        }
    }
}

fn run_podpilot(sess: &SharedSession, iface: &InterfaceEntry, stop_evt: Handle) -> bool {
    let handle = open_interface(&iface.path, true);
    if handle == INVALID_HANDLE_VALUE {
        set_connected(sess, iface.kind, false);
        return false;
    }
    let io_evt = new_event();
    if io_evt == 0 {
        close(handle);
        return false;
    }

    let mut info = [0_u8; 24];
    if let Some(count) =
        overlapped_ioctl(handle, POD_GET_INFO, &[], &mut info, io_evt, stop_evt, 1500)
    {
        if count >= 16 {
            let addr = u64::from_le_bytes(info[8..16].try_into().unwrap_or_default());
            if addr != 0 && addr != lock(sess).bt_addr {
                close(io_evt);
                close(handle);
                return false;
            }
        }
    }

    if overlapped_ioctl(handle, POD_CONNECT, &[], &mut [], io_evt, stop_evt, 5000).is_none() {
        set_connected(sess, iface.kind, false);
        close(io_evt);
        close(handle);
        return false;
    }

    let send = |data: &[u8]| {
        overlapped_ioctl(handle, POD_SEND, data, &mut [], io_evt, stop_evt, 2000).is_some()
    };
    if !handshake(send, stop_evt) {
        set_connected(sess, iface.kind, false);
        pod_disconnect(handle);
        close(io_evt);
        close(handle);
        return wait_stop(stop_evt, 0);
    }
    set_connected(sess, iface.kind, true);

    let mut buffer = [0_u8; 1024];
    while !wait_stop(stop_evt, 0) {
        let Some(count) =
            receive_overlapped(handle, Some(POD_RECEIVE), &mut buffer, io_evt, stop_evt)
        else {
            break;
        };
        if count > 0 {
            if let Some(parsed) = parse_battery_packet(&buffer[..count]) {
                record_battery(sess, iface.kind, &parsed);
            }
        }
    }
    set_connected(sess, iface.kind, false);
    pod_disconnect(handle);
    close(io_evt);
    close(handle);
    true
}

fn run_magic(sess: &SharedSession, iface: &InterfaceEntry, stop_evt: Handle) -> bool {
    let handle = open_interface(&iface.path, true);
    if handle == INVALID_HANDLE_VALUE {
        set_connected(sess, iface.kind, false);
        return false;
    }
    let io_evt = new_event();
    if io_evt == 0 {
        close(handle);
        return false;
    }

    let send = |data: &[u8]| overlapped_write(handle, data, io_evt, stop_evt, 2000);
    if !handshake(send, stop_evt) {
        set_connected(sess, iface.kind, false);
        close(io_evt);
        close(handle);
        return wait_stop(stop_evt, 0);
    }
    set_connected(sess, iface.kind, true);

    let mut buffer = [0_u8; 2048];
    let mut stream = Vec::new();
    while !wait_stop(stop_evt, 0) {
        let Some(count) = receive_overlapped(handle, None, &mut buffer, io_evt, stop_evt) else {
            break;
        };
        if count > 0 {
            stream.extend_from_slice(&buffer[..count]);
            let mut delta = BatteryReading::default();
            if extract_battery_packets(&mut stream, &mut delta) {
                record_battery(sess, iface.kind, &delta);
            }
        }
    }
    set_connected(sess, iface.kind, false);
    close(io_evt);
    close(handle);
    true
}

fn worker(sess: SharedSession, stop_evt: Handle, candidates: Vec<InterfaceEntry>) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for iface in candidates {
            if wait_stop(stop_evt, 0) {
                break;
            }
            let handled = match iface.kind {
                BackendKind::NtPods => run_ntpods(&sess, &iface, stop_evt),
                BackendKind::PodPilot => run_podpilot(&sess, &iface, stop_evt),
                BackendKind::MagicAap => run_magic(&sess, &iface, stop_evt),
            };
            if handled {
                break;
            }
        }
    }));
    let mut session = lock(&sess);
    session.running = false;
    session.starting = false;
    session.snap.connected = false;
    session.last_attempt_tick = tick_ms();
}

pub fn ensure_session(addr: u64) -> bool {
    if addr == 0 {
        return false;
    }
    let now = tick_ms();
    {
        let map = lock(sessions());
        if let Some(sess) = map.get(&addr) {
            let session = lock(sess);
            if session.running || now.wrapping_sub(session.last_attempt_tick) < RETRY_BACKOFF_MS {
                return false;
            }
        }
    }

    let candidates = matching_interfaces(addr);
    if candidates.is_empty() {
        return false;
    }

    let mut map = lock(sessions());
    let sess = map
        .entry(addr)
        .or_insert_with(|| Arc::new(Mutex::new(Session::default())))
        .clone();
    let mut session = lock(&sess);
    if session.running
        || tick_ms().wrapping_sub(session.last_attempt_tick) < RETRY_BACKOFF_MS
    {
        return false;
    }

    if let Some(previous) = session.thread.take() {
        let _ = previous.join();
    }
    close(session.stop_evt);
    session.stop_evt = new_event();
    if session.stop_evt == 0 {
        return false;
    }
    session.bt_addr = addr;
    session.running = true;
    session.starting = true;
    session.last_attempt_tick = tick_ms();
    session.snap.connected = false;

    let worker_session = Arc::clone(&sess);
    let stop_evt = session.stop_evt;
    match thread::Builder::new().spawn(move || worker(worker_session, stop_evt, candidates)) {
        Ok(handle) => {
            session.thread = Some(handle);
            true
        }
        Err(_) => {
            session.running = false;
            session.starting = false;
            close(session.stop_evt);
            session.stop_evt = 0;
            false
        }
    }
}

pub fn is_starting(addr: u64) -> bool {
    lock(sessions())
        .get(&addr)
        .map(|sess| {
            let session = lock(sess);
            session.running && session.starting
        })
        .unwrap_or(false)
}

fn stop_session(sess: &SharedSession) {
    let (handle, stop_evt) = {
        let mut session = lock(sess);
        session.running = false;
        session.starting = false;
        session.snap.connected = false;
        (session.thread.take(), std::mem::replace(&mut session.stop_evt, 0))
    };
    if stop_evt != 0 {
        // SAFETY: The session owns this live event.
        unsafe {
            SetEvent(stop_evt);
        }
    }
    if let Some(handle) = handle {
        let native = handle.as_raw_handle() as Handle;
        // SAFETY: The native handle belongs to the live JoinHandle.
        let finished = unsafe { WaitForSingleObject(native, 3000) == WAIT_OBJECT_0 };
        if finished {
            let _ = handle.join();
            close(stop_evt);
        }
    } else {
        close(stop_evt);
    }
}

pub fn release_session(addr: u64) {
    if addr == 0 {
        return;
    }
    let sess = lock(sessions()).remove(&addr);
    if let Some(sess) = sess {
        stop_session(&sess);
    }
}

pub fn get_reading(addr: u64) -> Option<Snapshot> {
    if addr == 0 {
        return None;
    }
    let sess = lock(sessions()).get(&addr).cloned()?;
    let session = lock(&sess);
    if session.snap.connected && session.snap.battery.has_any() {
        Some(session.snap.clone())
    } else {
        None
    }
}

pub fn shutdown() {
    let pending: Vec<_> = {
        let mut map = lock(sessions());
        std::mem::take(&mut *map).into_values().collect()
    };
    for sess in &pending {
        let session = lock(sess);
        if session.stop_evt != 0 {
            // SAFETY: The session owns this live event.
            unsafe {
                SetEvent(session.stop_evt);
            }
        }
    }
    for sess in pending {
        stop_session(&sess);
    }
}
