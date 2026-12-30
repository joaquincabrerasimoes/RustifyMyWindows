// JBL Flip 7 (Harman 0057, PID 2107) and JBL Charge 6 (Harman 0057, PID 20E3).
// JBL Portable AA protocol reference:
// https://github.com/ffrafat/JBLControl/blob/main/docs/PROTOCOL-FLIP7.md
// Read-only speaker-info request AA 11 00; no EQ, modes, or firmware writes.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::devices::PollContext;
use crate::devprops::{
    all_present_devices, DEVPKEY_DEVICE_FRIENDLY_NAME, DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{sleep_ms, tick_ms};
use crate::winrt::{self, Com, Guid};

const FLIP_7: u16 = 0x2107;
const CHARGE_6: u16 = 0x20e3;
const REQUEST: [u8; 3] = [0xaa, 0x11, 0x00];

const SERVICE_UUID: Guid = Guid::new(
    0x65786365,
    0x6c70,
    0x6f69,
    [0x6e, 0x74, 0x2e, 0x63, 0x6f, 0x6d, 0x00, 0x00],
);
const RX_UUID: Guid = Guid::new(
    0x65786365,
    0x6c70,
    0x6f69,
    [0x6e, 0x74, 0x2e, 0x63, 0x6f, 0x6d, 0x00, 0x01],
);
const TX_UUID: Guid = Guid::new(
    0x65786365,
    0x6c70,
    0x6f69,
    [0x6e, 0x74, 0x2e, 0x63, 0x6f, 0x6d, 0x00, 0x02],
);
const IID_RECEIVED_HANDLER: Guid = Guid::new(
    0x90eb4eca,
    0xd465,
    0x5ea0,
    [0xa6, 0x1c, 0x03, 0x3c, 0x8c, 0x5e, 0xce, 0xf2],
);
const IID_RECEIVED_ARGS: Guid = Guid::new(
    0x27987ddf,
    0xe596,
    0x41be,
    [0x8d, 0x43, 0x9e, 0x67, 0x31, 0xd4, 0xa9, 0x13],
);
const IID_RECEIVED_ARGS2: Guid = Guid::new(
    0x12d9c87b,
    0x0399,
    0x5f0e,
    [0xa3, 0x48, 0x53, 0xb0, 0x2b, 0x6b, 0x16, 0x2e],
);
const IID_WATCHER: Guid = Guid::new(
    0xa6ac336f,
    0xf3d3,
    0x4297,
    [0x8d, 0x6c, 0xc8, 0x1e, 0xa6, 0x62, 0x3f, 0x40],
);

#[derive(Default)]
struct Info {
    percent: Option<u8>,
    charging: bool,
    pid: u16,
    address: u64,
    pending: Vec<u8>,
}

impl Info {
    fn feed(&mut self, data: &[u8]) {
        if data.is_empty() || data.len() > 4096 {
            return;
        }
        if self.pending.len() + data.len() > 8192 {
            self.pending.clear();
        }
        self.pending.extend_from_slice(data);

        loop {
            match self.pending.iter().position(|&byte| byte == 0xaa) {
                Some(start) => {
                    self.pending.drain(..start);
                }
                None => {
                    self.pending.clear();
                    return;
                }
            }
            if self.pending.len() < 3 {
                return;
            }
            let Some(&cmd) = self.pending.get(1) else {
                return;
            };
            let long_len = cmd == 0x92 || (0x96..=0x99).contains(&cmd);
            let header = if long_len { 4 } else { 3 };
            if self.pending.len() < header {
                return;
            }
            let Some(&length_byte) = self.pending.get(2) else {
                return;
            };
            let len = if long_len {
                let Some(&low_byte) = self.pending.get(3) else {
                    return;
                };
                usize::from(length_byte) * 256 + usize::from(low_byte)
            } else {
                usize::from(length_byte)
            };
            if len > 4096 {
                self.pending.drain(..1);
                continue;
            }
            let Some(end) = header.checked_add(len) else {
                return;
            };
            let Some(payload) = self.pending.get(header..end) else {
                return;
            };

            if cmd == 0x12 && len >= 3 && payload.first() == Some(&0) {
                match payload.get(1).copied() {
                    Some(0x44) if len == 3 => {
                        if let Some(&value) = payload.get(2) {
                            if value & 0x7f <= 100 {
                                self.percent = Some(value & 0x7f);
                                self.charging = value & 0x80 != 0;
                            }
                        }
                    }
                    Some(0x42) if len == 4 => {
                        if let (Some(&high), Some(&low)) = (payload.get(2), payload.get(3)) {
                            self.pid = u16::from_be_bytes([high, low]);
                        }
                    }
                    Some(0x48) if len == 8 => {
                        if let Some(address_bytes) = payload.get(2..8) {
                            self.address = address_bytes
                                .iter()
                                .fold(0u64, |address, &byte| {
                                    (address << 8) | u64::from(byte)
                                });
                        }
                    }
                    _ => {}
                }
            }
            self.pending.drain(..end);
        }
    }
}

#[derive(Clone)]
struct Speaker {
    name: String,
    key: String,
    address: u64,
    expected_pid: u16,
}

#[derive(Clone, Copy)]
struct Candidate {
    address: u64,
    address_type: i32,
    rssi: i16,
}

fn speakers() -> Vec<Speaker> {
    let mut out = Vec::new();
    for device in all_present_devices() {
        let Some(prefix) = device.instance_id.get(..12) else {
            continue;
        };
        if !prefix.eq_ignore_ascii_case("BTHENUM\\DEV_") {
            continue;
        }
        if device.property(&DEVPKEY_DEVICE_IS_CONNECTED).map(|(kind, _)| kind) != Some(0x11)
            || device.byte_property(&DEVPKEY_DEVICE_IS_CONNECTED) != Some(1)
        {
            continue;
        }
        if device.property(&DEVPKEY_DEVICE_FRIENDLY_NAME).map(|(kind, _)| kind) != Some(0x12) {
            continue;
        }
        let Some(name) = device.string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME) else {
            continue;
        };
        let lower = name.to_lowercase();
        let expected_pid = if lower.contains("jbl flip 7") {
            FLIP_7
        } else if lower.contains("jbl charge 6") {
            CHARGE_6
        } else {
            continue;
        };
        let Some(hex) = device.instance_id.get(12..24) else {
            continue;
        };
        let Ok(address) = u64::from_str_radix(hex, 16) else {
            continue;
        };
        if address == 0 {
            continue;
        }
        out.push(Speaker {
            name,
            key: format!("jbl-speaker:{hex}"),
            address,
            expected_pid,
        });
    }
    out
}

