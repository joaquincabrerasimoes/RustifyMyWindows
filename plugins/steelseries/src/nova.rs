//! The base station of an Arctis Nova Pro Wireless. Reports have 64 bytes: `06 <command> <values>`. Three commands ask,
//! and are answered with their own number; the others change something at once, until the base station loses its power:
//! 09 makes it stay.

use crate::gear::{self, choice, Fail, Gear, Rgb};
use crate::hid::{self, Dev};
use crate::panel::{Canvas, Content, Font, Item, Opt, Slider, What};
use std::time::{Duration, Instant};

const MAKER: u16 = 0x1038;
const MODELS: [u16; 2] = [0x12E0, 0x12E5];
const PAGE: u16 = 0xFFC0;

const SAVE: u8 = 0x09;
const ASK_SOUND: u8 = 0x20;
const MIC_GAIN: u8 = 0x27;
const PRESET: u8 = 0x2E;
const BANDS: u8 = 0x33;
const MIC_VOLUME: u8 = 0x37;
const SIDETONE: u8 = 0x39;
const LINE_OUT: u8 = 0x43;
const MIX: u8 = 0x47;
const ASK_SCREEN: u8 = 0x80;
const DIM: u8 = 0x83;
const SCREEN: u8 = 0x85;
const HOME: u8 = 0x89;
const ASK_RADIO: u8 = 0xB0;
const BLUETOOTH: u8 = 0xB2;
const CALL: u8 = 0xB3;
const MIC_LIGHT: u8 = 0xBF;
const TURN_OFF: u8 = 0xC1;
const RADIO: u8 = 0xC3;

/// The number of the user's own equalizer. (5 to 18 are the ones of games.)
const CUSTOM: u8 = 4;
const PRESETS: [&str; 5] = ["Flat", "Bass boost", "Focus", "Smiley", "Custom"];
const TIMES: [u8; 7] = [0, 1, 5, 10, 15, 30, 60];
const HZ: [&str; 10] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
/// dB up and down.
const RANGE: i32 = 10;

fn time(i: usize) -> String {
    match TIMES[i] {
        0 => tr!("Never").into(),
        n => tn!(n, "{0} minute", "{0} minutes", n),
    }
}

#[derive(Clone, Default)]
struct State {
    preset: u8,
    /// Half decibels.
    bands: [i32; 10],
    mic_gain: bool,
    mic_volume: u8,
    sidetone: u8,
    line_out: u8,
    /// Game and chat, line in, microphone: what the line out gets.
    mix: [u8; 3],
    dim: u8,
    screen: u8,
    home: u8,
    bluetooth: bool,
    call: u8,
    /// Percent of the battery in the headset, and of the one in the base station.
    batteries: [u8; 2],
    on: bool,
    charging: bool,
    /// The base station doesn't tell these: only what was chosen here.
    mic_light: Option<u8>,
    turn_off: Option<u8>,
    radio: Option<u8>,
}

#[derive(Default)]
pub struct Nova {
    dev: Option<Dev>,
    now: State,
    /// Changed, and not made to stay.
    unsaved: bool,
    sent: Option<Instant>,
}

fn eighths(v: u8) -> u8 {
    (v.min(8) as f32 * 12.5).round() as u8
}

