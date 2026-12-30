// Shared BLE advertisement watcher: AirPods proximity messages and Fast Pair battery broadcasts.
// See ble_adverts.h. The watcher only listens; it never sends data.

use std::ffi::c_void;
use std::ptr;
use std::sync::{Mutex, OnceLock};

use crate::reader;
use crate::winrt::{self, Com, Guid, HString};

const IID_WATCHER: Guid =
    Guid::new(0xa6ac336f, 0xf3d3, 0x4297, [0x8d, 0x6c, 0xc8, 0x1e, 0xa6, 0x62, 0x3f, 0x40]);
const IID_RECEIVED_ARGS: Guid =
    Guid::new(0x27987ddf, 0xe596, 0x41be, [0x8d, 0x43, 0x9e, 0x67, 0x31, 0xd4, 0xa9, 0x13]);
const IID_RECEIVED_HANDLER: Guid =
    Guid::new(0x90eb4eca, 0xd465, 0x5ea0, [0xa6, 0x1c, 0x03, 0x3c, 0x8c, 0x5e, 0xce, 0xf2]);

const WATCHER_STOPPED: i32 = 3;
const WATCHER_ABORTED: i32 = 4;
const SERVICE_DATA_16: u8 = 0x16;

struct WatcherState {
    watcher: Option<Com>,
    handler: Option<Com>,
    active_wanted: bool,
    active_set: bool,
}

static WATCHER: OnceLock<Mutex<WatcherState>> = OnceLock::new();

fn state() -> &'static Mutex<WatcherState> {
    WATCHER.get_or_init(|| {
        Mutex::new(WatcherState {
            watcher: None,
            handler: None,
            active_wanted: false,
            active_set: false,
        })
    })
}

fn object_at(owner: &Com, index: usize) -> Option<Com> {
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        unsafe { owner.slot(index) };
    if (unsafe { f(owner.raw(), &mut raw) }) < 0 {
        None
    } else {
        unsafe { Com::from_raw(raw) }
    }
}

fn integer_at(owner: &Com, index: usize) -> Option<i32> {
    let mut value = 0i32;
    let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
        unsafe { owner.slot(index) };
    ((unsafe { f(owner.raw(), &mut value) }) >= 0).then_some(value)
}

fn size_at(owner: &Com) -> Option<u32> {
    let mut value = 0u32;
    let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        unsafe { owner.slot(7) };
    ((unsafe { f(owner.raw(), &mut value) }) >= 0).then_some(value)
}

fn item_at(view: &Com, index: u32) -> Option<Com> {
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
        unsafe { view.slot(6) };
    if (unsafe { f(view.raw(), index, &mut raw) }) < 0 {
        None
    } else {
        unsafe { Com::from_raw(raw) }
    }
}

fn filtered_view(advertisement: &Com, index: usize, filter: u16) -> Option<Com> {
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, u16, *mut *mut c_void) -> i32 =
        unsafe { advertisement.slot(index) };
    if (unsafe { f(advertisement.raw(), filter, &mut raw) }) < 0 {
        None
    } else {
        unsafe { Com::from_raw(raw) }
    }
}

fn local_name(advertisement: &Com) -> Option<String> {
    let mut raw = ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        unsafe { advertisement.slot(8) };
    if (unsafe { f(advertisement.raw(), &mut raw) }) < 0 {
        return None;
    }
    Some(unsafe { HString::from_raw(raw) }?.to_string_lossy())
}

fn address(args: &Com) -> u64 {
    let mut address = 0u64;
    let f: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32 =
        unsafe { args.slot(7) };
    unsafe { f(args.raw(), &mut address) };
    address
}

fn rssi(args: &Com) -> i32 {
    let mut signal = -127i16;
    let f: unsafe extern "system" fn(*mut c_void, *mut i16) -> i32 =
        unsafe { args.slot(6) };
    unsafe { f(args.raw(), &mut signal) };
    i32::from(signal)
}

