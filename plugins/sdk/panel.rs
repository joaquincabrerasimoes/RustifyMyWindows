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
    /// A second line under the name.
    pub fn detail(self, text: &str) -> Item {
        self.with("detail", text.into())
    }
    /// Instead of the glyph: a PNG or JPEG as "data:image/png;base64,...".
    pub fn picture(self, data: &str) -> Item {
        self.with("picture", data.into())
    }
    /// The picture is of a person: a circle.
    pub fn round(self) -> Item {
        self.with("round", true.into())
    }
    /// What is gray in the picture is drawn in the color of the text.
    pub fn tint(self) -> Item {
        self.with("tint", true.into())
    }
    pub fn gauge(self, g: Gauge) -> Item {
        self.with("gauge", g.0)
    }
    /// Clicking the row is `What::Click`.
    pub fn click(self) -> Item {
        self.with("click", true.into())
    }
    /// List the apps that play on these output devices, each with its volume.
    pub fn apps(self, devices: &[&str]) -> Item {
        self.with("apps", Json::Arr(devices.iter().map(|d| (*d).into()).collect()))
    }
}

/// A level, such as a battery: the icon of a panel on the taskbar (`gauge` in the capabilities, `Host::panel_gauge`)
/// or at the right of an item. Styles: bar, battery, outline, inside, ring, text (docs/plugins.md).
#[derive(Clone)]
pub struct Gauge(pub Json);
impl Gauge {
    /// `value` is 0..1; None: not known.
    pub fn new(style: &str, value: Option<f32>, text: &str) -> Gauge {
        let mut g = Gauge(Json::obj(vec![("style", style.into()), ("text", text.into())]));
        if let Some(v) = value {
            g.0.set("value", num(v));
        }
        g
    }
    fn with(mut self, key: &str, v: Json) -> Gauge {
        self.0.set(key, v);
        self
    }
    pub fn charging(self, on: bool) -> Gauge {
        self.with("charging", on.into())
    }
    /// The battery stands up.
    pub fn upright(self, on: bool) -> Gauge {
        self.with("upright", on.into())
    }
    /// Asleep, or read some time ago: paler.
    pub fn dim(self, on: bool) -> Gauge {
        self.with("dim", on.into())
    }
    /// Code point in Segoe Fluent Icons.
    pub fn glyph(self, hex: &str) -> Gauge {
        self.with("glyph", hex.into())
    }
    /// "#RRGGBB"; without one it has the color of the text.
    pub fn color(self, c: &str) -> Gauge {
        self.with("color", c.into())
    }
    pub fn glyph_color(self, c: &str) -> Gauge {
        self.with("glyph_color", c.into())
    }
    /// Another battery in the same icon, in the styles that have one.
    pub fn second(self, g: Gauge) -> Gauge {
        self.with("second", g.0)
    }
}

/// The top of a panel: a large picture and a name, with small signs under it.
pub struct Hero {
    head: Json,
    signs: Vec<Json>,
}
impl Hero {
    pub fn new(title: &str) -> Hero {
        Hero { head: Json::obj(vec![("title", title.into())]), signs: vec![] }
    }
    fn with(mut self, key: &str, v: Json) -> Hero {
        self.head.set(key, v);
        self
    }
    pub fn sub(self, text: &str) -> Hero {
        self.with("sub", text.into())
    }
    pub fn glyph(self, hex: &str) -> Hero {
        self.with("glyph", hex.into())
    }
    pub fn picture(self, data: &str) -> Hero {
        self.with("picture", data.into())
    }
    /// Another picture around it, such as the edge of a phone; it fills what this one goes around.
    pub fn frame(self, data: &str) -> Hero {
        self.with("frame", data.into())
    }
    /// Clicking it is `What::Click` with this item.
    pub fn click(self, id: &str) -> Hero {
        self.with("id", id.into())
    }
    /// A small picture (or none), a text (or none), and what the mouse says over it.
    pub fn sign(mut self, picture: Option<&str>, text: &str, tip: &str) -> Hero {
        self.signs.push(Json::obj(vec![("picture", picture.map(Json::from).unwrap_or(Json::Null)), ("text", text.into()), ("tip", tip.into())]));
        self
    }
}

