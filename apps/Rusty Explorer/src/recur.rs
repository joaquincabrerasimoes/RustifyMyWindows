//! When an event repeats: a rule in the words of iCalendar's RRULE ("FREQ=WEEKLY;BYDAY=MO,WE"), the days it
//! gives and how it reads. No UI. Days are counted since 1970-01-01, weekdays from Monday (0).
//!
//! `Rule::parse` takes the rules our window can show; for any other it is `None`, and the text is kept as is.
use crate::calendar::{civil_from_days, days_from_civil, unix_to_local};

const DAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freq {
    Day,
    Week,
    Month,
    Year,
}
/// The day of a month.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// The 1st to the 31st; the last day in a month that doesn't have it.
    Day(i64),
    /// The first to the fourth (1 to 4) or the last (-1) of a weekday.
    Nth(i64, usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Never,
    /// The last day it can be on.
    Until(i64),
    Times(i64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub freq: Freq,
    pub every: i64,
    /// The weekdays of a weekly one.
    pub days: [bool; 7],
    /// The day weeks start on: it matters every two weeks or more.
    pub week_start: usize,
    /// The day of a monthly or yearly one.
    pub by: By,
    /// The month of a yearly one.
    pub month: i64,
    pub end: End,
}

pub fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}
/// Days in a month.
fn length(y: i64, m: i64) -> i64 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    days_from_civil(ny, nm, 1) - days_from_civil(y, m, 1)
}
/// The ways to say a day of its month: the 27th, the fourth Sunday, the last Sunday.
pub fn ways(day: i64) -> Vec<By> {
    let (y, m, d) = civil_from_days(day);
    let mut v = vec![By::Day(d)];
    if d <= 28 {
        v.push(By::Nth((d + 6) / 7, weekday(day)));
    }
    if d + 7 > length(y, m) {
        v.push(By::Nth(-1, weekday(day)));
    }
    v
}

impl Rule {
    pub fn new(freq: Freq, start: i64) -> Rule {
        let (_, month, d) = civil_from_days(start);
        let mut days = [false; 7];
        days[weekday(start)] = true;
        Rule { freq, every: 1, days, week_start: 0, by: By::Day(d), month, end: End::Never }
    }

