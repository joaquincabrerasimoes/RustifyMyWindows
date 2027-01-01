//! What the panel shows of the interface, and what it changes. The interface keeps each change by itself.

use crate::driver::Driver;
use crate::gear::{self, choice, Fail, Gear, Rgb};
use crate::panel::{Canvas, Content, Font, Item, Slider, What};
use crate::schema::{Map, Member};
use std::time::Duration;

const GAIN: &str = "preampInputGain";
const INSTRUMENT: &str = "instInput";
const AIR: &str = "inputAir";
const PHANTOM: &str = "enablePhantomPower";
const SAFE: &str = "clipSafe";
const AUTO: &str = "autogainInProgress";
const AUTO_ENDED: &str = "autogainExitStatus";
const LINK: &str = "inputChannelsLink";
const DIRECT: &str = "directMonitoring";
const BRIGHT: &str = "brightness";
const VOLUME: &str = "outputVol";
const LOW_POWER: &str = "inLowVoltageState";
const CHANNEL: &str = "parameterChannel";
const VALUE: &str = "parameterValue";
/// All that is read.
const READ: [&str; 12] = [GAIN, INSTRUMENT, AIR, PHANTOM, SAFE, AUTO, AUTO_ENDED, LINK, DIRECT, BRIGHT, VOLUME, LOW_POWER];
/// All that is ever changed, and what is said after it; when an interface says that it is another number, it isn't touched.
/// (Which input is selected is left out on purpose: changing it hangs the interface.)
const CHANGED: [(&str, &[u32]); 9] = [(GAIN, &[12]), (INSTRUMENT, &[13]), (AIR, &[15]), (PHANTOM, &[11]), (SAFE, &[14]), (AUTO, &[10]), (LINK, &[17, 18]), (DIRECT, &[16]), (BRIGHT, &[36, 37])];
const SELECTED: &str = "selectedInput";
const MOST_GAIN: i32 = 70;

/// Which of each list belongs to an input. None: it doesn't have it.
#[derive(Clone, Copy)]
struct Input {
    gain: Option<usize>,
    instrument: Option<usize>,
    air: Option<usize>,
    phantom: Option<usize>,
    safe: Option<usize>,
}
struct Model {
    name: &'static str,
    inputs: [Input; 2],
    /// What the direct monitor can be: 0 none, 1 on or off, 2 mono or stereo too.
    direct: i32,
    /// Its volume and the one of the headphones, in the list of the outputs.
    volumes: Option<[usize; 2]>,
}
fn model(pid: u16) -> Model {
    let whole = |i: usize, phantom: usize| Input { gain: Some(i), instrument: Some(i), air: Some(i), phantom: Some(phantom), safe: Some(i) };
    match pid {
        // (its first input is the one for instruments, the second the microphone; their gain is only a knob)
        0x8218 => Model {
            name: "Scarlett Solo",
            inputs: [Input { gain: None, instrument: Some(0), air: None, phantom: None, safe: None }, Input { gain: None, instrument: None, air: Some(1), phantom: Some(1), safe: None }],
            direct: 1,
            volumes: None,
        },
        // (one 48V for both)
        0x8219 => Model { name: "Scarlett 2i2", inputs: [whole(0, 0), whole(1, 0)], direct: 2, volumes: None },
        _ => Model { name: "Scarlett 4i4", inputs: [whole(0, 0), whole(1, 1)], direct: 0, volumes: Some([0, 4]) },
    }
}