/// An option of a menu. `Opt::line()` is a line between them.
pub struct Opt(pub Json);
impl Opt {
    pub fn new(id: &str, label: &str) -> Opt {
        Opt(Json::obj(vec![("id", id.into()), ("label", label.into())]))
    }
    pub fn line() -> Opt {
        Opt::new("", "")
    }
    /// Checked.
    pub fn on(mut self, on: bool) -> Opt {
        self.0.set("on", on.into());
        self
    }
    /// A submenu.
    pub fn sub(label: &str, items: Vec<Opt>) -> Opt {
        Opt(Json::obj(vec![("label", label.into()), ("items", list(items))]))
    }
}
fn list(v: Vec<Opt>) -> Json {
    Json::Arr(v.into_iter().map(|o| o.0).collect())
}

/// A drawing, in 96-dpi units from its left top corner. Colors: text, dim, accent, on_accent, border, card, back or
/// danger, which follow the theme, with a percentage after a slash ("text/20"); or "#RRGGBB" and "#RRGGBBAA".
pub struct Canvas {
    size: (f32, f32),
    scale: f32,
    ops: Vec<Json>,
    places: Vec<Json>,
}
pub struct Font<'a> {
    pub size: f32,
    pub weight: i32,
    /// "left", "center", "right"
    pub align: &'a str,
    pub color: &'a str,
}
/// Left, top, width, height.
pub type Area = [f32; 4];
impl Canvas {
    pub fn new(w: f32, h: f32) -> Canvas {
        Canvas { size: (w, h), scale: 1.0, ops: vec![], places: vec![] }
    }
    /// All of it larger or smaller.
    pub fn scale(mut self, k: f32) -> Canvas {
        self.scale = k;
        self
    }
    fn op(&mut self, name: &str, at: Option<Area>, more: Vec<(&str, Json)>) {
        let mut v = vec![("op", name.into())];
        if let Some([x, y, w, h]) = at {
            v.extend([("x", num(x)), ("y", num(y)), ("w", num(w)), ("h", num(h))]);
        }
        v.extend(more);
        self.ops.push(Json::obj(v));
    }
    pub fn fill(&mut self, at: Area, radius: f32, color: &str) {
        self.op("rect", Some(at), vec![("radius", num(radius)), ("fill", color.into())]);
    }
    pub fn frame(&mut self, at: Area, radius: f32, width: f32, color: &str) {
        self.op("rect", Some(at), vec![("radius", num(radius)), ("line", color.into()), ("width", num(width))]);
    }
    pub fn disc(&mut self, (x, y): (f32, f32), r: f32, color: &str) {
        self.fill([x - r, y - r, 2.0 * r, 2.0 * r], r, color);
    }
    /// With round ends.
    pub fn line(&mut self, points: &[(f32, f32)], width: f32, color: &str) {
        self.op("line", None, vec![("points", flat(points)), ("width", num(width)), ("color", color.into())]);
    }
    pub fn poly(&mut self, points: &[(f32, f32)], color: &str) {
        self.op("poly", None, vec![("points", flat(points)), ("color", color.into())]);
    }
    /// `from` and `to` in turns, from the top clockwise.
    pub fn arc(&mut self, (x, y): (f32, f32), r: f32, (from, to): (f32, f32), width: f32, color: &str) {
        self.op("arc", None, vec![("x", num(x)), ("y", num(y)), ("radius", num(r)), ("from", num(from)), ("to", num(to)), ("width", num(width)), ("color", color.into())]);
    }
    /// One line, in the middle of the height.
    pub fn text(&mut self, at: Area, text: &str, f: Font) {
        self.op("text", Some(at), vec![("text", text.into()), ("size", num(f.size)), ("weight", (f.weight as i64).into()), ("align", f.align.into()), ("color", f.color.into())]);
    }
    /// As many lines as fit.
    pub fn words(&mut self, at: Area, text: &str, f: Font) {
        self.op("text", Some(at), vec![("text", text.into()), ("size", num(f.size)), ("weight", (f.weight as i64).into()), ("align", f.align.into()), ("color", f.color.into()), ("wrap", true.into())]);
    }
    /// Code point in Segoe Fluent Icons.
    pub fn glyph(&mut self, at: Area, hex: &str, size: f32, color: &str) {
        self.op("glyph", Some(at), vec![("glyph", hex.into()), ("size", num(size)), ("color", color.into())]);
    }
    /// "data:image/png;base64,..." or "file:" with a path; `cut` is the part of it to show, in 0..1.
    pub fn picture(&mut self, at: Area, picture: &str, cut: Area) {
        self.op("picture", Some(at), vec![("picture", picture.into()), ("cut", Json::Arr(cut.iter().map(|v| Json::Num((*v as f64 * 100_000.0).round() / 100_000.0)).collect()))]);
    }
    /// Clicking there is `What::Click` with this item. `hover`: it lights up under the mouse.
    pub fn place(&mut self, id: &str, [x, y, w, h]: Area, hover: bool) {
        self.places.push(Json::obj(vec![("id", id.into()), ("x", num(x)), ("y", num(y)), ("w", num(w)), ("h", num(h)), ("hover", hover.into())]));
    }
    fn json(self) -> Json {
        Json::obj(vec![("w", num(self.size.0)), ("h", num(self.size.1)), ("scale", num(self.scale)), ("ops", Json::Arr(self.ops)), ("places", Json::Arr(self.places))])
    }
}
fn flat(points: &[(f32, f32)]) -> Json {
    Json::Arr(points.iter().flat_map(|p| [num(p.0), num(p.1)]).collect())
}

