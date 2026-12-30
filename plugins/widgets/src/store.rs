//! The widgets the user has, in `widgets.json` of the plugin's folder.
use crate::json::{self, Json};
use crate::puzzle::Game;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Clock,
    Cpu,
    Gpu,
    Weather,
    Puzzle,
}
pub const KINDS: [Kind; 5] = [Kind::Clock, Kind::Cpu, Kind::Gpu, Kind::Weather, Kind::Puzzle];
impl Kind {
    /// In the file and in the menus; never translated.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Clock => "clock",
            Kind::Cpu => "cpu",
            Kind::Gpu => "gpu",
            Kind::Weather => "weather",
            Kind::Puzzle => "puzzle",
        }
    }
    pub fn of(key: &str) -> Option<Kind> {
        KINDS.into_iter().find(|k| k.key() == key)
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Clock => tr!("Clock"),
            Kind::Cpu => tr!("CPU Meter"),
            Kind::Gpu => tr!("GPU Meter"),
            Kind::Weather => tr!("Weather"),
            Kind::Puzzle => tr!("Picture Puzzle"),
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Kind::Clock => "E823",
            Kind::Cpu => "EC4A",
            Kind::Gpu => "E950",
            Kind::Weather => "E706",
            Kind::Puzzle => "EA86",
        }
    }
}

/// The least and the most a widget can be scaled: what Rusty Explorer allows.
pub const SCALES: (f32, f32) = (0.5, 3.0);

/// What the options of a widget are is up to its kind.
#[derive(Clone)]
pub struct Widget {
    /// Never used again for another one: its place on the screen is kept by it.
    pub id: String,
    pub kind: Kind,
    /// 1 is the normal size.
    pub size: f32,
    /// Clock: "analog", "digital" or "both".
    pub face: String,
    pub seconds: bool,
    pub date: bool,
    /// Clock: the time zone, as Windows calls it; empty: the one of the PC.
    pub zone: String,
    /// Weather: one of the places of the settings; empty: the first.
    pub place: String,
    /// GPU meter: the name of the graphics card; empty: the one with the most memory.
    pub card: String,
    pub game: Game,
}
impl Widget {
    pub fn new(id: String, kind: Kind) -> Widget {
        Widget { id, kind, size: 1.0, face: "analog".into(), seconds: true, date: true, zone: String::new(), place: String::new(), card: String::new(), game: Game::new() }
    }
}

#[derive(Default)]
pub struct Store {
    file: String,
    next: i64,
    /// The place whose weather is inside the taskbar; empty: the first of the settings.
    pub bar: String,
    pub list: Vec<Widget>,
}
impl Store {
    pub fn load(folder: &str) -> Store {
        let file = format!(r"{folder}\widgets.json");
        let j = std::fs::read_to_string(&file).ok().and_then(|t| json::parse(&t).ok()).unwrap_or(Json::Null);
        let list: Vec<Widget> = j.at("widgets").arr().iter().filter_map(read).collect();
        // (above every one there is, whatever the file says)
        let used = list.iter().filter_map(|w| w.id.strip_prefix('w')?.parse::<i64>().ok()).max().unwrap_or(0);
        Store { file, next: j.num("next").map_or(1, |n| n as i64).max(used + 1), bar: j.str("bar").unwrap_or("").to_string(), list }
    }
    pub fn save(&self) -> Result<(), String> {
        let list = self
            .list
            .iter()
            .map(|w| {
                Json::obj(vec![
                    ("id", w.id.as_str().into()),
                    ("kind", w.kind.key().into()),
                    ("size", (w.size as f64).into()),
                    ("face", w.face.as_str().into()),
                    ("seconds", w.seconds.into()),
                    ("date", w.date.into()),
                    ("zone", w.zone.as_str().into()),
                    ("place", w.place.as_str().into()),
                    ("card", w.card.as_str().into()),
                    ("game", w.game.json()),
                ])
            })
            .collect();
        let text = Json::obj(vec![("next", self.next.into()), ("bar", self.bar.as_str().into()), ("widgets", Json::Arr(list))]).to_string();
        let new = format!("{}.new", self.file);
        std::fs::write(&new, text).and_then(|_| std::fs::rename(&new, &self.file)).map_err(|e| e.to_string())
    }
    pub fn add(&mut self, kind: Kind) {
        let id = format!("w{}", self.next);
        self.next += 1;
        self.list.push(Widget::new(id, kind));
    }
    pub fn remove(&mut self, id: &str) {
        self.list.retain(|w| w.id != id);
    }
}
fn read(j: &Json) -> Option<Widget> {
    let mut w = Widget::new(j.str("id")?.to_string(), Kind::of(j.str("kind")?)?);
    let text = |k: &str| j.str(k).unwrap_or("").to_string();
    w.size = j.num("size").unwrap_or(1.0).clamp(SCALES.0 as f64, SCALES.1 as f64) as f32;
    w.face = text("face");
    w.seconds = j.bool("seconds");
    w.date = j.bool("date");
    w.zone = text("zone");
    w.place = text("place");
    w.card = text("card");
    if let Some(g) = Game::read(j.at("game")) {
        w.game = g;
    }
    Some(w)
}
