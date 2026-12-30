//! The weather, from Open-Meteo.com (no account or key; its data is CC BY 4.0, so its name is on the widget).
//! It gets the name of the place the user typed, and then its coordinates. Without a place nothing is asked.
use crate::http;
use crate::json::{self, Json};
use crate::panel::{Canvas, Font, Opt};
use crate::store::Widget;
use crate::win;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

pub const SITE: &str = "https://open-meteo.com/";

#[derive(Clone, PartialEq, Debug)]
pub struct Ask {
    pub place: String,
    pub metric: bool,
}
#[derive(Clone, Debug)]
pub struct Day {
    pub name: String,
    pub code: i64,
    pub high: f32,
    pub low: f32,
}
#[derive(Clone, Debug)]
pub struct Report {
    pub place: String,
    pub temperature: f32,
    pub feels: f32,
    pub humidity: f32,
    pub wind: f32,
    pub code: i64,
    pub light: bool,
    pub days: Vec<Day>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    /// There is no place with that name.
    Unknown,
    /// It couldn't be read: what was asked for, and why.
    Failed(Step, Why),
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Place,
    Forecast,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// There was no connection: the error of Windows.
    Windows(u32),
    /// The service answered with an error.
    Http(u32),
    /// The answer isn't what was expected.
    Answer,
}
impl Step {
    fn log(self) -> &'static str {
        match self {
            Step::Place => "finding the place",
            Step::Forecast => "reading the forecast",
        }
    }
}
impl Fault {
    /// For the log: never the place, which says where the user lives.
    pub fn log(self) -> String {
        let (step, why) = match self {
            Fault::Unknown => return "weather: no place with the name in the settings was found".into(),
            Fault::Failed(step, why) => (step, why),
        };
        let step = step.log();
        match why {
            Why::Windows(e) => format!("weather: {step} failed, also without the proxy of Windows: error {e}"),
            Why::Http(s) => format!("weather: {step} failed: HTTP {s}"),
            Why::Answer => format!("weather: {step} failed: the answer wasn't understood"),
        }
    }
    /// For the user, under the text that it failed.
    fn reason(self) -> Option<String> {
        match self {
            Fault::Failed(_, Why::Windows(e)) => Some(tf!("Windows couldn't connect (error {0})", e)),
            Fault::Failed(_, Why::Http(s)) => Some(tf!("The service answered with an error (HTTP {0})", s)),
            Fault::Failed(_, Why::Answer) => Some(tr!("The answer of the service wasn't understood").into()),
            Fault::Unknown => None,
        }
    }
}
pub type Answer = Result<Report, Fault>;

thread_local! {
    /// What became of each request, for the log: without the address, which has the place.
    static NOTES: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}
/// Ask, and note how it went.
fn ask(step: Step, url: &str, direct: bool) -> Result<http::Response, u32> {
    let since = Instant::now();
    let r = http::get_or_code(url, direct);
    let how = match &r {
        Ok(r) => format!("HTTP {}, {} bytes", r.status, r.body.len()),
        Err(e) => format!("error {e} of Windows"),
    };
    let way = if direct { "without a proxy" } else { "with the proxy settings of Windows" };
    NOTES.with_borrow_mut(|n| n.push(format!("weather: {}, {way}: {how}, {} ms", step.log(), since.elapsed().as_millis())));
    r
}

/// Answers one after the other, on a thread of its own. `tell` gets the lines for the log too.
pub fn work(asked: Receiver<Ask>, tell: impl Fn(Ask, Answer, Vec<String>) + Send + 'static) {
    // (where a place is doesn't change)
    let mut known: Vec<(String, (f64, f64, String))> = vec![];
    while let Ok(a) = asked.recv() {
        let answer = read(&a, &mut known);
        tell(a, answer, NOTES.take());
    }
}
pub fn start(tell: impl Fn(Ask, Answer, Vec<String>) + Send + 'static) -> Sender<Ask> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || work(rx, tell));
    tx
}

