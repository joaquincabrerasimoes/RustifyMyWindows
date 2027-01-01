//! What a plugin puts in a panel (`plugins::panels::Content`), drawn in the style of our own ones:
//! rows one under the other, or columns side by side with vertical faders. The window around it
//! (the mixer, quick/, plugpanel.rs) hands it the mouse and shows its menus.
use crate::audio::apps::{decay, AppList};
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::plugins::panels::{self, Content, Item, Key, Opt, Place, Slider};
use crate::popmenu::{Icon, PItem, Sub};
use crate::sys::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

pub const PAD: i32 = 12;
const SECTION_H: i32 = 34;
const SECTION_GAP: i32 = 8;
const TOGGLE_H: i32 = 22;
/// Rows: an app inside of an item (name, then slider), or the text that there are none.
const APP_H: i32 = 54;
const NO_APPS_H: i32 = 26;
const MESSAGE_H: i32 = 130;
const LINKS_H: i32 = 40;
/// The picture and name on top, and a row with two lines.
const HERO_H: i32 = 92;
const DETAIL_H: i32 = 50;
/// Columns.
const COL_GAP: i32 = 6;
const COL_W: i32 = 74;
const COL_W_TOGGLES: i32 = 98;
const COL_MIN: i32 = 60;
/// With tabs there is room for the names of the devices, and their columns grow to fill the line.
const COL_W_MENU: i32 = 150;
const COL_MOST: i32 = 240;
const TABS_H: i32 = 46;
const FADER_H: i32 = 184;
const COL_APP_H: i32 = 42;
const COL_APPS: usize = 3;
/// A column of a grid.
const CELL_W: i32 = 336;
/// After letting a slider go, the plugin may still say where it was a moment ago.
const SETTLE_MS: u128 = 500;

pub fn bg_color(t: &Theme) -> COLORREF {
    if t.dark { gfx::rgb(36, 36, 36) } else { gfx::rgb(249, 249, 249) }
}
pub fn card_color(t: &Theme) -> COLORREF {
    if t.dark { gfx::rgb(44, 44, 44) } else { gfx::rgb(255, 255, 255) }
}
pub fn volume_glyph(v: f32, muted: bool) -> char {
    if muted {
        g::MUTE
    } else if v <= 0.0 {
        g::VOLUME0
    } else if v < 0.34 {
        g::VOLUME1
    } else if v < 0.67 {
        g::VOLUME2
    } else {
        g::VOLUME3
    }
}

/// A slider lying in `r`. With a level it is one bar for both: pale up to where it is set, and the sound in it. Returns where the track starts and ends.
pub fn slider_h(dc: HDC, dpi: u32, t: &Theme, r: &RECT, v: f32, muted: bool, peak: Option<f32>, hot: bool) -> (i32, i32) {
    let s = |v| sc(v, dpi);
    let cy = (r.top + r.bottom) / 2;
    let (a, b) = (r.left + s(10), (r.right - s(10)).max(r.left + s(11)));
    let x = a + ((b - a) as f32 * v.clamp(0.0, 1.0)).round() as i32;
    let color = if muted { t.dim } else { t.accent };
    let h = s(if peak.is_some() { 3 } else { 2 });
    let bar = |to: i32, c: COLORREF| gfx::round_fill(dc, &gfx::rc(a, cy - h, to.max(a + 2 * h), cy + h), h, c);
    bar(b, t.border);
    bar(x, if peak.is_some() { set_color(t, color) } else { color });
    let p = heard(peak);
    if p > 0.0 {
        let to = |p: f32| a + ((b - a) as f32 * p).round() as i32;
        if p > LOUD && !muted {
            bar(to(p), t.danger);
        }
        bar(to(if muted { p } else { p.min(LOUD) }), color);
    }
    knob(dc, dpi, t, x, cy, color, hot);
    (a, b)
}
/// The icon of a plugin's panel in the middle of `r`: its own in its colors, or a tinted one or its glyph in `color`.
pub fn panel_icon(dc: HDC, d: &panels::Def, font: HFONT, r: &RECT, px: i32, color: COLORREF) {
    let (x, y) = ((r.left + r.right - px) / 2, (r.top + r.bottom - px) / 2);
    match d.icon.as_ref().and_then(|i| Some((crate::appicons::nth_of_file(&i.file, i.index, &i.version, px)?, i.tint))) {
        Some((h, true)) => crate::thumbs::draw_hicon_in(dc, h, x, y, px, color),
        Some((h, false)) => crate::thumbs::draw_hicon(dc, h, x, y, px),
        None => gfx::glyph(dc, font, d.glyph, r, color),
    }
}
/// How far a level fills its slider: nothing for silence.
fn heard(peak: Option<f32>) -> f32 {
    peak.filter(|p| *p > 0.01).map_or(0.0, |p| p.min(1.0))
}
/// Above this it gets too loud.
const LOUD: f32 = 0.9;
/// The part of a slider that says where it is set, behind the level that moves in it.
fn set_color(t: &Theme, color: COLORREF) -> COLORREF {
    gfx::blend(color, card_color(t), 0.4)
}
/// Windows 11 thumb: a ring in the background colour around the accent dot.
fn knob(dc: HDC, dpi: u32, t: &Theme, x: i32, y: i32, color: COLORREF, hot: bool) {
    let k = sc(20, dpi);
    let r = gfx::rcw(x - k / 2, y - k / 2, k, k);
    gfx::round_fill(dc, &r, k / 2, card_color(t));
    gfx::round_frame(dc, &r, k / 2, t.border);
    let d = sc(if hot { 14 } else { 10 }, dpi);
    gfx::round_fill(dc, &gfx::rcw(x - d / 2, y - d / 2, d, d), d / 2, color);
}
/// The mute button. `strong`: red while on, as the ones of a mixing desk.
pub fn mute_button(dc: HDC, dpi: u32, t: &Theme, f: &Fonts, r: &RECT, glyph: char, on: bool, strong: bool, hot: bool) {
    let red = strong && on;
    if red {
        gfx::round_fill(dc, r, sc(5, dpi), t.danger);
    } else if hot {
        gfx::round_fill(dc, r, sc(5, dpi), t.hover);
    }
    gfx::glyph(dc, f.icon, glyph, r, if red { gfx::rgb(255, 255, 255) } else { t.text });
}
/// A drop-down button filling `r`.
pub fn chip(dc: HDC, dpi: u32, t: &Theme, f: &Fonts, r: &RECT, text: &str, hot: bool) {
    let s = |v| sc(v, dpi);
    gfx::round_fill(dc, r, s(4), if hot { t.hover } else { card_color(t) });
    gfx::round_frame(dc, r, s(4), t.border);
    // (the ones of a column have little room)
    let (left, arrow) = if gfx::width(r) < s(100) { (s(5), s(15)) } else { (s(8), s(20)) };
    gfx::label(dc, text, &gfx::rc(r.left + left, r.top, r.right - arrow, r.bottom), t.text, f.small);
    gfx::glyph(dc, f.icon_sm, g::CHEVRON_DOWN, &gfx::rc(r.right - arrow, r.top, r.right - s(3), r.bottom), t.dim);
}

#[derive(Clone, PartialEq, Debug)]
enum Sl {
    Item(String),
    /// An app, by its process.
    App(u32),
}
#[derive(Clone, PartialEq, Debug)]
enum Hot {
    None,
    Fold(usize),
    Slide(Sl),
    Mute(Sl),
    Toggle(String, String),
    Menu(String),
    Link(String),
    Tab(usize),
    /// A row, or the picture and name on top.
    Row(String),
    /// A sign beside the picture: only has a tip.
    Sign(usize),
}
struct Track {
    sl: Sl,
    vertical: bool,
    from: i32,
    to: i32,
}

