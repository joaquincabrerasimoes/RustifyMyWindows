//! Panels of plugins (`provides=panels`, docs/plugins.md): a panel of their own with an icon on the
//! taskbar, a tab in the volume panel, or a card in the network, battery and quick settings ones.
//!
//! The plugin only says what is in it (`Content`: sections of items with a slider, a mute button,
//! toggles, a menu...); panelview.rs draws it, so it looks like our own panels and a plugin that
//! hangs can't freeze the taskbar. All messages are notifications: ours go out on one thread, in
//! order, and what the plugin sends is kept here for the window that shows the panel.
use super::host::Instance;
use crate::canvas::Canvas;
use crate::gauge::Gauge;
use crate::json::Json;
use crate::pics::Pic;
use crate::sys::*;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

/// To the window that shows a panel: there is something new. wparam: 0 the content, 1 the levels.
pub const WM_APP_PANEL: u32 = WM_APP + 921;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// An icon of its own on the taskbar, which opens it.
    Taskbar,
    /// In a panel of ours: a tab in the volume one, a card in the others.
    Volume,
    Network,
    Battery,
    Quick,
    /// On the screen all the time, without an icon or a header: the plugin adds and removes them.
    Widget,
}

/// Which panel: the plugin's id (of the account) and the id the plugin gave it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub plugin: String,
    pub id: String,
}

/// An icon in a file of the plugin's folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub file: String,
    pub index: i32,
    /// Of the plugin: another one has the icon read again.
    pub version: String,
    /// Only its shape counts, drawn in the color a glyph would have.
    pub tint: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Def {
    pub key: Key,
    pub title: String,
    pub glyph: char,
    /// Instead of the glyph.
    pub icon: Option<Picture>,
    /// On the taskbar instead of both: a level, such as a battery.
    pub gauge: Option<Gauge>,
    /// On a taskbar with room for it, instead of all of them: a drawing, with places to click.
    pub strip: Option<Arc<Canvas>>,
    pub tip: String,
    pub place: Place,
    /// The user can keep it open, and put it anywhere on the screen.
    pub pinnable: bool,
    /// A widget whose size the user changes with its corners: the plugin takes `panel.scale`.
    pub resizable: bool,
    /// Its icon goes before the hidden icons of the taskbar. None: the plugin has no setting for it, so it's ours.
    pub before: Option<bool>,
    /// The displays whose taskbar has its icon (shared/displays.rs). Empty: all of them.
    pub displays: Vec<String>,
}

