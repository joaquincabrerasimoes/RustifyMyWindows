//! The Settings pages of the Control Panel: every page of Windows' Settings app,
//! drawn here from the catalogue and the values of engine.rs. A page that needs
//! more than rows of controls (arranging displays, the list of installed apps...)
//! has a purpose-built part in `native/`, drawn above or instead of the rows.
use super::catalog::{Action, Page};
use super::engine::{self, Item, Node};
use super::native;
use super::{Cp, Hot, Pen};
use crate::gfx;
use crate::json::Json;
use crate::popmenu::{self, Icon, PItem};
use crate::sys::*;
use crate::util::*;
use std::collections::HashSet;

/// What a control does.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Toggle,
    Choose,
    Slide,
    Edit,
    Press,
    Expand,
}

/// State of the page on screen.
#[derive(Default)]
pub struct View {
    pub key: String,
    pub native: Option<Box<dyn native::Native>>,
    /// `native` is out, handling a click (it may have a menu open): keep the picture there is.
    pub busy: bool,
    /// Expanders the user opened or closed (the ones that start the other way).
    flipped: HashSet<String>,
    /// Slider being dragged: setting, track, value.
    pub drag: Option<(String, RECT, f64)>,
}

// ------------------------------------------------------------------ search
struct Entry {
    name: String,
    /// The page it is on; empty for a page itself.
    on: String,
    key: &'static str,
    low: String,
}
/// Every page and setting by name, and whether that is all of them yet.
static INDEX: std::sync::Mutex<(Vec<Entry>, bool)> = std::sync::Mutex::new((Vec::new(), false));

/// Starts reading the names, once per process: Windows takes its time for each of them, so it is done
/// before anyone searches. The pages come first, and what is there can be searched meanwhile.
pub(super) fn build_index() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| {
            let t0 = std::time::Instant::now();
            let redraw = || super::WINDOWS.lock().unwrap().iter().for_each(|&w| invalidate(w));
            if let Some(v) = load_index() {
                debug!("settings index: {} read in {:?}", v.len(), t0.elapsed());
                *INDEX.lock().unwrap() = (v, true);
                return redraw();
            }
            com_init();
            let pages: Vec<_> = engine::catalogue().pages.iter().filter(|p| engine::cat_of(p.key).is_some() && page_applies(p.id)).map(|p| (p, engine::page_title(p.key))).collect();
            let mut seen: HashSet<(String, String)> = HashSet::new();
            // (a row with the name of a page leads there)
            let titles: HashSet<String> = pages.iter().map(|p| p.1.to_lowercase()).collect();
            let mut add = |name: String, on: &str, key: &'static str| {
                if !on.is_empty() && titles.contains(&name.to_lowercase()) {
                    return;
                }
                if seen.insert((name.to_lowercase(), on.to_lowercase())) {
                    let low = format!("{name} {on}").to_lowercase();
                    INDEX.lock().unwrap().0.push(Entry { name, on: on.into(), key, low });
                }
            };
            for (p, title) in &pages {
                add(title.clone(), "", p.key);
            }
            // what our own pages have
            for (key, name) in NAMES.lines().filter_map(|l| l.split_once('\t')) {
                let name = crate::i18n::tr(name);
                if let Some((p, title)) = pages.iter().find(|p| p.0.key == key).filter(|p| p.1 != name) {
                    add(name.into(), title, p.key);
                }
            }
            redraw();
            // each text takes a moment: several at a time
            let next = std::sync::atomic::AtomicUsize::new(0);
            let add = std::sync::Mutex::new(add);
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| {
                        com_init();
                        while let Some((p, title)) = pages.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                            for s in engine::settings_of(&p.nodes) {
                                if hidden(s.tpl) || s.text_only && s.link.is_empty() {
                                    continue;
                                }
                                if let Some(n) = engine::label(s.id).0.filter(|n| is_name(n) && !n.eq_ignore_ascii_case(title)) {
                                    add.lock().unwrap()(n, title, p.key);
                                }
                            }
                        }
                    });
                }
            });
            INDEX.lock().unwrap().1 = true;
            redraw();
            save_index();
            debug!("settings index: {} in {:?}", INDEX.lock().unwrap().0.len(), t0.elapsed());
        });
    });
}
/// The rows of our own pages, by page key; see `collect_names`.
const NAMES: &str = include_str!("names.txt");

fn index_file() -> String {
    expand_env("%LOCALAPPDATA%\\RustyExplorer\\settings-index.txt")
}
/// What the names depend on: this version, Windows' version and its language.
fn index_stamp() -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    const K: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let build = reg_get_string(HKEY_LOCAL_MACHINE, K, "CurrentBuildNumber").unwrap_or_default();
    let ubr = reg_get_dword(HKEY_LOCAL_MACHINE, K, "UBR").unwrap_or(0);
    let exe = std::fs::metadata(exe_path()).map(|m| m.len()).unwrap_or(0);
    format!("1 {} {exe} {build}.{ubr} {} {}", env!("CARGO_PKG_VERSION"), unsafe { GetUserDefaultUILanguage() }, crate::i18n::code())
}
fn load_index() -> Option<Vec<Entry>> {
    let text = std::fs::read_to_string(index_file()).ok()?;
    let mut lines = text.lines();
    if lines.next()? != index_stamp() {
        return None;
    }
    let keys: std::collections::HashMap<&str, &'static str> = engine::catalogue().pages.iter().map(|p| (p.key, p.key)).collect();
    let v: Vec<Entry> = lines
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (key, name, on) = (keys.get(f.next()?)?, f.next()?, f.next()?);
            Some(Entry { name: name.into(), on: on.into(), key, low: format!("{name} {on}").to_lowercase() })
        })
        .collect();
    (!v.is_empty()).then_some(v)
}
fn save_index() {
    let mut s = index_stamp();
    for e in &INDEX.lock().unwrap().0 {
        let one = |t: &str| t.replace(['\t', '\r', '\n'], " ");
        s.push_str(&format!("\n{}\t{}\t{}", e.key, one(&e.name), one(&e.on)));
    }
    // whole or not at all: other windows read it
    let tmp = format!("{}.{}", index_file(), std::process::id());
    if std::fs::write(&tmp, s).is_ok() && std::fs::rename(&tmp, index_file()).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}
