//! The additional clocks of the Date & time page: up to two other time zones, shown in
//! the taskbar clock's tip and above the calendar.
use crate::sys::*;
use crate::util::*;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn SystemTimeToTzSpecificLocalTimeEx(zone: *const DynZone, utc: *const SYSTEMTIME, local: *mut SYSTEMTIME) -> BOOL;
}
/// DYNAMIC_TIME_ZONE_INFORMATION
#[repr(C)]
struct DynZone {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: SYSTEMTIME,
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: SYSTEMTIME,
    daylight_bias: i32,
    key: [u16; 128],
    no_dynamic: u8,
}

/// The time `utc` in a zone (its key in the registry), with the daylight saving rules of that year.
fn in_zone(zone: &str, utc: &SYSTEMTIME) -> Option<SYSTEMTIME> {
    if zone.is_empty() || zone.contains('\\') {
        return None;
    }
    // REG_TZI_FORMAT: three biases, then the standard and daylight dates
    let b = reg_get_binary(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones\{zone}"), "TZI").filter(|b| b.len() >= 44)?;
    let int = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let date = |i: usize| {
        let w = |n: usize| u16::from_le_bytes([b[i + 2 * n], b[i + 2 * n + 1]]);
        SYSTEMTIME { wYear: w(0), wMonth: w(1), wDayOfWeek: w(2), wDay: w(3), wHour: w(4), wMinute: w(5), wSecond: w(6), wMilliseconds: w(7) }
    };
    let mut key = [0u16; 128];
    for (k, c) in key.iter_mut().take(127).zip(zone.encode_utf16()) {
        *k = c;
    }
    let z = DynZone { bias: int(0), standard_name: [0; 32], standard_date: date(12), standard_bias: int(4), daylight_name: [0; 32], daylight_date: date(28), daylight_bias: int(8), key, no_dynamic: 0 };
    let mut local = SYSTEMTIME::default();
    (unsafe { SystemTimeToTzSpecificLocalTimeEx(&z, utc, &mut local) } != 0).then_some(local)
}

/// "" today, else the name of the day there.
fn day_word(here: &SYSTEMTIME, there: &SYSTEMTIME) -> &'static str {
    let d = |t: &SYSTEMTIME| (t.wYear, t.wMonth, t.wDay);
    match d(there).cmp(&d(here)) {
        std::cmp::Ordering::Less => "yesterday",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "tomorrow",
    }
}

/// The clocks turned on: name, and time ("15:04, tomorrow").
pub fn extra() -> Vec<(String, String)> {
    let mut utc = SYSTEMTIME::default();
    let ft = FILETIME::from_u64(now_filetime());
    unsafe { FileTimeToSystemTime(&ft, &mut utc) };
    let here = crate::taskbar::local_time();
    (1..=2)
        .filter_map(|i| {
            let k = format!("Control Panel\\TimeDate\\AdditionalClocks\\{i}");
            if reg_get_dword(HKEY_CURRENT_USER, &k, "Enable") != Some(1) {
                return None;
            }
            let t = in_zone(&reg_get_string(HKEY_CURRENT_USER, &k, "TzRegKeyName")?, &utc)?;
            let name = reg_get_string(HKEY_CURRENT_USER, &k, "DisplayName").filter(|s| !s.trim().is_empty()).unwrap_or_else(|| format!("Clock {i}"));
            let (time, day) = (fmt_clock_st(&t, false), day_word(&here, &t));
            Some((name, if day.is_empty() { time } else { format!("{time}, {day}") }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_clocks_follow_daylight_saving() {
        assert_eq!(std::mem::size_of::<DynZone>(), 432);
        let at = |m, d| SYSTEMTIME { wYear: 2026, wMonth: m, wDay: d, wHour: 12, ..Default::default() };
        let hour = |z, t| in_zone(z, &t).map(|t| t.wHour);
        assert_eq!(hour("Eastern Standard Time", at(7, 1)), Some(8));
        assert_eq!(hour("Eastern Standard Time", at(12, 25)), Some(7));
        assert_eq!(hour("Tokyo Standard Time", at(7, 1)), Some(21));
        assert_eq!(in_zone("No such zone", &at(7, 1)).map(|t| t.wHour), None);
        assert_eq!(day_word(&at(12, 31), &SYSTEMTIME { wYear: 2027, wMonth: 1, wDay: 1, ..Default::default() }), "tomorrow");
        assert_eq!(day_word(&at(7, 1), &at(6, 30)), "yesterday");
    }
}
