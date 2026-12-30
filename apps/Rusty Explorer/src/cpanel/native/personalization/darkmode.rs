//! Dark mode on a schedule: from sunset to sunrise (computed here from a place) or between fixed
//! hours. The shell's thread switches the mode only when the time of day changes sides, so a
//! change by hand holds until the next switch. Kept in darkmode.ini beside config.ini.
use super::*;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetUserGeoID(class: i32) -> i32;
    fn GetSystemTime(t: *mut SYSTEMTIME);
    fn GetGeoInfoW(id: i32, kind: i32, out: *mut u16, n: i32, lang: u16) -> i32;
}

#[derive(Clone, Default)]
struct Plan {
    /// 0 off, 1 sunset to sunrise, 2 fixed hours
    mode: usize,
    /// Minutes of the day.
    from: u32,
    to: u32,
    /// Latitude and longitude the user gave.
    place: Option<(f64, f64)>,
    /// What the schedule set last: dark or not.
    last: Option<bool>,
}
fn path() -> String {
    join_path(&config::config_dir(), "darkmode.ini")
}
fn load() -> Plan {
    let mut p = Plan { from: 20 * 60, to: 7 * 60, ..Default::default() };
    for l in std::fs::read_to_string(path()).unwrap_or_default().lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        match k {
            "mode" => p.mode = v.parse().unwrap_or(0),
            "from" => p.from = v.parse::<u32>().unwrap_or(1200) % 1440,
            "to" => p.to = v.parse::<u32>().unwrap_or(420) % 1440,
            "place" => p.place = parse_place(v),
            "last" => p.last = Some(v == "dark"),
            _ => {}
        }
    }
    p
}
fn store(p: &Plan) -> bool {
    let mut s = format!("mode={}\nfrom={}\nto={}\n", p.mode, p.from, p.to);
    if let Some((a, b)) = p.place {
        s.push_str(&format!("place={a}, {b}\n"));
    }
    if let Some(d) = p.last {
        s.push_str(if d { "last=dark\n" } else { "last=light\n" });
    }
    let _ = std::fs::create_dir_all(config::config_dir());
    std::fs::write(path(), s).is_ok()
}
/// "-34.6, -58.4"
fn parse_place(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.split_once(',')?;
    let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
    ((-90.0..=90.0).contains(&a) && (-180.0..=180.0).contains(&b)).then_some((a, b))
}
/// The middle of the country or region set in Windows.
fn region_place() -> Option<(f64, f64)> {
    unsafe {
        let id = GetUserGeoID(16 /*GEOCLASS_NATION*/);
        let get = |kind| {
            let mut b = [0u16; 32];
            (GetGeoInfoW(id, kind, b.as_mut_ptr(), 32, 0) > 0).then(|| from_wz(&b).trim().replace(',', ".").parse::<f64>().ok()).flatten()
        };
        Some((get(2 /*GEO_LATITUDE*/)?, get(3 /*GEO_LONGITUDE*/)?))
    }
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Sun {
    /// Sunrise and sunset, minutes of the UTC day.
    Times(f64, f64),
    AlwaysUp,
    AlwaysDown,
}
/// NOAA's equations, good to a minute or two.
fn sun(day_of_year: u32, lat: f64, lon: f64) -> Sun {
    let g = std::f64::consts::TAU / 365.0 * (day_of_year as f64 - 1.0);
    let eq = 229.18 * (0.000075 + 0.001868 * g.cos() - 0.032077 * g.sin() - 0.014615 * (2.0 * g).cos() - 0.040849 * (2.0 * g).sin());
    let decl = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos() + 0.000907 * (2.0 * g).sin() - 0.002697 * (3.0 * g).cos() + 0.00148 * (3.0 * g).sin();
    let la = lat.clamp(-89.9, 89.9).to_radians();
    // 90.833 degrees: the sun's edge, with the air bending its light
    let c = 90.833f64.to_radians().cos() / (la.cos() * decl.cos()) - la.tan() * decl.tan();
    if c > 1.0 {
        return Sun::AlwaysDown;
    }
    if c < -1.0 {
        return Sun::AlwaysUp;
    }
    let ha = c.acos().to_degrees();
    Sun::Times((720.0 - 4.0 * (lon + ha) - eq).rem_euclid(1440.0), (720.0 - 4.0 * (lon - ha) - eq).rem_euclid(1440.0))
}
/// Is `now` from `a` until `b`, around a clock?
fn within(now: f64, a: f64, b: f64) -> bool {
    if a <= b { now >= a && now < b } else { now >= a || now < b }
}
fn day_of_year(t: &SYSTEMTIME) -> u32 {
    const DAYS: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let y = t.wYear as u32;
    let leap = t.wMonth > 2 && y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    DAYS[(t.wMonth.clamp(1, 12) - 1) as usize] + t.wDay as u32 + leap as u32
}
fn minute(t: &SYSTEMTIME) -> f64 {
    t.wHour as f64 * 60.0 + t.wMinute as f64
}
/// UTC and local time.
fn clocks() -> (SYSTEMTIME, SYSTEMTIME) {
    let (mut u, mut l): (SYSTEMTIME, SYSTEMTIME) = (zeroed(), zeroed());
    unsafe {
        GetSystemTime(&mut u);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &u, &mut l);
    }
    (u, l)
}
impl Plan {
    fn at(&self) -> Option<(f64, f64)> {
        self.place.or_else(region_place)
    }
    /// Should it be dark now? None when it can't be told.
    fn dark(&self) -> Option<bool> {
        let (u, l) = clocks();
        match self.mode {
            1 => {
                let (lat, lon) = self.at()?;
                Some(match sun(day_of_year(&u), lat, lon) {
                    Sun::Times(rise, set) => !within(minute(&u), rise, set),
                    Sun::AlwaysUp => false,
                    Sun::AlwaysDown => true,
                })
            }
            2 => Some(self.from != self.to && within(minute(&l), self.from as f64, self.to as f64)),
            _ => None,
        }
    }
}
/// Switch the mode when its time has come, or at once with `now`.
fn tick(now: bool) {
    let Some(dark) = load().dark() else { return };
    let mut p = load();
    if p.mode == 0 || !now && p.last == Some(dark) {
        return;
    }
    p.last = Some(dark);
    store(&p);
    let light = u32::from(!dark);
    if dword(PERSONALIZE, "SystemUsesLightTheme", 1) == light && dword(PERSONALIZE, "AppsUseLightTheme", 1) == light {
        return;
    }
    set_dword(PERSONALIZE, "SystemUsesLightTheme", light);
    set_dword(PERSONALIZE, "AppsUseLightTheme", light);
    colors_changed();
}
/// The shell's part: look at the clock now and then. Also right after the PC wakes up.
pub fn start() {
    let _ = std::thread::Builder::new().name("dark mode".into()).spawn(|| loop {
        tick(false);
        std::thread::sleep(std::time::Duration::from_secs(30));
    });
}