impl Nova {
    fn send(&mut self, data: &[u8]) -> Result<(), Fail> {
        let mut m = vec![6u8];
        m.extend_from_slice(data);
        if !self.dev.as_ref().is_some_and(|d| d.write(&m)) {
            self.dev = None;
            return Err(Fail::Gone);
        }
        Ok(())
    }
    fn change(&mut self, data: &[u8]) -> Result<(), Fail> {
        self.send(data)?;
        self.unsaved = true;
        self.sent = Some(Instant::now());
        Ok(())
    }
    /// `answers`: how many to wait for. The first about the radio can be an old one.
    fn ask(&mut self, what: u8, answers: usize) -> Result<Vec<u8>, Fail> {
        if let Some(d) = &self.dev {
            d.flush();
        }
        self.send(&[what])?;
        let d = self.dev.as_ref().ok_or(Fail::Gone)?;
        let (mut last, mut n) = (None, 0);
        // (it also sends what happens on it, such as the volume wheel)
        for _ in 0..8 {
            let Some(r) = d.read(if last.is_some() { 120 } else { 400 }) else { break };
            if r.len() >= 27 && r[1] == what {
                last = Some(r);
                n += 1;
                if n == answers {
                    break;
                }
            }
        }
        last.ok_or(Fail::Silent)
    }
    fn send_bands(&mut self) -> Result<(), Fail> {
        // (only its own equalizer can be changed)
        if self.now.preset != CUSTOM {
            self.change(&[PRESET, CUSTOM])?;
            self.now.preset = CUSTOM;
        }
        let mut m = vec![BANDS];
        m.extend(self.now.bands.iter().map(|b| (b + 2 * RANGE) as u8));
        self.change(&m)
    }
}