/// What the window around it has to do after a click.
pub enum Act {
    None,
    Repaint,
    /// Show `menu` under its button and give the answer to `View::chosen`.
    Menu(Ask),
}
pub struct Ask {
    /// In the coordinates of the window.
    pub at: RECT,
    pub menu: Vec<PItem>,
    item: String,
    ids: Vec<String>,
}

thread_local! {
    /// The tab each panel was left at.
    static TABS: std::cell::RefCell<HashMap<Key, usize>> = std::cell::RefCell::new(HashMap::new());
}

pub struct View {
    pub key: Key,
    tab: usize,
    dpi: u32,
    /// There is room for columns.
    wide: bool,
    content: Option<Arc<Content>>,
    /// Where it was drawn last.
    area: RECT,
    levels: HashMap<String, f32>,
    /// Sliders the user moved, until the plugin has caught up.
    moved: HashMap<String, (f32, Instant)>,
    folded: HashSet<usize>,
    hot: Hot,
    pressed: Hot,
    drag: Option<Sl>,
    scroll: gfx::VScroll,
    scroll_drag: bool,
    rects: Vec<(RECT, Hot)>,
    tracks: Vec<Track>,
    /// The scale the user gives the drawing with a corner of the window, until the plugin draws it so; and
    /// when the corner was let go.
    scale: Option<(f32, Option<Instant>)>,
}

/// The place of a section: its title and its items, from the top left corner of the content.
struct Spot {
    k: usize,
    title: RECT,
    items: Vec<RECT>,
}