    /// `start` is the first day of the event: a rule may leave out what that says.
    pub fn parse(text: &str, start: i64) -> Option<Rule> {
        let text = text.trim();
        let get = |k: &str| text.split(';').filter_map(|p| p.split_once('=')).find(|p| p.0.eq_ignore_ascii_case(k)).map(|p| p.1.trim().to_ascii_uppercase());
        const KNOWN: [&str; 9] = ["FREQ", "INTERVAL", "BYDAY", "BYMONTHDAY", "BYMONTH", "BYSETPOS", "WKST", "UNTIL", "COUNT"];
        if text.split(';').any(|p| !p.is_empty() && !KNOWN.iter().any(|k| p.split('=').next().unwrap_or("").eq_ignore_ascii_case(k))) {
            return None;
        }
        let freq = match get("FREQ")?.as_str() {
            "DAILY" => Freq::Day,
            "WEEKLY" => Freq::Week,
            "MONTHLY" => Freq::Month,
            "YEARLY" => Freq::Year,
            _ => return None,
        };
        let mut r = Rule::new(freq, start);
        if let Some(n) = get("INTERVAL") {
            r.every = n.parse::<i64>().ok().filter(|n| (1..=999).contains(n))?;
        }
        if let Some(w) = get("WKST") {
            r.week_start = DAYS.iter().position(|d| *d == w)?;
        }
        if let Some(n) = get("COUNT") {
            r.end = End::Times(n.parse::<i64>().ok().filter(|n| *n > 0)?);
        } else if let Some(u) = get("UNTIL") {
            r.end = End::Until(until(&u)?);
        }
        let at = match get("BYSETPOS") {
            Some(p) => Some(p.parse::<i64>().ok()?),
            None => None,
        };
        // each weekday, with its number when it has one ("2TU")
        let mut by = vec![];
        for d in get("BYDAY").unwrap_or_default().split(',').filter(|d| !d.is_empty()) {
            let (n, name) = d.split_at_checked(d.len().checked_sub(2)?)?;
            by.push((if n.is_empty() { None } else { Some(n.trim_start_matches('+').parse::<i64>().ok()?) }, DAYS.iter().position(|x| *x == name)?));
        }
        let month_days: Vec<i64> = match get("BYMONTHDAY") {
            Some(l) => l.split(',').map(|n| n.trim().parse::<i64>().ok()).collect::<Option<_>>()?,
            None => vec![],
        };
        match freq {
            Freq::Day | Freq::Week => {
                if at.is_some() || !month_days.is_empty() || get("BYMONTH").is_some() || by.iter().any(|b| b.0.is_some()) {
                    return None;
                }
                if !by.is_empty() {
                    // every day, but only on some weekdays: a weekly one
                    if freq == Freq::Day && r.every != 1 {
                        return None;
                    }
                    r.freq = Freq::Week;
                    r.days = [false; 7];
                    by.iter().for_each(|b| r.days[b.1] = true);
                }
            }
            Freq::Month | Freq::Year => {
                match get("BYMONTH") {
                    Some(m) if freq == Freq::Year => r.month = m.parse::<i64>().ok().filter(|m| (1..=12).contains(m))?,
                    Some(_) => return None,
                    // (the third Monday of the whole year)
                    None if !by.is_empty() && freq == Freq::Year => return None,
                    None => {}
                }
                r.by = match (&by[..], &month_days[..], at.as_ref()) {
                    ([], [], None) => r.by,
                    ([], [-1], None) => By::Day(31),
                    ([], [d @ 1..=28], None) => By::Day(*d),
                    // on its own it leaves out the months without it, which is not what we show
                    ([], [d @ 29..=31], None) if freq == Freq::Year && *d <= length(2000, r.month) && r.month != 2 => By::Day(*d),
                    // the last of 28, 29, 30: see `text`
                    ([], l, Some(-1)) if l.iter().enumerate().all(|(i, d)| *d == 28 + i as i64) && l.len() <= 4 => By::Day(27 + l.len() as i64),
                    ([(Some(n), w)], [], None) | ([(None, w)], [], Some(n)) if (1..=4).contains(n) || *n == -1 => By::Nth(*n, *w),
                    _ => return None,
                };
            }
        }
        Some(r)
    }

    /// As RRULE says it (without the name). `UNTIL` is a date.
    pub fn text(&self) -> String {
        let mut s = format!("FREQ={}", match self.freq { Freq::Day => "DAILY", Freq::Week => "WEEKLY", Freq::Month => "MONTHLY", Freq::Year => "YEARLY" });
        if self.every > 1 {
            s += &format!(";INTERVAL={}", self.every);
        }
        if self.freq == Freq::Week {
            let d: Vec<&str> = (0..7).filter(|i| self.days[*i]).map(|i| DAYS[i]).collect();
            s += &format!(";BYDAY={};WKST={}", d.join(","), DAYS[self.week_start]);
        }
        if self.freq == Freq::Year {
            s += &format!(";BYMONTH={}", self.month);
        }
        if matches!(self.freq, Freq::Month | Freq::Year) {
            match self.by {
                By::Day(d) if d <= 28 => s += &format!(";BYMONTHDAY={d}"),
                // a month without a 31st would be left out: the last one there is of these
                By::Day(d) => s += &format!(";BYMONTHDAY={};BYSETPOS=-1", (28..=d).map(|x| x.to_string()).collect::<Vec<_>>().join(",")),
                By::Nth(n, w) => s += &format!(";BYDAY={n}{}", DAYS[w]),
            }
        }
        match self.end {
            End::Never => {}
            End::Until(d) => {
                let (y, m, d) = civil_from_days(d);
                s += &format!(";UNTIL={y:04}{m:02}{d:02}");
            }
            End::Times(n) => s += &format!(";COUNT={n}"),
        }
        s
    }

    fn in_month(&self, y: i64, m: i64) -> i64 {
        let first = days_from_civil(y, m, 1);
        let n = length(y, m);
        match self.by {
            By::Day(d) => first + d.min(n) - 1,
            By::Nth(-1, w) => {
                let last = first + n - 1;
                last - (weekday(last) + 7 - w) as i64 % 7
            }
            By::Nth(k, w) => first + (w + 7 - weekday(first)) as i64 % 7 + 7 * (k - 1),
        }
    }