pub struct Content {
    head: Vec<(String, Json)>,
    /// The next section starts a column.
    column: bool,
    sections: Vec<Json>,
    links: Vec<Json>,
    menus: Vec<(String, Json)>,
    notes: Vec<Json>,
}
impl Content {
    pub fn new(title: &str) -> Content {
        Content { head: vec![("title".into(), title.into())], column: false, sections: vec![], links: vec![], menus: vec![], notes: vec![] }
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
    /// Rows, with the sections side by side when the panel is one of the plugin's own: see `column`.
    pub fn grid(self) -> Content {
        self.with("layout", "grid".into())
    }
    /// In a `grid`: the section that comes next starts another column.
    pub fn column(mut self) -> Content {
        self.column = true;
        self
    }
    /// With `columns`: the sections are tabs, one shown at a time.
    pub fn tabs(self) -> Content {
        self.with("tabs", true.into())
    }
    /// A drawing of your own. Without anything else in the content, it is all there is in the panel.
    pub fn canvas(self, c: Canvas) -> Content {
        self.with("canvas", c.json())
    }
    /// The menu of the right button, in a pinned panel or a widget: `What::Choose` with an empty item.
    pub fn context(self, options: Vec<Opt>) -> Content {
        self.menu("context", options)
    }
    /// Instead of sections: why there is nothing to show.
    pub fn message(self, title: &str, text: &str) -> Content {
        self.with("message", Json::obj(vec![("title", title.into()), ("text", text.into())]))
    }
    pub fn hero(self, mut h: Hero) -> Content {
        h.head.set("signs", Json::Arr(h.signs));
        self.with("hero", h.head)
    }
    pub fn section(mut self, title: &str, items: Vec<Item>) -> Content {
        let mut s = Json::obj(vec![("title", title.into()), ("items", Json::Arr(items.into_iter().map(|i| i.0).collect()))]);
        if std::mem::take(&mut self.column) {
            s.set("column", true.into());
        }
        self.sections.push(s);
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
    /// An item with `click`, or the top of the panel.
    Click,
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
            "click" => What::Click,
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
    /// The same for a panel whose icon is a gauge.
    pub fn panel_gauge(&self, panel: &str, g: Gauge, tip: &str) {
        self.notify("panel.icon", Json::obj(vec![("panel", panel.into()), ("gauge", g.0), ("tip", tip.into())]));
    }
}
