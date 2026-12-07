//! Times as the plugin API writes them: `YYYY-MM-DDTHH:MM:SSZ` (UTC) and `YYYY-MM-DD` (all-day,
//! end exclusive), and the RFC 3339 forms web APIs answer with.
#![allow(dead_code)]

pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `2026-12-07T09:30:00Z`
pub fn fmt_utc(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// `2026-12-07` of a day number (UTC midnight)
pub fn fmt_date(t: i64) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// `2026-12-07` -> UTC midnight
pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.get(..10)?;
    let y = s.get(0..4)?.parse().ok()?;
    let m = s.get(5..7)?.parse().ok()?;
    let d = s.get(8..10)?.parse().ok()?;
    (s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-').then(|| days_from_civil(y, m, d) * 86400)
}

/// RFC 3339 / ISO 8601: `2026-12-07T09:30:00-03:00`, `...Z`, `...09:30:00.0000000` (no zone:
/// `assume_utc` decides). Returns UTC seconds.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let s = s.trim();
    let day = parse_date(s)?;
    if s.len() == 10 {
        return Some(day);
    }
    let rest = s.get(11..)?;
    let h: i64 = rest.get(0..2)?.parse().ok()?;
    let mi: i64 = rest.get(3..5)?.parse().ok()?;
    let sec: i64 = rest.get(6..8).and_then(|x| x.parse().ok()).unwrap_or(0);
    let mut t = day + h * 3600 + mi * 60 + sec;
    // the zone, after any fraction
    let tail = rest.get(8..).unwrap_or("");
    let tail = tail.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if let Some(z) = tail.strip_prefix('+').map(|z| (1, z)).or(tail.strip_prefix('-').map(|z| (-1, z))) {
        let (sign, z) = z;
        let zh: i64 = z.get(0..2)?.parse().ok()?;
        let zm: i64 = z.get(3..5).or(z.get(2..4)).and_then(|x| x.parse().ok()).unwrap_or(0);
        t -= sign * (zh * 3600 + zm * 60);
    }
    Some(t)
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339() {
        assert_eq!(parse_rfc3339("2026-12-07T09:30:00Z").map(fmt_utc).as_deref(), Some("2026-12-07T09:30:00Z"));
        assert_eq!(parse_rfc3339("2026-12-07T09:30:00-03:00").map(fmt_utc).as_deref(), Some("2026-12-07T12:30:00Z"));
        assert_eq!(parse_rfc3339("2026-12-07T09:30:00.0000000").map(fmt_utc).as_deref(), Some("2026-12-07T09:30:00Z"));
        assert_eq!(parse_rfc3339("2026-12-07T00:30:00+01:00").map(fmt_utc).as_deref(), Some("2026-12-06T23:30:00Z"));
        assert_eq!(parse_rfc3339("2026-12-07").map(fmt_date).as_deref(), Some("2026-12-07"));
    }
}