impl View {
    pub fn new(key: Key, dpi: u32, wide: bool) -> View {
        View {
            content: panels::content(&key),
            tab: TABS.with(|t| t.borrow().get(&key).copied().unwrap_or(0)),
            key,
            dpi,
            wide,
            area: RECT::default(),
            levels: HashMap::new(),
            moved: HashMap::new(),
            folded: HashSet::new(),
            hot: Hot::None,
            pressed: Hot::None,
            drag: None,
            scroll: Default::default(),
            scroll_drag: false,
            rects: vec![],
            tracks: vec![],
            scale: None,
        }
    }
    /// Show it in `hwnd`, which gets WM_APP_PANEL.
    pub fn open(&self, place: Place, hwnd: HWND) {
        panels::open(&self.key, place, hwnd);
    }
    /// For pictures.
    pub fn set_content(&mut self, c: Content) {
        let level = |i: usize| 0.25 + 0.5 * ((i * 37 % 10) as f32 / 10.0);
        self.levels = c.sections.iter().flat_map(|s| &s.items).enumerate().map(|(i, x)| (x.id.clone(), level(i))).collect();
        self.content = Some(Arc::new(c));
    }
    pub fn content(&self) -> Option<&Content> {
        self.content.as_deref()
    }
    /// WM_APP_PANEL: true when it has to be painted.
    pub fn news(&mut self, what: usize) -> bool {
        if what != 0 {
            let mut changed = false;
            for (k, v) in panels::levels(&self.key) {
                let old = self.levels.entry(k).or_insert(0.0);
                let v = decay(*old, v);
                changed |= (*old - v).abs() > 0.004;
                *old = v;
            }
            return changed;
        }
        self.content = panels::content(&self.key);
        if let (Some((k, Some(at))), Some(now)) = (self.scale, self.scale()) {
            if (k - now).abs() < 0.011 || at.elapsed().as_millis() > SETTLE_MS {
                self.scale = None;
            }
        }
        self.moved.retain(|_, (_, at)| at.elapsed().as_millis() < SETTLE_MS);
        true
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    /// The scale the plugin gives its drawing.
    pub fn scale(&self) -> Option<f32> {
        self.content.as_ref()?.canvas.as_ref().map(|c| c.scale())
    }
    /// Draw it with another scale. `done`: the corner was let go, and the plugin has been told.
    pub fn set_scale(&mut self, k: f32, done: bool) {
        self.scale = Some((k, done.then(Instant::now)));
    }
    /// The size of its drawing, which is all there is, with this scale.
    pub fn size_at(&self, k: f32) -> Option<(i32, i32)> {
        let c = self.content.as_ref()?.canvas.as_ref()?;
        Some(c.size(self.dpi as f32 * k / c.scale()))
    }
    /// The DPI to draw it with.
    fn canvas_dpi(&self, c: &crate::canvas::Canvas) -> f32 {
        self.dpi as f32 * self.scale.map_or(1.0, |(k, _)| k / c.scale())
    }
    pub fn busy(&self) -> bool {
        self.drag.is_some() || self.scroll_drag
    }

    // ------------------------------------------------------------ layout

    fn columns(&self) -> bool {
        self.wide && self.content.as_ref().is_some_and(|c| c.columns)
    }
    fn grid(&self) -> bool {
        self.wide && self.content.as_ref().is_some_and(|c| c.grid && c.message.is_none())
    }
    /// How many columns the grid has in this width. 1: it is as any other panel with rows.
    fn across(&self, w: i32) -> i32 {
        if !self.grid() {
            return 1;
        }
        // (the first section is in the first column anyway)
        let wants = 1 + self.content.as_ref().map_or(0, |c| c.sections.iter().skip(1).filter(|x| x.column).count()) as i32;
        ((w - self.s(PAD)) / self.s(CELL_W + PAD)).clamp(1, wants)
    }
    /// The width of each of them.
    fn cell_w(&self, w: i32, across: i32) -> i32 {
        (w - self.s(PAD) * (across + 1)) / across
    }
    /// In a grid: the drawing is on top of the first column, and not over all of them.
    fn beside(&self, w: i32) -> bool {
        let Some(c) = &self.content else { return false };
        self.across(w) > 1 && c.hero.is_none() && c.canvas.as_ref().is_some_and(|k| k.size(self.canvas_dpi(k)).0 <= self.s(CELL_W + 4))
    }
    /// The section to show, when they are tabs.
    fn tab(&self) -> Option<usize> {
        let c = self.content.as_ref()?;
        (self.columns() && c.tabs && c.sections.len() > 1).then(|| self.tab.min(c.sections.len() - 1))
    }
    pub fn set_tab(&mut self, n: usize) {
        self.tab = n;
        self.scroll.pos = 0;
        TABS.with(|t| t.borrow_mut().insert(self.key.clone(), n));
    }
    /// The plugin's drawing is all there is.
    fn bare(&self) -> bool {
        self.content.as_ref().is_some_and(|c| c.canvas.is_some() && c.sections.is_empty() && c.links.is_empty() && c.hero.is_none() && c.message.is_none())
    }
    fn row_h(&self, i: &Item, w: i32, apps: &AppList) -> i32 {
        let s = |v| self.s(v);
        let mut h = s(if i.detail.is_empty() { 34 } else { DETAIL_H });
        if i.slider.is_some() {
            h += s(32);
        }
        if !i.toggles.is_empty() && !self.on_line(i, w) {
            h += self.toggle_lines(i, w) * s(TOGGLE_H + 4) + s(2);
        }
        if !i.apps.is_empty() {
            let n = apps.playing_on(&i.apps).len() as i32;
            h += if n == 0 { s(NO_APPS_H) } else { s(APP_H) * n + s(6) };
        }
        h
    }
    /// Toggles: as many in a line as fit, each as wide as the widest text needs.
    fn toggle_w(&self, i: &Item) -> i32 {
        let longest = i.toggles.iter().map(|t| t.label.chars().count()).max().unwrap_or(0) as i32;
        self.s((longest * 7 + 16).clamp(30, 160))
    }
    /// In a grid: the toggles are beside the name, when nothing else is and there is room.
    fn on_line(&self, i: &Item, w: i32) -> bool {
        if !self.grid() || i.toggles.is_empty() || i.slider.is_some() || i.menu.is_some() || i.gauge.is_some() || i.mute.is_some() || !i.sub.is_empty() || !i.detail.is_empty() {
            return false;
        }
        // (as for the toggles, by the number of letters: the ones of Chinese are twice as wide)
        let name: i32 = i.title.chars().map(|c| if c as u32 >= 0x2E80 { 14 } else { 7 }).sum();
        let icon = if i.glyph.is_some() || i.picture.is_some() { 30 } else { 0 };
        self.s(12 + icon + name + 8) + i.toggles.len() as i32 * (self.toggle_w(i) + self.s(4)) + self.s(4) <= w
    }
    fn toggle_lines(&self, i: &Item, w: i32) -> i32 {
        let room = w - self.s(44 + 8);
        let a_line = (room / (self.toggle_w(i) + self.s(4))).max(1);
        (i.toggles.len() as i32 + a_line - 1) / a_line
    }
    fn column_h(&self, i: &Item, apps: &AppList) -> i32 {
        let mut h = 8 + 20 + 26;
        if i.slider.is_some() || !i.toggles.is_empty() {
            h += FADER_H.max(i.toggles.len() as i32 * (TOGGLE_H + 2)) + 8;
        }
        if i.slider.is_some() {
            h += 20;
        }
        if i.mute.is_some() {
            h += 34;
        }
        if !i.apps.is_empty() {
            let n = apps.playing_on(&i.apps).len();
            h += 6 + if n == 0 { 22 } else { n.min(COL_APPS) as i32 * COL_APP_H } + if n > COL_APPS { 20 } else { 0 };
        }
        self.s(h + 6)
    }
    fn column_w(i: &Item) -> i32 {
        if i.toggles.is_empty() { COL_W } else { COL_W_TOGGLES }
    }

    fn tab_column_w(i: &Item) -> i32 {
        if i.menu.is_some() { COL_W_MENU } else { Self::column_w(i) }
    }

    /// Width and height that show everything, no wider than `most` (pixels).
    pub fn wanted(&self, most: i32, apps: &AppList) -> (i32, i32) {
        if let Some(k) = self.content.as_ref().filter(|_| self.bare()).and_then(|c| c.canvas.as_ref()) {
            return k.size(self.canvas_dpi(k));
        }
        if self.grid() {
            let one = |n: i32| self.s(PAD) + n * self.s(CELL_W + PAD);
            let n = self.across(most);
            let drawing = self.content.as_ref().and_then(|c| c.canvas.as_ref()).map_or(0, |k| k.size(self.canvas_dpi(k)).0 + 2 * self.s(PAD));
            // (a drawing that is wider than the columns makes them wider)
            let w = if n > 1 { one(n).max(drawing) } else { self.s(360).max(drawing) }.min(most);
            return (w, self.height(w, apps));
        }
        let Some(c) = self.content.as_ref().filter(|c| self.columns() && c.message.is_none()) else {
            let w = self.s(360).min(most);
            return (w, self.height(w, apps));
        };
        let one = if self.tab().is_some() { Self::tab_column_w } else { Self::column_w };
        let widths: Vec<i32> = c.sections.iter().map(|x| self.s(x.items.iter().map(|i| one(i) + COL_GAP).sum::<i32>() - COL_GAP)).collect();
        let all: i32 = if self.tab().is_some() { i32::MAX } else { widths.iter().map(|w| w + self.s(PAD)).sum::<i32>() + self.s(PAD) };
        let w = if all <= most { all } else { (widths.iter().copied().max().unwrap_or(0) + 2 * self.s(PAD)).min(most) };
        let w = w.max(self.s(360).min(most));
        (w, self.height(w, apps))
    }
    pub fn height(&self, w: i32, apps: &AppList) -> i32 {
        self.layout(w, apps).1
    }

    fn layout(&self, w: i32, apps: &AppList) -> (Vec<Spot>, i32) {
        let s = |v| self.s(v);
        let mut out = vec![];
        let mut y = s(4);
        let Some(c) = &self.content else { return (out, y + s(MESSAGE_H)) };
        let links = if c.links.is_empty() { 0 } else { s(LINKS_H) };
        if c.message.is_some() {
            return (out, y + s(MESSAGE_H) + links);
        }
        if let Some(k) = &c.canvas {
            let h = k.size(self.canvas_dpi(k)).1;
            if self.bare() {
                return (out, h);
            }
            if !self.beside(w) {
                y += h + s(8);
            }
        }
        if c.hero.is_some() {
            y += s(HERO_H);
        }
        if let Some(k) = self.tab() {
            y += s(TABS_H);
            let items = &c.sections[k].items;
            let full: i32 = items.iter().map(|i| s(Self::tab_column_w(i))).sum();
            let room = (w - 2 * s(PAD) - s(COL_GAP) * (items.len() as i32 - 1).max(0)).max(1);
            // what is left over goes to the ones with a device, or to all if there are none
            let grows = |i: &Item| i.menu.is_some() || items.iter().all(|i| i.menu.is_none());
            let more = (room - full).max(0) / items.iter().filter(|i| grows(i)).count().max(1) as i32;
            // (all tabs are as high as the highest, so that the panel stays where it is)
            let h = c.sections.iter().flat_map(|x| &x.items).map(|i| self.column_h(i, apps)).max().unwrap_or(0);
            let mut x = s(PAD);
            let items = items
                .iter()
                .map(|i| {
                    let cw = s(Self::tab_column_w(i));
                    let cw = if full > room { (cw as i64 * room as i64 / full as i64) as i32 } else if grows(i) { cw + more } else { cw };
                    let r = gfx::rcw(x, y, cw.clamp(s(COL_MIN), s(COL_MOST)), h);
                    x = r.right + s(COL_GAP);
                    r
                })
                .collect();
            out.push(Spot { k, title: RECT::default(), items });
            return (out, y + h + s(PAD) + links);
        }
        let titled = |x: &panels::Section| if x.title.is_empty() { 0 } else { s(SECTION_H) };
        if self.columns() {
            let (mut x, mut line_h) = (s(PAD), 0);
            for (k, sec) in c.sections.iter().enumerate() {
                let n = sec.items.len() as i32;
                let full: i32 = sec.items.iter().map(|i| s(Self::column_w(i))).sum();
                let gaps = s(COL_GAP) * (n - 1).max(0);
                let room = w - 2 * s(PAD);
                if x > s(PAD) && x + full + gaps > w - s(PAD) {
                    // the next line of sections
                    x = s(PAD);
                    y += line_h + s(SECTION_GAP);
                    line_h = 0;
                }
                // too many columns for the screen: narrower ones
                let squeeze = |cw: i32| if full + gaps > room { ((cw as i64 * (room - gaps).max(1) as i64 / full.max(1) as i64) as i32).max(s(COL_MIN)) } else { cw };
                let top = y + titled(sec);
                let h = sec.items.iter().map(|i| self.column_h(i, apps)).max().unwrap_or(0);
                let mut items = vec![];
                let left = x;
                for i in &sec.items {
                    let cw = squeeze(s(Self::column_w(i)));
                    items.push(gfx::rcw(x, top, cw, h));
                    x += cw + s(COL_GAP);
                }
                let right = items.last().map_or(left, |r| r.right);
                out.push(Spot { k, title: gfx::rc(left, y, right, top), items });
                x = right + s(PAD);
                line_h = line_h.max(top - y + h);
            }
            return (out, y + line_h + s(PAD) + links);
        }
        let across = self.across(w);
        if across > 1 {
            let cell = self.cell_w(w, across);
            let mut low = vec![y; across as usize];
            if let Some(k) = c.canvas.as_ref().filter(|_| self.beside(w)) {
                low[0] += k.size(self.canvas_dpi(k)).1 + s(8);
            }
            let mut n = 0;
            for (k, sec) in c.sections.iter().enumerate() {
                // (what there is no room for goes under the last one)
                if k > 0 && sec.column && n + 1 < low.len() {
                    n += 1;
                }
                let x = s(PAD) + n as i32 * (cell + s(PAD));
                let y = &mut low[n];
                let title = gfx::rcw(x, *y, cell, titled(sec));
                *y = title.bottom;
                let mut items = vec![];
                for i in &sec.items {
                    let h = self.row_h(i, cell, apps);
                    items.push(gfx::rcw(x, *y, cell, h));
                    *y += h + s(4);
                }
                out.push(Spot { k, title, items });
                *y += s(SECTION_GAP);
            }
            return (out, low.into_iter().max().unwrap_or(y) + links);
        }
        for (k, sec) in c.sections.iter().enumerate() {
            let title = gfx::rc(s(PAD) - s(4), y, w - s(PAD) + s(4), y + titled(sec));
            y = title.bottom;
            let mut items = vec![];
            if !self.folded.contains(&k) {
                for i in &sec.items {
                    let h = self.row_h(i, w - 2 * s(PAD), apps);
                    items.push(gfx::rc(s(PAD), y, w - s(PAD), y + h));
                    y += h + s(4);
                }
            }
            out.push(Spot { k, title, items });
            y += s(SECTION_GAP);
        }
        (out, y + links)
    }

    // ------------------------------------------------------------ drawing

    pub fn draw(&mut self, dc: HDC, area: &RECT, f: &Fonts, t: &Theme, apps: &AppList) {
        self.area = *area;
        self.rects.clear();
        self.tracks.clear();
        let w = gfx::width(area);
        let (spots, h) = self.layout(w, apps);
        self.scroll.set(h, gfx::height(area));
        let (ox, oy) = (area.left, area.top - self.scroll.pos);
        let s = |v| sc(v, f.dpi);
        let c = self.content.clone();
        unsafe {
            let sv = SaveDC(dc);
            IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
            match &c {
                None => gfx::text(dc, tr!("Waiting for the plugin…"), &gfx::rcw(ox, oy, w, s(MESSAGE_H)), t.dim, f.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER),
                Some(c) => {
                    if let Some((title, text)) = &c.message {
                        let card = gfx::rc(ox + s(PAD), oy + s(8), ox + w - s(PAD), oy + s(MESSAGE_H));
                        gfx::round_fill(dc, &card, s(6), card_color(t));
                        gfx::glyph(dc, f.icon, g::INFO, &gfx::rcw(card.left + s(12), card.top + s(12), s(24), s(24)), t.dim);
                        gfx::label(dc, title, &gfx::rc(card.left + s(44), card.top + s(12), card.right - s(12), card.top + s(36)), t.text, f.bold);
                        gfx::text(dc, text, &gfx::rc(card.left + s(44), card.top + s(40), card.right - s(14), card.bottom - s(8)), t.dim, f.small, DT_WORDBREAK | DT_END_ELLIPSIS);
                    }
                    let mut top = oy;
                    if let Some(k) = c.canvas.as_ref().filter(|_| c.message.is_none()) {
                        let dpi = self.canvas_dpi(k);
                        let (kw, kh) = k.size(dpi);
                        let beside = self.beside(w);
                        let room = if beside { self.cell_w(w, self.across(w)) + 2 * s(PAD) } else { w };
                        let at = (ox + (room - kw) / 2, if self.bare() { oy } else { oy + s(8) });
                        k.draw(dc, at.0, at.1, dpi, t, if let Hot::Row(id) = &self.hot { id } else { "" });
                        for (id, r) in k.places(dpi) {
                            self.push(moved(&r, at.0, at.1), Hot::Row(id));
                        }
                        top += if beside { 0 } else { kh + s(8) };
                    }
                    if let Some(x) = c.hero.as_ref().filter(|_| c.message.is_none()) {
                        self.draw_hero(dc, &gfx::rcw(ox + s(PAD), top + s(8), w - 2 * s(PAD), s(HERO_H) - s(8)), x, f, t);
                        top += s(HERO_H);
                    }
                    if let Some(now) = self.tab().filter(|_| c.message.is_none()) {
                        let mut x = ox + s(PAD);
                        for (k, sec) in c.sections.iter().enumerate() {
                            let font = if k == now { f.bold } else { f.ui };
                            let r = gfx::rcw(x, top + s(8), gfx::measure(dc, f.bold, &sec.title) + s(28), s(34));
                            if self.hot == Hot::Tab(k) && k != now {
                                gfx::round_fill(dc, &r, s(5), t.hover);
                            }
                            gfx::text(dc, &sec.title, &r, if k == now { t.text } else { t.dim }, font, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                            if k == now {
                                gfx::round_fill(dc, &gfx::rc(r.left + s(12), r.bottom - s(4), r.right - s(12), r.bottom - s(1)), s(1), t.accent);
                            }
                            self.push(r, Hot::Tab(k));
                            x = r.right + s(4);
                        }
                    }
                    for spot in &spots {
                        let sec = &c.sections[spot.k];
                        let tr = moved(&spot.title, ox, oy);
                        if !sec.title.is_empty() && self.tab().is_none() {
                            self.draw_title(dc, &tr, spot.k, &sec.title, f, t);
                        }
                        for (r, i) in spot.items.iter().zip(&sec.items) {
                            let r = moved(r, ox, oy);
                            if r.bottom < area.top || r.top > area.bottom {
                                continue;
                            }
                            gfx::round_fill(dc, &r, s(6), card_color(t));
                            if self.columns() {
                                self.draw_column(dc, &r, i, f, t, apps);
                            } else {
                                self.draw_row(dc, &r, i, f, t, apps);
                            }
                        }
                    }
                    let mut x = ox + s(PAD) - s(4);
                    let top = oy + h - s(LINKS_H);
                    for (id, label) in &c.links {
                        let r = gfx::rcw(x, top + s(4), gfx::measure(dc, f.ui, label) + s(20), s(LINKS_H - 8));
                        let hot = Hot::Link(id.clone());
                        if self.hot == hot {
                            gfx::round_fill(dc, &r, s(4), t.hover);
                        }
                        gfx::text(dc, label, &r, t.accent, f.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                        self.push(r, hot);
                        x = r.right + s(4);
                    }
                }
            }
            self.scroll.draw(dc, &self.bar(), t, self.dpi);
            RestoreDC(dc, sv);
        }
    }

    fn bar(&self) -> RECT {
        gfx::rc(self.area.right - self.s(10), self.area.top, self.area.right, self.area.bottom)
    }
    fn push(&mut self, r: RECT, h: Hot) {
        let a = &self.area;
        if gfx::intersects(&r, a) {
            self.rects.push((gfx::rc(r.left, r.top.max(a.top), r.right, r.bottom.min(a.bottom)), h));
        }
    }

    fn draw_hero(&mut self, dc: HDC, r: &RECT, x: &panels::Hero, f: &Fonts, t: &Theme) {
        let s = |v| sc(v, f.dpi);
        let hot = Hot::Row(x.id.clone());
        let on = !x.id.is_empty() && self.hot == hot;
        gfx::round_fill(dc, r, s(6), if on { t.hover } else { card_color(t) });
        if !x.id.is_empty() {
            self.push(*r, hot);
        }
        let mut left = r.left + s(12);
        if x.picture.is_some() || x.glyph.is_some() {
            let pr = gfx::rc(left, r.top + s(8), left + s(44), r.bottom - s(8));
            match (&x.picture, x.glyph) {
                (Some(p), _) => p.draw(dc, &pr, false, None),
                (_, Some(gl)) => gfx::glyph(dc, f.icon_xl, gl, &pr, t.accent),
                _ => {}
            }
            left = pr.right + s(12);
        }
        // the lines there are, in the middle
        let mut lines = 24;
        lines += if x.sub.is_empty() { 0 } else { 18 };
        lines += if x.signs.is_empty() { 0 } else { 24 };
        let mut y = (r.top + r.bottom - s(lines)) / 2;
        gfx::label(dc, &x.title, &gfx::rc(left, y, r.right - s(10), y + s(24)), t.text, f.title);
        y += s(24);
        if !x.sub.is_empty() {
            gfx::label(dc, &x.sub, &gfx::rc(left, y, r.right - s(10), y + s(18)), t.dim, f.small);
            y += s(18);
        }
        for (n, g) in x.signs.iter().enumerate() {
            let from = left;
            let ir = gfx::rcw(left, y + s(4), s(16), s(16));
            match (&g.picture, g.glyph) {
                (Some(p), _) => p.draw(dc, &ir, false, Some(t.text)),
                (_, Some(gl)) => gfx::glyph(dc, f.icon_sm, gl, &ir, t.text),
                _ => {}
            }
            if g.picture.is_some() || g.glyph.is_some() {
                left = ir.right + s(5);
            }
            if !g.text.is_empty() {
                let w = gfx::measure(dc, f.small, &g.text) + s(2);
                gfx::label(dc, &g.text, &gfx::rc(left, y, (left + w).min(r.right - s(8)), y + s(24)), t.text, f.small);
                left += w + s(5);
            }
            if !g.tip.is_empty() {
                self.push(gfx::rc(from, y, left, y + s(24)), Hot::Sign(n));
            }
            left += s(5);
            if left > r.right - s(20) {
                break;
            }
        }
    }
    /// What to say about the sign the mouse is over, and its place in the window.
    pub fn tip(&self) -> Option<(String, RECT)> {
        let Hot::Sign(n) = self.hot else { return None };
        let r = self.rects.iter().find(|(_, h)| *h == self.hot)?.0;
        Some((self.content.as_ref()?.hero.as_ref()?.signs.get(n)?.tip.clone(), r))
    }
    /// Nothing there reacts to a click: the window can be dragged from it.
    pub fn grabs(&self, x: i32, y: i32) -> bool {
        matches!(self.hit(x, y), Hot::None | Hot::Sign(_)) && !(self.scroll.visible() && gfx::hit(&self.bar(), x, y))
    }
    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi;
        self.rects.clear();
        self.tracks.clear();
    }

    fn draw_title(&mut self, dc: HDC, r: &RECT, k: usize, title: &str, f: &Fonts, t: &Theme) {
        let s = |v| sc(v, f.dpi);
        if self.columns() || self.across(gfx::width(&self.area)) > 1 {
            gfx::label(dc, title, &gfx::rc(r.left + s(2), r.top, r.right, r.bottom), t.text, f.bold);
            return;
        }
        let hr = gfx::rc(r.left, r.top, r.right, r.bottom - s(2));
        if self.hot == Hot::Fold(k) {
            gfx::round_fill(dc, &hr, s(4), t.hover);
        }
        gfx::label(dc, title, &gfx::rc(hr.left + s(4), hr.top, hr.right - s(32), hr.bottom), t.text, f.bold);
        gfx::glyph(dc, f.icon_sm, if self.folded.contains(&k) { g::CHEVRON_DOWN } else { g::CHEVRON_UP }, &gfx::rc(hr.right - s(30), hr.top, hr.right - s(4), hr.bottom), t.dim);
        self.push(hr, Hot::Fold(k));
    }

    /// The value shown: the one the user just chose, or the plugin's.
    fn value(&self, i: &Item) -> f32 {
        match (self.moved.get(&i.id), &i.slider) {
            (Some((v, at)), _) if self.drag == Some(Sl::Item(i.id.clone())) || at.elapsed().as_millis() < SETTLE_MS => *v,
            (_, Some(s)) => s.value,
            _ => 0.0,
        }
    }
    fn is_hot(&self, sl: &Sl) -> bool {
        self.drag.as_ref() == Some(sl) || self.hot == Hot::Slide(sl.clone())
    }

    fn draw_toggle(&mut self, dc: HDC, r: RECT, i: &Item, n: usize, f: &Fonts, t: &Theme) {
        let radius = sc(4, f.dpi);
        let b = &i.toggles[n];
        let h = Hot::Toggle(i.id.clone(), b.id.clone());
        let hot = self.hot == h;
        if b.on {
            gfx::round_fill(dc, &r, radius, if hot { gfx::blend(t.accent, t.text, 0.85) } else { t.accent });
        } else {
            gfx::round_fill(dc, &r, radius, if hot { t.hover } else { card_color(t) });
            gfx::round_frame(dc, &r, radius, t.border);
        }
        gfx::text(dc, &b.label, &r, if b.on { t.accent_text } else { t.dim }, f.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS);
        self.push(r, h);
    }

    fn draw_row(&mut self, dc: HDC, row: &RECT, i: &Item, f: &Fonts, t: &Theme, apps: &AppList) {
        let s = |v| sc(v, f.dpi);
        let mut right = row.right - s(8);
        // (first: a button in the row is on top of it)
        if i.click {
            let hot = Hot::Row(i.id.clone());
            if self.hot == hot {
                gfx::round_fill(dc, row, s(6), t.hover);
            }
            self.push(*row, hot);
        }
        // the first line, as high as it is
        let line = s(if i.detail.is_empty() { 34 } else { DETAIL_H });
        if let Some(gauge) = &i.gauge {
            let w = gauge.width(dc, f).min(gfx::width(row) / 2);
            gauge.draw(dc, &gfx::rc(right - w, row.top, right, row.top + line), f, t);
            right -= w + s(8);
        }
        if let Some(m) = &i.menu {
            let w = (gfx::measure(dc, f.small, &m.text) + s(34)).clamp(s(60), gfx::width(row) * 50 / 100);
            let r = gfx::rc(right - w, row.top + s(5), right, row.top + s(29));
            let hot = Hot::Menu(i.id.clone());
            chip(dc, f.dpi, t, f, &r, &m.text, self.hot == hot);
            self.push(r, hot);
            right = r.left - s(8);
        } else if !i.sub.is_empty() {
            let w = gfx::measure(dc, f.small, &i.sub).min(gfx::width(row) / 2);
            gfx::label(dc, &i.sub, &gfx::rc(right - w, row.top + s(4), right + s(2), row.top + s(30)), t.dim, f.small);
            right -= w + s(8);
        }
        let on_line = self.on_line(i, gfx::width(row));
        if on_line {
            let tw = self.toggle_w(i);
            let from = right - i.toggles.len() as i32 * (tw + s(4)) + s(4);
            for n in 0..i.toggles.len() {
                self.draw_toggle(dc, gfx::rcw(from + n as i32 * (tw + s(4)), row.top + (line - s(TOGGLE_H)) / 2, tw, s(TOGGLE_H)), i, n, f, t);
            }
            right = from - s(8);
        }
        let mut x = row.left + s(12);
        let px = s(if i.detail.is_empty() { 20 } else { 32 });
        let ir = gfx::rcw(row.left + s(10), row.top + (line - px) / 2, px, px);
        if let Some(p) = &i.picture {
            p.draw(dc, &ir, i.round, i.tint.then_some(t.text));
            x = ir.right + s(10);
        } else if let Some(gl) = i.glyph {
            gfx::glyph(dc, f.icon, gl, &ir, t.text);
            x = ir.right + s(10);
        }
        // (without a slider the mute button is beside the name)
        if let (None, Some(on)) = (&i.slider, i.mute) {
            let r = gfx::rc(right - s(32), row.top + s(1), right, row.top + s(33));
            self.draw_mute(dc, &r, i, on, 1.0, f, t);
            right = r.left - s(4);
        }
        if i.detail.is_empty() {
            gfx::label(dc, &i.title, &gfx::rc(x, row.top + s(4), right, row.top + s(30)), t.text, f.ui);
        } else {
            gfx::label(dc, &i.title, &gfx::rc(x, row.top + s(6), right, row.top + s(26)), t.text, f.ui);
            gfx::label(dc, &i.detail, &gfx::rc(x, row.top + s(25), right, row.top + s(44)), t.dim, f.small);
        }
        let mut y = row.top + line - s(4);
        if let Some(sl) = &i.slider {
            let v = self.value(i);
            let muted = i.mute == Some(true);
            let mut left = row.left + s(6);
            if i.mute.is_some() {
                let r = gfx::rcw(left, y + s(1), s(32), s(32));
                self.draw_mute(dc, &r, i, muted, sl.pos(v), f, t);
                left = r.right + s(4);
            }
            let r = gfx::rc(left, y, row.right - s(74), y + s(34));
            let which = Sl::Item(i.id.clone());
            let peak = i.meter.then(|| self.levels.get(&i.id).copied().unwrap_or(0.0));
            let (from, to) = slider_h(dc, f.dpi, t, &r, sl.pos(v), muted, peak, self.is_hot(&which));
            gfx::text(dc, &sl.text(v), &gfx::rc(row.right - s(72), y, row.right - s(8), y + s(34)), t.text, f.small, DT_SINGLELINE | DT_RIGHT | DT_VCENTER);
            self.push(r, Hot::Slide(which.clone()));
            self.tracks.push(Track { sl: which, vertical: false, from, to });
            y += s(34);
        }
        if !i.toggles.is_empty() && !on_line {
            let (tw, x0) = (self.toggle_w(i), row.left + s(44));
            let a_line = ((gfx::width(row) - s(44 + 8)) / (tw + s(4))).max(1);
            for n in 0..i.toggles.len() {
                let (c, l) = (n as i32 % a_line, n as i32 / a_line);
                self.draw_toggle(dc, gfx::rcw(x0 + c * (tw + s(4)), y + l * s(TOGGLE_H + 4), tw, s(TOGGLE_H)), i, n, f, t);
            }
            y += self.toggle_lines(i, gfx::width(row)) * s(TOGGLE_H + 4) + s(2);
        }
        if i.apps.is_empty() {
            return;
        }
        let list = apps.playing_on(&i.apps);
        y += s(4);
        gfx::hline(dc, row.left + s(12), row.right - s(12), y, t.border);
        if list.is_empty() {
            gfx::label(dc, tr!("No apps are playing here"), &gfx::rc(row.left + s(44), y + s(2), row.right - s(12), y + s(NO_APPS_H) - s(2)), t.dim, f.small);
        }
        y += s(4);
        for n in list {
            let a = &apps.apps[n];
            let r = gfx::rc(row.left + s(14), y, row.right - s(8), y + s(APP_H) - s(4));
            gfx::round_fill(dc, &r, s(5), gfx::blend(card_color(t), bg_color(t), 0.55));
            apps.draw_icon(dc, a, &gfx::rcw(r.left + s(8), r.top + s(5), s(16), s(16)), f, t);
            gfx::label(dc, &a.name, &gfx::rc(r.left + s(32), r.top + s(2), r.right - s(8), r.top + s(24)), t.text, f.small);
            let line = gfx::rc(r.left + s(4), r.top + s(20), r.right - s(6), r.bottom - s(1));
            let mute = gfx::rcw(line.left, (line.top + line.bottom) / 2 - s(14), s(28), s(28));
            let hot = Hot::Mute(Sl::App(a.pid));
            mute_button(dc, f.dpi, t, f, &mute, volume_glyph(a.volume, a.muted), a.muted, false, self.hot == hot);
            self.push(mute, hot);
            gfx::text(dc, &format!("{}", (a.volume * 100.0).round() as i32), &gfx::rc(line.right - s(34), line.top, line.right, line.bottom), t.text, f.small, DT_SINGLELINE | DT_RIGHT | DT_VCENTER);
            self.draw_app_slider(dc, &gfx::rc(mute.right + s(4), line.top, line.right - s(38), line.bottom), a, f, t);
            y += s(APP_H);
        }
    }

    fn draw_app_slider(&mut self, dc: HDC, r: &RECT, a: &crate::audio::apps::App, f: &Fonts, t: &Theme) {
        let which = Sl::App(a.pid);
        let (from, to) = slider_h(dc, f.dpi, t, r, a.volume, a.muted, Some(a.peak), self.is_hot(&which));
        self.push(*r, Hot::Slide(which.clone()));
        self.tracks.push(Track { sl: which, vertical: false, from, to });
    }

    fn draw_mute(&mut self, dc: HDC, r: &RECT, i: &Item, on: bool, pos: f32, f: &Fonts, t: &Theme) {
        let hot = Hot::Mute(Sl::Item(i.id.clone()));
        mute_button(dc, f.dpi, t, f, r, volume_glyph(pos, on), on, true, self.hot == hot);
        self.push(*r, hot);
    }

    /// As on a mixing desk: name, what it is connected to, the fader with its level and the
    /// toggles beside it, the value, mute, and the apps that play into it.
    fn draw_column(&mut self, dc: HDC, r: &RECT, i: &Item, f: &Fonts, t: &Theme, apps: &AppList) {
        let s = |v| sc(v, f.dpi);
        let (l, rr) = (r.left + s(6), r.right - s(6));
        let mut y = r.top + s(8);
        let center = DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS;
        gfx::text(dc, &i.title, &gfx::rc(l, y, rr, y + s(20)), t.text, f.bold, center);
        y += s(20);
        if let Some(m) = &i.menu {
            let b = gfx::rc(l, y + s(1), rr, y + s(23));
            let hot = Hot::Menu(i.id.clone());
            chip(dc, f.dpi, t, f, &b, &m.text, self.hot == hot);
            self.push(b, hot);
        } else {
            gfx::text(dc, &i.sub, &gfx::rc(l, y, rr, y + s(22)), t.dim, f.small, center);
        }
        y += s(26);
        let body = s(FADER_H.max(i.toggles.len() as i32 * (TOGGLE_H + 2)));
        let toggles_w = if i.toggles.is_empty() { 0 } else { (gfx::width(r) * 34 / 100).min(s(44)) };
        let muted = i.mute == Some(true);
        if let Some(sl) = &i.slider {
            let v = self.value(i);
            let right = if toggles_w > 0 { rr - toggles_w - s(4) } else { rr };
            let cx = (l + right) / 2;
            let (top, bottom) = (y + s(12), y + body - s(12));
            let up = |p: f32| bottom - ((bottom - top) as f32 * p).round() as i32;
            let at = |v: f32| up(sl.pos(v));
            let color = if muted { t.dim } else { t.accent };
            // one bar: pale up to where the fader is, and the sound in it
            let h = s(if i.meter { 3 } else { 2 });
            let bar = |to: i32, c: COLORREF| gfx::round_fill(dc, &gfx::rc(cx - h, to.min(bottom - 2 * h), cx + h, bottom), h, c);
            if let Some(d) = sl.default {
                gfx::fill(dc, &gfx::rcw(cx - s(9), at(d), s(18), s(1).max(1)), t.dim);
            }
            bar(top, t.border);
            bar(at(v), if i.meter { set_color(t, color) } else { color });
            let p = heard(i.meter.then(|| self.levels.get(&i.id).copied().unwrap_or(0.0)));
            if p > 0.0 {
                if p > LOUD && !muted {
                    bar(up(p), t.danger);
                }
                bar(up(if muted { p } else { p.min(LOUD) }), color);
            }
            let which = Sl::Item(i.id.clone());
            knob(dc, f.dpi, t, cx, at(v), color, self.is_hot(&which));
            self.push(gfx::rc(l, y, right, y + body), Hot::Slide(which.clone()));
            self.tracks.push(Track { sl: which, vertical: true, from: bottom, to: top });
        }
        for n in 0..i.toggles.len() {
            self.draw_toggle(dc, gfx::rcw(rr - toggles_w, y + n as i32 * s(TOGGLE_H + 2), toggles_w, s(TOGGLE_H)), i, n, f, t);
        }
        if i.slider.is_some() || !i.toggles.is_empty() {
            y += body + s(8);
        }
        if let Some(sl) = &i.slider {
            gfx::text(dc, &sl.text(self.value(i)), &gfx::rc(l, y - s(4), rr, y + s(16)), t.text, f.small, center);
            y += s(20);
        }
        if let Some(on) = i.mute {
            let pos = i.slider.as_ref().map_or(1.0, |sl| sl.pos(self.value(i)));
            self.draw_mute(dc, &gfx::rcw((r.left + r.right) / 2 - s(20), y - s(2), s(40), s(30)), i, on, pos, f, t);
            y += s(34);
        }
        if i.apps.is_empty() {
            return;
        }
        gfx::hline(dc, l, rr, y, t.border);
        y += s(6);
        let list = apps.playing_on(&i.apps);
        if list.is_empty() {
            gfx::text(dc, tr!("No apps"), &gfx::rc(l, y, rr, y + s(20)), t.dim, f.small, center);
        }
        for &n in list.iter().take(COL_APPS) {
            let a = &apps.apps[n];
            apps.draw_icon(dc, a, &gfx::rcw(l, y + s(1), s(16), s(16)), f, t);
            gfx::label(dc, &a.name, &gfx::rc(l + s(20), y - s(1), rr, y + s(19)), t.text, f.small);
            self.draw_app_slider(dc, &gfx::rc(l - s(4), y + s(18), rr + s(4), y + s(38)), a, f, t);
            y += s(COL_APP_H);
        }
        if list.len() > COL_APPS {
            gfx::text(dc, &tf!("+{0} more", list.len() - COL_APPS), &gfx::rc(l, y, rr, y + s(18)), t.dim, f.small, center);
        }
    }

    // ------------------------------------------------------------ mouse (coordinates of the window)

    fn hit(&self, x: i32, y: i32) -> Hot {
        // (the last one drawn is on top)
        self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x, y)).map_or(Hot::None, |(_, h)| h.clone())
    }
    fn item(&self, id: &str) -> Option<&Item> {
        self.content.as_ref()?.sections.iter().flat_map(|s| &s.items).find(|i| i.id == id)
    }
    fn slider(&self, id: &str) -> Option<&Slider> {
        self.item(id)?.slider.as_ref()
    }
    fn change(&mut self, id: &str, f: impl FnOnce(&mut Item)) {
        if let Some(c) = &mut self.content {
            Arc::make_mut(c).sections.iter_mut().flat_map(|s| &mut s.items).find(|i| i.id == id).map(f);
        }
    }

