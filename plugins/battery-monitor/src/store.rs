//! What the user chose and what was read last, in the plugin's folder: `config.json` and `devices.json`.
use crate::json::{self, Json};
use crate::model::{DeviceKind, DeviceStatus};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A device that wasn't there for this long is forgotten, unless the user changed something of it.
const KEEP: u64 = 30 * 24 * 3600;
pub const MAX_ICONS: usize = 32;

pub const KINDS: [(DeviceKind, &str, &str); 9] = [
    (DeviceKind::Mouse, "Mouse", "E962"),
    (DeviceKind::Keyboard, "Keyboard", "E765"),
    (DeviceKind::Headset, "Headset", "E7F6"),
    (DeviceKind::Gamepad, "Controller", "E7FC"),
    (DeviceKind::Phone, "Phone", "E8EA"),
    (DeviceKind::Speaker, "Speaker", "E7F5"),
    (DeviceKind::Microphone, "Microphone", "E720"),
    (DeviceKind::Touchpad, "Touchpad", "EFA5"),
    (DeviceKind::Other, "Other", "E772"),
];
/// The translated names of `KINDS`.
pub fn kind_name(k: DeviceKind) -> &'static str {
    match k {
        DeviceKind::Mouse => tr!("Mouse"),
        DeviceKind::Keyboard => tr!("Keyboard"),
        DeviceKind::Headset => tr!("Headset"),
        DeviceKind::Gamepad => tr!("Controller"),
        DeviceKind::Phone => tr!("Phone"),
        DeviceKind::Speaker => tr!("Speaker"),
        DeviceKind::Microphone => tr!("Microphone"),
        DeviceKind::Touchpad => tr!("Touchpad"),
        DeviceKind::Other => tr!("Other"),
    }
}
pub fn glyph(k: DeviceKind, bluetooth: bool) -> &'static str {
    match k {
        DeviceKind::Other if bluetooth => "E702",
        _ => KINDS.iter().find(|x| x.0 == k).map_or("E772", |x| x.2),
    }
}
pub fn kind_id(k: DeviceKind) -> &'static str {
    KINDS.iter().find(|x| x.0 == k).map_or("Other", |x| x.1)
}
pub fn kind_of(id: &str) -> Option<DeviceKind> {
    KINDS.iter().find(|x| x.1 == id).map(|x| x.0)
}

