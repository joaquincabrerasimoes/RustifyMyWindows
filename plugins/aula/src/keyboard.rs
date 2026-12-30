//! What the panel shows of the keyboard, and what it changes. The keyboard keeps each change for good, so they go to it a
//! moment after the last one (`settle`), with a copy of what was there before.

use crate::board::{self, Board};
use crate::gear::{self, choice, hex, Fail, Gear, Rgb};
use crate::layout::{self, Layout};
use crate::panel::{Canvas, Content, Font, Item, Opt, Slider, What};
use crate::rpc::Host;
use std::sync::Arc;

/// In the configuration: 1 = each key has its color, and then the effect is 0.
const KEYS_MODE: usize = 9;
const EFFECT: usize = 10;
/// Two bytes for each effect from the first: brightness; speed in the high half, colors in the low one.
const EFFECTS_AT: usize = 0x3A;
const ONE_COLOR: u8 = 0;
const ALL_COLORS: u8 = 7;
const FASTEST: u8 = 4;

struct Effect {
    name: &'static str,
    speed: bool,
    /// It can have one color of the user's; else it has its own.
    color: bool,
}
const fn effect(name: &'static str, speed: bool, color: bool) -> Effect {
    Effect { name, speed, color }
}
/// In the order of the keyboard: their number is what it keeps.
const EFFECTS: [Effect; 19] = [
    effect("Off", false, false),
    effect("Always on", false, true),
    effect("Breathing", true, true),
    effect("Rainbow", true, false),
    effect("Flash away", true, true),
    effect("Raindrops", true, true),
    effect("Rainbow wheel", true, true),
    effect("Ripples", true, true),
    effect("Twinkling stars", true, true),
    effect("Fading shadow", true, true),
    effect("Snake", true, true),
    effect("Neon stream", true, true),
    effect("Reaction", true, true),
    effect("Sine wave", true, true),
    effect("Scanner", true, true),
    effect("Windmill", true, false),
    effect("Waterfall of colors", true, false),
    effect("Blossom", true, false),
    effect("Storm", true, true),
];

#[derive(Clone, PartialEq)]
struct Lights {
    config: Vec<u8>,
    colors: Vec<u8>,
    keys: Vec<u8>,
}
impl Lights {
    fn read(b: &Board) -> Result<Lights, Fail> {
        Ok(Lights { config: b.read(board::CONFIG)?, colors: b.read(board::COLORS)?, keys: b.read(board::KEYS)? })
    }
    fn by_key(&self) -> bool {
        self.config[KEYS_MODE] != 0
    }
    fn effect(&self) -> usize {
        self.config[EFFECT] as usize
    }
    /// Of the effect in use, where its two bytes are. None: it is off, or one we don't know.
    fn at(&self) -> Option<usize> {
        (1..EFFECTS.len()).contains(&self.effect()).then(|| EFFECTS_AT + 2 * (self.effect() - 1))
    }
    fn color(&self) -> Rgb {
        let i = 21 * self.effect().min(EFFECTS.len() - 1);
        [self.colors[i], self.colors[i + 1], self.colors[i + 2]]
    }
    fn set_color(&mut self, c: Rgb) {
        let i = 21 * self.effect().min(EFFECTS.len() - 1);
        self.colors[i..i + 3].copy_from_slice(&c);
    }
    fn key(&self, place: usize) -> Rgb {
        [0, 1, 2].map(|p| self.keys[p * board::PLANE + place])
    }
    fn set_key(&mut self, place: usize, c: Rgb) {
        for (p, v) in c.iter().enumerate() {
            self.keys[p * board::PLANE + place] = *v;
        }
    }
    /// It shows the one color that can be chosen.
    fn one_color(&self) -> bool {
        self.at().is_some_and(|a| EFFECTS[self.effect()].color && self.config[a + 1] & 15 != ALL_COLORS)
    }
}

