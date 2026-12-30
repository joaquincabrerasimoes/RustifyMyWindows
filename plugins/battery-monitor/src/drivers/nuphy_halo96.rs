// NuPhy Halo96 V2 with custom battery firmware. Protocol and hardware evidence
// are in docs/nuphy-halo96-v2.md. The stock receiver forwards the reports.

use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VENDOR: u16 = 0x19F5;
const PRODUCT: u16 = 0x3247;
const READ_TIMEOUT_MS: u32 = 250;
const SAMPLE_LIFETIME_MS: u64 = 35_000;

#[derive(Clone, Copy, Default)]
struct BatterySample {
    percent: Option<u8>,
    charging: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Next {
    #[default]
    Start,
    ChargingStart,
    High,
    Low,
    Release,
}

#[derive(Default)]
struct BatteryFrame {
    next: Next,
    started_ms: u64,
    percent: i32,
    charging: bool,
}

impl BatteryFrame {
    fn consume(&mut self, report: &[u8], now_ms: u64) -> BatterySample {
        if report.len() < 3 || report.get(0) != Some(&0x03) {
            return BatterySample::default();
        }
        let usage = i32::from(report[1]) | (i32::from(report[2]) << 8);
        if usage == 0x0F {
            self.next = Next::ChargingStart;
            self.started_ms = now_ms;
        } else if usage == 0x07 {
            self.charging = self.next == Next::ChargingStart
                && now_ms.wrapping_sub(self.started_ms) <= 500;
            self.next = Next::High;
            self.started_ms = now_ms;
        } else if now_ms.wrapping_sub(self.started_ms) > 500 {
            self.next = Next::Start;
        } else if self.next == Next::High && (0x08..=0x0E).contains(&usage) {
            self.percent = (usage - 0x08) << 4;
            self.next = Next::Low;
        } else if self.next == Next::Low && (0x10..=0x1F).contains(&usage) {
            self.percent |= usage - 0x10;
            self.next = Next::Release;
        } else {
            let valid = self.next == Next::Release && usage == 0 && self.percent <= 100;
            self.next = Next::Start;
            if valid {
                return BatterySample {
                    percent: Some(self.percent as u8),
                    charging: self.charging,
                };
            }
        }
        BatterySample::default()
    }
}

#[derive(Default)]
struct Reading {
    sample: BatterySample,
    received_ms: u64,
}

type StopSignal = (Mutex<bool>, Condvar);

struct Receiver {
    stop: Arc<StopSignal>,
    reading: Arc<Mutex<Reading>>,
    thread: Option<JoinHandle<()>>,
}

impl Receiver {
    fn new(collection: HidColl) -> Option<Self> {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let reading = Arc::new(Mutex::new(Reading::default()));
        let thread_stop = Arc::clone(&stop);
        let thread_reading = Arc::clone(&reading);
        let thread = thread::Builder::new()
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    read_reports(collection, &thread_stop, &thread_reading);
                }));
            })
            .ok()?;
        Some(Self {
            stop,
            reading,
            thread: Some(thread),
        })
    }

    fn sample(&self) -> BatterySample {
        let reading = self.reading.lock().unwrap_or_else(|p| p.into_inner());
        if tick_ms().wrapping_sub(reading.received_ms) <= SAMPLE_LIFETIME_MS {
            reading.sample
        } else {
            BatterySample::default()
        }
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let (stopped, wake) = &*self.stop;
        *stopped.lock().unwrap_or_else(|p| p.into_inner()) = true;
        wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn is_stopped(stop: &StopSignal) -> bool {
    *stop.0.lock().unwrap_or_else(|p| p.into_inner())
}

fn wait_or_stop(stop: &StopSignal) -> bool {
    let (stopped, wake) = stop;
    let guard = stopped.lock().unwrap_or_else(|p| p.into_inner());
    if *guard {
        return false;
    }
    let (guard, _) = wake
        .wait_timeout(guard, Duration::from_millis(u64::from(READ_TIMEOUT_MS)))
        .unwrap_or_else(|p| p.into_inner());
    !*guard
}

fn update_sample(reading: &Mutex<Reading>, sample: BatterySample, now: u64) {
    let mut reading = reading.lock().unwrap_or_else(|p| p.into_inner());
    reading.sample = sample;
    reading.received_ms = now;
}

fn read_reports(collection: HidColl, stop: &StopSignal, reading: &Mutex<Reading>) {
    let mut device: Option<HidDev> = None;
    let mut frame = BatteryFrame::default();
    while !is_stopped(stop) {
        if device.is_none() {
            device = HidDev::open_read_only(&collection);
            if device.is_none() {
                if !wait_or_stop(stop) {
                    break;
                }
                continue;
            }
        }

        let started = tick_ms();
        let report = device.as_ref().and_then(|dev| dev.read(READ_TIMEOUT_MS));
        let now = tick_ms();
        match report {
            Some(report) => {
                let sample = frame.consume(&report, now);
                if sample.percent.is_some() {
                    update_sample(reading, sample, now);
                }
            }
            None if now.wrapping_sub(started) < u64::from(READ_TIMEOUT_MS / 2) => {
                // A rapid failure may mean a USB reconnect invalidated the handle.
                device = None;
                frame = BatteryFrame::default();
                update_sample(reading, BatterySample::default(), now);
                if !wait_or_stop(stop) {
                    break;
                }
            }
            None => {}
        }
    }
}

fn receivers() -> &'static Mutex<HashMap<String, Receiver>> {
    static RECEIVERS: OnceLock<Mutex<HashMap<String, Receiver>>> = OnceLock::new();
    RECEIVERS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn poll_nuphy_halo96(ctx: &mut PollContext) {
    // Listening preserves burst timing without delaying the normal poll for
    // the next broadcast, including when stock firmware sends no battery frame.
    let colls = ctx
        .find(VENDOR, PRODUCT, |c| {
            c.iface == 1 && c.page == 0x000C && c.usage == 0x0001 && c.in_len == 3
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let mut receivers = receivers().lock().unwrap_or_else(|p| p.into_inner());
    let mut present = HashSet::new();

    for coll in colls {
        let path = coll.path_string();
        if !receivers.contains_key(&path) {
            // Other NuPhy models share this receiver VID/PID.
            if hid::hid_product(&coll) != "NuPhy Halo96 V2 Dongle" {
                continue;
            }
            let Some(receiver) = Receiver::new(coll) else {
                continue;
            };
            receivers.insert(path.clone(), receiver);
        }
        present.insert(path.clone());

        let Some(sample) = receivers.get(&path).map(Receiver::sample) else {
            continue;
        };
        let Some(percent) = sample.percent else {
            continue;
        };
        let mut status = DeviceStatus::new(
            &format!("nuphy:{path}"),
            "NuPhy Halo96 V2",
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        status.percent = Some(percent);
        status.charging = sample.charging;
        ctx.add(status, VENDOR, PRODUCT);
    }

    receivers.retain(|path, _| present.contains(path));
}