fn get(step: Step, url: &str) -> Result<Json, Fault> {
    // (a proxy that is left in the settings of Windows and isn't there anymore: go on without it once that works)
    static DIRECT: AtomicBool = AtomicBool::new(false);
    let direct = DIRECT.load(Ordering::Relaxed);
    let r = match ask(step, url, direct) {
        Ok(r) => r,
        Err(e) => match ask(step, url, !direct) {
            Ok(r) => {
                DIRECT.store(!direct, Ordering::Relaxed);
                r
            }
            Err(_) => return Err(Fault::Failed(step, Why::Windows(e))),
        },
    };
    if r.status != 200 {
        return Err(Fault::Failed(step, Why::Http(r.status)));
    }
    json::parse(&r.text()).map_err(|_| Fault::Failed(step, Why::Answer))
}
fn read(a: &Ask, known: &mut Vec<(String, (f64, f64, String))>) -> Answer {
    if !known.iter().any(|k| k.0 == a.place) {
        known.push((a.place.clone(), find(&a.place)?));
    }
    let (lat, lon, name) = known.iter().find(|k| k.0 == a.place).map(|k| k.1.clone()).ok_or(Fault::Unknown)?;
    let units = if a.metric { "temperature_unit=celsius&wind_speed_unit=kmh" } else { "temperature_unit=fahrenheit&wind_speed_unit=mph" };
    let j = get(Step::Forecast, &format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,is_day,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=4&{units}"
    ))?;
    parse(&j, name).ok_or(Fault::Failed(Step::Forecast, Why::Answer))
}
type Place = (f64, f64, String);

/// "London", "London, Canada", "Austin, TX, USA" or "Austin TX".
fn find(place: &str) -> Result<Place, Fault> {
    let (name, rest) = place.split_once(',').unwrap_or((place, ""));
    match look(name, rest) {
        // (without a comma: the last word may be the country)
        Err(Fault::Unknown) if rest.is_empty() => {
            let (name, rest) = name.trim().rsplit_once(' ').ok_or(Fault::Unknown)?;
            look(name, rest)
        }
        r => r,
    }
}
/// Of the places with the name, the first where the rest is right too.
fn look(name: &str, rest: &str) -> Result<Place, Fault> {
    let rest: Vec<String> = rest.split(',').map(plain).filter(|r| !r.is_empty()).collect();
    let list = |language: &str| {
        let q = http::form(&[("name", name.trim()), ("count", if rest.is_empty() { "1" } else { "50" }), ("language", language), ("format", "json")]);
        get(Step::Place, &format!("https://geocoding-api.open-meteo.com/v1/search?{q}"))
    };
    let first = |j: &Json| {
        let p = j.at("results").arr().iter().find(|p| rest.iter().all(|r| is_in(p, r)))?;
        Some((p.num("latitude")?, p.num("longitude")?, p.str("name").unwrap_or(name.trim()).to_string()))
    };
    let own = crate::i18n::code();
    if let Some(p) = first(&list(own)?) {
        return Ok(p);
    }
    // the names of countries are in the language that was asked for: the user may have typed the English one
    if rest.is_empty() || own == "en" {
        return Err(Fault::Unknown);
    }
    first(&list("en")?).ok_or(Fault::Unknown)
}
/// Is the place in that country, state or region? `part` is `plain`.
fn is_in(p: &Json, part: &str) -> bool {
    let is = |k: &str, v: &str| p.str(k).is_some_and(|x| plain(x) == v);
    if ["country", "country_code", "admin1", "admin2"].iter().any(|k| is(k, part)) {
        return true;
    }
    let country = match part {
        "usa" | "eeuu" | "eua" | "united states of america" => "us",
        "uk" | "great britain" => "gb",
        "uae" => "ae",
        _ => "",
    };
    if !country.is_empty() {
        return is("country_code", country);
    }
    // (their names are the same in the other languages, or are found in English)
    STATES.iter().any(|(code, short, name)| *short == part && is("country_code", code) && is("admin1", name))
}
/// To compare names: small letters, without accents and points.
fn plain(s: &str) -> String {
    let one = |c: char| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    };
    s.trim().to_lowercase().chars().filter(|c| *c != '.').map(one).collect()
}
/// How the states of the United States and the provinces of Canada are written short.
const STATES: [(&str, &str, &str); 64] = [
    ("us", "al", "alabama"), ("us", "ak", "alaska"), ("us", "az", "arizona"), ("us", "ar", "arkansas"),
    ("us", "ca", "california"), ("us", "co", "colorado"), ("us", "ct", "connecticut"), ("us", "de", "delaware"),
    ("us", "dc", "district of columbia"), ("us", "fl", "florida"), ("us", "ga", "georgia"), ("us", "hi", "hawaii"),
    ("us", "id", "idaho"), ("us", "il", "illinois"), ("us", "in", "indiana"), ("us", "ia", "iowa"),
    ("us", "ks", "kansas"), ("us", "ky", "kentucky"), ("us", "la", "louisiana"), ("us", "me", "maine"),
    ("us", "md", "maryland"), ("us", "ma", "massachusetts"), ("us", "mi", "michigan"), ("us", "mn", "minnesota"),
    ("us", "ms", "mississippi"), ("us", "mo", "missouri"), ("us", "mt", "montana"), ("us", "ne", "nebraska"),
    ("us", "nv", "nevada"), ("us", "nh", "new hampshire"), ("us", "nj", "new jersey"), ("us", "nm", "new mexico"),
    ("us", "ny", "new york"), ("us", "nc", "north carolina"), ("us", "nd", "north dakota"), ("us", "oh", "ohio"),
    ("us", "ok", "oklahoma"), ("us", "or", "oregon"), ("us", "pa", "pennsylvania"), ("us", "ri", "rhode island"),
    ("us", "sc", "south carolina"), ("us", "sd", "south dakota"), ("us", "tn", "tennessee"), ("us", "tx", "texas"),
    ("us", "ut", "utah"), ("us", "vt", "vermont"), ("us", "va", "virginia"), ("us", "wa", "washington"),
    ("us", "wv", "west virginia"), ("us", "wi", "wisconsin"), ("us", "wy", "wyoming"), ("ca", "ab", "alberta"),
    ("ca", "bc", "british columbia"), ("ca", "mb", "manitoba"), ("ca", "nb", "new brunswick"), ("ca", "nl", "newfoundland and labrador"),
    ("ca", "ns", "nova scotia"), ("ca", "nt", "northwest territories"), ("ca", "nu", "nunavut"), ("ca", "on", "ontario"),
    ("ca", "pe", "prince edward island"), ("ca", "qc", "quebec"), ("ca", "sk", "saskatchewan"), ("ca", "yt", "yukon"),
];
fn parse(j: &Json, place: String) -> Option<Report> {
    let c = j.at("current");
    let n = |k: &str| c.num(k).map(|v| v as f32);
    let d = j.at("daily");
    let of = |k: &str, i: usize| match d.at(k).arr().get(i) {
        Some(Json::Num(v)) => Some(*v),
        _ => None,
    };
    let days = d.at("time").arr().iter().enumerate().filter_map(|(i, t)| Some(Day { name: weekday(t.as_str()?)?, code: of("weather_code", i)? as i64, high: of("temperature_2m_max", i)? as f32, low: of("temperature_2m_min", i)? as f32 })).collect();
    Some(Report { place, temperature: n("temperature_2m")?, feels: n("apparent_temperature")?, humidity: n("relative_humidity_2m")?, wind: n("wind_speed_10m")?, code: n("weather_code")? as i64, light: n("is_day")? > 0.5, days })
}
/// "2026-12-29" -> "Tue", in the language of the dates of Windows.
fn weekday(date: &str) -> Option<String> {
    let mut p = date.split('-').map(|v| v.parse::<u16>().ok());
    let t = win::SYSTEMTIME { year: p.next()??, month: p.next()??, day: p.next()??, hour: 12, ..Default::default() };
    Some(win::date_text(&t, "ddd"))
}