/// The name of a setting, not a sentence about the state of something.
fn is_name(s: &str) -> bool {
    s.chars().count() < 70 && !s.ends_with(['.', '!', ':']) && !s.contains(['{', '%', '\n']) && !s.contains(". ")
}
/// Settings that match all the words: (name, page it is on, page key), and whether all could be looked at.
pub(super) fn matches(words: &[&str]) -> (Vec<(String, String, &'static str)>, bool) {
    let g = INDEX.lock().unwrap();
    let mut v: Vec<&Entry> = g.0.iter().filter(|e| words.iter().all(|w| e.low.contains(w))).collect();
    // what was typed is in the name, best at its start; pages before settings
    let first = words.first().copied().unwrap_or("");
    v.sort_by_cached_key(|e| {
        let n = e.name.to_lowercase();
        (!n.starts_with(first), !words.iter().all(|w| n.contains(w)), !e.on.is_empty(), n)
    });
    (v.into_iter().map(|e| (e.name.clone(), e.on.clone(), e.key)).collect(), g.1)
}

struct Row<'a> {
    id: &'a str,
    name: String,
    desc: String,
    level: i32,
}

const HIDDEN: &[&str] = &["NoShow", "Hidden", "Invisible", "TroubleshootEntry"];
/// Pages for hardware this PC may not have.
fn page_applies(id: &str) -> bool {
    let digitizer = unsafe { GetSystemMetrics(94 /*SM_DIGITIZER*/) };
    match id {
        "SettingsPageDevicesTouch" => digitizer & 0x3 != 0,
        "SettingsPageDevicesPen" => digitizer & 0xc != 0,
        "SettingsPageNetworkWiFi" => has_adapter(false),
        "SettingsPageNetworkMobileBroadband" => has_adapter(true),
        "SettingsPageNetworkDirectAccess" | "SettingsPageRadialController" | "SettingsPagePCSystemDisplayRemote" => false,
        _ => true,
    }
}
/// Wi-Fi or a mobile broadband modem.
fn has_adapter(mobile: bool) -> bool {
    static W: std::sync::OnceLock<[bool; 2]> = std::sync::OnceLock::new();
    W.get_or_init(|| {
        let all = super::sysdata::net_info().adapters;
        ["Wi-Fi", tr!("Mobile broadband")].map(|k| all.iter().any(|a| a.kind == k))
    })[mobile as usize]
}

impl Cp {
    /// The page changed: follow its settings.
    pub(super) fn set_opened(&mut self) {
        let key = match &self.page {
            Page::Set(k) => k.clone(),
            // (a category with something above its pages)
            Page::SetCat(c) if engine::catalogue().cats.get(*c).is_some_and(|c| c.id == "SettingsPageGroupPersonalization") => tr!("Personalization").into(),
            _ => {
                if !self.set.key.is_empty() {
                    self.set.key.clear();
                    self.set.native = None;
                    engine::watch(self.hwnd, vec![]);
                }
                return;
            }
        };
        if key == self.set.key {
            return;
        }
        self.set.drag = None;
        self.set.native = native::page(&key, self.hwnd);
        self.set.key = key.clone();
        let replaces = self.set.native.as_ref().is_some_and(|n| n.replaces());
        let mut ids: Vec<String> = vec![];
        if let Some(p) = engine::page(&key).filter(|_| !replaces) {
            for s in engine::settings_of(&p.nodes) {
                if !s.text_only && !hidden(s.tpl) && !self.set.native.as_ref().is_some_and(|n| n.hides(s.id)) && !ids.iter().any(|i| i == s.id) {
                    ids.push(s.id.to_string());
                }
            }
        }
        engine::watch(self.hwnd, ids);
    }

    // -------------------------------------------------------------- drawing
    /// The pages of a category this PC has: (glyph, name, what is there, key).
    pub(super) fn set_pages(&self, cat: usize) -> Vec<(char, String, String, &'static str)> {
        let mut seen: HashSet<String> = HashSet::new();
        let Some(c) = engine::catalogue().cats.get(cat) else { return vec![] };
        c.pages
            .iter()
            .filter(|p| page_applies(p.0))
            .map(|&(id, key, glyph)| (glyph, engine::page_title(key), engine::label(id).1.unwrap_or_default(), key))
            .filter(|p| seen.insert(p.1.to_lowercase()))
            .collect()
    }
    pub(super) fn draw_set_cat(&self, p: &mut Pen, cat: usize) {
        let Some(c) = engine::catalogue().cats.get(cat) else { return };
        p.title(&engine::label(c.id).0.unwrap_or_else(|| engine::words(c.id)));
        if let Some(n) = &self.set.native {
            n.draw(p);
        }
        let tiles = self.set_pages(cat).into_iter().map(|(g, title, desc, key)| (g, title, desc, Hot::Nav(Page::Set(key.into())))).collect();
        p.page_grid(tiles);
    }

    pub(super) fn draw_set(&self, p: &mut Pen, key: &str) {
        p.title(&engine::page_title(key));
        if let Some(n) = engine::note() {
            p.para(&n, p.t.danger);
        }
        let mut rows = true;
        if let Some(n) = &self.set.native {
            n.draw(p);
            rows = !n.replaces();
        }
        if rows {
            let y0 = p.y;
            if let Some(d) = engine::page(key) {
                self.draw_nodes(p, &d.nodes, 0, false);
            }
            if p.y == y0 && self.set.native.is_none() {
                p.para(if engine::loaded() { tr!("This PC has nothing to set here.") } else { tr!("Loading...") }, p.t.dim);
            }
        }
        if let Some(u) = engine::uri_of(key) {
            p.gap(16);
            p.links_flow(&[(tr!("Open this page in Windows Settings").into(), Hot::Act(Action::WindowsSettings(u)))], p.f.small);
        }
    }