    /// The days from `from` to `to` it is on, when its first one can be `start`.
    pub fn days_in(&self, start: i64, from: i64, to: i64) -> Vec<i64> {
        let mut out = vec![];
        let every = self.every.max(1);
        let to = if let End::Until(u) = self.end { to.min(u) } else { to };
        let from = from.max(start);
        if to < from {
            return out;
        }
        let (y, m, _) = civil_from_days(start);
        // the longest a step can be, to begin near `from`; the times have to be counted from the first
        let step = every * match self.freq { Freq::Day => 1, Freq::Week => 7, Freq::Month => 31, Freq::Year => 366 };
        let mut k = if matches!(self.end, End::Times(_)) { 0 } else { ((from - start) / step - 1).max(0) };
        let mut left = if let End::Times(n) = self.end { n } else { i64::MAX };
        loop {
            // the first day this step can give, and the days it gives
            let (first, days) = match self.freq {
                Freq::Day => (start + k * every, vec![start + k * every]),
                Freq::Week => {
                    let monday = start - (weekday(start) + 7 - self.week_start) as i64 % 7 + 7 * every * k;
                    (monday, (monday..monday + 7).filter(|d| self.days[weekday(*d)]).collect())
                }
                Freq::Month => {
                    let n = y * 12 + m - 1 + every * k;
                    let (y, m) = (n.div_euclid(12), n.rem_euclid(12) + 1);
                    (days_from_civil(y, m, 1), vec![self.in_month(y, m)])
                }
                Freq::Year => {
                    let y = y + every * k;
                    (days_from_civil(y, self.month, 1), vec![self.in_month(y, self.month)])
                }
            };
            if first > to {
                return out;
            }
            for d in days {
                if d < start {
                    continue;
                }
                if d > to || left == 0 {
                    return out;
                }
                left -= 1;
                if d >= from {
                    out.push(d);
                }
            }
            k += 1;
        }
    }

    /// The first day it is on, from `start`.
    pub fn first(&self, start: i64) -> Option<i64> {
        self.days_in(start, start, start + 366 * (self.every + 1)).first().copied()
    }

    /// "Every 2 weeks on Mon and Wed, until 2027-03-01"
    pub fn words(&self) -> String {
        let unit = match self.freq { Freq::Day => "day", Freq::Week => "week", Freq::Month => "month", Freq::Year => "year" };
        let mut s = if self.every == 1 { tf!("Every {0}", unit) } else { tf!("Every {0} {1}s", self.every, unit) };
        match self.freq {
            Freq::Day => {}
            Freq::Week if self.days == [true, true, true, true, true, false, false] => s += tr!(", Monday to Friday"),
            Freq::Week => {
                let d: Vec<&str> = (0..7).filter(|i| self.days[*i]).map(|i| &NAMES[i][..3]).collect();
                s += &match &d[..] {
                    [] => String::new(),
                    [one] => format!(" on {one}"),
                    [rest @ .., last] => tf!(" on {0} and {1}", rest.join(", "), last),
                };
            }
            Freq::Month => s += &format!(" {}", self.by.words()),
            Freq::Year => s += &format!(" {} of {}", self.by.words(), MONTHS[(self.month - 1).clamp(0, 11) as usize]),
        }
        match self.end {
            End::Never => {}
            End::Until(d) => {
                let (y, m, d) = civil_from_days(d);
                s += &tf!(", until {0}-{1}-{2}", format!("{:04}", y), format!("{:02}", m), format!("{:02}", d));
            }
            End::Times(1) => s += ", once",
            End::Times(n) => s += &tf!(", {0} times", n),
        }
        s
    }
}
const NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
impl By {
    /// "on day 27", "on the last Sunday"
    pub fn words(&self) -> String {
        match self {
            By::Day(d) => tf!("on day {0}", d),
            By::Nth(n, w) => tf!("on the {0} {1}", match n { 1 => tr!("first"), 2 => tr!("second"), 3 => tr!("third"), 4 => tr!("fourth"), _ => tr!("last") }, crate::i18n::tr(NAMES[*w])),
        }
    }
}