/// The codes of the World Meteorological Organization, in the groups that have a picture.
#[derive(Clone, Copy, PartialEq)]
enum Sky {
    Clear,
    Some,
    Clouds,
    Fog,
    Rain,
    Snow,
    Storm,
}
fn sky(code: i64) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, tr!("Clear sky")),
        1 => (Sky::Some, tr!("Mostly clear")),
        2 => (Sky::Some, tr!("Partly cloudy")),
        3 => (Sky::Clouds, tr!("Cloudy")),
        45 | 48 => (Sky::Fog, tr!("Fog")),
        51..=57 => (Sky::Rain, tr!("Drizzle")),
        61..=67 => (Sky::Rain, tr!("Rain")),
        71..=77 => (Sky::Snow, tr!("Snow")),
        80..=82 => (Sky::Rain, tr!("Showers")),
        85 | 86 => (Sky::Snow, tr!("Snow showers")),
        95..=99 => (Sky::Storm, tr!("Thunderstorm")),
        _ => (Sky::Clouds, tr!("Cloudy")),
    }
}

/// Inside the taskbar, 48 high as a taskbar is: the sky, how warm it is, and the most and the least of today.
pub fn strip(r: &Report) -> Canvas {
    let mut c = Canvas::new(100.0, 48.0);
    picture(&mut c, (22.0, 24.0), 0.62, r.code, r.light);
    let day = r.days.first();
    c.text([42.0, if day.is_some() { 6.0 } else { 14.0 }, 56.0, 20.0], &format!("{:.0}°", r.temperature), Font { size: 15.0, weight: 600, align: "left", color: "text" });
    if let Some(d) = day {
        c.text([42.0, 25.0, 56.0, 16.0], &format!("{:.0}° {:.0}°", d.high, d.low), Font { size: 11.0, weight: 400, align: "left", color: "dim" });
    }
    c
}
/// The same in words.
pub fn tip(r: &Report) -> String {
    format!("{}: {:.0}°, {}", r.place, r.temperature, sky(r.code).1)
}