    /// Whether anything in these nodes is on screen.
    fn any_visible(&self, nodes: &[Node]) -> bool {
        nodes.iter().any(|n| match n {
            Node::Group { kids, .. } => self.any_visible(kids),
            Node::Setting(s) => !s.text_only && self.visible(s).is_some(),
        })
    }
    fn visible(&self, s: &Item) -> Option<Json> {
        if hidden(s.tpl) || self.set.native.as_ref().is_some_and(|n| n.hides(s.id)) {
            return None;
        }
        if s.text_only {
            return Some(Json::Null);
        }
        engine::state(s.id).filter(|j| !j.bool("no") && j.bool("ok"))
    }

    fn draw_nodes(&self, p: &mut Pen, nodes: &[Node], level: i32, head: bool) {
        for n in nodes {
            match n {
                Node::Setting(s) => self.draw_setting(p, s, level, head.then_some(("", false))),
                Node::Group { id, tpl, kids } => {
                    if !self.any_visible(kids) {
                        // links to other pages have no value but are worth showing
                        if !kids.iter().any(|k| matches!(k, Node::Setting(s) if s.text_only && !s.link.is_empty())) {
                            continue;
                        }
                    }
                    let expander = kids.len() > 1 && (tpl.starts_with("Expandable") || tpl.contains("Collapsible") || tpl.contains("Expander") && !tpl.contains("Content"));
                    if expander && level == 0 {
                        let mut items = vec![];
                        if let Node::Group { kids, .. } = &kids[0] {
                            items = engine::settings_of(kids);
                        } else if let Node::Setting(s) = &kids[0] {
                            items.push(*s);
                        }
                        let first = items.iter().find(|s| self.visible(s).is_some());
                        if let Some(first) = first {
                            let more = self.any_visible(&kids[1..]);
                            let open = tpl.contains("ExpandedByDefault") != self.set.flipped.contains(first.id);
                            self.draw_setting(p, first, 0, more.then_some((first.id, open)));
                            for s in items.iter().filter(|s| s.id != first.id && !s.text_only) {
                                self.draw_setting(p, s, 1, None);
                            }
                            if open && more {
                                self.draw_nodes(p, &kids[1..], 1, false);
                            }
                            continue;
                        }
                    }
                    if level == 0 && !id.is_empty() {
                        if let Some(t) = engine::label(id).0.filter(|t| t.len() < 80) {
                            p.section(&t);
                        }
                    }
                    self.draw_nodes(p, kids, level, false);
                }
            }
        }
    }

    fn draw_setting(&self, p: &mut Pen, s: &Item, level: i32, expander: Option<(&str, bool)>) {
        let Some(st) = self.visible(s) else { return };
        let (name, desc) = engine::label(s.id);
        let link = target(s.link).or_else(|| (!s.more.is_empty() && engine::page(s.more).is_some()).then(|| Action::Page(Page::Set(s.more.into()))));
        if s.text_only {
            let Some(name) = name else { return };
            let row = Row { id: s.id, name, desc: desc.unwrap_or_default(), level };
            return match (link, expander) {
                (Some(a), _) => p.nav_row(&row.name, &row.desc, level, Hot::Act(a)),
                (None, Some((id, open))) if !id.is_empty() => p.exp_row(&row.name, &row.desc, id, open),
                // a header without a page of its own, or a paragraph
                _ if row.name.len() > 90 || s.tpl.contains("Description") => p.para(&row.name, p.t.dim),
                _ => {}
            };
        }
        let d = st.str("d").unwrap_or("").trim().to_string();
        let named = name.is_some() || !d.is_empty();
        let kind = st.at("t").as_i64().unwrap_or(0);
        if !named && !matches!(kind, 3 | 4 | 6) {
            return self.draw_items(p, &st, level);
        }
        let (name, desc) = match name {
            Some(n) => {
                let desc = desc.or_else(|| (!d.is_empty() && d != n).then(|| d.clone())).unwrap_or_default();
                (n, desc)
            }
            None if !d.is_empty() => (d, String::new()),
            None => (engine::words(s.id), String::new()),
        };
        let row = Row { id: s.id, name, desc, level };
        self.draw_value(p, &row, &st, link, expander.filter(|e| !e.0.is_empty()));
        self.draw_items(p, &st, level);
    }

