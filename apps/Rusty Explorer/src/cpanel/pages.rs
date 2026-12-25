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
    /// (setting, page) of every text, for the search; built once, on a thread.
    index: std::sync::Arc<std::sync::Mutex<Option<Vec<(String, String, &'static str)>>>>,
    indexing: bool,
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
        ["Wi-Fi", "Mobile broadband"].map(|k| all.iter().any(|a| a.kind == k))
    })[mobile as usize]
}

impl Cp {
    /// The page changed: follow its settings.
    pub(super) fn set_opened(&mut self) {
        let key = match &self.page {
            Page::Set(k) => k.clone(),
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

    pub(super) fn build_index(&mut self) {
        if self.set.indexing {
            return;
        }
        self.set.indexing = true;
        let (out, hwnd) = (self.set.index.clone(), self.hwnd);
        std::thread::spawn(move || {
            com_init();
            let mut v: Vec<(String, String, &'static str)> = vec![];
            for p in &engine::catalogue().pages {
                if engine::cat_of(p.key).is_none() {
                    continue;
                }
                let title = engine::page_title(p.key);
                v.push((title.clone(), String::new(), p.key));
                for s in engine::settings_of(&p.nodes) {
                    if let Some(n) = engine::label(s.id).0.filter(|n| n.len() < 110 && *n != title) {
                        if !v.iter().any(|x| x.0 == n && x.2 == p.key) {
                            v.push((n, title.clone(), p.key));
                        }
                    }
                }
            }
            *out.lock().unwrap() = Some(v);
            invalidate(hwnd);
        });
    }
    /// Settings that match all the words: (text, page it is on, page key).
    pub(super) fn set_matches(&self, words: &[&str]) -> Option<Vec<(String, String, &'static str)>> {
        let g = self.set.index.lock().unwrap();
        let mut v: Vec<_> = g.as_ref()?.iter().filter(|(a, b, _)| {
            let h = format!("{a} {b}").to_lowercase();
            words.iter().all(|w| h.contains(w))
        }).cloned().collect();
        // names that start with what was typed first
        v.sort_by_key(|x| (!x.0.to_lowercase().starts_with(words.first().unwrap_or(&"")), !x.1.is_empty()));
        v.truncate(60);
        Some(v)
    }

    // -------------------------------------------------------------- drawing
    pub(super) fn draw_set_cat(&self, p: &mut Pen, cat: usize) {
        let Some(c) = engine::catalogue().cats.get(cat) else { return };
        p.title(&engine::label(c.id).0.unwrap_or_else(|| engine::words(c.id)));
        let mut seen: HashSet<String> = HashSet::new();
        for &(id, key, glyph) in &c.pages {
            let title = engine::page_title(key);
            if !page_applies(id) || !seen.insert(title.to_lowercase()) {
                continue;
            }
            let desc = engine::label(id).1.unwrap_or_default();
            let hot = Hot::Nav(Page::Set(key.into()));
            let h = p.s(if desc.is_empty() { 50 } else { 62 });
            let r = gfx::rcw(p.x, p.y, p.w, h);
            p.card(&r, p.hover.as_ref() == Some(&hot));
            gfx::glyph(p.dc, p.f.icon, glyph, &gfx::rcw(r.left + p.s(8), r.top, p.s(40), h), p.t.text);
            let (x, right) = (r.left + p.s(56), r.right - p.s(44));
            if desc.is_empty() {
                gfx::label(p.dc, &title, &gfx::rc(x, r.top, right, r.bottom), p.t.text, p.f.ui);
            } else {
                gfx::label(p.dc, &title, &gfx::rc(x, r.top + p.s(10), right, r.top + p.s(32)), p.t.text, p.f.ui);
                gfx::label(p.dc, &desc, &gfx::rc(x, r.top + p.s(32), right, r.bottom - p.s(8)), p.t.dim, p.f.small);
            }
            gfx::glyph(p.dc, p.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(r.right - p.s(40), r.top, p.s(32), h), p.t.dim);
            p.hots.push((r, hot));
            p.y += h + p.s(4);
        }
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
                p.para(if engine::loaded() { "This PC has nothing to set here." } else { "Loading..." }, p.t.dim);
            }
        }
        if let Some(u) = engine::uri_of(key) {
            p.gap(16);
            let r = p.link_at(p.x, p.y, p.w, "Open this page in Windows Settings", p.f.small, Hot::Act(Action::WindowsSettings(u)));
            p.y = r.bottom + p.s(8);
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
                            p.gap(4);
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
            desc = format!("{desc}{}Set by your organization", if desc.is_empty() { "" } else { "  \u{2022}  " });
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
                None => Ctl::Combo("Choose".into()),
            },
            5 => Ctl::Edit(value_text()),
            7 if link.is_none() => Ctl::Button(if row.name.len() < 26 { row.name.clone() } else { "Open".into() }),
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
            return p.nav_row("More options", "", row.level + 1, Hot::Act(a));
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
                if let Some(s) = crate::dialogs::prompt(self.hwnd, "Settings", &name.or(st.str("d").map(str::to_string)).unwrap_or_default(), st.str("v").unwrap_or("")) {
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
        Json::Bool(b) => if *b { "On" } else { "Off" }.into(),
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

// ------------------------------------------------------------------ drawing helpers (also for native pages)
impl Pen<'_> {
    pub(super) fn card(&self, r: &RECT, hot: bool) {
        let fill = if hot { self.t.hover } else { gfx::blend(self.t.text, self.t.bg, 0.035) };
        gfx::round_fill(self.dc, r, self.s(5), fill);
        gfx::round_frame(self.dc, r, self.s(5), self.t.border);
    }
    /// Title of a group of rows.
    pub(super) fn section(&mut self, s: &str) {
        self.gap(14);
        gfx::label(self.dc, s, &gfx::rcw(self.x, self.y, self.w, self.s(24)), self.t.text, self.f.bold);
        self.y += self.s(30);
    }
    /// A row with a name, a description and a control. `hot` gives what a click on the control does.
    pub(super) fn set_row(&mut self, name: &str, desc: &str, level: i32, ctl: Ctl, on: bool, hot: &dyn Fn(Op) -> Hot, expander: Option<(&str, bool)>) {
        let ind = self.s(if level > 0 { 28 } else { 0 });
        let (x, w) = (self.x + ind, self.w - ind);
        let mut right = x + w - self.s(16);
        if expander.is_some() {
            right -= self.s(34);
        }
        let cw = match &ctl {
            Ctl::None => 0,
            Ctl::Switch(_) => self.s(76),
            Ctl::Slider(..) => self.s(250).min(w / 2),
            Ctl::Combo(t) | Ctl::Edit(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(48)).clamp(self.s(120), (w / 2).max(self.s(120))),
            Ctl::Button(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(32)).max(self.s(84)),
            Ctl::Text(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(8)).min(w / 2),
        };
        let tx = x + self.s(16);
        let tw = (right - cw - self.s(16) - tx).max(self.s(80));
        // a button with the row's own name says it all
        let name = if matches!(&ctl, Ctl::Button(b) if b == name) && !desc.is_empty() { desc } else { name };
        let desc = if name == desc { "" } else { desc };
        let nh = self.text_height(name, self.f.ui, tw).max(self.s(20));
        let dh = if desc.is_empty() { 0 } else { self.text_height(desc, self.f.small, tw) + self.s(2) };
        let h = (nh + dh + self.s(18)).max(self.s(if level > 0 { 44 } else { 52 }));
        let r = gfx::rcw(x, self.y, w, h);
        if r.bottom >= self.clip.top && r.top <= self.clip.bottom {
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
        self.y += h + self.s(3);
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
                gfx::text(self.dc, if *v { "On" } else { "Off" }, &gfx::rc(area.left, area.top, r.left - self.s(8), area.bottom), if on { t.text } else { t.dim }, self.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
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
                    self.hots.push((gfx::rc(track.left, cy - self.s(14), track.right, cy + self.s(14)), hot(Op::Slide)));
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
                gfx::round_fill(self.dc, &r, self.s(4), if hov(self, &h) { t.hover } else { t.input });
                gfx::round_frame(self.dc, &r, self.s(4), t.border);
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
        let ind = self.s(if level > 0 { 28 } else { 0 });
        self.hots.push((gfx::rc(self.x + ind, y, self.x + self.w, self.y - self.s(3)), hot));
    }
    fn exp_row(&mut self, name: &str, desc: &str, id: &str, open: bool) {
        let y = self.y;
        let hot = Hot::Set(id.to_string(), Op::Expand);
        self.hover_row(name, desc, 0, &hot, if open { '\u{E70E}' } else { '\u{E70D}' });
        self.hots.push((gfx::rc(self.x, y, self.x + self.w, self.y - self.s(3)), hot));
    }
    fn hover_row(&mut self, name: &str, desc: &str, level: i32, hot: &Hot, glyph: char) {
        let ind = self.s(if level > 0 { 28 } else { 0 });
        let (x, w) = (self.x + ind, self.w - ind);
        let tw = w - self.s(70);
        let nh = self.text_height(name, self.f.ui, tw).max(self.s(20));
        let dh = if desc.is_empty() { 0 } else { self.text_height(desc, self.f.small, tw) + self.s(2) };
        let h = (nh + dh + self.s(18)).max(self.s(if level > 0 { 44 } else { 52 }));
        let r = gfx::rcw(x, self.y, w, h);
        self.card(&r, self.hover.as_ref() == Some(hot));
        let top = r.top + (h - nh - dh) / 2;
        gfx::text(self.dc, name, &gfx::rcw(x + self.s(16), top, tw, nh), self.t.text, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
        if dh > 0 {
            gfx::text(self.dc, desc, &gfx::rcw(x + self.s(16), top + nh, tw, dh), self.t.dim, self.f.small, DT_WORDBREAK | DT_EDITCONTROL);
        }
        gfx::glyph(self.dc, self.f.icon_sm, glyph, &gfx::rcw(r.right - self.s(42), r.top, self.s(32), h), self.t.dim);
        self.y += h + self.s(3);
    }
}