// ------------------------------------------------------------------ what is in a panel

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub title: String,
    /// Small text at the right of the title.
    pub badge: String,
    /// Instead of the sections: why there are none (a title and a text).
    pub message: Option<(String, String)>,
    /// Above the sections: what the panel is about.
    pub hero: Option<Hero>,
    /// Items side by side with vertical sliders (a panel of its own only), or one under the other.
    pub columns: bool,
    /// Rows, but with the sections side by side while there is room (a panel of its own only).
    pub grid: bool,
    /// With columns: one section at a time, with tabs to choose it.
    pub tabs: bool,
    /// Drawn by the plugin with simple shapes; alone, it is all there is in the panel.
    pub canvas: Option<Arc<Canvas>>,
    pub sections: Vec<Section>,
    /// Links at the end: id, text.
    pub links: Vec<(String, String)>,
    /// Lists the menus of the items choose from.
    pub menus: HashMap<String, Vec<Opt>>,
    /// Volume panel: a text beside an output device and the apps playing on it.
    pub notes: Vec<(String, String)>,
}
/// A large picture with a name, and small signs under it (a phone: connected, battery...).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hero {
    /// Clicking it is an event of this item; empty: nothing to click.
    pub id: String,
    pub title: String,
    pub sub: String,
    pub glyph: Option<char>,
    pub picture: Option<Pic>,
    pub signs: Vec<Sign>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sign {
    pub glyph: Option<char>,
    pub picture: Option<Pic>,
    pub text: String,
    pub tip: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub title: String,
    /// In a grid: it starts the next column.
    pub column: bool,
    pub items: Vec<Item>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub sub: String,
    /// A second line under the title.
    pub detail: String,
    /// At the right of the row.
    pub gauge: Option<Gauge>,
    pub glyph: Option<char>,
    /// Instead of the glyph.
    pub picture: Option<Pic>,
    /// The picture is a circle (people).
    pub round: bool,
    /// What is gray in the picture has the color of the text.
    pub tint: bool,
    /// Clicking the row is an event.
    pub click: bool,
    pub slider: Option<Slider>,
    pub meter: bool,
    /// Has a mute button, and is it on.
    pub mute: Option<bool>,
    pub toggles: Vec<Toggle>,
    pub menu: Option<Menu>,
    /// Output devices whose apps are listed in it, with their volume.
    pub apps: Vec<String>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toggle {
    pub id: String,
    pub label: String,
    pub on: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    pub text: String,
    /// Its name in `Content::menus`, and the id of the option in use.
    pub list: String,
    pub chosen: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opt {
    /// Empty: a line between options.
    pub id: String,
    pub label: String,
    pub items: Vec<Opt>,
    /// Checked, besides the one the item says is in use.
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slider {
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    /// Double-clicking goes back to it.
    pub default: Option<f32>,
    /// Fine steps at the top, as the faders of a mixer.
    pub audio: bool,
    pub unit: String,
}
impl Slider {
    /// Where on the slider (0..1) a value is.
    pub fn pos(&self, v: f32) -> f32 {
        let d = ((self.max - v) / (self.max - self.min)).clamp(0.0, 1.0);
        1.0 - if self.audio { d.sqrt() } else { d }
    }
    /// The value at a place of the slider.
    pub fn at(&self, pos: f32) -> f32 {
        let d = 1.0 - pos.clamp(0.0, 1.0);
        self.fit(self.max - (self.max - self.min) * if self.audio { d * d } else { d })
    }
    /// Rounded to a step and inside of the range.
    pub fn fit(&self, v: f32) -> f32 {
        // (through whole steps, so that 0.1 steps give -6.1 and not -6.1000004)
        let v = if self.step > 0.0 { ((v as f64 / self.step as f64).round() * self.step as f64) as f32 } else { v };
        v.clamp(self.min, self.max)
    }
    /// One notch of the mouse wheel.
    pub fn notch(&self) -> f32 {
        if self.unit == "dB" { 1.0 } else { ((self.max - self.min) * 0.02).max(self.step) }
    }
    pub fn text(&self, v: f32) -> String {
        if self.unit == "dB" {
            let r = (v * 10.0).round() / 10.0;
            return if r > 0.0 { format!("+{r:.1} dB") } else if r == 0.0 { "0.0 dB".into() } else { format!("{r:.1} dB") };
        }
        let digits = if self.step > 0.0 && self.step < 1.0 { 1 } else { 0 };
        let sep = if self.unit.is_empty() || self.unit == "%" { "" } else { " " };
        format!("{v:.digits$}{sep}{}", self.unit)
    }
}

/// A plugin may send anything: enough for a big panel, and no more.
const MOST_SECTIONS: usize = 24;
const MOST_ITEMS: usize = 64;
const MOST_OPTIONS: usize = 400;

fn text(j: &Json, key: &str) -> String {
    j.str(key).unwrap_or("").chars().take(400).collect()
}
/// A code point of Segoe Fluent Icons in hexadecimal, as everywhere in the protocol.
fn glyph(j: &Json) -> Option<char> {
    j.str("glyph").and_then(|g| u32::from_str_radix(g, 16).ok()).and_then(char::from_u32)
}
fn slider(j: &Json) -> Option<Slider> {
    let n = |k: &str| j.num(k).map(|v| v as f32).filter(|v| v.is_finite());
    let (min, max) = (n("min").unwrap_or(0.0), n("max").unwrap_or(100.0));
    if j.is_null() || max <= min {
        return None;
    }
    Some(Slider {
        value: n("value").unwrap_or(min).clamp(min, max),
        min,
        max,
        step: n("step").unwrap_or(1.0).max(0.0),
        default: n("default").map(|v| v.clamp(min, max)),
        audio: j.str("curve") == Some("audio"),
        unit: text(j, "unit"),
    })
}
/// `deep`: how many submenus one can be in.
fn options(j: &Json, deep: u32) -> Vec<Opt> {
    j.arr().iter().take(MOST_OPTIONS).map(|o| Opt { id: text(o, "id"), label: text(o, "label"), on: o.bool("on"), items: if deep > 0 { options(o.at("items"), deep - 1) } else { vec![] } }).collect()
}
fn picture(j: &Json) -> Option<Pic> {
    j.str("picture").and_then(Pic::read)
}
fn hero(j: &Json) -> Option<Hero> {
    if j.is_null() {
        return None;
    }
    let signs = j.at("signs").arr().iter().take(8).map(|s| Sign { glyph: glyph(s), picture: picture(s), text: text(s, "text"), tip: text(s, "tip") }).collect();
    let picture = match (picture(j), j.str("frame").and_then(Pic::read)) {
        (Some(p), Some(f)) => Some(p.framed(&f)),
        (p, f) => p.or(f),
    };
    Some(Hero { id: text(j, "id"), title: text(j, "title"), sub: text(j, "sub"), glyph: glyph(j), picture, signs })
}
fn item(j: &Json) -> Item {
    Item {
        id: text(j, "id"),
        title: text(j, "title"),
        sub: text(j, "sub"),
        detail: text(j, "detail"),
        gauge: crate::gauge::read(j.at("gauge")),
        glyph: glyph(j),
        picture: picture(j),
        round: j.bool("round"),
        tint: j.bool("tint"),
        click: j.bool("click"),
        slider: slider(j.at("slider")),
        meter: j.bool("meter"),
        mute: j.get("mute").and_then(|m| if let Json::Bool(b) = m { Some(*b) } else { None }),
        toggles: j.at("toggles").arr().iter().take(MOST_ITEMS).map(|t| Toggle { id: text(t, "id"), label: text(t, "label"), on: t.bool("on") }).collect(),
        menu: j.get("menu").filter(|m| !m.is_null()).map(|m| Menu { text: text(m, "text"), list: text(m, "list"), chosen: text(m, "chosen") }),
        apps: j.at("apps").arr().iter().filter_map(|a| a.as_str()).map(str::to_string).collect(),
    }
}
/// (Reads the pictures in it: not on a UI thread.)
pub fn parse(j: &Json) -> Content {
    Content {
        title: text(j, "title"),
        badge: text(j, "badge"),
        message: j.get("message").filter(|m| !m.is_null()).map(|m| (text(m, "title"), text(m, "text"))),
        hero: hero(j.at("hero")),
        columns: j.str("layout") == Some("columns"),
        grid: j.str("layout") == Some("grid"),
        tabs: j.bool("tabs"),
        canvas: Canvas::read(j.at("canvas")).map(Arc::new),
        sections: j.at("sections").arr().iter().take(MOST_SECTIONS).map(|s| Section { title: text(s, "title"), column: s.bool("column"), items: s.at("items").arr().iter().take(MOST_ITEMS).map(item).collect() }).collect(),
        links: j.at("links").arr().iter().take(8).map(|l| (text(l, "id"), text(l, "label"))).collect(),
        menus: match j.at("menus") {
            Json::Obj(v) => v.iter().map(|(k, o)| (k.clone(), options(o, 2))).collect(),
            _ => HashMap::new(),
        },
        notes: j.at("notes").arr().iter().take(MOST_ITEMS).map(|n| (text(n, "device"), text(n, "text"))).collect(),
    }
}

// ------------------------------------------------------------------ which panels there are

/// What `panel.icon` changed since the plugin declared its panels: glyph, tooltip, gauge, drawing.
type Changed = (Option<char>, Option<String>, Option<Gauge>, Option<Arc<Canvas>>);
static ICONS: Mutex<Option<HashMap<Key, Changed>>> = Mutex::new(None);

/// Where the user dragged an icon, until its plugin declares its panels again.
static SIDES: Mutex<Option<HashMap<Key, bool>>> = Mutex::new(None);
/// The user dragged the icon to the other side of the hidden icons: the plugin has a setting for it.
pub fn set_before(key: &Key, on: bool) {
    SIDES.lock().unwrap().get_or_insert_with(HashMap::new).insert(key.clone(), on);
    send(key, "panel.side", vec![("side", if on { "left" } else { "right" }.into())]);
}
/// The user made a widget larger or smaller: the `scale` its drawing has to have.
pub fn scaled(key: &Key, scale: f32) {
    send(key, "panel.scale", vec![("scale", Json::Num((scale as f64 * 100.0).round() / 100.0))]);
}
/// The user closed a widget: the plugin takes it off its list.
pub fn dismissed(key: &Key) {
    send(key, "panel.closed", vec![]);
}

/// Panels of one plugin.
const MOST_PANELS: usize = 32;

/// The panels of the plugins that run in this process (never waits for one).
pub fn list() -> Vec<Def> {
    let mut running: Vec<Arc<Instance>> = super::RUNNING.lock().unwrap().iter().filter(|i| i.alive()).cloned().collect();
    running.sort_by(|a, b| a.id.cmp(&b.id));
    let icons = ICONS.lock().unwrap();
    let mut v = vec![];
    for i in running {
        for p in i.caps.lock().unwrap().at("panels").arr().iter().take(MOST_PANELS) {
            let key = Key { plugin: i.id.clone(), id: text(p, "id") };
            let place = match p.str("place").unwrap_or("taskbar") {
                "taskbar" => Place::Taskbar,
                "volume" => Place::Volume,
                "network" => Place::Network,
                "battery" => Place::Battery,
                "quick" => Place::Quick,
                "widget" => Place::Widget,
                _ => continue,
            };
            let title = p.str("title").unwrap_or(&i.manifest.name).to_string();
            let now = icons.as_ref().and_then(|m| m.get(&key)).cloned().unwrap_or_default();
            // (a glyph sent with `panel.icon` comes first: it says something)
            let icon = p.str("icon").filter(|f| now.0.is_none() && !f.is_empty() && !f.contains(['/', '\\', ':'])).map(|f| {
                let (file, index) = f.rsplit_once(',').and_then(|(f, n)| Some((f, n.trim().parse::<u16>().ok()?))).unwrap_or((f, 0));
                Picture { file: format!(r"{}\{file}", i.dir), index: index as i32, version: i.manifest.version.clone(), tint: p.bool("tint") }
            });
            let before = p.str("side").map(|s| s == "left");
            let moved = SIDES.lock().unwrap().as_ref().and_then(|m| m.get(&key).copied());
            v.push(Def {
                icon,
                before: before.map(|b| moved.unwrap_or(b)),
                gauge: now.2.or_else(|| crate::gauge::read(p.at("gauge"))).filter(|_| place == Place::Taskbar),
                strip: now.3.filter(|_| place == Place::Taskbar),
                glyph: now.0.or_else(|| glyph(p)).unwrap_or(i.manifest.glyph),
                tip: now.1.or_else(|| p.str("tip").map(str::to_string)).unwrap_or_else(|| title.clone()),
                key,
                title,
                place,
                displays: p.at("displays").arr().iter().take(32).filter_map(|d| d.as_str().map(str::to_string)).collect(),
                pinnable: place == Place::Widget || place == Place::Taskbar && p.bool("pinnable"),
                resizable: place == Place::Widget && p.bool("resizable"),
            });
        }
    }
    v
}
pub fn at(place: Place) -> Vec<Def> {
    list().into_iter().filter(|d| d.place == place).collect()
}

/// The ones with an icon on the taskbar of this display, which has these names.
pub fn on_taskbar(display: &[String]) -> Vec<Def> {
    let mut v = at(Place::Taskbar);
    v.retain(|d| d.displays.is_empty() || d.displays.iter().any(|x| display.iter().any(|y| x.eq_ignore_ascii_case(y))));
    v
}

// ------------------------------------------------------------------ open panels

#[derive(Default)]
struct Live {
    /// The window that shows it, 0 when closed (the content stays, for the next time).
    hwnd: HWND,
    content: Option<Arc<Content>>,
    levels: HashMap<String, f32>,
}
static LIVE: Mutex<Option<HashMap<Key, Live>>> = Mutex::new(None);

fn live<R>(f: impl FnOnce(&mut HashMap<Key, Live>) -> R) -> R {
    f(LIVE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

/// `hwnd` shows the panel: the plugin is asked for the content, which comes as WM_APP_PANEL.
pub fn open(key: &Key, place: Place, hwnd: HWND) {
    live(|m| m.entry(key.clone()).or_default().hwnd = hwnd);
    let place = format!("{place:?}").to_ascii_lowercase();
    send(key, "panel.open", vec![("place", place.into())]);
}
pub fn close(key: &Key, hwnd: HWND) {
    let was = live(|m| m.get_mut(key).filter(|l| l.hwnd == hwnd).map(|l| l.hwnd = 0).is_some());
    if was {
        send(key, "panel.close", vec![]);
    }
}
/// The content it has, or had the last time.
pub fn content(key: &Key) -> Option<Arc<Content>> {
    live(|m| m.get(key).and_then(|l| l.content.clone()))
}
pub fn levels(key: &Key) -> HashMap<String, f32> {
    live(|m| m.get(key).map(|l| l.levels.clone()).unwrap_or_default())
}

/// The user did something: `event` is slide, mute, toggle, choose, click, link or wheel.
pub fn event(key: &Key, item: &str, event: &str, value: Json) {
    send(key, "panel.event", vec![("item", item.into()), ("event", event.into()), ("value", value)]);
}

struct Out {
    plugin: String,
    method: &'static str,
    params: Json,
}
/// Messages to plugins, sent by a thread: writing to one that doesn't read could wait.
fn send(key: &Key, method: &'static str, mut params: Vec<(&str, Json)>) {
    params.insert(0, ("panel", key.id.clone().into()));
    tell(&key.plugin, method, Json::obj(params));
}
/// The same for any notification.
pub fn tell(plugin: &str, method: &'static str, params: Json) {
    static TX: Mutex<Option<Sender<Out>>> = Mutex::new(None);
    let out = Out { plugin: plugin.to_string(), method, params };
    let mut tx = TX.lock().unwrap_or_else(|e| e.into_inner());
    let tx = tx.get_or_insert_with(|| {
        let (tx, rx) = channel::<Out>();
        std::thread::Builder::new()
            .name("plugin-panels".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut batch = vec![first];
                    batch.extend(rx.try_iter());
                    let slide = |o: &Out| o.params.str("event") == Some("slide");
                    for i in 0..batch.len() {
                        let o = &batch[i];
                        // of a slider being dragged only the last place matters
                        if slide(o) && batch[i + 1..].iter().any(|l| slide(l) && l.plugin == o.plugin && ["panel", "item"].iter().all(|k| l.params.at(k) == o.params.at(k))) {
                            continue;
                        }
                        if let Some(inst) = super::running(&o.plugin) {
                            // a click may open a window of the plugin: let it come to the front
                            if matches!(o.params.str("event"), Some("click" | "link" | "choose")) {
                                if let Some(pid) = inst.pid() {
                                    unsafe { AllowSetForegroundWindow(pid) };
                                }
                            }
                            inst.notify(o.method, o.params.clone());
                        }
                    }
                }
            })
            .ok();
        tx
    });
    let _ = tx.send(out);
}

// ------------------------------------------------------------------ from the plugin

/// `panel.update`, `panel.levels` and `panel.icon`.
pub fn incoming(inst: &Arc<Instance>, method: &str, p: &Json) -> Result<Json, String> {
    let key = Key { plugin: inst.id.clone(), id: p.str("panel").ok_or(tr!("panel missing"))?.to_string() };
    let tell = |hwnd: HWND, what: usize| {
        if hwnd != 0 {
            unsafe { PostMessageW(hwnd, WM_APP_PANEL, what, 0) };
        }
    };
    match method {
        "panel.update" => {
            let c = Arc::new(parse(p.at("content")));
            let h = live(|m| {
                let l = m.entry(key).or_default();
                l.content = Some(c);
                l.hwnd
            });
            tell(h, 0);
        }
        "panel.levels" => {
            let Json::Obj(v) = p.at("levels") else { return Err(tr!("levels missing").into()) };
            let h = live(|m| {
                let l = m.entry(key).or_default();
                l.levels = v.iter().take(256).filter_map(|(k, v)| if let Json::Num(n) = v { Some((k.clone(), (*n as f32).clamp(0.0, 1.0))) } else { None }).collect();
                l.hwnd
            });
            tell(h, 1);
        }
        _ => {
            // (read before the lock: it may have pictures)
            let new = (glyph(p), p.str("tip").map(str::to_string), crate::gauge::read(p.at("gauge")), Canvas::read(p.at("canvas")).map(Arc::new));
            ICONS.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, new);
            crate::app::broadcast(super::WM_APP_PLUGINS, super::what::PANELS, 0);
        }
    }
    Ok(Json::Null)
}

/// The plugin declared its panels again, or stopped: forget what was said about the old ones.
pub fn forget(plugin: &str) {
    if let Some(m) = ICONS.lock().unwrap().as_mut() {
        m.retain(|k, _| k.plugin != plugin);
    }
    if let Some(m) = SIDES.lock().unwrap().as_mut() {
        m.retain(|k, _| k.plugin != plugin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faders() {
        let s = Slider { value: 0.0, min: -60.0, max: 12.0, step: 0.1, default: Some(0.0), audio: true, unit: "dB".into() };
        assert_eq!((s.at(1.0), s.at(0.0), s.at(2.0)), (12.0, -60.0, 12.0));
        for i in 0..=100 {
            let x = i as f32 / 100.0;
            assert!((s.pos(s.at(x)) - x).abs() < 0.03, "{x}");
        }
        assert_eq!((s.text(-6.04), s.text(3.0), s.text(-0.01)), ("-6.0 dB".into(), "+3.0 dB".into(), "0.0 dB".into()));
        let p = Slider { value: 0.0, min: 0.0, max: 100.0, step: 1.0, default: None, audio: false, unit: "%".into() };
        assert_eq!((p.at(0.5), p.text(50.0)), (50.0, "50%".into()));
    }
}