    /// The items of a list setting (apps, devices, accounts...).
    fn draw_items(&self, p: &mut Pen, st: &Json, level: i32) {
        for it in st.at("items").arr() {
            if it.get("ok").is_some() && !it.bool("ok") {
                continue;
            }
            let pick = |k: &[&str]| k.iter().find_map(|k| it.str(k).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with("ms-resource")));
            let Some(name) = pick(&["DisplayName", "Name", "Title", "d"]) else { continue };
            let mut desc: Vec<String> = ["Publisher", "Version", "Status", "SecondaryDescription", "AdditionalDescription", "ErrorText"].iter().filter_map(|k| pick(&[k])).collect();
            desc.dedup();
            let id = it.str("s").unwrap_or("").to_string();
            let row = Row { id: &id, name, desc: desc.join("  \u{2022}  "), level: level + 1 };
            self.draw_value(p, &row, it, None, None);
            self.draw_items(p, it, level + 1);
        }
    }

    fn draw_value(&self, p: &mut Pen, row: &Row, st: &Json, link: Option<Action>, expander: Option<(&str, bool)>) {
        let kind = st.at("t").as_i64().unwrap_or(0);
        let on = st.bool("on");
        let v = st.at("v");
        let op = |o: Op| Hot::Set(row.id.to_string(), o);
        let mut desc = row.desc.clone();
        if st.bool("pol") {
            desc = tf!("{0}{1}Set by your organization", desc, if desc.is_empty() { "" } else { "  \u{2022}  " });
        }
        let value_text = || match v {
            Json::Str(s) => s.trim().to_string(),
            Json::Num(n) => format!("{n}"),
            _ => String::new(),
        };
        let ctl = match kind {
            3 => Ctl::Switch(matches!(v, Json::Bool(true)) || v.as_i64().is_some_and(|n| n != 0)),
            4 if v.as_i64().is_some() => {
                let dragged = self.set.drag.as_ref().filter(|d| d.0 == row.id).map(|d| d.2);
                let (lo, hi) = (st.num("min").unwrap_or(0.0), st.num("max").unwrap_or(100.0));
                Ctl::Slider(dragged.unwrap_or(v.as_i64().unwrap_or(0) as f64), lo, hi.max(lo + 1.0))
            }
            6 => match current(st) {
                Some(c) => Ctl::Combo(c),
                None if st.at("opts").arr().is_empty() => Ctl::Text(value_text()),
                None => Ctl::Combo(tr!("Choose").into()),
            },
            5 => Ctl::Edit(value_text()),
            7 if link.is_none() => Ctl::Button(if row.name.len() < 26 { row.name.clone() } else { tr!("Open").into() }),
            1 => {
                let t = value_text();
                if t != row.name && t.len() > 40 {
                    desc = t;
                    Ctl::None
                } else {
                    Ctl::Text(if t == row.name { String::new() } else { t })
                }
            }
            _ => Ctl::Text(value_text()),
        };
        if let Some(a) = link {
            if matches!(ctl, Ctl::Text(_) | Ctl::None) {
                let t = match ctl {
                    Ctl::Text(t) if desc.is_empty() => t,
                    _ => desc,
                };
                return p.nav_row(&row.name, &t, row.level, Hot::Act(a));
            }
            p.set_row(&row.name, &desc, row.level, ctl, on, &op, expander);
            return p.nav_row(tr!("More options"), "", row.level + 1, Hot::Act(a));
        }
        p.set_row(&row.name, &desc, row.level, ctl, on, &op, expander);
    }

    // -------------------------------------------------------------- input
    /// A setting's state; an item of a list is inside the list's.
    fn state_of(&self, id: &str) -> Option<Json> {
        fn find(j: &Json, id: &str) -> Option<Json> {
            if j.str("s") == Some(id) {
                return Some(j.clone());
            }
            j.at("items").arr().iter().find_map(|x| find(x, id))
        }
        find(&engine::state(id.split('>').next()?)?, id)
    }
    pub(super) fn set_op(&mut self, id: &str, op: Op) {
        if op == Op::Expand {
            if !self.set.flipped.remove(id) {
                self.set.flipped.insert(id.to_string());
            }
            return invalidate(self.hwnd);
        }
        let Some(st) = self.state_of(id) else { return };
        let t = st.at("pt").as_i64().unwrap_or(12);
        match op {
            Op::Toggle => {
                let on = matches!(st.at("v"), Json::Bool(true)) || st.at("v").as_i64().is_some_and(|n| n != 0);
                engine::set(id, st.at("pt").as_i64().unwrap_or(11), if t == 11 || st.at("v").is_null() { (!on).into() } else { (!on as i64).into() });
            }
            Op::Choose => {
                let opts = st.at("opts").arr();
                let cur = current_index(&st);
                let items: Vec<PItem> = opts.iter().enumerate().map(|(i, o)| PItem::new(i as u32 + 1, &opt_text(o).replace('&', "&&"), Icon::None).checked(cur == Some(i))).collect();
                if items.is_empty() {
                    return;
                }
                let r = self.hots.iter().find(|(_, h)| matches!(h, Hot::Set(i, Op::Choose) if i == id)).map(|x| x.0).unwrap_or_default();
                let mut pt = POINT { x: r.left, y: r.bottom };
                unsafe { ClientToScreen(self.hwnd, &mut pt) };
                if let Some(i) = popmenu::track(self.hwnd, pt.x, pt.y, items, &mut |_| vec![], false) {
                    let i = i as usize - 1;
                    let v = if t == 12 { opts[i].clone() } else { (i as i64).into() };
                    engine::set(id, t, v);
                }
            }
            Op::Edit => {
                let (name, _) = engine::label(id);
                if let Some(s) = crate::dialogs::prompt(self.hwnd, tr!("Settings"), &name.or(st.str("d").map(str::to_string)).unwrap_or_default(), st.str("v").unwrap_or("")) {
                    engine::set(id, 12, s.into());
                }
            }
            Op::Press => engine::invoke(id),
            Op::Slide | Op::Expand => {}
        }
        invalidate(self.hwnd);
    }
    /// The mouse is at `x` on a slider.
    pub(super) fn slide_to(&mut self, id: &str, r: RECT, x: i32) {
        let Some(st) = self.state_of(id) else { return };
        let (lo, hi) = (st.num("min").unwrap_or(0.0), st.num("max").unwrap_or(100.0));
        let f = ((x - r.left) as f64 / gfx::width(&r).max(1) as f64).clamp(0.0, 1.0);
        self.set.drag = Some((id.to_string(), r, (lo + f * (hi - lo)).round()));
        invalidate(self.hwnd);
    }
    pub(super) fn slide_end(&mut self) {
        if let Some((id, _, v)) = self.set.drag.take() {
            let t = self.state_of(&id).and_then(|s| s.at("pt").as_i64()).unwrap_or(4);
            engine::set(&id, t, v.into());
            invalidate(self.hwnd);
        }
    }
}