/// Of a place whose weather isn't known.
fn state(report: Option<&Answer>) -> &'static str {
    match report {
        Some(Err(Fault::Unknown)) => tr!("No place with this name was found"),
        Some(Err(Fault::Failed(..))) => tr!("The weather can't be read now. It is tried again in a few minutes."),
        _ => tr!("Reading the weather..."),
    }
}
/// The tip on the taskbar while there is only the icon: why.
pub fn waiting_tip(place: &str, report: Option<&Answer>) -> String {
    if place.is_empty() { tr!("Which place? Type it in the settings of the plugin").into() } else { format!("{place}: {}", state(report)) }
}

/// `report`: None while it is asked for.
pub fn draw(w: &Widget, place: &str, metric: bool, report: Option<&Answer>) -> Canvas {
    let mut c = Canvas::new(250.0, 186.0).scale(w.size);
    let small = |align: &'static str| Font { size: 12.0, weight: 400, align, color: "dim" };
    let r = match report {
        _ if place.is_empty() => {
            sun(&mut c, (125.0, 56.0), 24.0);
            c.words([20.0, 96.0, 210.0, 40.0], tr!("Which place? Type it in the settings of the plugin"), Font { size: 13.0, weight: 400, align: "center", color: "text" });
            c.text([20.0, 144.0, 210.0, 24.0], tr!("Open the settings"), Font { size: 13.0, weight: 600, align: "center", color: "accent" });
            c.place("settings", [40.0, 142.0, 170.0, 28.0], true);
            return c;
        }
        Some(Ok(r)) => r,
        _ => {
            c.text([12.0, 10.0, 226.0, 20.0], place, Font { size: 14.0, weight: 600, align: "left", color: "text" });
            c.words([20.0, 60.0, 210.0, 60.0], state(report), Font { size: 13.0, weight: 400, align: "center", color: "dim" });
            if let Some(why) = report.and_then(|r| r.as_ref().err()?.reason()) {
                c.words([20.0, 128.0, 210.0, 40.0], &why, Font { size: 11.0, weight: 400, align: "center", color: "dim" });
            }
            return c;
        }
    };
    let (_, name) = sky(r.code);
    // (the buttons of the widget are at the right)
    c.text([12.0, 8.0, 170.0, 20.0], &r.place, Font { size: 14.0, weight: 600, align: "left", color: "text" });
    picture(&mut c, (46.0, 64.0), 1.0, r.code, r.light);
    c.text([86.0, 32.0, 86.0, 44.0], &format!("{:.0}°", r.temperature), Font { size: 38.0, weight: 300, align: "left", color: "text" });
    c.text([86.0, 76.0, 156.0, 18.0], name, Font { size: 13.0, weight: 400, align: "left", color: "text" });
    let unit = if metric { "km/h" } else { "mph" };
    for (i, t) in [tf!("Feels like {0}°", format!("{:.0}", r.feels)), format!("{:.0} {unit}", r.wind), format!("{:.0}%", r.humidity)].iter().enumerate() {
        c.text([150.0, 32.0 + i as f32 * 15.0, 90.0, 15.0], t, Font { size: 11.0, ..small("right") });
    }
    c.line(&[(12.0, 102.0), (238.0, 102.0)], 1.0, "border");
    let n = r.days.len().max(1) as f32;
    for (i, d) in r.days.iter().enumerate() {
        let (l, cw) = (8.0 + i as f32 * 234.0 / n, 234.0 / n);
        c.text([l, 106.0, cw, 16.0], &d.name, small("center"));
        picture(&mut c, (l + cw / 2.0, 135.0), 0.42, d.code, true);
        c.text([l, 151.0, cw, 16.0], &format!("{:.0}° {:.0}°", d.high, d.low), Font { size: 11.0, weight: 400, align: "center", color: "text" });
    }
    c.text([12.0, 169.0, 226.0, 13.0], "Open-Meteo.com", Font { size: 9.0, ..small("right") });
    c.place("site", [160.0, 168.0, 80.0, 16.0], false);
    c
}