/// Of one device. `warn`: the level, or None for the general one, or 0 for never.
#[derive(Clone, Default, PartialEq)]
pub struct Prefs {
    pub name: String,
    pub kind: Option<DeviceKind>,
    pub hidden: bool,
    pub warn: Option<u8>,
}
#[derive(Clone, PartialEq)]
pub struct Icon {
    /// Never changes, never says which device it is.
    pub id: String,
    /// The key of the device; empty: all of them.
    pub device: String,
    /// The key of another device whose battery is in the same icon, such as the spare one of a headset. Empty: none.
    /// Only in the styles that have a battery.
    pub second: String,
    /// bar, battery, outline, inside, ring, text
    pub style: String,
    /// The battery stands up, in the styles that have one.
    pub upright: bool,
    /// auto, brand, accent, text or #RRGGBB
    pub color: String,
    pub glyph_color: String,
    pub number: bool,
    pub hide_off: bool,
    /// On the taskbar, before the hidden icons.
    pub left: bool,
    /// The displays whose taskbar has it (shared/displays.rs). Empty: all of them, also the ones to come.
    pub displays: Vec<String>,
}
#[derive(Clone, PartialEq)]
pub struct General {
    pub minutes: u32,
    /// 0: never
    pub warn: u8,
    pub tiers: bool,
    pub full: bool,
    pub keep_level: bool,
    /// Devices that only say a rough level: its number instead of its word.
    pub rough_number: bool,
    pub g435: bool,
}
#[derive(Clone)]
pub struct Seen {
    pub status: DeviceStatus,
    /// Seconds since 1970; 0: never read.
    pub read: u64,
    pub there: u64,
}
#[derive(Clone)]
pub struct Store {
    pub dir: PathBuf,
    pub general: General,
    pub icons: Vec<Icon>,
    pub prefs: BTreeMap<String, Prefs>,
    pub seen: Vec<Seen>,
    next: u32,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
fn read(p: &Path) -> Json {
    std::fs::read_to_string(p).ok().and_then(|s| json::parse(&s).ok()).unwrap_or(Json::Null)
}
/// Whole or not at all.
fn write(p: &Path, j: &Json) {
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, j.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}
fn flag(j: &Json, key: &str, default: bool) -> bool {
    match j.get(key) {
        Some(Json::Bool(b)) => *b,
        _ => default,
    }
}

impl Icon {
    /// Its style has a battery, which can stand up.
    pub fn has_battery(&self) -> bool {
        matches!(self.style.as_str(), "battery" | "outline" | "inside")
    }
    pub fn new(id: String, device: &str) -> Icon {
        Icon { id, device: device.into(), second: String::new(), style: "bar".into(), upright: false, color: "auto".into(), glyph_color: "text".into(), number: true, hide_off: false, left: false, displays: vec![] }
    }
}

impl Seen {
    fn new(mut s: DeviceStatus, last: Option<Seen>, t: u64) -> Seen {
        let mut read = if s.percent.is_some() && !s.asleep && s.connected { t } else { 0 };
        if let Some(l) = last {
            if read == 0 {
                read = l.read;
            }
            if s.percent.is_none() && !s.raw_report_policy {
                s.percent = l.status.percent;
                if s.level_text.is_empty() {
                    s.level_text = l.status.level_text;
                    s.coarse = l.status.coarse;
                }
            }
        }
        Seen { status: s, read, there: t }
    }
}

impl Store {
    pub fn load(dir: &str) -> Store {
        let dir = PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        let c = read(&dir.join("config.json"));
        let g = c.at("general");
        let general = General {
            minutes: g.num("minutes").map_or(2, |v| v.clamp(1.0, 60.0) as u32),
            warn: g.num("warn").map_or(20, |v| v.clamp(0.0, 95.0) as u8),
            tiers: flag(g, "tiers", true),
            full: flag(g, "full", false),
            keep_level: flag(g, "keep_level", true),
            rough_number: flag(g, "rough_number", false),
            g435: flag(g, "g435", false),
        };
        let text = |j: &Json, k: &str, d: &str| j.str(k).unwrap_or(d).to_string();
        let mut icons: Vec<Icon> = c
            .at("icons")
            .arr()
            .iter()
            .filter(|i| i.str("id").is_some_and(|s| !s.is_empty()))
            .map(|i| Icon {
                id: text(i, "id", ""),
                device: text(i, "device", ""),
                second: text(i, "second", ""),
                style: text(i, "style", "bar"),
                upright: i.bool("upright"),
                color: text(i, "color", "auto"),
                glyph_color: text(i, "glyph_color", "text"),
                number: flag(i, "number", true),
                hide_off: i.bool("hide_off"),
                left: i.bool("left"),
                displays: i.at("displays").arr().iter().filter_map(|d| d.as_str().map(str::to_string)).collect(),
            })
            .take(MAX_ICONS)
            .collect();
        if c.get("icons").is_none() {
            icons.push(Icon::new("all".into(), ""));
        }
        let mut prefs = BTreeMap::new();
        for p in c.at("devices").arr() {
            if let Some(key) = p.str("key") {
                prefs.insert(key.to_string(), Prefs { name: text(p, "name", ""), kind: p.str("kind").and_then(kind_of), hidden: p.bool("hidden"), warn: p.num("warn").map(|v| v.clamp(0.0, 95.0) as u8) });
            }
        }
        let mut seen = vec![];
        for d in read(&dir.join("devices.json")).arr() {
            let (Some(key), Some(name)) = (d.str("key"), d.str("name")) else { continue };
            let mut s = DeviceStatus::new(key, name, d.str("via").unwrap_or(""), d.str("kind").and_then(kind_of).unwrap_or_default());
            s.percent = d.num("percent").map(|v| v.clamp(0.0, 100.0) as u8);
            s.level_text = text(d, "level", "");
            s.coarse = d.bool("coarse");
            s.vid = d.num("vid").map_or(0, |v| v as u16);
            s.connected = false;
            seen.push(Seen { status: s, read: d.num("read").map_or(0, |v| v as u64), there: d.num("there").map_or(0, |v| v as u64) });
        }
        let next = c.num("next").map_or(1, |v| v as u32);
        Store { dir, general, icons, prefs, seen, next }
    }
    pub fn save(&self) {
        let g = &self.general;
        let general = Json::obj(vec![
            ("minutes", (g.minutes as i64).into()),
            ("warn", (g.warn as i64).into()),
            ("tiers", g.tiers.into()),
            ("full", g.full.into()),
            ("keep_level", g.keep_level.into()),
            ("rough_number", g.rough_number.into()),
            ("g435", g.g435.into()),
        ]);
        let icons = self
            .icons
            .iter()
            .map(|i| {
                Json::obj(vec![
                    ("id", i.id.as_str().into()),
                    ("device", i.device.as_str().into()),
                    ("second", i.second.as_str().into()),
                    ("style", i.style.as_str().into()),
                    ("upright", i.upright.into()),
                    ("color", i.color.as_str().into()),
                    ("glyph_color", i.glyph_color.as_str().into()),
                    ("number", i.number.into()),
                    ("hide_off", i.hide_off.into()),
                    ("left", i.left.into()),
                    ("displays", Json::Arr(i.displays.iter().map(|d| d.as_str().into()).collect())),
                ])
            })
            .collect();
        let devices = self
            .prefs
            .iter()
            .filter(|p| *p.1 != Prefs::default())
            .map(|(key, p)| {
                let mut j = Json::obj(vec![("key", key.as_str().into()), ("name", p.name.as_str().into()), ("hidden", p.hidden.into())]);
                if let Some(k) = p.kind {
                    j.set("kind", kind_id(k).into());
                }
                if let Some(w) = p.warn {
                    j.set("warn", (w as i64).into());
                }
                j
            })
            .collect();
        write(&self.dir.join("config.json"), &Json::obj(vec![("general", general), ("icons", Json::Arr(icons)), ("devices", Json::Arr(devices)), ("next", (self.next as i64).into())]));
    }
    pub fn save_seen(&self) {
        let list = self
            .seen
            .iter()
            .filter(|d| !d.status.unsupported)
            .map(|d| {
                let s = &d.status;
                let mut j = Json::obj(vec![
                    ("key", s.key.as_str().into()),
                    ("name", s.name.as_str().into()),
                    ("via", s.via.as_str().into()),
                    ("kind", kind_id(s.kind).into()),
                    ("vid", (s.vid as i64).into()),
                    ("level", s.level_text.as_str().into()),
                    ("coarse", s.coarse.into()),
                    ("read", (d.read as i64).into()),
                    ("there", (d.there as i64).into()),
                ]);
                if let Some(p) = s.percent {
                    j.set("percent", (p as i64).into());
                }
                j
            })
            .collect();
        write(&self.dir.join("devices.json"), &Json::Arr(list));
    }
    pub fn add_icon(&mut self, device: &str) {
        if self.icons.len() < MAX_ICONS {
            self.icons.push(Icon::new(format!("i{}", self.next), device));
            self.next += 1;
        }
    }
    pub fn prefs(&self, key: &str) -> Prefs {
        self.prefs.get(key).cloned().unwrap_or_default()
    }
    pub fn name(&self, s: &DeviceStatus) -> String {
        match self.prefs.get(&s.key) {
            Some(p) if !p.name.is_empty() => p.name.clone(),
            _ => s.name.clone(),
        }
    }
    pub fn kind(&self, s: &DeviceStatus) -> DeviceKind {
        self.prefs.get(&s.key).and_then(|p| p.kind).unwrap_or(s.kind)
    }
    pub fn glyph(&self, s: &DeviceStatus) -> &'static str {
        glyph(self.kind(s), s.via == "Bluetooth")
    }
    /// The level its warning comes at; None: never.
    pub fn warn_at(&self, key: &str) -> Option<u8> {
        self.prefs.get(key).and_then(|p| p.warn).or(Some(self.general.warn)).filter(|w| *w > 0)
    }
    /// What goes in the panels: not the hidden ones, and none that can't say its battery.
    pub fn shown(&self) -> Vec<&Seen> {
        self.seen.iter().filter(|d| !d.status.unsupported && !self.prefs.get(&d.status.key).is_some_and(|p| p.hidden)).collect()
    }
    /// One device of a reading that isn't over: it says nothing about the others.
    pub fn found(&mut self, s: DeviceStatus) {
        let last = self.seen.iter().position(|o| o.status.key == s.key).map(|i| self.seen.remove(i));
        self.seen.push(Seen::new(s, last, now()));
    }
    /// What was just read, with the last known level of the ones that don't say it now.
    pub fn merge(&mut self, list: Vec<DeviceStatus>) {
        let t = now();
        let mut old = std::mem::take(&mut self.seen);
        for s in list {
            let last = old.iter().position(|o| o.status.key == s.key).map(|i| old.remove(i));
            self.seen.push(Seen::new(s, last, t));
        }
        for mut o in old {
            if o.status.connected && t.saturating_sub(o.there) < o.status.grace_sec as u64 {
                self.seen.push(o);
                continue;
            }
            o.status.connected = false;
            o.status.charging = false;
            o.status.full = false;
            let used = self.prefs.contains_key(&o.status.key) || self.icons.iter().any(|i| i.device == o.status.key || i.second == o.status.key);
            if !o.status.unsupported && (used || t.saturating_sub(o.there) < KEEP) {
                self.seen.push(o);
            }
        }
    }
}
