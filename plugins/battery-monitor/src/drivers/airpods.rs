// Apple AirPods / Beats over Bluetooth Classic AAP and BLE proximity advertisements.
// AAP supplies 1% levels; proximity advertisements supply 10% steps.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::devprops::{
    all_present_devices, DEVPKEY_DEVICE_FRIENDLY_NAME, DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::drivers::{airpods_aap, airpods_protocol};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

#[derive(Default)]
struct AppleDevice {
    name: String,
    pid: u16,
    addr: u64,
    connected: bool,
    apple: bool,
}

static ADVERTS: OnceLock<Mutex<BTreeMap<u64, airpods_protocol::Advert>>> = OnceLock::new();

fn adverts() -> &'static Mutex<BTreeMap<u64, airpods_protocol::Advert>> {
    ADVERTS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn parse_hex12(text: &str) -> u64 {
    let Some(digits) = text.get(..12) else {
        return 0;
    };
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return 0;
    }
    u64::from_str_radix(digits, 16).unwrap_or(0)
}

fn parse_pid(id: &str, start: usize) -> Option<u16> {
    let suffix = id.get(start..)?;
    let position = suffix.find("_PID&")?;
    let digits: String = suffix[position + 5..]
        .chars()
        .take_while(|ch| ch.is_ascii_hexdigit())
        .collect();
    if digits.is_empty() {
        return Some(0);
    }
    Some(digits.bytes().fold(0u16, |value, byte| {
        let digit = (byte as char).to_digit(16).unwrap_or(0) as u16;
        value.wrapping_mul(16).wrapping_add(digit)
    }))
}

fn paired_apple_audio() -> Vec<AppleDevice> {
    let mut by_container = BTreeMap::<String, AppleDevice>::new();

    for device in all_present_devices() {
        let id = device.instance_id.to_uppercase();
        if !id.starts_with("BTHENUM\\") {
            continue;
        }
        let Some(container) = device.container_id.as_ref() else {
            continue;
        };
        let entry = by_container.entry(container.clone()).or_default();

        if let Some(position) = id.find("_VID&0001004C") {
            entry.apple = true;
            if let Some(pid) = parse_pid(&id, position) {
                entry.pid = pid;
            }
        }

        if let Some(address_text) = id.strip_prefix("BTHENUM\\DEV_") {
            let address = parse_hex12(address_text);
            if address != 0 {
                entry.addr = address;
            }
            entry.name = device
                .string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME)
                .unwrap_or_default();
            if let Some((property_type, bytes)) =
                device.property(&DEVPKEY_DEVICE_IS_CONNECTED)
            {
                if property_type == 0x11 {
                    if let Some(value) = bytes.first() {
                        entry.connected = *value != 0;
                    }
                }
            }
        }
    }

    let mut result: Vec<_> = by_container
        .into_values()
        .filter(|device| {
            let name = device.name.to_uppercase();
            let looks_apple = name.contains("AIRPODS") || name.contains("BEATS");
            // Apple audio model IDs are 0x20xx. Keep paired models while disconnected
            // so headphones charging on a desk can still report through BLE.
            let apple_audio = device.apple && (device.pid & 0xFF00) == 0x2000;
            apple_audio || (device.connected && looks_apple && device.pid == 0)
        })
        .collect();
    result.sort_by(|a, b| b.connected.cmp(&a.connected));
    result
}

fn pick_ble(device: &AppleDevice) -> Option<airpods_protocol::Advert> {
    let snapshot: Vec<_> = adverts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values()
        .copied()
        .collect();
    airpods_protocol::pick_best_advert(&snapshot, device.pid, device.connected, tick_ms())
}

fn pct(value: Option<u8>) -> String {
    value.map_or_else(|| "?".to_string(), |percent| format!("{percent}%"))
}

fn fill_dual_bud_status(
    status: &mut DeviceStatus,
    left: Option<u8>,
    left_charging: bool,
    right: Option<u8>,
    right_charging: bool,
    case_level: Option<u8>,
    case_charging: bool,
    suffix: &str,
) -> bool {
    let mut discharging_low = None;
    let mut charging_low = None;
    for (level, charging) in [(left, left_charging), (right, right_charging)] {
        if let Some(level) = level {
            let target: &mut Option<u8> = if charging {
                &mut charging_low
            } else {
                &mut discharging_low
            };
            *target = Some((*target).map_or(level, |previous: u8| previous.min(level)));
        }
    }

    if let Some(level) = discharging_low {
        status.percent = Some(level);
        status.charging = false;
    } else if let Some(level) = charging_low {
        status.percent = Some(level);
        status.charging = true;
    } else {
        status.percent = case_level;
        status.charging = case_charging;
    }
    let Some(level) = status.percent else {
        return false;
    };
    status.full = status.charging && level >= 100;

    let left_text = format!(
        "{}{}",
        pct(left),
        if left_charging { " ⚡" } else { "" }
    );
    let right_text = format!(
        "{}{}",
        pct(right),
        if right_charging { " ⚡" } else { "" }
    );
    let case_text = format!(
        "{}{}",
        pct(case_level),
        if case_charging { " ⚡" } else { "" }
    );
    status.detail = tf!(
        "L {0}, R {1}, case {2}{3}",
        left_text,
        right_text,
        case_text,
        suffix
    )
    .into();

    // Each part appears separately on the dashboard (PR #3946).
    for (name, level, charging) in [
        (tr!("Left"), left, left_charging),
        (tr!("Right"), right, right_charging),
        (tr!("Case"), case_level, case_charging),
    ] {
        if let Some(level) = level {
            status.batteries.push(BatteryComponent {
                name: name.into(),
                percent: Some(level),
                charging,
                full: charging && level >= 100,
            });
        }
    }
    true
}

