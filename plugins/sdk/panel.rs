//! Panels of a plugin (`provides=panels`, docs/plugins.md): helpers to say what is in one.
//!
//! ```ignore
//! let volume = Item::new("volume", "Volume").slider(Slider::percent(40.0)).mute(false).meter();
//! host.panel_update("main", Content::new("My player").section("Now playing", vec![volume]).json());
//! ```
#![allow(dead_code)]

use crate::json::Json;
use crate::rpc::Host;

pub struct Slider(Json);
impl Slider {
    pub fn new(value: f32, min: f32, max: f32, step: f32, unit: &str) -> Slider {
        Slider(Json::obj(vec![("value", num(value)), ("min", num(min)), ("max", num(max)), ("step", num(step)), ("unit", unit.into())]))
    }
    pub fn percent(value: f32) -> Slider {
        Slider::new(value, 0.0, 100.0, 1.0, "%")
    }
    /// A fader in dB, with fine steps at the top; double-clicking it goes to 0 dB.
    pub fn gain(value: f32, min: f32, max: f32) -> Slider {
        let mut s = Slider::new(value, min, max, 0.1, "dB").default(0.0);
        s.0.set("curve", "audio".into());
        s
    }
    /// Where a double click goes.
    pub fn default(mut self, value: f32) -> Slider {
        self.0.set("default", num(value));
        self
    }
}
/// (0.1, and not what an f32 makes of it)
fn num(v: f32) -> Json {
    Json::Num((v as f64 * 1000.0).round() / 1000.0)
}

pub struct Item(Json);
impl Item {
    pub fn new(id: &str, title: &str) -> Item {
        Item(Json::obj(vec![("id", id.into()), ("title", title.into())]))
    }
    fn with(mut self, key: &str, v: Json) -> Item {
        self.0.set(key, v);
        self
    }
    /// Small text beside the name.
    pub fn sub(self, text: &str) -> Item {
        self.with("sub", text.into())
    }
    /// Code point in Segoe Fluent Icons ("E767").
    pub fn glyph(self, hex: &str) -> Item {
        self.with("glyph", hex.into())
    }
    pub fn slider(self, s: Slider) -> Item {
        self.with("slider", s.0)
    }
    /// It has a level: send it with `Host::panel_levels`.
    pub fn meter(self) -> Item {
        self.with("meter", true.into())
    }
    pub fn mute(self, on: bool) -> Item {
        self.with("mute", on.into())
    }
    /// Buttons that are on or off: id, text, on.
    pub fn toggles(self, list: Vec<(String, String, bool)>) -> Item {
        self.with("toggles", Json::Arr(list.into_iter().map(|(id, label, on)| Json::obj(vec![("id", id.into()), ("label", label.into()), ("on", on.into())])).collect()))
    }
    /// A button with a menu: its text, the name of the list (`Content::menu`) and the option in use.
    pub fn menu(self, text: &str, list: &str, chosen: &str) -> Item {
        self.with("menu", Json::obj(vec![("text", text.into()), ("list", list.into()), ("chosen", chosen.into())]))
    }
    /// List the apps that play on these output devices, each with its volume.
    pub fn apps(self, devices: &[&str]) -> Item {
        self.with("apps", Json::Arr(devices.iter().map(|d| (*d).into()).collect()))
    }
}

/// An option of a menu. `Opt::line()` is a line between them.
pub struct Opt(Json);
impl Opt {
    pub fn new(id: &str, label: &str) -> Opt {
        Opt(Json::obj(vec![("id", id.into()), ("label", label.into())]))
    }
    pub fn line() -> Opt {
        Opt::new("", "")
    }
    /// A submenu.
    pub fn sub(label: &str, items: Vec<Opt>) -> Opt {
        Opt(Json::obj(vec![("label", label.into()), ("items", list(items))]))
    }
}
fn list(v: Vec<Opt>) -> Json {
    Json::Arr(v.into_iter().map(|o| o.0).collect())
}