/// What the interface has: each setting, with its values.
#[derive(Clone, Default)]
struct State(Vec<(&'static str, Vec<i32>)>);
impl State {
    fn get(&self, name: &str, i: usize) -> Option<i32> {
        self.0.iter().find(|s| s.0 == name)?.1.get(i).copied()
    }
    fn on(&self, name: &str, i: usize) -> bool {
        self.get(name, i).is_some_and(|v| v != 0)
    }
    fn tuning(&self) -> bool {
        self.on(AUTO, 0) || self.on(AUTO, 1)
    }
}
/// These say 2 and 3 for on and off while they switch: the sound is silent for a moment, or it would crack.
fn quiet(name: &str) -> bool {
    matches!(name, PHANTOM | INSTRUMENT)
}

struct Device {
    driver: Driver,
    map: Map,
    /// How many levels it measures; 0: they couldn't be read.
    meters: u16,
}
impl Device {
    fn open() -> Result<Device, Fail> {
        let driver = Driver::open()?;
        let map = Map::read(&driver.map()?).ok_or(Fail::Refused)?;
        let meters = driver.meters().unwrap_or(0);
        Ok(Device { driver, map, meters })
    }
    fn read(&self) -> Result<State, Fail> {
        let list: Vec<(&'static str, &Member)> = READ.iter().filter_map(|n| Some((*n, self.map.get(n)?))).filter(|m| m.1.n <= 32 && m.1.size <= 4).collect();
        let start = list.iter().map(|m| m.1.at).min().ok_or(Fail::Refused)?;
        let end = list.iter().map(|m| m.1.at + m.1.size * m.1.n).max().unwrap_or(start);
        if end - start > 4096 {
            return Err(Fail::Refused);
        }
        let data = self.driver.read(start, end - start)?;
        let value = |m: &Member, i: usize| {
            let b = data.get(m.at - start + i * m.size..)?.get(..m.size)?;
            Some(match (b, m.signed) {
                ([a], true) => *a as i8 as i32,
                ([a, b], true) => i16::from_le_bytes([*a, *b]) as i32,
                _ => b.iter().rev().fold(0i32, |v, b| v << 8 | *b as i32),
            })
        };
        let all = |name: &str, m: &Member| -> Vec<i32> { (0..m.n).filter_map(|i| value(m, i)).map(|v| if quiet(name) { (v ^ (v >> 1)) & 1 } else { v }).collect() };
        Ok(State(list.iter().map(|(n, m)| (*n, all(n, m))).collect()))
    }
    /// How a setting is changed: where the number of the input goes, where the value, and what is said then.
    fn way(&self, name: &str, i: usize) -> Option<(usize, usize, u32)> {
        let m = self.map.get(name).filter(|m| m.buffered && m.size == 1 && i < m.n)?;
        let event = m.event.filter(|e| CHANGED.iter().any(|c| c.0 == name && c.1.contains(e)))?;
        if self.map.get(SELECTED).is_some_and(|s| s.event == Some(event)) {
            return None;
        }
        let one = |name: &str| self.map.get(name).filter(|m| m.size == 1 && m.n == 1).map(|m| m.at);
        Some((one(CHANNEL)?, one(VALUE)?, event))
    }
    fn set(&self, name: &str, i: usize, value: i32) -> Result<(), Fail> {
        let (channel, place, event) = self.way(name, i).ok_or(Fail::Refused)?;
        let sent = if quiet(name) { if value != 0 { 2 } else { 3 } } else { u8::try_from(value).map_err(|_| Fail::Refused)? };
        self.driver.write(channel, i as u8)?;
        self.driver.write(place, sent)?;
        self.driver.notify(event)
    }
}

#[derive(Default)]
pub struct Scarlett {
    dev: Option<Device>,
    pid: u16,
    now: State,
    rate: u32,
}

impl Scarlett {
    /// Whether it can be changed: the panel shows only what can.
    fn can(&self, name: &str, i: Option<usize>) -> Option<usize> {
        let i = i.filter(|i| self.now.get(name, *i).is_some())?;
        // (a made-up one has no device)
        self.dev.as_ref().is_none_or(|d| d.way(name, i).is_some()).then_some(i)
    }
    fn set(&mut self, name: &str, i: usize, value: i32) -> Result<(), Fail> {
        // (it doesn't take anything else while it listens)
        if self.now.tuning() && name != AUTO {
            return Err(Fail::Refused);
        }
        let d = self.dev.as_ref().ok_or(Fail::Gone)?;
        d.set(name, i, value)?;
        // (it says yes to everything: only reading it again tells, a moment later)
        for wait in [0, 40, 120] {
            std::thread::sleep(Duration::from_millis(wait));
            self.now = d.read()?;
            if self.now.get(name, i) == Some(value) {
                return Ok(());
            }
        }
        Err(Fail::Different)
    }
}

impl Gear for Scarlett {
    fn read(&mut self, all: bool) -> Result<(), Fail> {
        if let Some(d) = self.dev.as_ref().filter(|_| !all) {
            if let Ok(s) = d.read() {
                self.now = s;
                self.rate = d.driver.rate().unwrap_or(0);
                return Ok(());
            }
        }
        // (unplugged, or the PC slept: from the start)
        self.dev = None;
        let d = Device::open()?;
        self.now = d.read()?;
        self.rate = d.driver.rate().unwrap_or(0);
        self.pid = d.driver.model;
        self.dev = Some(d);
        Ok(())
    }
    fn there(&self) -> bool {
        self.dev.is_some()
    }
    fn missing(&self) -> String {
        tr!("Connect a Scarlett Solo, 2i2 or 4i4 of the 4th generation, with Focusrite's driver installed. Other interfaces aren't supported yet.").into()
    }
    fn every(&self) -> Option<Duration> {
        // (its own knobs and buttons change it too)
        self.dev.is_some().then_some(Duration::from_millis(if self.now.tuning() { 400 } else { 1000 }))
    }
    fn meters(&self) -> bool {
        // (the level is drawn in the slider of the gain, which a Solo doesn't have)
        self.dev.as_ref().is_some_and(|d| d.meters > 0) && model(self.pid).inputs.iter().any(|i| i.gain.is_some())
    }
    fn levels(&mut self) -> Vec<(String, f32)> {
        let Some(d) = &mut self.dev else { return vec![] };
        match d.driver.levels(d.meters) {
            Ok(v) => v.iter().take(2).enumerate().map(|(i, v)| (format!("gain:{i}"), scale(*v))).collect(),
            Err(_) => {
                // (not twenty times a second: until it is read again from the start)
                d.meters = 0;
                vec![]
            }
        }
    }
    fn color(&self) -> Option<Rgb> {
        None
    }
    fn set_color(&mut self, _: Rgb) -> Result<(), Fail> {
        Err(Fail::Refused)
    }
    fn state(&self) -> String {
        if self.dev.is_some() { model(self.pid).name.into() } else { String::new() }
    }

    fn act(&mut self, item: &str, what: &What) -> Result<(), Fail> {
        let (item, i) = match item.split_once(':') {
            Some((a, n)) => (a, n.parse::<usize>().ok().filter(|n| *n < 2).ok_or(Fail::Refused)?),
            None => (item, 0),
        };
        let input = model(self.pid).inputs[i];
        let at = |x: Option<usize>| x.ok_or(Fail::Refused);
        match (item, what) {
            ("gain", What::Slide(v)) => self.set(GAIN, at(input.gain)?, (v.round() as i32).clamp(0, MOST_GAIN)),
            ("switch", What::Toggle(id, on)) => {
                let (name, x) = match id.as_str() {
                    "48v" => (PHANTOM, input.phantom),
                    "instrument" => (INSTRUMENT, input.instrument),
                    _ => (SAFE, input.safe),
                };
                self.set(name, at(x)?, *on as i32)
            }
            ("air", What::Toggle(id, _)) => self.set(AIR, at(input.air)?, id.parse::<i32>().ok().filter(|v| (0..=2).contains(v)).ok_or(Fail::Refused)?),
            ("auto", What::Click) => {
                let x = at(input.gain)?;
                let on = !self.now.on(AUTO, x);
                self.set(AUTO, x, on as i32)
            }
            ("link", What::Toggle(_, on)) => self.set(LINK, 0, *on as i32),
            ("direct", What::Toggle(id, _)) => {
                let most = model(self.pid).direct;
                self.set(DIRECT, 0, id.parse::<i32>().ok().filter(|v| (0..=most).contains(v)).ok_or(Fail::Refused)?)
            }
            ("bright", What::Toggle(id, _)) => self.set(BRIGHT, 0, id.parse::<i32>().ok().filter(|v| (0..=2).contains(v)).ok_or(Fail::Refused)?),
            _ => Ok(()),
        }
    }

    fn show(&self, c: Content) -> Content {
        show(c, self)
    }
}

/// 0..4095, for the meter: from -60 dB to 0.
fn scale(v: u32) -> f32 {
    if v == 0 { 0.0 } else { ((20.0 * (v as f32 / 4095.0).log10() + 60.0) / 60.0).clamp(0.0, 1.0) }
}
/// How the last time ended.
fn ended(v: i32) -> &'static str {
    match v {
        0 | 1 => tr!("Speak or play as loud as you will, for ten seconds."),
        2 => tr!("Done, with the least gain there is: it is very loud."),
        3 => tr!("It was too quiet. Speak or play louder."),
        4 => tr!("Done, with the most gain there is: it is quiet."),
        5 => tr!("It was too loud even so."),
        _ => tr!("It was stopped."),
    }
}

fn show(mut c: Content, s: &Scarlett) -> Content {
    let m = model(s.pid);
    let now = &s.now;
    c = c.canvas(picture(s, &m));
    if now.on(LOW_POWER, 0) {
        c = c.section("", vec![Item::new("power", tr!("It doesn't get enough power")).glyph("E7BA").detail(tr!("Connect it to a USB port of the PC itself, or to its own power supply."))]);
    }
    let meter = s.dev.as_ref().is_none_or(|d| d.meters > 0);
    for (i, input) in m.inputs.iter().enumerate() {
        let id = |name: &str| format!("{name}:{i}");
        let mut items = vec![];
        let gain = s.can(GAIN, input.gain);
        if let Some(x) = gain {
            let i = Item::new(&id("gain"), tr!("Gain")).slider(Slider::new(now.get(GAIN, x).unwrap_or(0) as f32, 0.0, MOST_GAIN as f32, 1.0, "dB"));
            items.push(if meter { i.meter() } else { i });
        }
        let switches: Vec<_> = [("48v", "48V", PHANTOM, input.phantom), ("instrument", tr!("Instrument"), INSTRUMENT, input.instrument), ("safe", "Clip Safe", SAFE, input.safe)]
            .into_iter()
            .filter_map(|(id, text, name, x)| Some((id.to_string(), text.to_string(), now.on(name, s.can(name, x)?))))
            .collect();
        if !switches.is_empty() {
            items.push(Item::new(&id("switch"), tr!("Switches")).toggles(switches));
        }
        if let Some(x) = s.can(AIR, input.air) {
            let list = vec![("0".to_string(), tr!("Off").to_string()), ("1".to_string(), "Presence".to_string()), ("2".to_string(), "Presence + Drive".to_string())];
            items.push(Item::new(&id("air"), "Air").toggles(choice(list, &now.get(AIR, x).unwrap_or(0).to_string())));
        }
        if let Some(x) = s.can(AUTO, gain) {
            let on = now.on(AUTO, x);
            let text = if on { tr!("It is listening…") } else { ended(now.get(AUTO_ENDED, x).unwrap_or(0)) };
            items.push(Item::new(&id("auto"), if on { tr!("Stop") } else { tr!("Find the gain by itself") }).detail(text).glyph(if on { "E71A" } else { "E720" }).click());
        }
        if i > 0 {
            c = c.column();
        }
        c = c.section(&tf!("Input {0}", i + 1), items);
    }
    let mut items = vec![];
    let yes = |on: bool| vec![("on".to_string(), if on { tr!("Yes") } else { tr!("No") }.to_string(), on)];
    if let Some(x) = s.can(LINK, m.inputs[0].gain) {
        items.push(Item::new("link", tr!("Inputs 1 and 2 go together")).toggles(yes(now.on(LINK, x))));
    }
    if let Some(x) = s.can(DIRECT, (m.direct > 0).then_some(0)) {
        let mut list = vec![("0".to_string(), tr!("Off").to_string()), ("1".to_string(), if m.direct == 1 { tr!("On") } else { tr!("Mono") }.to_string())];
        if m.direct == 2 {
            list.push(("2".to_string(), tr!("Stereo").to_string()));
        }
        items.push(Item::new("direct", tr!("Hear the inputs directly")).toggles(choice(list, &now.get(DIRECT, x).unwrap_or(0).to_string())));
    }
    if let Some(x) = s.can(BRIGHT, Some(0)) {
        let list = vec![("0".to_string(), tr!("High").to_string()), ("1".to_string(), tr!("Medium").to_string()), ("2".to_string(), tr!("Low").to_string())];
        items.push(Item::new("bright", tr!("Its lights")).toggles(choice(list, &now.get(BRIGHT, x).unwrap_or(0).to_string())));
    }
    if !items.is_empty() {
        c = c.column().section(tr!("Interface"), items);
    }
    c.link("again", tr!("Read again"))
}

/// The front of the interface, with the light of each knob as it is, and what is only to be read.
fn picture(s: &Scarlett, m: &Model) -> Canvas {
    const RED: &str = "#B4202B";
    let now = &s.now;
    let mut c = Canvas::new(gear::WIDTH, 184.0);
    c.text([0.0, 0.0, gear::WIDTH, 24.0], m.name, Font { size: 17.0, weight: 600, align: "left", color: "text" });
    c.fill([0.0, 30.0, gear::WIDTH, 98.0], 9.0, "#6E1219");
    c.fill([0.0, 30.0, gear::WIDTH, 95.0], 9.0, RED);
    c.fill([10.0, 38.0, gear::WIDTH - 20.0, 79.0], 6.0, "#1A1C1F");
    let mut knob = |x: f32, r: f32, part: Option<f32>| {
        let at = (x, 72.0);
        // (its light goes around it, open below)
        c.arc(at, r + 5.0, (0.625, 1.375), 3.0, "#3A3F45");
        if let Some(p) = part.filter(|p| *p > 0.01) {
            c.arc(at, r + 5.0, (0.625, 0.625 + 0.75 * p.min(1.0)), 3.0, "#3DDC84");
        }
        c.disc(at, r, "#3A3F45");
        c.disc(at, r - 2.0, "#26292D");
        let turn = (0.625 + 0.75 * part.unwrap_or(0.5).clamp(0.0, 1.0)) * std::f32::consts::TAU;
        let end = |d: f32| (at.0 + turn.sin() * d, at.1 - turn.cos() * d);
        c.line(&[end(r * 0.45), end(r - 4.0)], 2.0, "#F2F4F6");
    };
    for (i, input) in m.inputs.iter().enumerate() {
        let gain = input.gain.and_then(|x| now.get(GAIN, x)).map(|v| v as f32 / MOST_GAIN as f32);
        knob(84.0 + 96.0 * i as f32, 13.0, gain);
    }
    // (from -60 dB, where nothing is heard anymore)
    let volume = |k: usize| m.volumes.and_then(|v| now.get(VOLUME, v[k])).filter(|v| *v <= 0);
    knob(282.0, 19.0, volume(0).map(|v| (v as f32 + 60.0) / 60.0));
    let small = |color| Font { size: 9.5, weight: 600, align: "center", color };
    for (i, input) in m.inputs.iter().enumerate() {
        let x = 38.0 + 96.0 * i as f32;
        c.disc((x, 72.0), 17.0, "#4A4F55");
        c.disc((x, 72.0), 15.0, "#0E0F11");
        for (dx, dy) in [(-6.0, -4.0), (6.0, -4.0), (0.0, 7.0)] {
            c.disc((x + dx, 72.0 + dy), 2.2, "#6A7078");
        }
        c.text([x - 20.0, 98.0, 40.0, 14.0], &(i + 1).to_string(), small("#F2F4F6"));
        let on = |name: &str, i: Option<usize>| i.is_some_and(|i| now.on(name, i));
        let lights = [("48V", on(PHANTOM, input.phantom), "#FF5A4F"), ("INST", on(INSTRUMENT, input.instrument), "#3DDC84"), ("AIR", on(AIR, input.air), "#FFC24B")];
        for (k, (text, lit, color)) in lights.into_iter().enumerate() {
            c.text([x + 16.0 + 21.0 * k as f32, 98.0, 24.0, 14.0], text, Font { size: 8.0, ..small(if lit { color } else { "#5A6068" }) });
        }
    }
    let db = |v: Option<i32>| v.map_or("–".to_string(), |v| if v <= -127 { "−∞ dB".into() } else { format!("{v} dB").replace('-', "−") });
    let mut cells = vec![(tr!("Samples a second"), if s.rate == 0 { "–".to_string() } else { format!("{} kHz", s.rate as f32 / 1000.0) })];
    if m.volumes.is_some() {
        cells.push((tr!("Volume"), db(volume(0))));
        cells.push((tr!("Headphones"), db(volume(1))));
    }
    let wide = (gear::WIDTH - 8.0 * (cells.len() - 1) as f32) / cells.len() as f32;
    for (i, (name, value)) in cells.iter().enumerate() {
        let x = i as f32 * (wide + 8.0);
        c.fill([x, 136.0, wide, 46.0], 6.0, "card");
        c.text([x + 8.0, 140.0, wide - 16.0, 15.0], name, Font { size: 11.0, weight: 400, align: "left", color: "dim" });
        c.text([x + 8.0, 156.0, wide - 16.0, 22.0], value, Font { size: 15.0, weight: 600, align: "left", color: "text" });
    }
    c
}

/// A made-up one, to look at.
pub fn sample() -> Content {
    let now = State(vec![
        (GAIN, vec![38, 12]),
        (INSTRUMENT, vec![0, 1]),
        (AIR, vec![1, 0]),
        (PHANTOM, vec![1, 0]),
        (SAFE, vec![1, 0]),
        (AUTO, vec![0, 0]),
        (AUTO_ENDED, vec![0, 3]),
        (LINK, vec![0]),
        (BRIGHT, vec![0]),
        (VOLUME, vec![-18, -18, 0, 0, -30, -30]),
        (LOW_POWER, vec![0]),
    ]);
    show(Content::new("Focusrite").grid(), &Scarlett { dev: None, pid: 0x821A, now, rate: 48000 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_in_decibels() {
        assert_eq!((scale(0), scale(4095), scale(1)), (0.0, 1.0, 0.0));
        assert!((scale(410) - 40.0 / 60.0).abs() < 0.01);
    }
    #[test]
    fn what_hangs_it_is_never_changed() {
        assert!(CHANGED.iter().all(|c| c.0 != SELECTED));
    }
}