pub fn on_advert(addr: u64, rssi: i32, data: &[u8]) {
    let Some(mut advert) = airpods_protocol::parse(data) else {
        return;
    };
    advert.rssi = rssi;
    advert.tick = tick_ms();

    let mut cache = adverts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.insert(addr, advert);
    // BLE addresses rotate; discard entries older than ten minutes.
    cache.retain(|_, entry| advert.tick.wrapping_sub(entry.tick) <= 10 * 60 * 1000);
}

pub fn poll_airpods(ctx: &mut PollContext) {
    let devices = paired_apple_audio();
    if devices.is_empty() {
        return;
    }

    let mut any_new_aap = false;
    for device in &devices {
        if device.addr == 0 {
            continue;
        }
        if device.connected {
            if airpods_aap::ensure_session(device.addr) {
                any_new_aap = true;
            }
        } else {
            airpods_aap::release_session(device.addr);
        }
    }

    if any_new_aap {
        for _ in 0..25 {
            let all_settled = devices.iter().all(|device| {
                !device.connected
                    || device.addr == 0
                    || airpods_aap::get_reading(device.addr).is_some()
                    || !airpods_aap::is_starting(device.addr)
            });
            if all_settled {
                break;
            }
            sleep_ms(100);
        }
    }

    let need_ble = devices.iter().any(|device| {
        !device.connected
            || device.addr == 0
            || !airpods_aap::get_reading(device.addr)
                .is_some_and(|snapshot| snapshot.battery.has_any())
    });

    if need_ble && crate::drivers::ble_adverts::ensure_ble_watcher() {
        // A newly started watcher may need a moment for a broadcast.
        for _ in 0..15 {
            if devices.iter().any(|device| pick_ble(device).is_some()) {
                break;
            }
            sleep_ms(200);
        }
    }

    let mut used_pid = HashSet::<u16>::new();
    for device in &devices {
        if device.pid != 0 && !device.connected && used_pid.contains(&device.pid) {
            continue;
        }

        let name = if device.name.is_empty() {
            "AirPods"
        } else {
            &device.name
        };
        let key = format!("airpods:{}:{}", hex4(device.pid), name);
        let kind = if airpods_protocol::is_speaker_model(device.pid) {
            DeviceKind::Speaker
        } else {
            DeviceKind::Headset
        };
        let mut status = DeviceStatus::new(&key, name, "Bluetooth", kind);
        status.vid = 0x004C;
        status.grace_sec = if device.connected { 300 } else { 0 };

        if device.connected && device.addr != 0 {
            if let Some(snapshot) = airpods_aap::get_reading(device.addr) {
                let battery = snapshot.battery;
                if battery.has_any() {
                    let single =
                        battery.single_model || airpods_protocol::is_single_battery_model(device.pid);
                    if single {
                        let (level, charging) = if let Some(level) = battery.single {
                            (Some(level), battery.single_charging)
                        } else if let Some(level) = battery.left {
                            (Some(level), battery.left_charging)
                        } else {
                            (battery.right, battery.right_charging)
                        };
                        if let Some(level) = level {
                            status.percent = Some(level);
                            status.charging = charging;
                            status.full = charging && level >= 100;
                            status.detail = tr!("AAP").into();
                            if device.pid != 0 {
                                used_pid.insert(device.pid);
                            }
                            ctx.out.push(status);
                            continue;
                        }
                    } else if fill_dual_bud_status(
                        &mut status,
                        battery.left,
                        battery.left_charging,
                        battery.right,
                        battery.right_charging,
                        battery.box_level,
                        battery.box_charging,
                        &tr!(" · AAP"),
                    ) {
                        if device.pid != 0 {
                            used_pid.insert(device.pid);
                        }
                        ctx.out.push(status);
                        continue;
                    }
                }
            }
        }

        let Some(advert) = pick_ble(device) else {
            continue;
        };
        if device.pid != 0 {
            used_pid.insert(device.pid);
        }
        if advert.single {
            status.percent = advert.left;
            status.charging = advert.left_chg;
            status.full = status.charging && status.percent.is_some_and(|level| level >= 100);
        } else if !fill_dual_bud_status(
            &mut status,
            advert.left,
            advert.left_chg,
            advert.right,
            advert.right_chg,
            advert.box_level,
            advert.box_chg,
            "",
        ) {
            continue;
        }
        ctx.out.push(status);
    }
}

pub fn shutdown() {
    airpods_aap::shutdown();
}