impl Gear for Nova {
    fn read(&mut self, _all: bool) -> Result<(), Fail> {
        // (it takes a moment to tell what was just changed)
        if self.sent.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return Ok(());
        }
        if self.dev.is_none() {
            let list = hid::list(&[MAKER]);
            let c = list.iter().find(|c| MODELS.contains(&c.pid) && c.page == PAGE && c.output >= 64 && c.input >= 64).ok_or(Fail::Gone)?;
            self.dev = Some(Dev::open(c).ok_or(Fail::Gone)?);
            self.unsaved = false;
            self.now = State::default();
        }
        let a = self.ask(ASK_SOUND, 1)?;
        let u = self.ask(ASK_SCREEN, 1)?;
        let w = self.ask(ASK_RADIO, 2)?;
        let s = &mut self.now;
        s.mic_gain = a[4] == 2;
        s.preset = a[6];
        for (b, v) in s.bands.iter_mut().zip(&a[7..17]) {
            *b = (*v as i32 - 2 * RANGE).clamp(-2 * RANGE, 2 * RANGE);
        }
        (s.mic_volume, s.sidetone, s.line_out) = (a[17], a[18], a[19]);
        s.mix = [a[22], a[24], a[25]];
        (s.dim, s.screen, s.home) = (u[2], u[3], u[5]);
        (s.bluetooth, s.call) = (w[2] != 0, w[3]);
        s.batteries = [eighths(w[6]), eighths(w[7])];
        (s.on, s.charging) = (matches!(w[15], 2 | 8), w[15] == 2);
        Ok(())
    }
    fn there(&self) -> bool {
        self.dev.is_some()
    }
    fn missing(&self) -> String {
        tr!("Connect the base station of an Arctis Nova Pro Wireless. Other devices of SteelSeries aren't supported yet.").into()
    }
    fn every(&self) -> Option<Duration> {
        self.dev.is_some().then_some(Duration::from_secs(5))
    }
    fn state(&self) -> String {
        let [headset, spare] = self.now.batteries;
        match (self.dev.is_some(), self.now.on) {
            (false, _) => String::new(),
            (_, true) => tf!("Headset {0}%, spare battery {1}%", headset, spare),
            _ => tf!("Headset off, spare battery {0}%", spare),
        }
    }
    fn color(&self) -> Option<Rgb> {
        None
    }
    fn set_color(&mut self, _: Rgb) -> Result<(), Fail> {
        Ok(())
    }

    fn act(&mut self, item: &str, what: &What) -> Result<(), Fail> {
        // (what is sent is kept in the range of each command)
        let id = match what {
            What::Choose(id) | What::Toggle(id, _) => id.parse::<u8>().unwrap_or(0),
            What::Slide(v) => v.round().clamp(0.0, 100.0) as u8,
            _ => 0,
        };
        match (item, what) {
            (i, What::Click) if i.starts_with("eq:") => {
                let mut p = i[3..].split(':');
                let band: usize = p.next().and_then(|v| v.parse().ok()).filter(|b| *b < 10).ok_or(Fail::Refused)?;
                let db: i32 = p.next().and_then(|v| v.parse().ok()).ok_or(Fail::Refused)?;
                self.now.bands[band] = 2 * db.clamp(-RANGE, RANGE);
                self.send_bands()?;
            }
            ("flat", What::Click) => {
                self.now.bands = [0; 10];
                self.send_bands()?;
            }
            ("preset", What::Choose(_)) => {
                let p = id.min(CUSTOM);
                self.change(&[PRESET, p])?;
                self.now.preset = p;
                // (the line of this one: once it has changed)
                std::thread::sleep(Duration::from_millis(150));
                self.sent = None;
                return self.read(false);
            }
            ("gain", What::Toggle(..)) => {
                self.now.mic_gain = id == 2;
                self.change(&[MIC_GAIN, id.clamp(1, 2)])?;
            }
            ("mic", What::Slide(_)) => {
                self.now.mic_volume = id.clamp(1, 10);
                self.change(&[MIC_VOLUME, self.now.mic_volume])?;
            }
            ("sidetone", What::Toggle(..)) => {
                self.now.sidetone = id.min(3);
                self.change(&[SIDETONE, self.now.sidetone])?;
            }
            ("line", What::Toggle(..)) => {
                self.now.line_out = id.clamp(1, 2);
                self.change(&[LINE_OUT, self.now.line_out])?;
            }
            ("mix0" | "mix1" | "mix2", What::Slide(_)) => {
                self.now.mix[(item.as_bytes()[3] - b'0') as usize] = id;
                let [main, line, mic] = self.now.mix;
                self.change(&[MIX, main, 0, line, mic])?;
            }
            ("screen", What::Slide(_)) => {
                self.now.screen = id.clamp(1, 10);
                self.change(&[SCREEN, self.now.screen])?;
            }
            ("dim", What::Choose(_)) => {
                self.now.dim = id.min(6);
                self.change(&[DIM, self.now.dim])?;
            }
            ("home", What::Toggle(..)) => {
                self.now.home = id.min(1);
                self.change(&[HOME, self.now.home])?;
            }
            ("light", What::Choose(_)) => {
                self.now.mic_light = Some(id.clamp(1, 10));
                self.change(&[MIC_LIGHT, id.clamp(1, 10)])?;
            }
            ("off", What::Choose(_)) => {
                self.now.turn_off = Some(id.min(6));
                self.change(&[TURN_OFF, id.min(6)])?;
            }
            ("radio", What::Choose(_)) => {
                self.now.radio = Some(id.min(1));
                self.change(&[RADIO, id.min(1)])?;
            }
            ("bluetooth", What::Toggle(_, on)) => {
                self.now.bluetooth = *on;
                self.change(&[BLUETOOTH, *on as u8])?;
            }
            ("call", What::Choose(_)) => {
                self.now.call = id.min(2);
                self.change(&[CALL, self.now.call])?;
            }
            ("save", What::Link) => {
                self.send(&[SAVE])?;
                self.unsaved = false;
            }
            _ => {}
        }
        Ok(())
    }

    fn show(&self, c: Content) -> Content {
        show(c, &self.now, self.unsaved)
    }
}

