//! What the panel shows of the keyboard, and what it changes: its lights, and what each key does. The keyboard keeps
//! each change for good, so they go to it a moment after the last one (`settle`), with a copy of what was there before.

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
    /// What each key does.
    map: Vec<u8>,
}
impl Lights {
    fn read(b: &Board) -> Result<Lights, Fail> {
        Ok(Lights { config: b.read(board::CONFIG)?, colors: b.read(board::COLORS)?, keys: b.read(board::KEYS)?, map: b.read(board::KEYMAP)? })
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
    fn task(&self, place: usize) -> Task {
        task_at(&self.map, place)
    }
    fn set_task(&mut self, place: usize, t: Task) {
        self.map[4 * place..4 * place + 4].copy_from_slice(&t);
    }
    /// It shows the one color that can be chosen.
    fn one_color(&self) -> bool {
        self.at().is_some_and(|a| EFFECTS[self.effect()].color && self.config[a + 1] & 15 != ALL_COLORS)
    }
}

/// What a key does: type, modifiers, high byte, and HID usage.
type Task = [u8; 4];
fn task_at(map: &[u8], place: usize) -> Task {
    [0, 1, 2, 3].map(|i| map.get(4 * place + i).copied().unwrap_or(0))
}
/// The key that has to stay: without it nothing else of the keyboard can be reached.
const FN: Task = [0x0D, 0, 0, 0];
const NOTHING: Task = [0; 4];
/// Left Ctrl, Shift, Alt and Windows, for what goes with a key.
const WITH: [(u8, &str); 4] = [(1, "Ctrl"), (2, "Shift"), (4, "Alt"), (8, "Win")];
const MODIFIERS: [(&str, &str); 8] = [("LCtrl", "Left Ctrl"), ("LShift", "Left Shift"), ("LAlt", "Left Alt"), ("LWin", "Left Windows key"), ("RCtrl", "Right Ctrl"), ("RShift", "Right Shift"), ("RAlt", "Right Alt"), ("RWin", "Right Windows key")];
/// Usages of the page of consumer devices.
const MEDIA: [(u16, &str); 9] = [(0xCD, "Play or pause"), (0xB5, "Next track"), (0xB6, "Previous track"), (0xE2, "Mute"), (0xE9, "Volume up"), (0xEA, "Volume down"), (0x192, "Calculator"), (0x223, "Home page of the browser"), (0x18A, "Mail")];
const LETTERS: &str = "A B C D E F G H I J K L M N O P Q R S T U V W X Y Z";
const DIGITS: &str = "1 2 3 4 5 6 7 8 9 0";
const SIGNS: &str = "~ - = [ ] \\ ; ' , . /";
const TOP: &str = "Esc F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12";
const EDITING: &str = "Enter Backspace Delete Insert Tab Space Caps PrtSc ScrLk Pause";
const MOVING: &str = "Up Down Left Right Home End PgUp PgDn";
const PAD: &str = "Num n0 n1 n2 n3 n4 n5 n6 n7 n8 n9 n. n+ n- n* n/ nEnter";

fn media(usage: u16) -> Task {
    [2, 0, (usage >> 8) as u8, usage as u8]
}
fn id(t: Task) -> String {
    format!("{:08x}", u32::from_be_bytes(t))
}
/// The name of a key, as it is written on it.
fn full(name: &str) -> String {
    match name.strip_prefix('n') {
        Some(rest) => tf!("Number pad {0}", rest),
        None => match name {
            "Space" => tr!("Space").into(),
            "Up" => "↑".into(),
            "Down" => "↓".into(),
            "Left" => "←".into(),
            "Right" => "→".into(),
            "Caps" => "Caps Lock".into(),
            "Num" => "Num Lock".into(),
            "ScrLk" => "Scroll Lock".into(),
            "PrtSc" => "Print Screen".into(),
            "PgUp" => "Page Up".into(),
            "PgDn" => "Page Down".into(),
            _ => MODIFIERS.iter().find(|m| m.0 == name).map_or(name, |m| crate::i18n::tr(m.1)).into(),
        },
    }
}
/// What a key does, in words.
fn describe(t: Task) -> String {
    if t == NOTHING {
        return tr!("Nothing").into();
    }
    if let Some(m) = MEDIA.iter().find(|m| media(m.0) == t) {
        return crate::i18n::tr(m.1).into();
    }
    if let Some(n) = layout::key_of(t) {
        return full(n);
    }
    if let Some(n) = layout::key_of([0, 0, 0, t[3]]).filter(|_| t[0] == 0 && t[2] == 0 && t[1] < 16) {
        let with = WITH.iter().filter(|w| t[1] & w.0 != 0).map(|w| format!("{} + ", w.1)).collect::<String>();
        return with + &full(n);
    }
    // (macros and functions of its own: they stay until another one is chosen)
    tr!("Something of the keyboard").into()
}
/// The same, for the drawing of the key.
fn short(t: Task) -> String {
    match layout::key_of(t) {
        Some("Space") => "␣".into(),
        Some(n) => cap(n).into(),
        None if t == NOTHING => "–".into(),
        None if t[0] == 2 => "♪".into(),
        None if t[0] == 0 => {
            let with = WITH.iter().filter(|w| t[1] & w.0 != 0).map(|w| &w.1[..1]).collect::<String>();
            format!("{with}+{}", layout::key_of([0, 0, 0, t[3]]).map_or("?", cap))
        }
        None => "•".into(),
    }
}
/// What is written on a key.
fn cap(name: &'static str) -> &'static str {
    match name {
        "Backspace" => "Back",
        "LCtrl" | "RCtrl" => "Ctrl",
        "LShift" | "RShift" => "Shift",
        "LAlt" => "Alt",
        "RAlt" => "AltGr",
        "LWin" | "RWin" => "Win",
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        "Delete" => "Del",
        "Insert" => "Ins",
        "Space" => "",
        "knob" => "",
        n => n.strip_prefix('n').unwrap_or(n),
    }
}
/// The ones to choose from. Only these are ever written.
fn tasks() -> Vec<Opt> {
    let list = |names: &str| names.split_whitespace().filter_map(|n| Some(Opt::new(&id(layout::plain(n)?), &full(n)))).collect::<Vec<_>>();
    vec![
        Opt::sub(tr!("Letters"), list(LETTERS)),
        Opt::sub(tr!("Digits"), list(DIGITS)),
        Opt::sub(tr!("Signs"), list(SIGNS)),
        Opt::sub(tr!("Esc and F1 to F12"), list(TOP)),
        Opt::sub(tr!("Editing"), list(EDITING)),
        Opt::sub(tr!("Moving"), list(MOVING)),
        Opt::sub(tr!("Number pad"), list(PAD)),
        Opt::sub(tr!("Ctrl, Shift, Alt and Windows"), MODIFIERS.iter().filter_map(|m| Some(Opt::new(&id(layout::plain(m.0)?), crate::i18n::tr(m.1)))).collect()),
        Opt::sub(tr!("Sound and programs"), MEDIA.iter().map(|m| Opt::new(&id(media(m.0)), crate::i18n::tr(m.1))).collect()),
        Opt::line(),
        Opt::new(&id(NOTHING), tr!("Nothing")),
    ]
}
/// A task of the menu, from its id.
fn chosen_task(s: &str) -> Option<Task> {
    let t = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    let known = t == NOTHING || MEDIA.iter().any(|m| media(m.0) == t) || [LETTERS, DIGITS, SIGNS, TOP, EDITING, MOVING, PAD].iter().flat_map(|l| l.split_whitespace()).chain(MODIFIERS.iter().map(|m| m.0)).any(|n| layout::plain(n) == Some(t));
    known.then_some(t)
}

pub struct Aula {
    host: Arc<Host>,
    board: Option<Board>,
    layout: Layout,
    /// Of `layout::MODELS`, when the user says which one it is.
    model: Option<usize>,
    /// What the keys did before anything was changed here.
    first: Vec<u8>,
    /// The panel shows what the keys do, and not their lights.
    mapping: bool,
    /// The place of the key whose task is shown.
    picked: Option<usize>,
    /// What the keyboard has, and what it should have.
    has: Option<Lights>,
    wants: Option<Lights>,
    /// What a click on a key paints.
    brush: Rgb,
}

impl Aula {
    pub fn new(host: &Arc<Host>) -> Aula {
        let model = std::fs::read_to_string(std::path::Path::new(&host.data_dir()).join(MODEL)).ok().and_then(|n| layout::MODELS.iter().position(|m| *m == n.trim()));
        Aula { host: host.clone(), board: None, layout: layout::f99_pro(), model, first: vec![], mapping: false, picked: None, has: None, wants: None, brush: [0, 90, 255] }
    }
    /// Which keyboard this table is of, and what its keys did at first. After keys were changed here the first copy
    /// tells it better. (An F99 and an F99 Pro have most of their keys at the same places: the model tells them apart.)
    fn know(&mut self, map: &[u8]) {
        let dir = std::path::Path::new(&self.host.data_dir()).join("backups");
        let same = |b: &Vec<u8>| b.len() == map.len() && layout::guess(b) == layout::guess(map) && b.chunks(4).zip(map.chunks(4)).filter(|(x, y)| x == y).count() >= 64;
        self.first = layout::MODELS.iter().filter_map(|m| std::fs::read(dir.join(format!("{}-first.bin", copy_of(m)))).ok()).find(same).unwrap_or_else(|| map.to_vec());
        self.layout = layout::of(&self.first, self.model);
        self.picked = self.picked.filter(|p| self.layout.keys.iter().any(|k| k.place == Some(*p)));
    }
    /// What the key at this place did at first.
    fn original(&self, place: usize) -> Task {
        task_at(&self.first, place)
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
        if wants.map != has.map {
            let now = b.read(board::KEYMAP)?;
            // (the first copy is what they did at first, also when the user says later that it is another model)
            let first = std::path::Path::new(&folder).join("backups").join(format!("{}-first.bin", copy_of(self.layout.name)));
            if !first.exists() {
                std::fs::create_dir_all(std::path::Path::new(&folder).join("backups")).and_then(|_| std::fs::write(&first, &self.first)).map_err(|_| Fail::NoCopy)?;
            }
            gear::keep_copy(&folder, &copy_of(self.layout.name), &now)?;
            b.write(board::KEYMAP, &gear::merge(&now, &has.map, &wants.map))?;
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

/// A file of the data folder.
const MODEL: &str = "model.txt";
/// The name of the copies of the keys of a model.
fn copy_of(model: &str) -> String {
    format!("keymap-{}", model.trim_start_matches("AULA ").replace(' ', "-").to_lowercase())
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
        let l = Lights::read(&b)?;
        self.know(&l.map);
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
        let l = self.wants.as_ref().filter(|_| !self.mapping)?;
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
        let place = |s: &str| s.parse::<usize>().ok().filter(|p| *p < board::PLANE).ok_or(Fail::Refused);
        match (item, what) {
            ("mode", What::Toggle(id, _)) => {
                self.mapping = id == "keys";
                return Ok(());
            }
            ("model", What::Choose(id)) => {
                self.model = id.parse().ok().filter(|m| *m < layout::MODELS.len());
                let file = std::path::Path::new(&self.host.data_dir()).join(MODEL);
                let _ = match self.model {
                    Some(m) => std::fs::write(file, layout::MODELS[m]),
                    None => std::fs::remove_file(file),
                };
                // (the copies have the name of the model: what waits goes with the old one)
                self.settle()?;
                if let Some(map) = self.has.as_ref().map(|l| l.map.clone()) {
                    self.know(&map);
                }
                return Ok(());
            }
            (k, What::Click) if k.starts_with("map:") => {
                self.picked = Some(place(&k[4..])?);
                return Ok(());
            }
            ("task" | "with" | "back", _) => {
                let p = self.picked.ok_or(Fail::Refused)?;
                let first = self.original(p);
                let l = self.wants.as_mut().ok_or(Fail::Gone)?;
                let now = l.task(p);
                if now == FN || first == FN {
                    return Err(Fail::Refused);
                }
                let t = match what {
                    What::Choose(id) => {
                        let t = chosen_task(id).ok_or(Fail::Refused)?;
                        // (another key, with the same Ctrl or Shift)
                        if combines(t) && combines(now) { [0, now[1], 0, t[3]] } else { t }
                    }
                    What::Toggle(id, on) => {
                        let bit = WITH.iter().find(|w| w.1 == id).filter(|_| combines(now)).ok_or(Fail::Refused)?.0;
                        [0, if *on { now[1] | bit } else { now[1] & !bit }, 0, now[3]]
                    }
                    _ => first,
                };
                l.set_task(p, t);
                return Ok(());
            }
            ("allback", What::Click) => {
                let first = self.first.clone();
                let l = self.wants.as_mut().ok_or(Fail::Gone)?;
                if first.len() == l.map.len() {
                    l.map = first;
                }
                return Ok(());
            }
            _ => {}
        }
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
                let place = place(&k[4..])?;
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
            Some(l) => show(c, self, l),
            None => c,
        }
    }
}

/// A key, alone or with Ctrl, Shift, Alt or Windows.
fn combines(t: Task) -> bool {
    t[0] == 0 && t[2] == 0 && t[3] != 0
}

fn show(mut c: Content, a: &Aula, l: &Lights) -> Content {
    let modes = vec![("lights".to_string(), tr!("Lights").to_string()), ("keys".to_string(), tr!("What the keys do").to_string())];
    let mode = Item::new("mode", tr!("Change")).toggles(choice(modes, if a.mapping { "keys" } else { "lights" }));
    let model = Item::new("model", tr!("Keyboard")).menu(a.layout.name, "models", &a.model.map_or("auto".into(), |m| m.to_string()));
    let mut models = vec![Opt::new("auto", tr!("Find out by itself")), Opt::line()];
    models.extend(layout::MODELS.iter().enumerate().map(|(i, m)| Opt::new(&i.to_string(), m)));
    c = c.canvas(picture(a, l)).menu("models", models);
    c = if a.mapping { show_keys(c, a, l, vec![mode, model]) } else { show_lights(c, &a.layout, l, vec![mode, model]) };
    c.link("again", tr!("Read again"))
}

fn show_keys(mut c: Content, a: &Aula, l: &Lights, mut items: Vec<Item>) -> Content {
    let changed = a.layout.keys.iter().filter_map(|k| k.place).filter(|p| l.task(*p) != a.original(*p)).count();
    if changed > 0 {
        items.push(Item::new("allback", tr!("All the keys as they were")).detail(&tn!(changed, "{0} key was changed", "{0} keys were changed", changed)).glyph("E7A7").click());
    }
    c = c.section("", items).column();
    let key = a.picked.and_then(|p| Some((p, a.layout.keys.iter().find(|k| k.place == Some(p))?)));
    let Some((p, key)) = key else {
        return c.section("", vec![Item::new("none", tr!("Click a key of the drawing")).glyph("E8B0").detail(tr!("Then choose what it does."))]);
    };
    let (now, first) = (l.task(p), a.original(p));
    let title = tf!("Key: {0}", full(key.name));
    if now == FN || first == FN {
        return c.section(&title, vec![Item::new("none", tr!("This key has to stay as it is")).glyph("E72E").detail(tr!("The rest of the keyboard is reached with it."))]);
    }
    let mut items = vec![Item::new("task", tr!("It does")).menu(&describe(now), "tasks", &id(if combines(now) { [0, 0, 0, now[3]] } else { now }))];
    if combines(now) {
        items.push(Item::new("with", tr!("Together with")).toggles(WITH.iter().map(|w| (w.1.to_string(), w.1.to_string(), now[1] & w.0 != 0)).collect()));
    }
    if now != first {
        items.push(Item::new("back", tr!("As it was")).detail(&describe(first)).glyph("E7A7").click());
    }
    c.section(&title, items).menu("tasks", tasks())
}

fn show_lights(mut c: Content, layout: &Layout, l: &Lights, mut items: Vec<Item>) -> Content {
    let by_key = l.by_key();
    let now = EFFECTS.get(l.effect());
    let name = if by_key { tr!("Each key its color") } else { now.map_or(tr!("Something else"), |e| crate::i18n::tr(e.name)) };
    let id = if by_key { "keys".to_string() } else { l.effect().to_string() };
    let mut more = vec![Item::new("effect", tr!("Effect")).menu(name, "effects", &id)];
    if by_key {
        more.push(Item::new("fill", tr!("Paint all the keys")).glyph("E771").click());
    } else if let (Some(a), Some(e)) = (l.at(), now) {
        if e.color {
            let list = vec![("one".to_string(), tr!("One").to_string()), ("all".to_string(), tr!("Many").to_string())];
            items.push(Item::new("colors", tr!("Colors")).glyph("E790").toggles(choice(list, if l.one_color() { "one" } else { "all" })));
        }
        more.push(Item::new("bright", tr!("Brightness")).glyph("E706").slider(Slider::new(l.config[a] as f32, 0.0, layout.brightest as f32, 1.0, "")));
        if e.speed {
            more.push(Item::new("speed", tr!("Speed")).glyph("EC4A").slider(Slider::new((l.config[a + 1] >> 4) as f32, 0.0, FASTEST as f32, 1.0, "")));
        }
    }
    let mut effects = vec![Opt::new("keys", tr!("Each key its color")), Opt::line()];
    effects.extend(EFFECTS.iter().enumerate().map(|(i, e)| Opt::new(&i.to_string(), crate::i18n::tr(e.name))));
    c = c.section("", items).column().section("", more);
    c.menu("effects", effects)
}

/// A color of the rainbow, `t` in turns.
fn hue(t: f32) -> Rgb {
    [0.0, 2.0 / 3.0, 1.0 / 3.0].map(|k: f32| (((t + k).fract() * 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0)).map(|v| (v * 255.0) as u8)
}

/// As wide as two columns of the panel.
const WIDTH: f32 = 2.0 * gear::WIDTH + 12.0;

/// The keyboard in the colors it has (an effect stands still), each key to be clicked when they have their own; and the
/// colors to choose, when there is one to choose. Or what each key does.
fn picture(a: &Aula, l: &Lights) -> Canvas {
    let layout = &a.layout;
    let k = (WIDTH - 12.0) / layout.width();
    let high = 6.0 * k + 12.0;
    let pick = !a.mapping && (l.by_key() || l.at().is_some() && EFFECTS[l.effect()].color);
    let hint = if a.mapping {
        tr!("Click a key to give it another task. The ones with another color were changed.")
    } else if l.by_key() {
        tr!("Choose a color, and click the keys to paint.")
    } else {
        ""
    };
    let top = 32.0;
    let mut c = Canvas::new(WIDTH, top + high + if hint.is_empty() { 0.0 } else { 20.0 });
    c.text([2.0, 2.0, 330.0, 22.0], layout.name, Font { size: 15.0, weight: 600, align: "left", color: "text" });
    // (its frame, with an edge that catches the light)
    c.fill([0.0, top, WIDTH, high], 9.0, "#2B2F34");
    c.fill([1.0, top + 1.5, WIDTH - 2.0, high - 2.5], 8.0, "#17191C");
    for key in &layout.keys {
        let [x, y, w, h] = key.at;
        let r = [6.0 + x * k + 0.75, top + 6.0 + y * k + 0.75, w * k - 1.5, h * k - 1.5];
        if key.name == "knob" {
            let (at, radius) = ((r[0] + r[2] / 2.0, r[1] + r[3] / 2.0), r[2] / 2.0);
            c.disc(at, radius, "#3A3F45");
            c.disc(at, radius - 2.0, "#5A6068");
            c.line(&[(at.0, at.1 - radius + 4.0), (at.0, at.1 - radius + 9.0)], 1.5, "#D8DCE0");
            continue;
        }
        let Some(place) = key.place else {
            c.fill(r, 4.0, "#4A4F55");
            continue;
        };
        let rgb = if a.mapping || !l.by_key() && l.at().is_none() {
            None
        } else if l.by_key() {
            Some(l.key(place))
        } else if l.one_color() {
            Some(l.color())
        } else {
            Some(hue((x + w / 2.0) / layout.width() + y * 0.03))
        }
        .filter(|c| *c != [0; 3]);
        let changed = a.mapping && l.task(place) != a.original(place);
        c.fill(r, 4.0, &if changed { "accent".to_string() } else { rgb.map_or("#33373C".to_string(), hex) });
        let label = if changed { short(l.task(place)) } else { cap(key.name).to_string() };
        if !label.is_empty() {
            let light = rgb.is_some_and(|[r, g, b]| r as u32 * 3 + g as u32 * 6 + b as u32 > 1300);
            // (as large as there is room for)
            let n = label.chars().count() as f32;
            let size = if n < 1.5 { 12.0 } else { ((r[2] - 3.0) / (n * 0.56)).clamp(6.5, 10.5) };
            let color = if changed { "on_accent" } else if light { "#101214" } else { "#F2F4F6" };
            c.text(r, &label, Font { size, weight: 600, align: "center", color });
        }
        if a.mapping {
            if a.picked == Some(place) {
                c.frame([r[0] - 1.0, r[1] - 1.0, r[2] + 2.0, r[3] + 2.0], 5.0, 2.0, "#FFFFFF");
            }
            c.place(&format!("map:{place}"), r, true);
        } else if l.by_key() {
            c.place(&format!("key:{place}"), r, true);
        }
    }
    if !hint.is_empty() {
        c.text([2.0, top + high + 3.0, WIDTH - 4.0, 17.0], hint, Font { size: 11.5, weight: 400, align: "left", color: "dim" });
    }
    if pick {
        // (beside the name)
        gear::palette(&mut c, (WIDTH - gear::WIDTH, 2.0), a.color());
    }
    c
}

/// A made-up one, to look at: "keys" with a color for each, "map" for what they do.
pub fn sample(kind: &str) -> Content {
    let layout = layout::f99_pro();
    let mut l = Lights { config: vec![0; 128], colors: vec![0; 512], keys: vec![0; 384], map: vec![0; 512] };
    for k in &layout.keys {
        if let (Some(p), Some(t)) = (k.place, layout::plain(k.name)) {
            l.set_task(p, t);
        }
    }
    let first = l.map.clone();
    let place = |n: &str| layout.keys.iter().find(|k| k.name == n).and_then(|k| k.place);
    if kind == "keys" {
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
    let mut picked = None;
    if kind == "map" {
        picked = place("Caps");
        for (n, t) in [("Caps", [0, 1, 0, 6]), ("ScrLk", media(0xCD))] {
            if let Some(p) = place(n) {
                l.set_task(p, t);
            }
        }
    }
    let a = Aula { host: crate::rpc::nobody(), board: None, layout, model: None, first, mapping: kind == "map", picked, has: Some(l.clone()), wants: Some(l.clone()), brush: [255, 80, 0] };
    show(Content::new("AULA").grid(), &a, &l)
}