pub struct Content {
    head: Vec<(String, Json)>,
    sections: Vec<Json>,
    links: Vec<Json>,
    menus: Vec<(String, Json)>,
    notes: Vec<Json>,
}
impl Content {
    pub fn new(title: &str) -> Content {
        Content { head: vec![("title".into(), title.into())], sections: vec![], links: vec![], menus: vec![], notes: vec![] }
    }
    fn with(mut self, key: &str, v: Json) -> Content {
        self.head.push((key.into(), v));
        self
    }
    /// Small text at the right of the title.
    pub fn badge(self, text: &str) -> Content {
        self.with("badge", text.into())
    }
    /// Items side by side with vertical sliders, when the panel is one of the plugin's own.
    pub fn columns(self) -> Content {
        self.with("layout", "columns".into())
    }
    /// Instead of sections: why there is nothing to show.
    pub fn message(self, title: &str, text: &str) -> Content {
        self.with("message", Json::obj(vec![("title", title.into()), ("text", text.into())]))
    }
    pub fn section(mut self, title: &str, items: Vec<Item>) -> Content {
        self.sections.push(Json::obj(vec![("title", title.into()), ("items", Json::Arr(items.into_iter().map(|i| i.0).collect()))]));
        self
    }
    pub fn link(mut self, id: &str, label: &str) -> Content {
        self.links.push(Json::obj(vec![("id", id.into()), ("label", label.into())]));
        self
    }
    /// A list for the menus of the items.
    pub fn menu(mut self, name: &str, options: Vec<Opt>) -> Content {
        self.menus.push((name.into(), list(options)));
        self
    }
    /// In the volume panel: a text beside an output device, and beside the apps that play on it.
    pub fn note(mut self, device: &str, text: &str) -> Content {
        self.notes.push(Json::obj(vec![("device", device.into()), ("text", text.into())]));
        self
    }
    pub fn json(self) -> Json {
        let mut v = self.head;
        v.extend([("sections".to_string(), Json::Arr(self.sections)), ("links".into(), Json::Arr(self.links)), ("menus".into(), Json::Obj(self.menus)), ("notes".into(), Json::Arr(self.notes))]);
        Json::Obj(v)
    }
}

/// What the user did (`panel.event`).
#[derive(Clone, Debug)]
pub struct Event {
    pub panel: String,
    /// The item, or the link. Empty for the wheel over the icon.
    pub item: String,
    pub event: What,
}
#[derive(Clone, Debug)]
pub enum What {
    Slide(f32),
    Mute(bool),
    /// The toggle's id, and is it on now.
    Toggle(String, bool),
    /// The id of an option of the item's menu.
    Choose(String),
    Link,
    /// Over the icon on the taskbar: notches, up is positive.
    Wheel(f32),
}
impl Event {
    pub fn read(p: &Json) -> Option<Event> {
        let v = p.at("value");
        let number = || if let Json::Num(n) = v { Some(*n as f32) } else { None };
        let event = match p.str("event")? {
            "slide" => What::Slide(number()?),
            "mute" => What::Mute(*v == Json::Bool(true)),
            "toggle" => What::Toggle(v.str("id")?.to_string(), v.bool("on")),
            "choose" => What::Choose(v.as_str()?.to_string()),
            "link" => What::Link,
            "wheel" => What::Wheel(number()?),
            _ => return None,
        };
        Some(Event { panel: p.str("panel")?.to_string(), item: p.str("item").unwrap_or("").to_string(), event })
    }
}

impl Host {
    /// What is in a panel, after `panel.open` and whenever it changes while it is open.
    pub fn panel_update(&self, panel: &str, content: Json) {
        self.notify("panel.update", Json::obj(vec![("panel", panel.into()), ("content", content)]));
    }
    /// The levels (0..1) of its items that have a meter, some 20 times a second while it is open.
    pub fn panel_levels(&self, panel: &str, levels: Vec<(String, f32)>) {
        let levels = Json::Obj(levels.into_iter().map(|(id, v)| (id, num(v))).collect());
        self.notify("panel.levels", Json::obj(vec![("panel", panel.into()), ("levels", levels)]));
    }
    /// The icon on the taskbar: another picture (code point), another tooltip.
    pub fn panel_icon(&self, panel: &str, glyph: Option<&str>, tip: &str) {
        self.notify("panel.icon", Json::obj(vec![("panel", panel.into()), ("glyph", glyph.map(Json::from).unwrap_or(Json::Null)), ("tip", tip.into())]));
    }
}