    fn set(&mut self, id: &str, v: f32) {
        self.moved.insert(id.to_string(), (v, Instant::now()));
        self.change(id, |i| i.slider.iter_mut().for_each(|s| s.value = v));
        // (as it is written, not as an f32 holds it)
        let v = (v as f64 * 1000.0).round() / 1000.0;
        panels::event(&self.key, id, "slide", v.into());
    }
    fn drag_to(&mut self, x: i32, y: i32, apps: &mut AppList) {
        let Some(sl) = self.drag.clone() else { return };
        let Some(t) = self.tracks.iter().find(|t| t.sl == sl) else { return };
        let at = if t.vertical { y } else { x };
        let pos = ((at - t.from) as f32 / if t.to == t.from { 1 } else { t.to - t.from } as f32).clamp(0.0, 1.0);
        match sl {
            Sl::App(pid) => {
                if let Some(n) = apps.apps.iter().position(|a| a.pid == pid) {
                    apps.set_volume(n, pos);
                }
            }
            Sl::Item(id) => {
                let Some(s) = self.slider(&id) else { return };
                let v = s.at(pos);
                if self.moved.get(&id).is_none_or(|m| m.0 != v) {
                    self.set(&id, v);
                }
            }
        }
    }

    /// True: it has the mouse until it is let go (the window captures it).
    pub fn down(&mut self, x: i32, y: i32, double: bool, apps: &mut AppList) -> bool {
        let bar = self.bar();
        if self.scroll.press(x, y, &bar) {
            self.scroll_drag = true;
            return true;
        }
        let h = self.hit(x, y);
        self.pressed = h.clone();
        if let Hot::Slide(sl) = h {
            if let (true, Sl::Item(id)) = (double, &sl) {
                // back to its default (and not a drag, or the hand's next move would change it)
                if let Some(d) = self.slider(id).and_then(|s| s.default) {
                    self.set(&id.clone(), d);
                    return true;
                }
            }
            // where it was is no longer what matters
            if let Sl::Item(id) = &sl {
                self.moved.remove(id);
            }
            self.drag = Some(sl);
            self.drag_to(x, y, apps);
        }
        true
    }
    /// True: paint again.
    pub fn mouse(&mut self, x: i32, y: i32, apps: &mut AppList) -> bool {
        if self.scroll_drag {
            let bar = self.bar();
            return self.scroll.drag_to(y, &bar);
        }
        if self.drag.is_some() {
            self.drag_to(x, y, apps);
            return true;
        }
        let h = self.hit(x, y);
        let on_bar = gfx::hit(&self.bar(), x, y);
        let changed = h != self.hot || on_bar != self.scroll.hot;
        self.hot = h;
        self.scroll.hot = on_bar;
        changed
    }
    /// The mouse left, or was taken away.
    pub fn leave(&mut self) {
        self.hot = Hot::None;
        self.pressed = Hot::None;
        self.scroll.hot = false;
        self.scroll.release();
        self.scroll_drag = false;
        self.drag = None;
    }
    pub fn up(&mut self, x: i32, y: i32, apps: &mut AppList) -> Act {
        self.scroll.release();
        if std::mem::take(&mut self.scroll_drag) || self.drag.take().is_some() {
            return Act::Repaint;
        }
        let h = self.hit(x, y);
        if std::mem::replace(&mut self.pressed, Hot::None) != h {
            return Act::None;
        }
        match h {
            Hot::None | Hot::Slide(_) | Hot::Sign(_) => return Act::None,
            Hot::Row(id) => panels::event(&self.key, &id, "click", Json::Null),
            Hot::Tab(k) => self.set_tab(k),
            Hot::Fold(k) => {
                if !self.folded.remove(&k) {
                    self.folded.insert(k);
                }
            }
            Hot::Mute(Sl::App(pid)) => {
                if let Some(n) = apps.apps.iter().position(|a| a.pid == pid) {
                    let on = !apps.apps[n].muted;
                    apps.set_mute(n, on);
                }
            }
            Hot::Mute(Sl::Item(id)) => {
                let on = !self.item(&id).and_then(|i| i.mute).unwrap_or(false);
                self.change(&id, |i| i.mute = Some(on));
                panels::event(&self.key, &id, "mute", on.into());
            }
            Hot::Toggle(id, which) => {
                let mut on = false;
                self.change(&id, |i| {
                    if let Some(b) = i.toggles.iter_mut().find(|b| b.id == which) {
                        b.on = !b.on;
                        on = b.on;
                    }
                });
                panels::event(&self.key, &id, "toggle", Json::obj(vec![("id", which.into()), ("on", on.into())]));
            }
            Hot::Link(id) => panels::event(&self.key, &id, "link", Json::Null),
            Hot::Menu(id) => return self.ask(&id, x, y).map_or(Act::None, Act::Menu),
        }
        Act::Repaint
    }

