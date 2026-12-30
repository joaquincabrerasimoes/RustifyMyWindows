// Logitech G435 LIGHTSPEED headset on the older 046D:0ACB dongle.
// Protocol: github.com/deddroid/logitech-g435-battery (MIT; docs/PROTOCOL.md,
// src/device.rs), from endes' "USB HID down the rabbit hole" write-up.
// Charging inference: github.com/minchiki/g435-hub (MIT; docs/battery.md).
//
// Entering the dongle's bootloader interrupts audio and microphone streams.
// GET_BATTERY must follow the connection query; sending it first can leave the
// dongle unresponsive until it is replugged.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::transmute_copy;
use std::ptr;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{sleep_ms, tick_ms};

const VID: u16 = 0x046D;
const PID: u16 = 0x0ACB;
const REPORT_ID: u8 = 0x06;
const CAT_OTA: u8 = 0x06;
const CAT_WIRELESS: u8 = 0x0E;
const GET_CONNECT: u8 = 0xE3;
const SET_MODE: u8 = 0xE1;
const INTERVAL_MS: u64 = 15 * 60 * 1000;
const RETRY_MS: u64 = 5 * 60 * 1000;
const SETTLE_MS: u64 = 15 * 1000;
const BUSY_RECHECK_MS: u64 = 30 * 1000;
const WAITING_FOR_QUIET: &str = "Waiting for a pause in the audio to read the battery";

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct PropertyKey {
    fmtid: Guid,
    pid: u32,
}

// PROPVARIANT is 24 bytes on 64-bit Windows and 16 bytes on 32-bit Windows.
// The extra storage is harmless when passed by pointer. Its LPWSTR is at offset 8.
#[repr(C, align(8))]
struct PropVariant {
    bytes: [u8; 24],
}

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xBCDE0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_MM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xA95664D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_AUDIO_METER: Guid = Guid {
    data1: 0xC02216F6,
    data2: 0x8C67,
    data3: 0x4B5B,
    data4: [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64],
};
const FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: Guid {
        data1: 0xA45C254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut c_void,
        context: u32,
        iid: *const Guid,
        result: *mut *mut c_void,
    ) -> i32;
    fn PropVariantClear(value: *mut PropVariant) -> i32;
}

type ComObject = *mut c_void;

unsafe fn method<T: Copy>(object: ComObject, index: usize) -> T {
    let table = unsafe { *(object as *const *const *const c_void) };
    let address = unsafe { *table.add(index) };
    unsafe { transmute_copy(&address) }
}

unsafe fn release(object: ComObject) {
    if !object.is_null() {
        let call: unsafe extern "system" fn(ComObject) -> u32 =
            unsafe { method(object, 2) };
        unsafe { call(object) };
    }
}

fn is_g435_usb_endpoint(name: &str) -> bool {
    let lower = name.to_lowercase();
    if lower.contains("hands-free") || lower.contains("bluetooth") {
        return false;
    }
    for (pos, _) in lower.match_indices("g435") {
        let left = lower[..pos]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric());
        let right = lower[pos + 4..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_alphanumeric());
        if left && right {
            return true;
        }
    }
    false
}

unsafe fn friendly_name(device: ComObject) -> String {
    let open: unsafe extern "system" fn(ComObject, u32, *mut ComObject) -> i32 =
        unsafe { method(device, 4) };
    let mut store: ComObject = ptr::null_mut();
    if unsafe { open(device, 0, &mut store) } < 0 || store.is_null() {
        return String::new();
    }

    let mut value = PropVariant { bytes: [0; 24] };
    let get: unsafe extern "system" fn(
        ComObject,
        *const PropertyKey,
        *mut PropVariant,
    ) -> i32 = unsafe { method(store, 5) };
    let mut name = String::new();
    if unsafe { get(store, &FRIENDLY_NAME, &mut value) } >= 0 {
        let variant_type = u16::from_ne_bytes([value.bytes[0], value.bytes[1]]);
        if variant_type == 31 {
            let wide = unsafe {
                ptr::read_unaligned(value.bytes.as_ptr().add(8) as *const *const u16)
            };
            if !wide.is_null() {
                let mut len = 0usize;
                while len < 4096 && unsafe { *wide.add(len) } != 0 {
                    len += 1;
                }
                name = String::from_utf16_lossy(unsafe {
                    std::slice::from_raw_parts(wide, len)
                });
            }
        }
    }
    unsafe { PropVariantClear(&mut value) };
    unsafe { release(store) };
    name
}