// QueryInterface takes an owned reference even though the callback supplies a borrowed pointer.
unsafe fn query_borrowed(raw: *mut c_void, iid: Guid) -> Option<Com> {
    if raw.is_null() {
        return None;
    }
    type Query = unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        *mut *mut c_void,
    ) -> i32;
    let table = unsafe { *(raw as *mut *mut *mut c_void) };
    let query: Query = unsafe { std::mem::transmute(*table) };
    let mut result = std::ptr::null_mut();
    if unsafe { query(raw, &iid, &mut result) } < 0 {
        return None;
    }
    unsafe { Com::from_raw(result) }
}

unsafe fn get_object(source: &Com, slot: usize) -> Option<Com> {
    type Get = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
    let get: Get = unsafe { source.slot(slot) };
    let mut raw = std::ptr::null_mut();
    if unsafe { get(source.raw(), &mut raw) } < 0 {
        return None;
    }
    unsafe { Com::from_raw(raw) }
}

fn received_candidate(raw: *mut c_void) -> Option<Candidate> {
    let args = unsafe { query_borrowed(raw, IID_RECEIVED_ARGS) }?;
    let advertisement = unsafe { get_object(&args, 10) }?;
    type ByCompany = unsafe extern "system" fn(
        *mut c_void,
        u16,
        *mut *mut c_void,
    ) -> i32;
    let get_by_company: ByCompany = unsafe { advertisement.slot(13) };
    let mut raw_view = std::ptr::null_mut();
    if unsafe { get_by_company(advertisement.raw(), 0x0057, &mut raw_view) } < 0 {
        return None;
    }
    let view = unsafe { Com::from_raw(raw_view) }?;

    type Size = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
    type At = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    let get_size: Size = unsafe { view.slot(7) };
    let get_at: At = unsafe { view.slot(6) };
    let mut count = 0;
    if unsafe { get_size(view.raw(), &mut count) } < 0 {
        return None;
    }
    let mut matched = false;
    for index in 0..count {
        let mut raw_data = std::ptr::null_mut();
        if unsafe { get_at(view.raw(), index, &mut raw_data) } < 0 {
            continue;
        }
        let Some(data) = (unsafe { Com::from_raw(raw_data) }) else {
            continue;
        };
        let Some(buffer) = (unsafe { get_object(&data, 8) }) else {
            continue;
        };
        let Some(bytes) = winrt::read_buffer(&buffer) else {
            continue;
        };
        let Some(product_bytes) = bytes.get(..2) else {
            continue;
        };
        let product = u16::from_le_bytes([product_bytes[0], product_bytes[1]]);
        if matches!(product, FLIP_7 | CHARGE_6) {
            matched = true;
            break;
        }
    }
    if !matched {
        return None;
    }

    type Address = unsafe extern "system" fn(*mut c_void, *mut u64) -> i32;
    type Rssi = unsafe extern "system" fn(*mut c_void, *mut i16) -> i32;
    type AddressType = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
    let get_address: Address = unsafe { args.slot(7) };
    let get_rssi: Rssi = unsafe { args.slot(6) };
    let mut address = 0;
    if unsafe { get_address(args.raw(), &mut address) } < 0 {
        return None;
    }
    let mut rssi = 0;
    unsafe {
        get_rssi(args.raw(), &mut rssi);
    }
    let mut address_type = -1;
    if let Some(args2) = args.query(IID_RECEIVED_ARGS2) {
        let get_type: AddressType = unsafe { args2.slot(6) };
        unsafe {
            get_type(args2.raw(), &mut address_type);
        }
    }
    Some(Candidate {
        address,
        address_type,
        rssi,
    })
}