fn hidden(tpl: &str) -> bool {
    HIDDEN.iter().any(|h| tpl.contains(h))
}
/// Where a link goes: one of our pages, or an address.
fn target(s: &str) -> Option<Action> {
    if s.is_empty() {
        return None;
    }
    if let Some(k) = engine::page_by_id(s) {
        return Some(Action::Page(Page::Set(k.into())));
    }
    s.contains(':').then(|| Action::Uri(s.to_string()))
}
fn opt_text(o: &Json) -> String {
    match o {
        Json::Str(s) => engine::choice(s),
        Json::Num(n) => format!("{n}"),
        Json::Bool(b) => if *b { tr!("On") } else { tr!("Off") }.into(),
        _ => String::new(),
    }
}
fn current_index(st: &Json) -> Option<usize> {
    let opts = st.at("opts").arr();
    let v = st.at("v");
    opts.iter().position(|o| o == v).or_else(|| v.as_i64().map(|i| i as usize).filter(|&i| i < opts.len()))
}
fn current(st: &Json) -> Option<String> {
    current_index(st).map(|i| opt_text(&st.at("opts").arr()[i])).filter(|s| !s.is_empty())
}

/// The control at the end of a row.
pub enum Ctl {
    None,
    Switch(bool),
    /// value, lowest, highest
    Slider(f64, f64, f64),
    Combo(String),
    Edit(String),
    Button(String),
    Text(String),
}

/// Something in a grid, with a picture: see `Pen::tiles`.
pub struct Tile {
    pub name: String,
    /// Version, maker...
    pub about: String,
    pub about_color: COLORREF,
    pub text: String,
    /// On the picture, and whether it asks for attention.
    pub badge: Option<(String, bool)>,
    /// The first is the main one, when it is true.
    pub buttons: Vec<(String, Hot, bool)>,
    /// A click anywhere else marks it; is it marked?
    pub mark: Option<(Hot, bool)>,
}