fn time_text(m: f64) -> String {
    let m = m.round().rem_euclid(1440.0) as u32;
    let mut t: SYSTEMTIME = zeroed();
    (t.wHour, t.wMinute) = ((m / 60) as u16, (m % 60) as u16);
    fmt_clock_st(&t, false)
}
/// "20:30", "8:30 pm", "7"
fn parse_time(s: &str) -> Option<u32> {
    let s = s.trim().to_lowercase();
    let (s, half) = if let Some(x) = s.strip_suffix("am") { (x.trim(), Some(0)) } else if let Some(x) = s.strip_suffix("pm") { (x.trim(), Some(12)) } else { (s.as_str(), None) };
    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
    let (h, m) = (h.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?);
    let h = match half {
        Some(add) if (1..=12).contains(&h) => h % 12 + add,
        Some(_) => return None,
        None => h,
    };
    (h < 24 && m < 60).then_some(h * 60 + m)
}
fn change(hwnd: HWND, f: impl FnOnce(&mut Plan)) {
    let mut p = load();
    f(&mut p);
    save(hwnd, store(&p));
    work(hwnd, || tick(true));
}
pub fn rows() -> Vec<Row<'static>> {
    let p = load();
    let mode = p.mode.min(2);
    let mut v = vec![Row::pick(tr!("Dark mode schedule"), tr!("Switches Windows and your apps by itself while Rusty Explorer is your taskbar. If you change the mode yourself, it stays until the next switch"), &[tr!("Off"), tr!("Sunset to sunrise"), tr!("Set hours")], move || Some(mode), |i, h| change(h, |p| p.mode = i))];
    if mode == 1 {
        let text = match p.at() {
            None => tr!("Give a place to know when the sun sets").to_string(),
            Some((lat, lon)) => {
                let (u, l) = clocks();
                let here = |m: f64| time_text(m + minute(&l) - minute(&u));
                let day = match sun(day_of_year(&u), lat, lon) {
                    Sun::Times(rise, set) => tf!("Today the sun rises at {0} and sets at {1}", here(rise), here(set)),
                    Sun::AlwaysUp => tr!("Today the sun doesn't set").into(),
                    Sun::AlwaysDown => tr!("Today the sun doesn't rise").into(),
                };
                format!("{day}. {}", if p.place.is_some() { tr!("For the place you gave") } else { tr!("For the middle of your country or region") })
            }
        };
        let now = p.place.map(|(a, b)| format!("{a}, {b}")).unwrap_or_default();
        v.push(Row::button(tr!("Place"), &text, tr!("Change"), move |h| {
            let Some(s) = dialogs::prompt(h, tr!("Dark mode schedule"), tr!("Latitude and longitude, like 40.4, -3.7 (empty: your country or region)"), &now) else { return };
            let place = parse_place(&s);
            if place.is_none() && !s.trim().is_empty() {
                return note(h, tr!("Write the latitude, a comma and the longitude in degrees, like 40.4, -3.7."));
            }
            change(h, |p| p.place = place);
        }).sub());
    }
    if mode == 2 {
        for (name, start) in [(tr!("Turn dark mode on at"), true), (tr!("Turn dark mode off at"), false)] {
            let now = if start { p.from } else { p.to };
            v.push(Row::button(name, "", &time_text(now as f64), move |h| {
                let Some(s) = dialogs::prompt(h, tr!("Dark mode schedule"), tr!("Time, like 20:30 or 8:30 pm"), &format!("{}:{:02}", now / 60, now % 60)) else { return };
                match parse_time(&s) {
                    Some(m) => change(h, |p| if start { p.from = m } else { p.to = m }),
                    None => note(h, tr!("This isn't a time.")),
                }
            }).sub());
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dark_sun_times() {
        let near = |s: Sun, rise: f64, set: f64| match s {
            Sun::Times(a, b) => assert!((a - rise).abs() < 4.0 && (b - set).abs() < 4.0, "{a} {b}"),
            s => panic!("{s:?}"),
        };
        // Greenwich, 21 June: 03:43 and 20:21 UTC; 21 December: 08:04 and 15:53
        near(sun(172, 51.48, 0.0), 223.0, 1221.0);
        near(sun(355, 51.48, 0.0), 484.0, 953.0);
        assert_eq!(sun(172, 78.2, 15.6), Sun::AlwaysUp);
        assert_eq!(sun(355, 78.2, 15.6), Sun::AlwaysDown);
        // Sydney, 21 December: sunset (09:05 UTC) before sunrise (18:41 UTC) in the UTC day
        near(sun(355, -33.87, 151.2), 1121.0, 545.0);
        assert!(within(1300.0, 1121.0, 545.0) && !within(700.0, 1121.0, 545.0));
    }
    #[test]
    fn dark_texts() {
        assert_eq!(parse_time("20:30"), Some(1230));
        assert_eq!(parse_time("8:30 PM"), Some(1230));
        assert_eq!(parse_time("12 am"), Some(0));
        assert_eq!(parse_time("7"), Some(420));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("13 pm"), None);
        assert_eq!(parse_place("40.4, -3.7"), Some((40.4, -3.7)));
        assert_eq!(parse_place("95, 0"), None);
    }
}