fn scan() -> Vec<Candidate> {
    let Some(object) = winrt::activate_instance(
        "Windows.Devices.Bluetooth.Advertisement.BluetoothLEAdvertisementWatcher",
    ) else {
        return Vec::new();
    };
    let Some(watcher) = object.query(IID_WATCHER) else {
        return Vec::new();
    };
    let candidates = Arc::new(Mutex::new(BTreeMap::<u64, Candidate>::new()));
    let captured = Arc::clone(&candidates);
    let handler = winrt::typed_event_handler(IID_RECEIVED_HANDLER, move |_, args| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(candidate) = received_candidate(args) {
                captured
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .insert(candidate.address, candidate);
            }
        }));
    });

    type SetMode = unsafe extern "system" fn(*mut c_void, i32) -> i32;
    type Add = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32;
    type StartStop = unsafe extern "system" fn(*mut c_void) -> i32;
    type Remove = unsafe extern "system" fn(*mut c_void, i64) -> i32;
    let set_mode: SetMode = unsafe { watcher.slot(12) };
    let add: Add = unsafe { watcher.slot(19) };
    let start: StartStop = unsafe { watcher.slot(17) };
    let stop: StartStop = unsafe { watcher.slot(18) };
    let remove: Remove = unsafe { watcher.slot(20) };

    unsafe {
        set_mode(watcher.raw(), 1);
    }
    let mut token = 0;
    if unsafe { add(watcher.raw(), handler.raw(), &mut token) } < 0 {
        return Vec::new();
    }
    if unsafe { start(watcher.raw()) } >= 0 {
        // Wait up to 10 s for intermittent adverts, stopping shortly after a match.
        let deadline = tick_ms().saturating_add(10_000);
        let mut match_at = None;
        while tick_ms() < deadline {
            sleep_ms(100);
            let has_match = !candidates
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .is_empty();
            if has_match {
                let now = tick_ms();
                match match_at {
                    None => match_at = Some(now),
                    Some(first) if now.saturating_sub(first) >= 500 => break,
                    _ => {}
                }
            }
        }
        unsafe {
            stop(watcher.raw());
        }
    }
    unsafe {
        remove(watcher.raw(), token);
    }

    let mut out: Vec<Candidate> = candidates
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .values()
        .copied()
        .collect();
    out.sort_by(|a, b| b.rssi.cmp(&a.rssi));
    out
}

fn remaining(deadline: u64) -> Duration {
    Duration::from_millis(deadline.saturating_sub(tick_ms()))
}

fn reverse_address(mut address: u64) -> u64 {
    let mut reversed = 0;
    for _ in 0..6 {
        reversed = (reversed << 8) | (address & 0xff);
        address >>= 8;
    }
    reversed
}

struct ChangedRegistration {
    characteristic: Com,
    token: i64,
    _handler: Com,
}

impl Drop for ChangedRegistration {
    fn drop(&mut self) {
        type Remove = unsafe extern "system" fn(*mut c_void, i64) -> i32;
        let remove: Remove = unsafe { self.characteristic.slot(21) };
        unsafe {
            remove(self.characteristic.raw(), self.token);
        }
    }
}