fn on_received(raw_args: *mut c_void) {
    if raw_args.is_null() {
        return;
    }
    // The event owns raw_args. QueryInterface supplies the reference owned by Com.
    let borrowed = unsafe { Com::from_raw(raw_args) };
    let Some(borrowed) = borrowed else { return };
    let args = borrowed.query(IID_RECEIVED_ARGS);
    std::mem::forget(borrowed);
    let Some(args) = args else { return };
    let Some(advertisement) = object_at(&args, 10) else { return };
    let addr = address(&args);
    let signal = rssi(&args);

    // These names are in scan responses when active scanning is requested.
    if let Some(name) = local_name(&advertisement) {
        if name.contains("ARMOR-X") {
            crate::drivers::armorx::on_advert(addr);
        }
        if name.to_lowercase().starts_with("gamesir-g8+") {
            crate::drivers::gamesir_ble::on_g8_advert(addr);
        }
    }

    if let Some(view) = filtered_view(&advertisement, 13, 0x004c) {
        if let Some(count) = size_at(&view) {
            for index in 0..count {
                let Some(manufacturer) = item_at(&view, index) else { continue };
                let Some(buffer) = object_at(&manufacturer, 8) else { continue };
                if let Some(bytes) = winrt::read_buffer(&buffer) {
                    crate::drivers::airpods::on_advert(addr, signal, &bytes);
                }
            }
        }
    }

    if let Some(view) = filtered_view(&advertisement, 14, u16::from(SERVICE_DATA_16)) {
        if let Some(count) = size_at(&view) {
            for index in 0..count {
                let Some(section) = item_at(&view, index) else { continue };
                let Some(buffer) = object_at(&section, 8) else { continue };
                let Some(bytes) = winrt::read_buffer(&buffer) else { continue };
                // AD service data begins with its little-endian 16-bit UUID.
                if bytes.get(0..2) == Some(&[0x2c, 0xfe][..]) && bytes.len() > 2 {
                    crate::drivers::fastpair::on_advert(addr, &bytes[2..]);
                }
            }
        }
    }
}

fn start(watcher: &Com) -> bool {
    let f: unsafe extern "system" fn(*mut c_void) -> i32 = unsafe { watcher.slot(17) };
    (unsafe { f(watcher.raw()) }) >= 0
}

fn stop(watcher: &Com) {
    let f: unsafe extern "system" fn(*mut c_void) -> i32 = unsafe { watcher.slot(18) };
    unsafe { f(watcher.raw()) };
}

fn set_active(watcher: &Com) -> bool {
    let f: unsafe extern "system" fn(*mut c_void, i32) -> i32 =
        unsafe { watcher.slot(12) };
    (unsafe { f(watcher.raw(), 1) }) >= 0
}

/// Starts the shared advertisement watcher or restarts it after the radio was switched off.
pub fn ensure_ble_watcher() -> bool {
    if reader::skipped(reader::BLE) {
        return false;
    }
    // Keep WinRT initialized for the poll thread, as the original watcher does.
    thread_local! {
        static RADIO: Option<winrt::RoThread> = winrt::RoThread::new();
    }
    let initialized = RADIO.with(|radio| radio.is_some());
    if !initialized {
        return false;
    }

    let mut state = state().lock().unwrap_or_else(|p| p.into_inner());
    if state.watcher.is_none() {
        let Some(instance) = winrt::activate_instance(
            "Windows.Devices.Bluetooth.Advertisement.BluetoothLEAdvertisementWatcher",
        ) else {
            return false;
        };
        let Some(watcher) = instance.query(IID_WATCHER) else { return false };
        let handler = winrt::typed_event_handler(IID_RECEIVED_HANDLER, |_, args| {
            let _ = std::panic::catch_unwind(|| on_received(args));
        });
        let mut token = 0i64;
        let add: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32 =
            unsafe { watcher.slot(19) };
        if (unsafe { add(watcher.raw(), handler.raw(), &mut token) }) < 0 {
            return false;
        }
        if state.active_wanted && set_active(&watcher) {
            state.active_set = true;
        }
        reader::listening();
        let started = start(&watcher);
        state.handler = Some(handler);
        state.watcher = Some(watcher);
        return started;
    }

    let WatcherState { watcher, active_wanted, active_set, .. } = &mut *state;
    let Some(watcher) = watcher.as_ref() else { return false };
    let Some(status) = integer_at(watcher, 10) else { return false };
    if *active_wanted && !*active_set {
        // Windows permits the scan mode to change only while the watcher is stopped.
        if status != WATCHER_STOPPED && status != WATCHER_ABORTED {
            stop(watcher);
            return false;
        }
        *active_set = set_active(watcher);
    }
    if status == WATCHER_STOPPED || status == WATCHER_ABORTED {
        start(watcher)
    } else {
        false
    }
}

/// Requests active scanning on a subsequent watcher start so scan-response names are received.
pub fn ble_want_active_scan() {
    state().lock().unwrap_or_else(|p| p.into_inner()).active_wanted = true;
}