pub struct Aula {
    host: Arc<Host>,
    board: Option<Board>,
    layout: Layout,
    /// What the keyboard has, and what it should have.
    has: Option<Lights>,
    wants: Option<Lights>,
    /// What a click on a key paints.
    brush: Rgb,
}

impl Aula {
    pub fn new(host: &Arc<Host>) -> Aula {
        Aula { host: host.clone(), board: None, layout: layout::f99_pro(), has: None, wants: None, brush: [0, 90, 255] }
    }
    /// Each part that is different: read again, a copy, and only the bytes that were changed here.
    fn send(&self) -> Result<(), Fail> {
        let (Some(b), Some(has), Some(wants)) = (&self.board, &self.has, &self.wants) else { return Err(Fail::Gone) };
        let folder = self.host.data_dir();
        if wants.keys != has.keys {
            let now = b.read(board::KEYS)?;
            gear::keep_copy(&folder, "keys", &now)?;
            b.write(board::KEYS, &gear::merge(&now, &has.keys, &wants.keys))?;
        }
        if wants.config != has.config {
            let now = b.read(board::CONFIG)?;
            gear::keep_copy(&folder, "config", &now)?;
            b.write(board::CONFIG, &gear::merge(&now, &has.config, &wants.config))?;
        }
        // (last: nothing may be read after it)
        if wants.colors != has.colors {
            let now = b.read(board::COLORS)?;
            gear::keep_copy(&folder, "colors", &now)?;
            b.write_colors(&gear::merge(&now, &has.colors, &wants.colors))?;
        }
        Ok(())
    }
}

impl Gear for Aula {
    fn read(&mut self, all: bool) -> Result<(), Fail> {
        if self.unsettled() && !all {
            return Ok(());
        }
        if let Some(b) = &self.board {
            match Lights::read(b) {
                Ok(l) => {
                    self.has = Some(l.clone());
                    self.wants = Some(l);
                    return Ok(());
                }
                Err(Fail::Gone) => {}
                Err(e) => return Err(e),
            }
        }
        (self.board, self.has, self.wants) = (None, None, None);
        let b = Board::find().ok_or(Fail::Gone)?;
        self.layout = layout::of(&b.keymap()?);
        let l = Lights::read(&b)?;
        self.board = Some(b);
        self.has = Some(l.clone());
        self.wants = Some(l);
        Ok(())
    }
    fn there(&self) -> bool {
        self.wants.is_some()
    }
    fn missing(&self) -> String {
        if board::receiver() { tr!("The keyboard can only be changed with its cable. Connect it, and look again.").into() } else { tr!("Connect an AULA F75, F87 Pro, F99, F99 Pro or F108 with its cable, and look again.").into() }
    }
    fn state(&self) -> String {
        self.wants.as_ref().map_or(String::new(), |_| self.layout.name.to_string())
    }
    fn color(&self) -> Option<Rgb> {
        let l = self.wants.as_ref()?;
        if l.by_key() { Some(self.brush) } else { l.one_color().then(|| l.color()) }
    }
    fn set_color(&mut self, c: Rgb) -> Result<(), Fail> {
        let l = self.wants.as_mut().ok_or(Fail::Gone)?;
        if l.by_key() {
            self.brush = c;
        } else if let Some(a) = l.at().filter(|_| EFFECTS[l.effect()].color) {
            l.set_color(c);
            l.config[a + 1] = l.config[a + 1] & 0xF0 | ONE_COLOR;
        }
        Ok(())
    }
    fn unsettled(&self) -> bool {
        self.wants != self.has
    }
    fn settle(&mut self) -> Result<(), Fail> {
        let r = self.send();
        match r {
            Ok(()) => self.has = self.wants.clone(),
            Err(Fail::Gone) => (self.board, self.has, self.wants) = (None, None, None),
            Err(_) => {
                // (part of it may have arrived)
                if let Some(l) = self.board.as_ref().and_then(|b| Lights::read(b).ok()) {
                    self.has = Some(l);
                }
                self.wants = self.has.clone();
            }
        }
        r
    }