// Sample active playback and recording endpoints five times over about 200 ms.
fn g435_audio_in_use() -> bool {
    let init = unsafe { CoInitializeEx(ptr::null_mut(), 0) };
    let mut enumerator: ComObject = ptr::null_mut();
    let mut meters: Vec<ComObject> = Vec::new();

    if unsafe {
        CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            ptr::null_mut(),
            1,
            &IID_MM_DEVICE_ENUMERATOR,
            &mut enumerator,
        )
    } >= 0
        && !enumerator.is_null()
    {
        let enumerate: unsafe extern "system" fn(
            ComObject,
            u32,
            u32,
            *mut ComObject,
        ) -> i32 = unsafe { method(enumerator, 3) };
        let mut list: ComObject = ptr::null_mut();
        if unsafe { enumerate(enumerator, 2, 1, &mut list) } >= 0 && !list.is_null() {
            let get_count: unsafe extern "system" fn(ComObject, *mut u32) -> i32 =
                unsafe { method(list, 3) };
            let get_item: unsafe extern "system" fn(
                ComObject,
                u32,
                *mut ComObject,
            ) -> i32 = unsafe { method(list, 4) };
            let mut count = 0u32;
            unsafe { get_count(list, &mut count) };
            for index in 0..count {
                let mut device: ComObject = ptr::null_mut();
                if unsafe { get_item(list, index, &mut device) } < 0 || device.is_null() {
                    continue;
                }
                let name = unsafe { friendly_name(device) };
                if is_g435_usb_endpoint(&name) {
                    let activate: unsafe extern "system" fn(
                        ComObject,
                        *const Guid,
                        u32,
                        *mut c_void,
                        *mut ComObject,
                    ) -> i32 = unsafe { method(device, 3) };
                    let mut meter: ComObject = ptr::null_mut();
                    if unsafe {
                        activate(
                            device,
                            &IID_AUDIO_METER,
                            1,
                            ptr::null_mut(),
                            &mut meter,
                        )
                    } >= 0
                        && !meter.is_null()
                    {
                        meters.push(meter);
                    }
                }
                unsafe { release(device) };
            }
            unsafe { release(list) };
        }
        unsafe { release(enumerator) };
    }

    let mut in_use = false;
    for sample in 0..5 {
        if in_use || meters.is_empty() {
            break;
        }
        if sample != 0 {
            sleep_ms(50);
        }
        for &meter in &meters {
            let get_peak: unsafe extern "system" fn(ComObject, *mut f32) -> i32 =
                unsafe { method(meter, 3) };
            let mut peak = 0.0f32;
            if unsafe { get_peak(meter, &mut peak) } >= 0 && peak > 0.001 {
                in_use = true;
            }
        }
    }
    for meter in meters {
        unsafe { release(meter) };
    }
    if init >= 0 {
        unsafe { CoUninitialize() };
    }
    in_use
}

fn enter() -> [u8; 3] {
    [REPORT_ID, 0x01, 0x03]
}

fn leave() -> [u8; 3] {
    [REPORT_ID, 0x08, 0x03]
}

fn pa(category: u8, seq: u8, len: u8, payload: &[u8]) -> Vec<u8> {
    let mut command = vec![0x50, 0x41, category, seq, len];
    command.extend_from_slice(payload);
    command
}

fn send(command: &[u8]) -> Vec<u8> {
    let length = command.len() as u16;
    let mut report = vec![
        REPORT_ID,
        0x04,
        0x03,
        (length & 0xff) as u8,
        (length >> 8) as u8,
    ];
    report.extend_from_slice(command);
    report
}

fn next_seq(seq: u8) -> u8 {
    seq % 127 + 1
}

fn parse_ack(data: &[u8]) -> Option<u8> {
    if data.first() == Some(&REPORT_ID) {
        data.get(1).copied()
    } else {
        None
    }
}

fn is_empty(data: &[u8]) -> bool {
    data.len() < 2 || data.get(1) == Some(&0xff)
}

fn parse_remote_value(data: &[u8], command: u8) -> Option<i32> {
    data.windows(4)
        .find(|part| part[0] == 0x02 && part[1] == 0x00 && part[2] == command)
        .map(|part| i32::from(part[3]))
}