fn query(candidate: Candidate, speaker: &Speaker, deadline: u64) -> Option<DeviceStatus> {
    let address_type = match candidate.address_type {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let device = winrt::open_ble_device(
        candidate.address,
        address_type,
        address_type.is_none(),
        remaining(deadline),
    )?;
    let service = winrt::find_service(
        &device,
        SERVICE_UUID,
        true,
        false,
        true,
        remaining(deadline),
    )?;
    let rx = winrt::find_characteristic(&service, RX_UUID, true, true, remaining(deadline))?;
    let tx = winrt::find_characteristic(&service, TX_UUID, true, true, remaining(deadline))?;
    let rx_properties = winrt::characteristic_properties(&rx)?;
    let tx_properties = winrt::characteristic_properties(&tx)?;
    if rx_properties & 16 == 0 || tx_properties & 12 == 0 {
        return None;
    }

    let info = Arc::new(Mutex::new(Info::default()));
    let captured = Arc::clone(&info);
    let handler = winrt::typed_event_handler(winrt::IID_CHANGED_HANDLER, move |_, args| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Some(changed) = (unsafe { query_borrowed(args, winrt::IID_CHANGED_ARGS) }) else {
                return;
            };
            let Some(buffer) = (unsafe { get_object(&changed, 6) }) else {
                return;
            };
            if let Some(bytes) = winrt::read_buffer(&buffer) {
                captured
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .feed(&bytes);
            }
        }));
    });
    type Add = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32;
    let add: Add = unsafe { rx.slot(20) };
    let mut token = 0;
    if unsafe { add(rx.raw(), handler.raw(), &mut token) } < 0 {
        return None;
    }
    let _registration = ChangedRegistration {
        characteristic: rx.clone(),
        token,
        _handler: handler,
    };

    if !winrt::write_cccd(&rx, 1, remaining(deadline)) {
        return None;
    }
    if !winrt::write_characteristic(
        &tx,
        &REQUEST,
        tx_properties & 8 == 0,
        remaining(deadline),
    ) {
        return None;
    }

    while tick_ms() < deadline {
        {
            let reading = info.lock().unwrap_or_else(|poison| poison.into_inner());
            if reading.pid == speaker.expected_pid
                && (candidate.address == speaker.address
                    || reading.address == speaker.address
                    || reverse_address(reading.address) == speaker.address)
            {
                if let Some(percent) = reading.percent {
                    let mut status = DeviceStatus::new(
                        &speaker.key,
                        &speaker.name,
                        "Bluetooth LE",
                        DeviceKind::Speaker,
                    );
                    status.percent = Some(percent);
                    status.charging = reading.charging;
                    status.grace_sec = 120;
                    return Some(status);
                }
            }
        }
        sleep_ms(20);
    }
    None
}

#[derive(Default)]
struct Cache {
    statuses: Vec<DeviceStatus>,
    cached_at: Option<u64>,
    started: bool,
}

static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();

fn cache() -> &'static Mutex<Cache> {
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

fn refresh(known: &mut BTreeMap<String, Candidate>) -> Vec<DeviceStatus> {
    let paired = speakers();
    if paired.is_empty() {
        known.clear();
        return Vec::new();
    }
    let Some(_radio) = winrt::RoThread::new() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for speaker in paired {
        if let Some(old) = known.get(&speaker.key).copied() {
            if let Some(status) = query(old, &speaker, tick_ms().saturating_add(4_000)) {
                out.push(status);
                continue;
            }
            known.remove(&speaker.key);
        }

        let mut candidates = scan();
        if !candidates
            .iter()
            .any(|candidate| candidate.address == speaker.address)
        {
            candidates.push(Candidate {
                address: speaker.address,
                address_type: -1,
                rssi: -127,
            });
        }
        let deadline = tick_ms().saturating_add(10_000);
        for candidate in candidates {
            if tick_ms() >= deadline {
                break;
            }
            if let Some(status) = query(candidate, &speaker, deadline) {
                known.insert(speaker.key.clone(), candidate);
                out.push(status);
                break;
            }
        }
    }
    out
}

fn worker() {
    let mut known = BTreeMap::new();
    loop {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let statuses = refresh(&mut known);
            let connected = !speakers().is_empty();
            (statuses, connected)
        }));
        match result {
            Ok((statuses, connected)) => {
                let empty = statuses.is_empty();
                if !empty || !connected {
                    let mut state = cache().lock().unwrap_or_else(|poison| poison.into_inner());
                    state.statuses = statuses;
                    state.cached_at = Some(tick_ms());
                }
                sleep_ms(if empty && connected { 10_000 } else { 60_000 });
            }
            Err(_) => sleep_ms(10_000),
        }
    }
}

// Discovery runs off the poll thread. Each poll reports a recent cached reading.
pub fn poll_jbl_speaker(ctx: &mut PollContext) {
    let mut state = cache().lock().unwrap_or_else(|poison| poison.into_inner());
    if !state.started {
        state.started = true;
        let _ = std::thread::Builder::new()
            .name("jbl-speaker".to_string())
            .spawn(worker);
    }
    if state
        .cached_at
        .is_some_and(|at| tick_ms().wrapping_sub(at) < 5 * 60 * 1_000)
    {
        ctx.out.extend(state.statuses.iter().cloned());
    }
}