/// `20270301`, or the local day of `20270301T225959Z`.
fn until(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let day = days_from_civil(n(0, 4)?, n(4, 6)?, n(6, 8)?);
    if !s.ends_with('Z') {
        return Some(day);
    }
    let (y, m, d, ..) = unix_to_local(day * 86400 + n(9, 11)? * 3600 + n(11, 13)? * 60);
    Some(days_from_civil(y, m, d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dates(rule: &str, start: (i64, i64, i64), n: usize) -> Vec<(i64, i64, i64)> {
        let s = days_from_civil(start.0, start.1, start.2);
        let r = Rule::parse(rule, s).unwrap();
        assert_eq!(Rule::parse(&r.text(), s), Some(r), "{rule}");
        let all = r.days_in(s, s, s + 4000);
        // asked by parts it has to give the same
        let parts: Vec<i64> = (0..8).flat_map(|i| r.days_in(s, s + i * 500, s + i * 500 + 499)).collect();
        assert_eq!(all.iter().filter(|d| **d < s + 4000).copied().collect::<Vec<_>>(), parts, "{rule}");
        all.into_iter().take(n).map(civil_from_days).collect()
    }

    #[test]
    fn days_of_rules() {
        // 2026-12-27 is a Sunday
        assert_eq!(dates("FREQ=DAILY;INTERVAL=3", (2026, 12, 27), 3), [(2026, 12, 27), (2026, 12, 30), (2027, 1, 2)]);
        assert_eq!(dates("FREQ=WEEKLY", (2026, 12, 27), 2), [(2026, 12, 27), (2027, 1, 3)]);
        assert_eq!(dates("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;WKST=MO", (2026, 12, 28), 4), [(2026, 12, 28), (2026, 12, 30), (2027, 1, 11), (2027, 1, 13)]);
        assert_eq!(dates("FREQ=WEEKLY;BYDAY=MO,WE;COUNT=3", (2026, 12, 28), 9).len(), 3);
        assert_eq!(dates("FREQ=DAILY;UNTIL=20261229", (2026, 12, 27), 9).len(), 3);
        assert_eq!(dates("FREQ=MONTHLY;BYMONTHDAY=28,29,30,31;BYSETPOS=-1", (2027, 1, 31), 3), [(2027, 1, 31), (2027, 2, 28), (2027, 3, 31)]);
        assert_eq!(dates("FREQ=MONTHLY;BYDAY=-1SU", (2026, 12, 27), 3), [(2026, 12, 27), (2027, 1, 31), (2027, 2, 28)]);
        assert_eq!(dates("FREQ=MONTHLY;INTERVAL=2;BYDAY=TU;BYSETPOS=2", (2027, 1, 12), 2), [(2027, 1, 12), (2027, 3, 9)]);
        assert_eq!(dates("FREQ=YEARLY", (2026, 12, 27), 2), [(2026, 12, 27), (2027, 12, 27)]);
        assert_eq!(dates("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=28,29;BYSETPOS=-1", (2028, 2, 29), 2), [(2028, 2, 29), (2029, 2, 28)]);
    }

    #[test]
    fn rules_left_alone() {
        for r in ["FREQ=HOURLY", "FREQ=MONTHLY;BYMONTHDAY=1,15", "FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=1", "FREQ=YEARLY;BYWEEKNO=20", "FREQ=MONTHLY;BYDAY=5MO", ""] {
            assert_eq!(Rule::parse(r, 20000), None, "{r}");
        }
    }

    #[test]
    fn ways_and_words() {
        let d = days_from_civil(2026, 12, 27);
        assert_eq!(ways(d), [By::Day(27), By::Nth(4, 6), By::Nth(-1, 6)]);
        let r = Rule { every: 2, end: End::Times(5), ..Rule::new(Freq::Week, d) };
        assert_eq!(r.words(), "Every 2 weeks on Sun, 5 times");
        assert_eq!(Rule::new(Freq::Year, d).words(), "Every year on day 27 of December");
    }
}
