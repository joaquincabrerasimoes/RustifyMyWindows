//! The data limit of a network, kept by Windows' data usage service, which counts the
//! data of each period and warns by itself. dusmapi.dll isn't documented: the layout was
//! read from Windows 11 24H2 and 25H2, and a DLL without these functions hides the limit.
use super::*;
use crate::calendar::{civil_from_days, days_from_civil, local_to_unix, unix_to_local};

late! {
    "dusmapi.dll";
    fn DusmSetUserDataPlan(conn: *const u8, plan: *const u8) -> u32 = 127;
    fn DusmQueryUserDataPlan(conn: *const u8, plan: *mut u8) -> u32 = 127;
}
const PLAN: usize = 0x44;
const EPOCH: i64 = 11_644_473_600; // 1601 to 1970, in seconds
pub const CYCLES: [&str; 3] = ["Monthly", "Weekly", "Daily"];
pub const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Limit {
    pub mb: u32,
    /// index in CYCLES; above: made by something else
    pub cycle: usize,
    /// When the first period started, in unix seconds.
    pub start: i64,
}
/// The interface and, for Wi-Fi, the name of the saved network.
fn conn(guid: &GUID, profile: &str) -> Vec<u8> {
    let mut b = vec![0u8; 0x210];
    b[..4].copy_from_slice(&guid.data1.to_le_bytes());
    b[4..6].copy_from_slice(&guid.data2.to_le_bytes());
    b[6..8].copy_from_slice(&guid.data3.to_le_bytes());
    b[8..16].copy_from_slice(&guid.data4);
    for (i, c) in profile.encode_utf16().take(255).enumerate() {
        b[16 + i * 2..18 + i * 2].copy_from_slice(&c.to_le_bytes());
    }
    b
}
fn plan_bytes(l: &Limit) -> [u8; PLAN] {
    let mut b = [0u8; PLAN];
    let ft = ((l.start + EPOCH) * 10_000_000) as u64;
    b[0x0c..0x10].copy_from_slice(&l.mb.to_le_bytes());
    b[0x18..0x20].copy_from_slice(&ft.to_le_bytes());
    // the length of a period: years, months, days
    let (at, n) = [(0x22, 1u16), (0x24, 7), (0x24, 1)][l.cycle.min(2)];
    b[at..at + 2].copy_from_slice(&n.to_le_bytes());
    b[0x30] = 1; // starts again after each period
    b
}
fn parse_plan(b: &[u8; PLAN]) -> Option<Limit> {
    let u = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let w = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
    let mb = u(0x0c);
    if mb == 0 || mb == u32::MAX {
        return None;
    }
    let cycle = match (w(0x20), w(0x22), w(0x24)) {
        (0, 1, 0) => 0,
        (0, 0, 7) => 1,
        (0, 0, 1) => 2,
        _ => 3,
    };
    let ft = u(0x18) as u64 | (u(0x1c) as u64) << 32;
    Some(Limit { mb, cycle, start: (ft / 10_000_000) as i64 - EPOCH })
}
/// Ok(None): no limit. Err: this Windows can't say.
pub fn read(guid: &GUID, profile: &str) -> Result<Option<Limit>, u32> {
    let mut b = [0u8; PLAN];
    match unsafe { DusmQueryUserDataPlan(conn(guid, profile).as_ptr(), b.as_mut_ptr()) } {
        0 => Ok(parse_plan(&b)),
        1168 /*not found*/ | 2 => Ok(None),
        e => Err(e),
    }
}
/// Set or remove (None): Win32 error.
pub fn write(guid: &GUID, profile: &str, l: Option<&Limit>) -> u32 {
    let b = l.map(plan_bytes);
    unsafe { DusmSetUserDataPlan(conn(guid, profile).as_ptr(), b.as_ref().map_or(std::ptr::null(), |b| b.as_ptr())) }
}
/// Midnight when the period in course started, and when the next one does (both local).
/// `day`: of the month (1 to 28) or of the week (0 = Monday).
pub fn period(cycle: usize, day: u32, now: i64) -> (i64, i64) {
    let (y, m, d, ..) = unix_to_local(now);
    let today = days_from_civil(y, m, d);
    let at = |n: i64| {
        let (y, m, d) = civil_from_days(n);
        local_to_unix(y, m, d, 0, 0)
    };
    match cycle {
        0 => {
            let day = (day as i64).clamp(1, 28);
            let next = |y: i64, m: i64| if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let (y, m) = if d >= day { (y, m) } else if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            let (ny, nm) = next(y, m);
            (local_to_unix(y, m, day, 0, 0), local_to_unix(ny, nm, day, 0, 0))
        }
        1 => {
            // 1970-01-01 was a Thursday
            let back = (today + 3 - day as i64).rem_euclid(7);
            (at(today - back), at(today - back + 7))
        }
        _ => (at(today), at(today + 1)),
    }
}
/// The day a limit starts again on, in the form `period` takes.
pub fn day_of(l: &Limit) -> u32 {
    let (y, m, d, ..) = unix_to_local(l.start);
    match l.cycle {
        0 => d.clamp(1, 28) as u32,
        1 => (days_from_civil(y, m, d) + 3).rem_euclid(7) as u32,
        _ => 0,
    }
}
/// "2.5" GB or MB as MB.
pub fn parse_mb(s: &str, gb: bool) -> Option<u32> {
    let v: f64 = s.trim().replace(',', ".").parse().ok()?;
    let mb = (v * if gb { 1024.0 } else { 1.0 }).round();
    (1.0..4_000_000_000.0).contains(&mb).then_some(mb as u32)
}
/// Ask for a limit.
pub fn ask(hwnd: HWND, name: &str, old: Option<&Limit>) -> Option<(u32, usize, u32)> {
    let mut l = old.cloned().unwrap_or(Limit { mb: 0, cycle: 0, start: 0 });
    let mut day = if old.is_some() { day_of(&l) } else { 1 };
    let mut gb = l.mb == 0 || l.mb % 1024 == 0;
    let mut text = match l.mb {
        0 => String::new(),
        n => (if gb { n / 1024 } else { n }).to_string(),
    };
    l.cycle = l.cycle.min(2);
    loop {
        let r = dialogs::form(hwnd, tr!("Data limit"), &tf!("Windows warns you when {0} gets near the limit. It doesn't cut the connection.", name), vec![Field::text(tr!("Limit"), &text), Field::choice(tr!("Unit"), strs(&["MB", "GB"]), gb as usize), Field::choice(tr!("Period"), strs(&CYCLES), l.cycle)], tr!("Next"))?;
        (text, gb, l.cycle) = (r[0].text(), r[1].index() == 1, r[2].index().min(2));
        let Some(mb) = parse_mb(&text, gb) else {
            dialogs::error(hwnd, tr!("Enter how much data, for example 5 or 2.5."));
            continue;
        };
        let (label, days): (&str, Vec<String>) = match l.cycle {
            0 => (tr!("Day of the month it starts again"), (1..=28).map(|d| d.to_string()).collect()),
            1 => (tr!("Day of the week it starts again"), strs(&DAYS)),
            _ => return Some((mb, 2, 0)),
        };
        let first = (l.cycle == 0) as u32;
        let sel = (day.saturating_sub(first) as usize).min(days.len() - 1);
        let r = dialogs::form(hwnd, tr!("Data limit"), "", vec![Field::choice(label, days, sel)], tr!("Save"))?;
        day = r[0].index() as u32 + first;
        return Some((mb, l.cycle, day));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_plan_bytes() {
        let l = Limit { mb: 5120, cycle: 0, start: 1_790_000_000 };
        let b = plan_bytes(&l);
        assert_eq!((b[0x0d], b[0x22], b[0x24], b[0x30]), (0x14, 1, 0, 1));
        for cycle in 0..3 {
            let l = Limit { cycle, ..l.clone() };
            assert_eq!(parse_plan(&plan_bytes(&l)), Some(l));
        }
        assert_eq!(parse_plan(&[0; PLAN]), None);
        let c = conn(&iid("00112233-4455-6677-8899-aabbccddeeff"), "Caf\u{e9}");
        assert_eq!((&c[..10], c[22]), (&[0x33, 0x22, 0x11, 0, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99][..], 0xe9));
    }
    #[test]
    fn data_periods() {
        let noon = local_to_unix(2026, 3, 10, 12, 0); // a Tuesday
        let days = |p: (i64, i64)| [p.0, p.1].map(|t| { let (y, m, d, h, _) = unix_to_local(t); (y, m, d, h) });
        assert_eq!(days(period(0, 15, noon)), [(2026, 2, 15, 0), (2026, 3, 15, 0)]);
        assert_eq!(days(period(0, 10, noon)), [(2026, 3, 10, 0), (2026, 4, 10, 0)]);
        assert_eq!(days(period(0, 20, local_to_unix(2026, 1, 5, 1, 0))), [(2025, 12, 20, 0), (2026, 1, 20, 0)]);
        assert_eq!(days(period(1, 0, noon)), [(2026, 3, 9, 0), (2026, 3, 16, 0)]);
        assert_eq!(days(period(1, 2, noon)), [(2026, 3, 4, 0), (2026, 3, 11, 0)]);
        assert_eq!(days(period(2, 0, noon)), [(2026, 3, 10, 0), (2026, 3, 11, 0)]);
        let l = Limit { mb: 1, cycle: 1, start: period(1, 2, noon).0 };
        assert_eq!(day_of(&l), 2);
        assert_eq!((parse_mb("2.5", true), parse_mb(" 300 ", false), parse_mb("0", true), parse_mb("x", true)), (Some(2560), Some(300), None, None));
    }
}