    /// Settings, for the button of the window: what the plugin's own link of that name opens, or else its page on Plugins.
    pub fn open_settings(&self) {
        if self.content.as_ref().is_some_and(|c| c.links.iter().any(|(id, _)| id == "settings")) {
            panels::event(&self.key, "settings", "link", Json::Null);
        } else {
            crate::cpanel::open_plugin_settings(&self.key.plugin);
        }
    }

    fn ask(&self, id: &str, x: i32, y: i32) -> Option<Ask> {
        let c = self.content.as_ref()?;
        let m = self.item(id)?.menu.as_ref()?;
        let at = self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x, y))?.0;
        let mut ids = vec![];
        let menu = build(c.menus.get(&m.list)?, &m.chosen, &mut ids);
        Some(Ask { at, menu, item: id.to_string(), ids })
    }
    /// The menu of the right button, which the plugin sends as the list "context". May be empty.
    pub fn context(&self) -> Ask {
        let mut ids = vec![];
        let menu = self.content.as_ref().and_then(|c| c.menus.get("context")).map(|l| build(l, "", &mut ids)).unwrap_or_default();
        Ask { at: RECT::default(), menu, item: String::new(), ids }
    }
    /// The answer of the menu.
    pub fn chosen(&mut self, ask: &Ask, id: Option<u32>) {
        let Some(id) = id.and_then(|n| ask.ids.get((n as usize).wrapping_sub(1))) else { return };
        panels::event(&self.key, &ask.item, "choose", id.clone().into());
    }

    /// `d`: the wheel's movement (120 a notch). Over a slider it changes it, else it scrolls.
    pub fn wheel(&mut self, x: i32, y: i32, d: i32, apps: &mut AppList) {
        let turn = d as f32 / 120.0;
        match self.hit(x, y) {
            Hot::Slide(Sl::Item(id)) => {
                let Some(i) = self.item(&id) else { return };
                let Some(s) = &i.slider else { return };
                let v = s.fit(self.value(i) + s.notch() * turn);
                self.set(&id, v);
            }
            Hot::Slide(Sl::App(pid)) => {
                if let Some(n) = apps.apps.iter().position(|a| a.pid == pid) {
                    let v = (apps.apps[n].volume + 0.02 * turn).clamp(0.0, 1.0);
                    apps.set_volume(n, v);
                }
            }
            _ => {
                self.scroll.by(-d * self.s(60) / 120);
            }
        }
    }
}