// ------------------------------------------------------------------ drawing helpers (also for native pages)
impl Pen<'_> {
    /// Parts of a page, one at a time: (name, how many things there need attention, what a click does).
    pub(super) fn tabs(&mut self, list: &[(String, usize, Hot)], on: usize) {
        self.leave();
        let h = self.s(38);
        let bottom = self.y + h;
        gfx::hline(self.dc, self.x, self.x + self.w, bottom - 1, self.t.border);
        let mut x = self.x;
        for (i, (name, n, hot)) in list.iter().enumerate() {
            let count = n.to_string();
            let nw = if *n > 0 { (gfx::measure(self.dc, self.f.small, &count) + self.s(12)).max(self.s(20)) } else { 0 };
            let tw = gfx::measure(self.dc, self.f.bold, name);
            let pad = self.s(16);
            let w = (tw + 2 * pad + if nw > 0 { nw + self.s(8) } else { 0 }).min((self.x + self.w - x).max(0));
            let r = gfx::rcw(x, self.y, w, h);
            let hov = self.hover.as_ref() == Some(hot);
            if self.look == super::CLASSIC && i == on {
                gfx::fill(self.dc, &r, self.t.bg);
                gfx::frame(self.dc, &gfx::rc(r.left, r.top, r.right, r.bottom + self.s(4)), self.t.border);
                gfx::fill(self.dc, &gfx::rc(r.left + 1, r.bottom - 1, r.right - 1, r.bottom + self.s(4)), self.t.bg);
            } else if hov && i != on {
                gfx::round_fill(self.dc, &gfx::rc(r.left, r.top, r.right, r.bottom - self.s(4)), self.round(4), self.t.hover);
            }
            gfx::label(self.dc, name, &gfx::rc(x + pad, r.top, (x + pad + tw + self.s(2)).min(r.right), r.bottom - self.s(2)), if i == on || hov { self.t.text } else { self.t.dim }, self.f.bold);
            if nw > 0 {
                let p = gfx::rcw(x + pad + tw + self.s(8), r.top + (h - self.s(20)) / 2 - self.s(1), nw, self.s(20));
                gfx::pill(self.dc, &p, 0.0, self.t.accent);
                gfx::text(self.dc, &count, &p, self.t.accent_text, self.f.small, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            }
            if i == on && self.look != super::CLASSIC {
                gfx::round_fill(self.dc, &gfx::rc(x + self.s(10), bottom - self.s(3), r.right - self.s(10), bottom), self.s(1), self.t.accent);
            }
            self.hots.push((r, hot.clone()));
            x = r.right + self.s(2);
        }
        self.y = bottom + self.s(14);
    }
    /// The button that matters most in its place.
    fn main_button(&mut self, r: &RECT, label: &str, hot: &Hot, font: HFONT) {
        let hov = self.hover.as_ref() == Some(hot);
        gfx::round_fill(self.dc, r, self.round(4), if hov { gfx::blend(self.t.accent, self.t.text, 0.85) } else { self.t.accent });
        gfx::text(self.dc, label, r, self.t.accent_text, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS);
        self.hots.push((*r, hot.clone()));
    }
    /// Things with a picture, side by side, each row as high as its highest. `picture` paints one (by its place in the
    /// list) in a space of 16:9.
    pub(super) fn tiles(&mut self, list: Vec<Tile>, picture: &dyn Fn(&Pen, usize, RECT)) {
        self.leave();
        let (gap, pad) = (self.s(12), self.s(10));
        let cols = ((self.w + gap) / (self.s(244) + gap)).clamp(1, 4);
        let w = (self.w - gap * (cols - 1)) / cols;
        let (iw, line) = (w - 2 * pad, self.s(18));
        let ih = iw * 9 / 16;
        let most = 4 * self.text_height("A", self.f.small, iw);
        for (from, row) in list.chunks(cols as usize).enumerate() {
            let y = self.y;
            let sized: Vec<(i32, Vec<RECT>)> = row
                .iter()
                .map(|t| {
                    let labels: Vec<(String, Hot)> = t.buttons.iter().map(|b| (b.0.clone(), b.1.clone())).collect();
                    (self.text_height(&t.text, self.f.small, iw).min(most), self.flow(0, 0, iw, &labels, self.f.ui))
                })
                .collect();
            let texts = sized.iter().map(|s| s.0).max().unwrap_or(0);
            let below = sized.iter().filter_map(|s| s.1.last()).map(|r| r.bottom).max().unwrap_or(0);
            let top = pad + ih + self.s(8) + self.s(22) + line + self.s(4);
            let h = top + texts + self.s(10) + below + pad;
            self.y += h + gap;
            if y + h < self.clip.top || y > self.clip.bottom {
                continue;
            }
            for (i, (t, (_, buttons))) in row.iter().zip(&sized).enumerate() {
                self.note_name(&t.name);
                let r = gfx::rcw(self.x + i as i32 * (w + gap), y, w, h);
                let marked = t.mark.as_ref().is_some_and(|m| m.1);
                let hov = t.mark.as_ref().is_some_and(|m| self.hover.as_ref() == Some(&m.0));
                gfx::round_fill(self.dc, &r, self.round(6), if hov { self.t.hover } else { gfx::blend(self.t.text, self.t.bg, 0.035) });
                gfx::round_frame(self.dc, &r, self.round(6), if marked { self.t.accent } else { self.t.border });
                if marked {
                    gfx::round_frame(self.dc, &gfx::inflate(&r, -1, -1), self.round(6), self.t.accent);
                }
                let at = gfx::rcw(r.left + pad, r.top + pad, iw, ih);
                picture(self, from * cols as usize + i, at);
                if let Some((text, loud)) = &t.badge {
                    let bw = (gfx::measure(self.dc, self.f.small, text) + self.s(18)).min(iw - self.s(44));
                    let b = gfx::rcw(at.left + self.s(6), at.top + self.s(6), bw, self.s(22));
                    gfx::pill(self.dc, &b, 0.0, if *loud { self.t.accent } else { self.t.bg });
                    gfx::text(self.dc, text, &b, if *loud { self.t.accent_text } else { self.t.text }, self.f.small, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS);
                }
                if let Some((hot, on)) = &t.mark {
                    // (under the buttons, which come later)
                    self.hots.push((r, hot.clone()));
                    let b = gfx::rcw(at.right - self.s(30), at.top + self.s(6), self.s(24), self.s(24));
                    gfx::round_fill(self.dc, &b, self.round(5), if *on { self.t.accent } else { self.t.bg });
                    gfx::round_frame(self.dc, &b, self.round(5), if *on || hov { self.t.accent } else { self.t.dim });
                    if *on {
                        gfx::glyph(self.dc, self.f.icon_sm, gfx::g::CHECK, &b, self.t.accent_text);
                    }
                }
                let x = at.left;
                let mut y = at.bottom + self.s(8);
                gfx::label(self.dc, &t.name, &gfx::rcw(x, y, iw, self.s(22)), self.t.text, self.f.bold);
                y += self.s(22);
                gfx::label(self.dc, &t.about, &gfx::rcw(x, y, iw, line), t.about_color, self.f.small);
                y += line + self.s(4);
                gfx::text(self.dc, &t.text, &gfx::rcw(x, y, iw, texts), self.t.dim, self.f.small, DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
                let low = r.bottom - pad - buttons.last().map_or(0, |b| b.bottom);
                for (b, (label, hot, main)) in buttons.iter().zip(&t.buttons) {
                    let b = gfx::rcw(x + b.left, low + b.top, gfx::width(b), gfx::height(b));
                    if *main {
                        self.main_button(&b, label, hot, self.f.ui);
                    } else {
                        self.button(&b, label, hot, self.f.ui);
                    }
                }
            }
        }
    }
    /// In the place of a picture that isn't there.
    pub(super) fn no_picture(&self, r: &RECT, icon: Option<HICON>, glyph: char) {
        gfx::round_fill(self.dc, r, self.round(5), gfx::blend(self.t.accent, self.t.bg, 0.10));
        let d = self.s(48);
        let at = gfx::rcw((r.left + r.right - d) / 2, (r.top + r.bottom - d) / 2, d, d);
        match icon {
            Some(i) => crate::thumbs::draw_hicon(self.dc, i, at.left, at.top, d),
            None => self.plate(glyph, &at),
        }
    }
    /// What can be done with what is marked, always in sight at the bottom of the window. The last thing of a page.
    pub(super) fn bottom_bar(&mut self, text: &str, buttons: &[(String, Hot, bool)]) {
        self.gap(64);
        let h = self.s(52);
        let r = gfx::rcw(self.x, self.clip.bottom - h - self.s(12), self.w, h);
        gfx::round_fill(self.dc, &r, self.round(8), gfx::blend(self.t.accent, self.t.bg, 0.16));
        gfx::round_frame(self.dc, &r, self.round(8), self.t.accent);
        // nothing behind it can be clicked
        self.hots.push((r, Hot::Plug(super::plugins::Plug::Nothing)));
        let mut right = r.right - self.s(12);
        for (label, hot, main) in buttons {
            let w = gfx::measure(self.dc, self.f.ui, label) + self.s(28);
            let b = gfx::rcw(right - w, r.top + (h - self.s(32)) / 2, w, self.s(32));
            if *main {
                self.main_button(&b, label, hot, self.f.ui);
            } else {
                self.button(&b, label, hot, self.f.ui);
            }
            right = b.left - self.s(8);
        }
        gfx::label(self.dc, text, &gfx::rc(r.left + self.s(16), r.top, right, r.bottom), self.t.text, self.f.bold);
    }
    /// A row of a panel. Rows that touch are one panel, with a line between them.
    pub(super) fn card(&self, r: &RECT, hot: bool) {
        let fill = if hot { self.t.hover } else { gfx::blend(self.t.text, self.t.bg, 0.035) };
        let mut c = self.cards.borrow_mut();
        if self.look == super::MODERN {
            // one card each: the gap below is part of the row
            let r = gfx::rc(r.left, r.top, r.right, r.bottom - self.s(3));
            gfx::round_fill(self.dc, &r, self.s(5), fill);
            gfx::round_frame(self.dc, &r, self.s(5), self.t.border);
        } else if self.look == super::FORGED || hot {
            gfx::fill(self.dc, r, fill);
        }
        if self.look != super::MODERN && c.last().is_some_and(|l| l.bottom == r.top && l.left == r.left && l.right == r.right) {
            gfx::hline(self.dc, r.left, r.right, r.top, gfx::blend(self.t.border, fill, 0.7));
        }
        c.push(*r);
    }
    /// Title of a group of rows, with a line to the end as in the dialogs of Windows.
    pub(super) fn section(&mut self, s: &str) {
        let s = &*crate::i18n::of(s);
        self.gap(18);
        let w = gfx::measure(self.dc, self.f.bold, s).min(self.w);
        gfx::label(self.dc, s, &gfx::rcw(self.x, self.y, w + self.s(2), self.s(24)), self.head(), self.f.bold);
        if self.look != super::MODERN {
            gfx::hline(self.dc, self.x + w + self.s(12), self.x + self.w, self.y + self.s(13), self.t.border);
        }
        self.y += self.s(30);
    }
    fn row_height(&self, level: i32) -> i32 {
        self.s([46, 40, 55][self.look.min(2) as usize] - if level > 0 { 6 } else { 0 })
    }
    fn note_name(&self, name: &str) {
        if let Some(n) = &self.names {
            n.borrow_mut().push(name.to_string());
        }
    }
    /// A row with a name, a description and a control. `hot` gives what a click on the control does.
    pub(super) fn set_row(&mut self, name: &str, desc: &str, level: i32, ctl: Ctl, on: bool, hot: &dyn Fn(Op) -> Hot, expander: Option<(&str, bool)>) {
        self.note_name(name);
        // what comes from a table of texts is translated here
        let (name, desc) = (&*crate::i18n::of(name), &*crate::i18n::of(desc));
        let ctl = match ctl {
            Ctl::Combo(t) => Ctl::Combo(crate::i18n::of(&t)),
            Ctl::Button(t) => Ctl::Button(crate::i18n::of(&t)),
            Ctl::Text(t) => Ctl::Text(crate::i18n::of(&t)),
            c => c,
        };
        let ind = self.s(if level > 0 { 28 } else { 0 });
        let (x, w) = (self.x, self.w);
        let mut right = x + w - self.s(16);
        if expander.is_some() {
            right -= self.s(34);
        }
        let cw = match &ctl {
            Ctl::None => 0,
            Ctl::Switch(_) => self.switch_w(),
            Ctl::Slider(..) => self.s(250).min(w / 2),
            Ctl::Combo(t) | Ctl::Edit(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(48)).clamp(self.s(120), (w / 2).max(self.s(120))),
            Ctl::Button(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(32)).max(self.s(84)),
            Ctl::Text(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(8)).min(w / 2),
        };
        let tx = x + self.s(16) + ind;
        let tw = (right - cw - self.s(16) - tx).max(self.s(80));
        // a button with the row's own name says it all
        let name = if matches!(&ctl, Ctl::Button(b) if b == name) && !desc.is_empty() { desc } else { name };
        let desc = if name == desc { "" } else { desc };
        let nh = self.text_height(name, self.f.ui, tw).max(self.s(20));
        let dh = if desc.is_empty() { 0 } else { self.text_height(desc, self.f.small, tw) + self.s(2) };
        let h = (nh + dh + self.s(16)).max(self.row_height(level));
        let r = gfx::rcw(x, self.y, w, h);
        if r.bottom < self.clip.top || r.top > self.clip.bottom {
            if let Some((id, _)) = expander {
                self.hots.push((r, Hot::Set(id.to_string(), Op::Expand)));
            }
            self.control(&ctl, gfx::rc(right - cw, r.top, right, r.bottom), on, hot);
        } else {
            self.card(&r, false);
            let top = r.top + (h - nh - dh) / 2;
            let fg = if on { self.t.text } else { self.t.dim };
            gfx::text(self.dc, name, &gfx::rcw(tx, top, tw, nh), fg, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
            if dh > 0 {
                gfx::text(self.dc, desc, &gfx::rcw(tx, top + nh, tw, dh), self.t.dim, self.f.small, DT_WORDBREAK | DT_EDITCONTROL);
            }
            if let Some((id, open)) = expander {
                let er = gfx::rcw(r.right - self.s(42), r.top, self.s(32), h);
                gfx::glyph(self.dc, self.f.icon_sm, if open { '\u{E70E}' } else { '\u{E70D}' }, &er, self.t.dim);
                // the whole row opens it, except its own control
                self.hots.push((r, Hot::Set(id.to_string(), Op::Expand)));
            }
            self.control(&ctl, gfx::rc(right - cw, r.top, right, r.bottom), on, hot);
        }
        self.y += h;
    }
    /// The width of a switch with its "On" or "Off", the same for both, however long they are in the user's language.
    pub(super) fn switch_w(&self) -> i32 {
        let text = [tr!("On"), tr!("Off")].into_iter().map(|t| gfx::measure(self.dc, self.f.ui, t)).max().unwrap_or(0);
        (text + self.s(40 + 8 + 4)).max(self.s(76))
    }
    pub(super) fn control(&mut self, ctl: &Ctl, area: RECT, on: bool, hot: &dyn Fn(Op) -> Hot) {
        let cy = (area.top + area.bottom) / 2;
        let t = self.t;
        let hov = |p: &Self, h: &Hot| on && p.hover.as_ref() == Some(h);
        match ctl {
            Ctl::None => {}
            Ctl::Text(s) => gfx::text(self.dc, s, &area, t.dim, self.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT | DT_END_ELLIPSIS),
            Ctl::Switch(v) => {
                let h = hot(Op::Toggle);
                let r = gfx::rcw(area.right - self.s(40), cy - self.s(10), self.s(40), self.s(20));
                let k = self.s(if hov(self, &h) { 14 } else { 12 });
                if *v {
                    gfx::pill(self.dc, &r, 0.0, if on { t.accent } else { t.dim });
                    gfx::pill(self.dc, &gfx::rcw(r.right - self.s(4) - k, cy - k / 2, k, k), 0.0, t.accent_text);
                } else {
                    gfx::pill(self.dc, &r, self.s(1).max(1) as f32, t.dim);
                    gfx::pill(self.dc, &gfx::rcw(r.left + self.s(4), cy - k / 2, k, k), 0.0, t.dim);
                }
                gfx::text(self.dc, if *v { tr!("On") } else { tr!("Off") }, &gfx::rc(area.left, area.top, r.left - self.s(8), area.bottom), if on { t.text } else { t.dim }, self.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
                if on {
                    self.hots.push((area, h));
                }
            }
            Ctl::Slider(v, lo, hi) => {
                let track = gfx::rc(area.left + self.s(48), cy - self.s(2), area.right - self.s(8), cy + self.s(2));
                let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
                let x = track.left + (gfx::width(&track) as f64 * f) as i32;
                gfx::round_fill(self.dc, &track, self.s(2), t.border);
                gfx::round_fill(self.dc, &gfx::rc(track.left, track.top, x.max(track.left + 1), track.bottom), self.s(2), if on { t.accent } else { t.dim });
                let k = self.s(16);
                gfx::pill(self.dc, &gfx::rcw(x - k / 2, cy - k / 2, k, k), 0.0, if on { t.accent } else { t.dim });
                gfx::text(self.dc, &format!("{v}"), &gfx::rc(area.left, area.top, track.left - self.s(12), area.bottom), t.dim, self.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
                if on {
                    let h = hot(Op::Slide);
                    self.sliders.borrow_mut().push((h.clone(), f));
                    self.hots.push((gfx::rc(track.left, cy - self.s(14), track.right, cy + self.s(14)), h));
                }
            }
            Ctl::Combo(s) | Ctl::Edit(s) | Ctl::Button(s) => {
                let (op, glyph) = match ctl {
                    Ctl::Combo(_) => (Op::Choose, Some('\u{E70D}')),
                    Ctl::Edit(_) => (Op::Edit, Some('\u{E70F}')),
                    _ => (Op::Press, None),
                };
                let h = hot(op);
                let r = gfx::rc(area.left, cy - self.s(16), area.right, cy + self.s(16));
                gfx::round_fill(self.dc, &r, self.round(4), if hov(self, &h) { t.hover } else { t.input });
                gfx::round_frame(self.dc, &r, self.round(4), t.border);
                let fg = if on { t.text } else { t.dim };
                match glyph {
                    Some(g) => {
                        gfx::label(self.dc, s, &gfx::rc(r.left + self.s(12), r.top, r.right - self.s(30), r.bottom), fg, self.f.ui);
                        gfx::glyph(self.dc, self.f.icon_sm, g, &gfx::rcw(r.right - self.s(30), r.top, self.s(26), gfx::height(&r)), t.dim);
                    }
                    None => gfx::text(self.dc, s, &r, fg, self.f.ui, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS),
                }
                if on {
                    self.hots.push((r, h));
                }
            }
        }
    }
    /// A row that opens something.
    pub(super) fn nav_row(&mut self, name: &str, desc: &str, level: i32, hot: Hot) {
        let y = self.y;
        let web = matches!(&hot, Hot::Act(a) if !matches!(a, Action::Page(_)));
        self.hover_row(name, desc, level, &hot, if web { '\u{E8A7}' } else { gfx::g::CHEVRON_RIGHT });
        self.hots.push((gfx::rc(self.x, y, self.x + self.w, self.y), hot));
    }
    fn exp_row(&mut self, name: &str, desc: &str, id: &str, open: bool) {
        let y = self.y;
        let hot = Hot::Set(id.to_string(), Op::Expand);
        self.hover_row(name, desc, 0, &hot, if open { '\u{E70E}' } else { '\u{E70D}' });
        self.hots.push((gfx::rc(self.x, y, self.x + self.w, self.y), hot));
    }
    /// A row that opens and closes what is below it.
    pub(super) fn open_row(&mut self, name: &str, desc: &str, hot: Hot, open: bool) {
        let y = self.y;
        self.hover_row(name, desc, 0, &hot, if open { '\u{E70E}' } else { '\u{E70D}' });
        self.hots.push((gfx::rc(self.x, y, self.x + self.w, self.y), hot));
    }
    fn hover_row(&mut self, name: &str, desc: &str, level: i32, hot: &Hot, glyph: char) {
        self.note_name(name);
        let (name, desc) = (&*crate::i18n::of(name), &*crate::i18n::of(desc));
        let ind = self.s(if level > 0 { 28 } else { 0 });
        let (x, w) = (self.x, self.w);
        let tx = x + self.s(16) + ind;
        let tw = w - self.s(70) - ind;
        let nh = self.text_height(name, self.f.ui, tw).max(self.s(20));
        let dh = if desc.is_empty() { 0 } else { self.text_height(desc, self.f.small, tw) + self.s(2) };
        let h = (nh + dh + self.s(16)).max(self.row_height(level));
        let r = gfx::rcw(x, self.y, w, h);
        self.card(&r, self.hover.as_ref() == Some(hot));
        let top = r.top + (h - nh - dh) / 2;
        gfx::text(self.dc, name, &gfx::rcw(tx, top, tw, nh), self.t.text, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
        if dh > 0 {
            gfx::text(self.dc, desc, &gfx::rcw(tx, top + nh, tw, dh), self.t.dim, self.f.small, DT_WORDBREAK | DT_EDITCONTROL);
        }
        gfx::glyph(self.dc, self.f.icon_sm, glyph, &gfx::rcw(r.right - self.s(42), r.top, self.s(32), h), self.t.dim);
        self.y += h;
    }
}