    fn act(&mut self, item: &str, what: &What) -> Result<(), Fail> {
        let brightest = self.layout.brightest;
        let l = self.wants.as_mut().ok_or(Fail::Gone)?;
        match (item, what) {
            ("effect", What::Choose(id)) => {
                if id == "keys" {
                    l.config[KEYS_MODE] = 1;
                    l.config[EFFECT] = 0;
                } else {
                    let n: usize = id.parse().ok().filter(|n| *n < EFFECTS.len()).ok_or(Fail::Refused)?;
                    l.config[KEYS_MODE] = 0;
                    l.config[EFFECT] = n as u8;
                }
            }
            ("bright", What::Slide(v)) => {
                if let Some(a) = l.at() {
                    l.config[a] = (v.round() as u8).min(brightest);
                }
            }
            ("speed", What::Slide(v)) => {
                if let Some(a) = l.at() {
                    l.config[a + 1] = (v.round() as u8).min(FASTEST) << 4 | l.config[a + 1] & 15;
                }
            }
            ("colors", What::Toggle(id, _)) => {
                if let Some(a) = l.at() {
                    l.config[a + 1] = l.config[a + 1] & 0xF0 | if id == "all" { ALL_COLORS } else { ONE_COLOR };
                }
            }
            (k, What::Click) if k.starts_with("key:") => {
                let place = k[4..].parse().ok().filter(|p| *p < board::PLANE).ok_or(Fail::Refused)?;
                if l.by_key() {
                    l.set_key(place, self.brush);
                }
            }
            ("fill", What::Click) => {
                for p in self.layout.keys.iter().filter_map(|k| k.place) {
                    l.set_key(p, self.brush);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn show(&self, c: Content) -> Content {
        match &self.wants {
            Some(l) => show(c, &self.layout, l, self.color()),
            None => c,
        }
    }
}

fn show(mut c: Content, layout: &Layout, l: &Lights, color: Option<Rgb>) -> Content {
    let by_key = l.by_key();
    let now = EFFECTS.get(l.effect());
    let name = if by_key { tr!("Each key its color") } else { now.map_or(tr!("Something else"), |e| crate::i18n::tr(e.name)) };
    let id = if by_key { "keys".to_string() } else { l.effect().to_string() };
    let mut items = vec![Item::new("effect", tr!("Effect")).menu(name, "effects", &id)];
    let mut more = vec![];
    if by_key {
        more.push(Item::new("fill", tr!("Paint all the keys")).glyph("E771").click());
    } else if let (Some(a), Some(e)) = (l.at(), now) {
        more.push(Item::new("bright", tr!("Brightness")).glyph("E706").slider(Slider::new(l.config[a] as f32, 0.0, layout.brightest as f32, 1.0, "")));
        if e.speed {
            more.push(Item::new("speed", tr!("Speed")).glyph("EC4A").slider(Slider::new((l.config[a + 1] >> 4) as f32, 0.0, FASTEST as f32, 1.0, "")));
        }
        if e.color {
            let list = vec![("one".to_string(), tr!("One").to_string()), ("all".to_string(), tr!("Many").to_string())];
            items.push(Item::new("colors", tr!("Colors")).glyph("E790").toggles(choice(list, if l.one_color() { "one" } else { "all" })));
        }
    }
    let mut effects = vec![Opt::new("keys", tr!("Each key its color")), Opt::line()];
    effects.extend(EFFECTS.iter().enumerate().map(|(i, e)| Opt::new(&i.to_string(), crate::i18n::tr(e.name))));
    c = c.canvas(picture(layout, l, color)).section("", items);
    if !more.is_empty() {
        c = c.column().section("", more);
    }
    c = c.menu("effects", effects);
    c.link("again", tr!("Read again"))
}

/// A color of the rainbow, `t` in turns.
fn hue(t: f32) -> Rgb {
    [0.0, 2.0 / 3.0, 1.0 / 3.0].map(|k: f32| (((t + k).fract() * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0)).map(|v| (v * 255.0) as u8)
}

/// As wide as two columns of the panel.
const WIDTH: f32 = 2.0 * gear::WIDTH + 12.0;

/// The keyboard in the colors it has (an effect stands still), each key to be clicked when they have their own; and the
/// colors to choose, when there is one to choose.
fn picture(layout: &Layout, l: &Lights, color: Option<Rgb>) -> Canvas {
    let k = (WIDTH - 12.0) / layout.width();
    let high = 6.0 * k + 12.0;
    let pick = l.by_key() || l.at().is_some() && EFFECTS[l.effect()].color;
    let hint = if l.by_key() { 20.0 } else { 0.0 };
    let top = 32.0;
    let mut c = Canvas::new(WIDTH, top + high + hint);
    c.text([2.0, 2.0, 330.0, 22.0], layout.name, Font { size: 15.0, weight: 600, align: "left", color: "text" });
    c.fill([0.0, top, WIDTH, high], 7.0, "#17191C");
    for key in &layout.keys {
        let [x, y, w, h] = key.at;
        let a = [6.0 + x * k + 0.75, top + 6.0 + y * k + 0.75, w * k - 1.5, h * k - 1.5];
        let Some(place) = key.place else {
            c.fill(a, if key.name == "knob" { a[2] / 2.0 } else { 4.0 }, "#4A4F55");
            continue;
        };
        let rgb = if l.by_key() {
            Some(l.key(place))
        } else if l.at().is_none() {
            None
        } else if l.one_color() {
            Some(l.color())
        } else {
            Some(hue((x + w / 2.0) / layout.width() + y * 0.03))
        }
        .filter(|c| *c != [0; 3]);
        c.fill(a, 4.0, &rgb.map_or("#33373C".into(), hex));
        // (there is room for one letter)
        let label = key.name.strip_prefix('n').filter(|n| n.len() == 1).unwrap_or(key.name);
        if label.chars().count() == 1 {
            let light = rgb.is_some_and(|[r, g, b]| r as u32 * 3 + g as u32 * 6 + b as u32 > 1300);
            c.text(a, label, Font { size: 12.0, weight: 600, align: "center", color: if light { "#101214" } else { "#F2F4F6" } });
        }
        if l.by_key() {
            c.place(&format!("key:{place}"), a, true);
        }
    }
    if l.by_key() {
        c.text([2.0, top + high + 3.0, WIDTH - 4.0, 17.0], tr!("Choose a color, and click the keys to paint."), Font { size: 11.5, weight: 400, align: "left", color: "dim" });
    }
    if pick {
        // (beside the name)
        gear::palette(&mut c, (WIDTH - gear::WIDTH, 2.0), color);
    }
    c
}

/// A made-up one, to look at.
pub fn sample(by_key: bool) -> Content {
    let layout = layout::f99_pro();
    let mut l = Lights { config: vec![0; 128], colors: vec![0; 512], keys: vec![0; 384] };
    if by_key {
        l.config[KEYS_MODE] = 1;
        for k in &layout.keys {
            if let Some(p) = k.place {
                l.set_key(p, if "WASD".contains(k.name) { [255, 80, 0] } else { hue(k.at[0] / 30.0 + 0.5) });
            }
        }
    } else {
        l.config[EFFECT] = 11;
        l.config[EFFECTS_AT + 20] = 3;
        l.config[EFFECTS_AT + 21] = 2 << 4;
        l.set_color([0, 220, 255]);
    }
    let color = if by_key { [255, 80, 0] } else { l.color() };
    show(Content::new("AULA").grid(), &layout, &l, Some(color))
}