use crate::json::Json;

/// The options of a menu; each id is its place in `ids`, counted from 1.
fn build(list: &[Opt], chosen: &str, ids: &mut Vec<String>) -> Vec<PItem> {
    list.iter()
        .map(|o| {
            if !o.items.is_empty() {
                let sub = build(&o.items, chosen, ids);
                return PItem::new(0, &o.label.replace('&', "&&"), Icon::None).sub(Sub::Items(sub));
            }
            if o.id.is_empty() {
                return PItem::sep();
            }
            ids.push(o.id.clone());
            PItem::new(ids.len() as u32, &o.label.replace('&', "&&"), Icon::None).checked(o.on || o.id == chosen)
        })
        .collect()
}

fn moved(r: &RECT, x: i32, y: i32) -> RECT {
    gfx::rc(r.left + x, r.top + y, r.right + x, r.bottom + y)
}

/// `--panel-shot <folder> <content.json>`: draws a content as a tab of the volume panel and as a
/// panel of its own, for developers of plugins.
pub fn screenshots(dir: &str, file: &str) {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let j = match crate::json::parse(text.trim_start_matches('\u{feff}').trim()) {
        Ok(j) => j,
        Err(e) => {
            error!("{file}: {e}");
            return;
        }
    };
    let c = panels::parse(&j);
    // some apps on the first devices the items ask for
    let devices: Vec<&str> = c.sections.iter().flat_map(|s| &s.items).filter_map(|i| i.apps.first()).map(|a| a.as_str()).collect();
    let apps = [(tr!("File Explorer"), r"%WINDIR%\explorer.exe", 0), (tr!("Notepad"), r"%WINDIR%\System32\notepad.exe", 1), (tr!("Command Prompt"), r"%WINDIR%\System32\cmd.exe", 0)];
    let apps: Vec<_> = apps.into_iter().filter(|a| a.2 < devices.len()).collect();
    let apps = AppList::sample(&devices, &apps);
    for dark in [true, false] {
        gfx::refresh_theme(Some(dark));
        let t = gfx::theme();
        for (name, wide, dpi, most) in [("rows", false, 96, 360), ("panel", true, 96, 1900), ("panel_150", true, 144, 2540), ("panel_narrow", true, 96, 1000)] {
            let f = Fonts::new(dpi);
            let mut v = View::new(Key { plugin: String::new(), id: String::new() }, dpi, wide);
            v.set_content(c.clone());
            let (w, h) = v.wanted(sc(most, dpi).min(most.max(sc(360, dpi))), &apps);
            gfx::draw_to_png(&format!("{dir}\\{name}_{}.png", if dark { "dark" } else { "light" }), w, h, |dc, r| {
                gfx::fill(dc, &r, bg_color(&t));
                v.draw(dc, &r, &f, &t, &apps);
            });
            if name != "panel" || v.tab().is_none() {
                continue;
            }
            for n in 1..c.sections.len() {
                v.set_tab(n);
                gfx::draw_to_png(&format!("{dir}\\{name}_tab{}_{}.png", n + 1, if dark { "dark" } else { "light" }), w, h, |dc, r| {
                    gfx::fill(dc, &r, bg_color(&t));
                    v.draw(dc, &r, &f, &t, &apps);
                });
            }
            v.set_tab(0);
        }
    }
}
