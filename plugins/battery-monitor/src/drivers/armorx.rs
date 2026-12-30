// BigBigWon Armor X Pro (PR #145).
// The 2.4 GHz dongle poses as a wired Xbox pad. The unpaired Bluetooth LE
// connection carries the real level in Battery Level characteristic 0x2A19.
// Charging is inferred from a sustained, median-smoothed rise; the controller
// LED remains the ground truth.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;

use crate::devices::PollContext;
use crate::drivers::ble_adverts::{
    ble_want_active_scan, ensure_ble_watcher, 
};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;
use crate::winrt::RoThread;

#[link(name = "cfgmgr32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CM_Get_Device_ID_List_SizeW(length: *mut u32, filter: *const u16, flags: u32) -> u32;
    fn CM_Get_Device_ID_ListW(filter: *const u16, buffer: *mut u16, length: u32, flags: u32) -> u32;
}

const CM_GETIDLIST_FILTER_ENUMERATOR: u32 = 0x0000_0001;
const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
const EVERY_MS: u64 = 60_000;
const STALE_MS: u64 = 600_000;
static ADDRESS: AtomicU64 = AtomicU64::new(0);
static STATE: OnceLock<Mutex<State>> = OnceLock::new();

#[derive(Default)]
struct Trend {
    raw: VecDeque<i32>,
    smooth: VecDeque<i32>,
}

impl Trend {
    fn add(&mut self, percent: i32) -> (u8, bool) {
        self.raw.push_back(percent);
        if self.raw.len() > 5 {
            self.raw.pop_front();
        }

        let mut values = self.raw.iter().copied().collect::<Vec<_>>();
        values.sort_unstable();
        let count = values.len();
        let level = if count % 2 == 1 {
            values[count / 2]
        } else {
            (values[count / 2 - 1] + values[count / 2] + 1) / 2
        };

        self.smooth.push_back(level);
        if self.smooth.len() > 4 {
            self.smooth.pop_front();
        }
        let charging = level < 99
            && self.smooth.len() == 4
            && self
                .smooth
                .back()
                .zip(self.smooth.front())
                .is_some_and(|(last, first)| last - first >= 2);
        (level.clamp(0, 100) as u8, charging)
    }
}

#[derive(Default)]
struct State {
    running: bool,
    percent: Option<u8>,
    charging: bool,
    last_ok: u64,
    last_attempt: u64,
    trend: Trend,
}

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

fn dongle_present() -> bool {
    let filter = [b'U' as u16, b'S' as u16, b'B' as u16, 0];
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut length = 0u32;
    // SAFETY: Both calls receive valid writable buffers of the stated length.
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut length, filter.as_ptr(), flags) != 0 || length == 0 {
            return false;
        }
        let Ok(capacity) = usize::try_from(length) else {
            return false;
        };
        let mut ids = vec![0u16; capacity];
        if CM_Get_Device_ID_ListW(filter.as_ptr(), ids.as_mut_ptr(), length, flags) != 0 {
            return false;
        }
        String::from_utf16_lossy(&ids)
            .to_uppercase()
            .contains("VID_045E&PID_0B12")
    }
}

fn read_thread(address: u64) {
    let result = std::panic::catch_unwind(|| {
        let _ro = RoThread::new();
        // Advertisement address type is unknown: try random, then public.
        crate::drivers::marshall::read_le_battery_level(address, true, false)
            .or_else(|| crate::drivers::marshall::read_le_battery_level(address, false, false))
    });

    let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Ok(Some(raw)) = result {
        let (percent, charging) = guard.trend.add(i32::from(raw));
        guard.percent = Some(percent);
        guard.charging = charging;
        guard.last_ok = tick_ms();
    }
    guard.running = false;
}

pub fn on_advert(addr: u64) {
    if addr != 0 {
        ADDRESS.store(addr, Ordering::Relaxed);
    }
}

pub fn poll_armorx(ctx: &mut PollContext) {
    if !dongle_present() {
        return;
    }
    ble_want_active_scan();
    ensure_ble_watcher();

    let address = ADDRESS.load(Ordering::Relaxed);
    if address == 0 {
        return;
    }

    // The dongle's "Full" is never real. Claim it only after hearing Armor X.
    ctx.claim(0x045E, 0x0B12);

    let mut guard = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = tick_ms();
    if !guard.running
        && (guard.last_attempt == 0 || now.wrapping_sub(guard.last_attempt) >= EVERY_MS)
    {
        guard.last_attempt = now;
        guard.running = true;
        if thread::Builder::new()
            .spawn(move || read_thread(address))
            .is_err()
        {
            guard.running = false;
        }
    }

    if guard.last_ok == 0 || now.wrapping_sub(guard.last_ok) >= STALE_MS {
        return;
    }

    let mut status = DeviceStatus::new(
        "armorx",
        "Armor X Pro",
        "Bluetooth",
        DeviceKind::Gamepad,
    );
    status.grace_sec = 1800;
    status.percent = guard.percent;
    status.charging = guard.charging;
    ctx.out.push(status);
}