fn parse_battery_raw(data: &[u8]) -> Option<i32> {
    data.windows(7)
        .find(|part| {
            part[0] == 0x07
                && part[1] == 0x00
                && part[2] == CAT_OTA
                && part[3] & 0x80 != 0
                && part[4] == 0x00
        })
        .map(|part| i32::from(part[5]) | (i32::from(part[6]) << 8))
}

fn is_battery_mv(mv: i32) -> bool {
    (2500..=4600).contains(&mv)
}

fn wait_ack(device: &HidDev) -> Option<u8> {
    let end = tick_ms().saturating_add(800);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        if let Some(report) = device.read(left.min(100) as u32) {
            if let Some(ack) = parse_ack(&report) {
                return Some(ack);
            }
        }
    }
}

fn bridge(device: &HidDev, message: &[u8]) -> bool {
    device.flush();
    device.write(message, 800) && wait_ack(device).is_some()
}

struct Session<'a> {
    device: &'a HidDev,
    seq: u8,
}

impl Session<'_> {
    fn query(
        &mut self,
        category: u8,
        len: u8,
        payload: &[u8],
        parse: impl Fn(&[u8]) -> Option<i32>,
    ) -> Option<i32> {
        let command = pa(category, self.seq, len, payload);
        self.seq = next_seq(self.seq);
        if !bridge(self.device, &send(&command)) {
            return None;
        }
        let end = tick_ms().saturating_add(1500);
        while tick_ms() < end {
            let report = self.device.get_feature(REPORT_ID)?;
            if is_empty(&report) {
                sleep_ms(30);
                continue;
            }
            if let Some(value) = parse(&report) {
                return Some(value);
            }
        }
        None
    }

    fn battery(&mut self) -> Option<i32> {
        self.query(CAT_OTA, 1, &[0x00, 0x31], parse_battery_raw)
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // Leaving restores audio even when a query fails.
        bridge(self.device, &leave());
    }
}

enum ResultReading {
    Ok(i32),
    Off,
    Failed,
}

fn read_millivolts(device: &HidDev) -> ResultReading {
    device.flush();
    if !device.write(&enter(), 800) {
        return ResultReading::Failed;
    }
    let mut session = Session { device, seq: 1 };
    if wait_ack(device).is_none() {
        return ResultReading::Failed;
    }

    for _ in 0..16 {
        match device.get_feature(REPORT_ID) {
            Some(report) if !is_empty(&report) => {}
            _ => break,
        }
    }

    let connected = session.query(CAT_WIRELESS, 1, &[GET_CONNECT], |report| {
        parse_remote_value(report, GET_CONNECT)
    });
    if connected == Some(0) {
        return ResultReading::Off;
    }

    if let Some(mv) = session.battery() {
        if is_battery_mv(mv) {
            return ResultReading::Ok(mv);
        }
    }

    // In remote mode 0 the dongle answers with a meaningless small value.
    // Route the command to the headset, then ask for the battery once more.
    session.query(CAT_WIRELESS, 2, &[SET_MODE, 0x01], |_| Some(0));
    match session.battery() {
        Some(mv) if is_battery_mv(mv) => ResultReading::Ok(mv),
        _ => ResultReading::Failed,
    }
}

#[derive(Default)]
struct Gate {
    seen: bool,
    next: u64,
    busy_until: u64,
}

impl Gate {
    fn seen(&mut self, now: u64, app_running: bool) {
        if self.seen {
            return;
        }
        self.seen = true;
        self.next = now.saturating_add(if app_running { SETTLE_MS } else { 0 });
    }

    fn waiting_for_audio(&self, now: u64) -> bool {
        now < self.busy_until
    }

    fn due(&self, now: u64, read_during_audio: bool) -> bool {
        self.seen
            && now >= self.next
            && (read_during_audio || !self.waiting_for_audio(now))
    }

    fn defer_for_audio(&mut self, now: u64, read_during_audio: bool) -> bool {
        if read_during_audio || !g435_audio_in_use() {
            return false;
        }
        self.busy_until = now.saturating_add(BUSY_RECHECK_MS);
        true
    }

    fn done(&mut self, now: u64, ok: bool) {
        self.next = now.saturating_add(if ok { INTERVAL_MS } else { RETRY_MS });
        self.busy_until = 0;
    }
}