// ---- the pictures, some 60 units wide

fn sun(c: &mut Canvas, (x, y): (f32, f32), r: f32) {
    for i in 0..8 {
        let (s, o) = (i as f32 / 8.0 * std::f32::consts::TAU).sin_cos();
        c.line(&[(x + r * 0.78 * s, y - r * 0.78 * o), (x + r * 1.06 * s, y - r * 1.06 * o)], r * 0.13, "#F5A623");
    }
    c.disc((x, y), r * 0.6, "#FFC93C");
}
fn moon(c: &mut Canvas, (x, y): (f32, f32), r: f32) {
    c.disc((x, y), r * 0.8, "#D9DEEA");
    for (dx, dy, q) in [(-0.3, -0.2, 0.17), (0.25, 0.25, 0.22), (0.2, -0.4, 0.1)] {
        c.disc((x + dx * r, y + dy * r), q * r, "#B4BCCE");
    }
}
fn cloud(c: &mut Canvas, (x, y): (f32, f32), k: f32, color: &str) {
    for (dx, dy, r) in [(-13.0, 3.0, 9.0), (-2.0, -5.0, 13.0), (12.0, 1.0, 10.0)] {
        c.disc((x + dx * k, y + dy * k), r * k, color);
    }
    c.fill([x - 22.0 * k, y + 1.0 * k, 44.0 * k, 11.0 * k], 5.5 * k, color);
}
fn picture(c: &mut Canvas, (x, y): (f32, f32), k: f32, code: i64, light: bool) {
    let star = |c: &mut Canvas, at: (f32, f32), r: f32| if light { sun(c, at, r) } else { moon(c, at, r) };
    let (white, gray) = ("#AFC1D3", "#8496A9");
    let up = (x, y - 8.0 * k);
    match sky(code).0 {
        Sky::Clear => star(c, (x, y), 26.0 * k),
        Sky::Some => {
            star(c, (x + 9.0 * k, y - 9.0 * k), 19.0 * k);
            cloud(c, (x - 4.0 * k, y + 6.0 * k), k, white);
        }
        Sky::Clouds => {
            cloud(c, (x + 9.0 * k, y - 7.0 * k), 0.75 * k, gray);
            cloud(c, (x - 3.0 * k, y + 4.0 * k), k, white);
        }
        Sky::Fog => {
            cloud(c, up, k, white);
            for i in 0..3 {
                let (l, t) = (x + (i as f32 * 5.0 - 22.0) * k, y + (10.0 + i as f32 * 7.0) * k);
                c.line(&[(l, t), (l + 34.0 * k, t)], 3.0 * k, gray);
            }
        }
        Sky::Rain => {
            cloud(c, up, k, gray);
            for i in 0..4 {
                let (l, t) = (x + (i as f32 * 10.0 - 13.0) * k, y + (9.0 + (i % 2) as f32 * 5.0) * k);
                c.line(&[(l, t), (l - 4.0 * k, t + 9.0 * k)], 2.8 * k, "#3E9BEA");
            }
        }
        Sky::Snow => {
            cloud(c, up, k, white);
            for i in 0..5 {
                c.disc((x + (i as f32 * 9.0 - 18.0) * k, y + (12.0 + (i % 2) as f32 * 8.0) * k), 2.6 * k, "#7CC4F2");
            }
        }
        Sky::Storm => {
            cloud(c, up, k, gray);
            let p = |a: f32, b: f32| (x + a * k, y + b * k);
            c.poly(&[p(2.0, 4.0), p(-8.0, 16.0), p(-1.0, 16.0), p(-4.0, 27.0), p(9.0, 12.0), p(2.0, 12.0), p(6.0, 4.0)], "#FFC93C");
        }
    }
}

pub fn menu(w: &Widget, places: &[String]) -> Vec<Opt> {
    let mut v: Vec<Opt> = vec![];
    if places.len() > 1 {
        v.extend(places.iter().enumerate().map(|(i, p)| Opt::new(&format!("place:{p}"), p).on(*p == w.place || i == 0 && !places.contains(&w.place))));
        v.push(Opt::line());
    }
    v.push(Opt::new("refresh", tr!("Read it again")));
    v.push(Opt::new("settings", tr!("Places and units...")));
    v
}
