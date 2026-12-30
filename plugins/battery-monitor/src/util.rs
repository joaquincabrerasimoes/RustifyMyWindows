//! Shared battery driver helpers.

use crate::hid::HidDev;
use crate::model::{BatteryOutcome, DeviceKind, DeviceStatus};
use std::time::{SystemTime, UNIX_EPOCH};

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetTickCount64() -> u64;
    fn Sleep(milliseconds: u32);
}

/// Formats a 16-bit value as four uppercase hexadecimal digits.
pub fn hex4(value: u16) -> String {
    format!("{value:04X}")
}

/// Clamps an integer percentage to 0 through 100.
pub fn clamp100(value: i32) -> u8 {
    value.clamp(0, 100) as u8
}

/// Maps a value linearly from lo..hi to 0..100, clamping the result.
pub fn map_to_100(value: i32, lo: i32, hi: i32) -> u8 {
    if hi <= lo {
        return clamp100(value);
    }
    let scaled = (i64::from(value) - i64::from(lo)) * 100 / (i64::from(hi) - i64::from(lo));
    scaled.clamp(0, 100) as u8
}

/// Interpolates between descending voltage points and their percentages.
pub fn interpolate(mv: i32, mv_table: &[i32], pct_table: &[i32]) -> u8 {
    let count = mv_table.len().min(pct_table.len());
    if count == 0 {
        return 0;
    }
    if mv >= mv_table[0] {
        return clamp100(pct_table[0]);
    }
    for index in 1..count {
        if mv >= mv_table[index] {
            let span = i64::from(mv_table[index - 1]) - i64::from(mv_table[index]);
            let span = if span == 0 { 1 } else { span };
            let pct = i64::from(pct_table[index])
                + (i64::from(pct_table[index - 1]) - i64::from(pct_table[index]))
                    * (i64::from(mv) - i64::from(mv_table[index]))
                    / span;
            return pct.clamp(0, 100) as u8;
        }
    }
    clamp100(pct_table[count - 1])
}

/// Guesses a device kind from its displayed name.
pub fn guess_kind(name: &str) -> DeviceKind {
    let name = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["trackpad", "touchpad"]) {
        DeviceKind::Touchpad
    } else if has(&["mouse", "mice", "trackball"]) {
        DeviceKind::Mouse
    } else if has(&["keyboard", "keys"]) {
        DeviceKind::Keyboard
    } else if has(&[
        "controller", "gamepad", "xbox", "dualsense", "dualshock", "joy-con",
    ]) {
        DeviceKind::Gamepad
    } else if has(&[
        "head", "buds", "pods", "ear", "wh-", "wf-", "audio", "speaker",
        "arctis", "cloud", "void", "virtuoso",
    ]) {
        DeviceKind::Headset
    } else {
        DeviceKind::Other
    }
}

/// Returns the Windows monotonic millisecond tick count.
pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// Sleeps for the requested number of milliseconds.
pub fn sleep_ms(milliseconds: u64) {
    let mut remaining = milliseconds;
    while remaining > 0 {
        let part = remaining.min(u64::from(u32::MAX));
        unsafe {
            Sleep(part as u32);
        }
        remaining -= part;
    }
}

/// Writes one HID request and accepts input reports until the deadline.
pub fn ask_hid(
    dev: &HidDev,
    req: &[u8],
    timeout_ms: u32,
    flush: bool,
    mut accept: impl FnMut(&[u8]) -> bool,
) -> bool {
    if flush {
        dev.flush();
    }
    if !dev.write(req, 500) {
        return false;
    }
    let deadline = tick_ms().saturating_add(u64::from(timeout_ms));
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return false;
        }
        let Some(report) = dev.read(remaining.min(u64::from(u32::MAX)) as u32) else {
            return false;
        };
        if accept(&report) {
            return true;
        }
    }
}

/// Extends a report ID and header with zeros up to the requested frame length.
pub fn hid_frame(head: &[u8], len: usize) -> Vec<u8> {
    let mut frame = head.to_vec();
    frame.resize(frame.len().max(len), 0);
    frame
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_piece = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_piece + 2) / 5 + 1;
    let month = month_piece + if month_piece < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year as i32, month as u32, day as u32)
}

/// Stamps a validated battery reading with monotonic and UTC times.
pub fn stamp_battery_report(status: &mut DeviceStatus) {
    status.report_tick = tick_ms().max(1);
    let seconds = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_secs().min(i64::MAX as u64) as i64,
        Err(error) => -(error.duration().as_secs().min(i64::MAX as u64) as i64),
    };
    status.report_seconds = seconds;
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    status.report_utc = format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3_600,
        time % 3_600 / 60,
        time % 60,
    );
}

/// Recognizes either canonical HID++ name for the MX Master 4.
pub fn is_mx_master4_name(name: &str) -> bool {
    let canonical = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    canonical == "mx master 4" || canonical == "logitech mx master 4"
}

/// Applies the MX Master 4 report and cache identity policy.
pub fn apply_mx_master4_policy(
    status: &mut DeviceStatus,
    transport: &str,
    slot: u32,
    unit: &str,
) {
    status.transport_id = transport.to_string();
    status.transport_slot = slot as i32;
    status.logical_identity = unit.to_string();
    if !is_mx_master4_name(&status.name) {
        return;
    }
    status.raw_report_policy = true;
    if !transport.is_empty() {
        let identity = if unit.is_empty() {
            "link".to_string()
        } else {
            format!("unit:{unit}")
        };
        status.cache_identity = format!("logi:{identity}|{transport}|slot:{slot}");
    }
    if matches!(
        status.outcome,
        BatteryOutcome::Unspecified | BatteryOutcome::Reported
    ) {
        status.outcome = if status.percent.is_some() {
            BatteryOutcome::Reported
        } else {
            BatteryOutcome::Unavailable
        };
    }
}

/// Rejects implausible generic percentages, including unplugged zero.
pub fn generic_level(percent: i32, charging: bool) -> Option<u8> {
    if !(0..=100).contains(&percent) || (percent == 0 && !charging) {
        None
    } else {
        Some(percent as u8)
    }
}

/// Scales a generic HID battery value, preserving Apple's percentage quirk.
pub fn scale_hid_battery(vid: u16, val: u32, min: i32, max: i32) -> Option<u8> {
    if (vid == 0x05ac || vid == 0x004c) && val <= 100 {
        return Some(val as u8);
    }
    if max > min {
        let scaled = (i64::from(val) - i64::from(min)) * 100
            / (i64::from(max) - i64::from(min));
        return Some(scaled.clamp(0, 100) as u8);
    }
    (val <= 100).then_some(val as u8)
}