fn show(mut c: Content, s: &State, unsaved: bool) -> Content {
    if unsaved {
        c = c.badge(tr!("Not saved"));
    }
    let list = |v: &[&'static str], from: usize| v.iter().enumerate().map(|(i, t)| ((i + from).to_string(), t.to_string())).collect::<Vec<_>>();
    let menu = |v: Vec<(String, String)>| v.iter().map(|(id, t)| Opt::new(id, t)).collect::<Vec<_>>();
    let untold = tr!("The base station doesn't say what it is now.");
    let known = |v: Option<u8>, text: &dyn Fn(usize) -> String| v.map_or((tr!("Choose…").to_string(), String::new()), |v| (text(v as usize), v.to_string()));

    let preset = PRESETS.get(s.preset as usize).map_or(tr!("Of a game"), |p| crate::i18n::tr(p));
    let presets: Vec<(String, String)> = PRESETS.iter().enumerate().map(|(i, p)| (i.to_string(), crate::i18n::tr(p).to_string())).collect();
    let mut eq = vec![Item::new("preset", tr!("Preset")).menu(preset, "presets", &s.preset.to_string())];
    if s.bands.iter().any(|b| *b != 0) {
        eq.push(Item::new("flat", tr!("Make my own one flat")).glyph("E7A7").click());
    }

    let sides = [tr!("Off"), tr!("Low"), tr!("Medium"), tr!("High")];
    let mic = vec![
        Item::new("mic", tr!("Volume")).glyph("E720").slider(Slider::new(s.mic_volume as f32, 1.0, 10.0, 1.0, "")),
        Item::new("gain", tr!("Gain")).toggles(choice(list(&[tr!("Low"), tr!("High")], 1), if s.mic_gain { "2" } else { "1" })),
        Item::new("sidetone", tr!("Hear yourself")).toggles(choice(list(&sides, 0), &s.sidetone.to_string())),
        {
            let (text, id) = known(s.mic_light, &|v| v.to_string());
            Item::new("light", tr!("Light when it is muted")).detail(untold).menu(&text, "levels", &id)
        },
    ];

    let mut line = vec![Item::new("line", tr!("It plays")).toggles(choice(list(&[tr!("What you hear"), tr!("A mix of its own")], 1), &s.line_out.to_string()))];
    if s.line_out == 2 {
        for (i, name) in [tr!("Game and chat"), tr!("Line in"), tr!("Microphone")].iter().enumerate() {
            line.push(Item::new(&format!("mix{i}"), name).slider(Slider::percent(s.mix[i].min(100) as f32)));
        }
    }

    let radios = [tr!("Fast"), tr!("Far")];
    let calls = [tr!("Nothing"), tr!("The game is quieter"), tr!("The game is muted")];
    let (off, off_id) = known(s.turn_off, &|v| time(v.min(6)));
    let (radio, radio_id) = known(s.radio, &|v| radios[v.min(1)].to_string());
    let wireless = vec![
        Item::new("off", tr!("Turn off after")).detail(untold).menu(&off, "times", &off_id),
        Item::new("radio", tr!("Wireless")).detail(untold).menu(&radio, "radios", &radio_id),
        Item::new("bluetooth", tr!("Bluetooth on when it turns on")).toggles(vec![("on".into(), if s.bluetooth { tr!("Yes") } else { tr!("No") }.into(), s.bluetooth)]),
        Item::new("call", tr!("In a Bluetooth call")).menu(calls[s.call.min(2) as usize], "calls", &s.call.to_string()),
    ];
    let screen = vec![
        Item::new("screen", tr!("Brightness")).glyph("E706").slider(Slider::new(s.screen as f32, 1.0, 10.0, 1.0, "")),
        Item::new("dim", tr!("Dim it after")).menu(&time(s.dim.min(6) as usize), "times", &s.dim.to_string()),
        Item::new("home", tr!("It shows")).toggles(choice(list(&[tr!("Everything"), tr!("Little")], 0), &s.home.to_string())),
    ];
    let times = (0..TIMES.len()).map(|i| (i.to_string(), time(i))).collect();
    let levels = (1..=10).map(|i: u8| (i.to_string(), i.to_string())).collect();
    c = c
        .canvas(picture(s))
        .section(tr!("Equalizer"), eq)
        .column()
        .section(tr!("Microphone"), mic)
        .section(tr!("Line out"), line)
        .column()
        .section(tr!("Headset"), wireless)
        .section(tr!("Screen of the base station"), screen)
        .menu("presets", menu(presets))
        .menu("times", menu(times))
        .menu("levels", menu(levels))
        .menu("radios", menu(list(&radios, 0)))
        .menu("calls", menu(list(&calls, 0)));
    if unsaved {
        c = c.link("save", tr!("Save on the base station"));
    }
    c.link("again", tr!("Read again"))
}

/// Both batteries, and the equalizer: a click puts the band there.
fn picture(s: &State) -> Canvas {
    const TOP: f32 = 62.0;
    const STEP: f32 = 6.0;
    let mut c = Canvas::new(gear::WIDTH, 214.0);
    let state = if !s.on { tr!("Off") } else if s.charging { tr!("Charging") } else { tr!("On") };
    let spare = if s.batteries[1] < 100 { tr!("Charging") } else { tr!("Full") };
    for (i, (name, more, on)) in [(tr!("Headset"), state, s.on), (tr!("Spare battery"), spare, true)].into_iter().enumerate() {
        let x = i as f32 * 172.0;
        let p = s.batteries[i];
        c.fill([x, 2.0, 164.0, 46.0], 6.0, "card");
        let text = if on { format!("{p}%") } else { "–".into() };
        c.text([x + 10.0, 5.0, 100.0, 18.0], name, Font { size: 13.0, weight: 600, align: "left", color: "text" });
        c.text([x + 10.0, 22.0, 100.0, 16.0], more, Font { size: 11.0, weight: 400, align: "left", color: "dim" });
        c.text([x + 94.0, 8.0, 60.0, 26.0], &text, Font { size: 18.0, weight: 600, align: "right", color: "text" });
        c.fill([x + 10.0, 40.0, 144.0, 3.0], 1.5, "text/15");
        if on && p > 0 {
            c.fill([x + 10.0, 40.0, 144.0 * p as f32 / 100.0, 3.0], 1.5, if p <= 25 { "danger" } else { "accent" });
        }
    }
    let y = |half: i32| TOP + (2 * RANGE - half) as f32 * STEP / 2.0 + STEP / 2.0;
    let x = |band: usize| 38.0 + band as f32 * 31.0;
    let small = |align| Font { size: 10.0, weight: 400, align, color: "dim" };
    for db in [-RANGE, 0, RANGE] {
        c.line(&[(26.0, y(2 * db)), (gear::WIDTH - 6.0, y(2 * db))], 1.0, if db == 0 { "text/25" } else { "text/10" });
        c.text([0.0, y(2 * db) - 7.0, 21.0, 14.0], &if db > 0 { format!("+{db}") } else { db.to_string() }, small("right"));
    }
    let points: Vec<(f32, f32)> = s.bands.iter().enumerate().map(|(i, b)| (x(i), y(*b))).collect();
    c.line(&points, 2.0, "accent");
    for (i, p) in points.iter().enumerate() {
        c.disc(*p, 4.5, "accent");
        c.text([p.0 - 16.0, y(-2 * RANGE) + 7.0, 32.0, 14.0], HZ[i], small("center"));
        for db in -RANGE..=RANGE {
            c.place(&format!("eq:{i}:{db}"), [p.0 - 14.0, y(2 * db) - STEP / 2.0, 28.0, STEP], true);
        }
    }
    c
}

/// A made-up one, to look at.
pub fn sample() -> Content {
    let s = State { preset: CUSTOM, bands: [8, 6, 3, 0, -2, -4, 0, 4, 6, 5], mic_volume: 8, sidetone: 1, line_out: 2, mix: [100, 60, 80], dim: 3, screen: 7, batteries: [88, 100], on: true, call: 1, turn_off: Some(5), ..State::default() };
    show(Content::new("SteelSeries").grid(), &s, true)
}