struct ChargeInference {
    last_mv: i32,
    last_at: u64,
    charging: bool,
    peak_mv: i32,
}

impl Default for ChargeInference {
    fn default() -> Self {
        Self {
            last_mv: -1,
            last_at: 0,
            charging: false,
            peak_mv: 0,
        }
    }
}

impl ChargeInference {
    fn observe(&mut self, mv: i32, now: u64) -> bool {
        let neighbour =
            self.last_mv >= 0 && now.wrapping_sub(self.last_at) <= 2 * 60 * 60 * 1000;
        if !neighbour {
            self.charging = false;
        } else if self.charging {
            self.charging = mv >= self.peak_mv - 15;
        } else if mv - self.last_mv >= 30 {
            self.charging = true;
            self.peak_mv = mv;
        }
        if !self.charging {
            self.peak_mv = 0;
        } else if mv > self.peak_mv {
            self.peak_mv = mv;
        }
        self.last_mv = mv;
        self.last_at = now;
        self.charging
    }
}

#[derive(Default)]
struct Dongle {
    gate: Gate,
    charge: ChargeInference,
    last: Option<DeviceStatus>,
}

#[derive(Default)]
struct State {
    dongles: BTreeMap<Vec<u16>, Dongle>,
    polled: bool,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn report_last(
    ctx: &mut PollContext,
    dongle: &Dongle,
    mut pending: DeviceStatus,
    waiting_for_quiet: bool,
) {
    if let Some(last) = &dongle.last {
        ctx.add(last.clone(), VID, PID);
    } else {
        if waiting_for_quiet {
            pending.note = tr!("Waiting for a pause in the audio to read the battery").to_string();
        }
        ctx.add(pending, VID, PID);
    }
}

pub fn poll_logitech_g435_acb(ctx: &mut PollContext) {
    let state = STATE.get_or_init(|| Mutex::new(State::default()));
    let mut state = state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let app_running = state.polled;
    state.polled = true;

    if ctx.is_claimed(VID, PID) {
        return;
    }
    let present = ctx.colls.iter().any(|coll| coll.vid == VID && coll.pid == PID);
    let collections: Vec<HidColl> = ctx
        .find(VID, PID, |coll| {
            coll.page == 0xFFC0
                && coll.usage == 0x0001
                && coll.feat_len == 64
                && coll.out_len >= 64
        })
        .into_iter()
        .cloned()
        .collect();
    state.dongles.retain(|path, _| {
        collections
            .iter()
            .any(|coll| coll.path.as_slice() == path.as_slice())
    });

    if !present {
        return;
    }
    ctx.claim(VID, PID);
    let Some(collection) = collections.first() else {
        return;
    };

    let dongle = state.dongles.entry(collection.path.clone()).or_default();
    let now = tick_ms();
    dongle.gate.seen(now, app_running);

    let mut status = DeviceStatus::new(
        "g435:0ACB",
        "Logitech G435",
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );

    let read_during_audio = crate::prefs::g435_read_during_audio();
    if !dongle.gate.due(now, read_during_audio) {
        let waiting_for_quiet =
            dongle.gate.waiting_for_audio(now) && !WAITING_FOR_QUIET.is_empty();
        report_last(ctx, dongle, status, waiting_for_quiet);
        return;
    }
    if dongle.gate.defer_for_audio(now, read_during_audio) {
        report_last(ctx, dongle, status, true);
        return;
    }

    let result = match HidDev::open(collection) {
        Some(device) => read_millivolts(&device),
        None => ResultReading::Failed,
    };
    dongle
        .gate
        .done(tick_ms(), !matches!(result, ResultReading::Failed));

    match result {
        ResultReading::Failed => {
            report_last(ctx, dongle, status, false);
            return;
        }
        ResultReading::Off => {
            status.connected = false;
        }
        ResultReading::Ok(mv) => {
            status.millivolts = mv as u16;
            status.percent = Some(crate::drivers::logitech_g435_0adf::percent(mv));
            status.charging = dongle.charge.observe(mv, now);
            if status.charging {
                status.detail = tr!("Charging inferred from a rising battery voltage").to_string();
            }
        }
    }

    dongle.last = Some(status.clone());
    ctx.add(status, VID, PID);
}
