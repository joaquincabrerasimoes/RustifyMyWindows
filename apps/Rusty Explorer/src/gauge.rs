//! Gauges: a level (a battery) that a plugin puts in its icon on the taskbar, or in a row of its panel. The
//! plugin chooses the style and the colors (docs/plugins.md, "Gauges"); everything is drawn here.
use crate::gfx::{self, sc, Fonts, Theme};
use crate::json::Json;
use crate::sys::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    /// The symbol, the text and a thin bar under it.
    Bar,
    /// A battery with the text inside, and the same without it.
    Battery,
    Outline,
    /// The symbol, and a battery with the text inside.
    Inside,
    /// Around the symbol.
    Ring,
    /// The symbol and the text.
    Text,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Gauge {
    pub style: Style,
    /// The battery stands up, with its tip at the top.
    pub upright: bool,
    /// 0 to 1. None: not known.
    pub value: Option<f32>,
    pub text: String,
    pub charging: bool,
    pub glyph: Option<char>,
    pub color: Option<COLORREF>,
    pub glyph_color: Option<COLORREF>,
    /// Asleep, or read some time ago.
    pub dim: bool,
}

const BOLT: char = '\u{E945}';
/// The body of a battery, without its tip.
const BODY: (i32, i32) = (36, 18);
const RING: i32 = 24;

/// "#RRGGBB"
fn color(j: &Json, key: &str) -> Option<COLORREF> {
    let v = u32::from_str_radix(j.str(key)?.strip_prefix('#').filter(|c| c.len() == 6)?, 16).ok()?;
    Some(gfx::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}
pub fn read(j: &Json) -> Option<Gauge> {
    let style = match j.str("style")? {
        "battery" => Style::Battery,
        "outline" => Style::Outline,
        "inside" => Style::Inside,
        "ring" => Style::Ring,
        "text" => Style::Text,
        _ => Style::Bar,
    };
    Some(Gauge {
        style,
        upright: j.bool("upright"),
        value: j.num("value").filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0) as f32),
        text: j.str("text").unwrap_or("").chars().filter(|c| !c.is_control()).take(8).collect(),
        charging: j.bool("charging"),
        glyph: j.str("glyph").and_then(|g| u32::from_str_radix(g, 16).ok()).and_then(char::from_u32),
        color: color(j, "color"),
        glyph_color: color(j, "glyph_color"),
        dim: j.bool("dim"),
    })
}

/// Dark text on a light color, light on a dark one.
fn ink(on: COLORREF) -> COLORREF {
    let part = |n: u32| (on >> n & 0xFF) as f32;
    if part(0) * 0.299 + part(8) * 0.587 + part(16) * 0.114 > 165.0 { gfx::rgb(20, 20, 20) } else { gfx::rgb(255, 255, 255) }
}

impl Gauge {
    fn text_width(&self, dc: HDC, f: &Fonts) -> i32 {
        if self.text.is_empty() { 0 } else { gfx::measure(dc, f.ui, &self.text) }
    }
    fn bolt(&self, f: &Fonts) -> i32 {
        if self.charging { sc(12, f.dpi) } else { 0 }
    }
    /// Of what is drawn, side by side.
    fn wide(&self, dc: HDC, f: &Fonts) -> i32 {
        let s = |v| sc(v, f.dpi);
        let glyph = if self.glyph.is_some() { s(22) } else { 0 };
        match self.style {
            Style::Battery => self.cell(dc, f).0,
            Style::Outline | Style::Inside => glyph + self.cell(dc, f).0,
            Style::Ring => s(RING),
            Style::Bar | Style::Text => glyph + (self.text_width(dc, f) + self.bolt(f)).max(if self.style == Style::Bar { s(24) } else { 0 }),
        }
    }
    /// How much of the taskbar its icon takes, along the bar.
    pub fn room(&self, dc: HDC, f: &Fonts, vert: bool) -> i32 {
        let s = |v| sc(v, f.dpi);
        if !vert {
            return (self.wide(dc, f) + s(12)).max(s(32));
        }
        match self.style {
            Style::Battery | Style::Outline | Style::Inside if self.upright => s(42),
            Style::Bar | Style::Text | Style::Outline | Style::Inside if self.glyph.is_some() => s(48),
            _ => s(32),
        }
    }
    /// In a row: its width, for `draw` with a rectangle as wide.
    pub fn width(&self, dc: HDC, f: &Fonts) -> i32 {
        self.wide(dc, f)
    }

    /// In the middle of `r`. One that is too wide for it (a vertical taskbar) goes one under the other.
    pub fn draw(&self, dc: HDC, r: &RECT, f: &Fonts, t: &Theme) {
        let s = |v| sc(v, f.dpi);
        let fade = |c: COLORREF| if self.dim { gfx::blend(c, t.dim, 0.45) } else { c };
        let text = if self.dim { t.dim } else { t.text };
        let fill = fade(self.color.unwrap_or(t.text));
        let sign = fade(self.glyph_color.unwrap_or(text));
        let w = self.wide(dc, f).min(gfx::width(r));
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let left = cx - w / 2;
        match self.style {
            Style::Ring => {
                let d = s(RING);
                let ring = gfx::rcw(cx - d / 2, cy - d / 2, d, d);
                self.ring(dc, &ring, fill, t.border);
                let gl = if self.charging { Some(BOLT) } else { self.glyph };
                if let Some(g) = gl {
                    gfx::glyph(dc, f.icon_sm, g, &ring, sign);
                }
            }
            Style::Battery | Style::Outline | Style::Inside => {
                let glyph = self.glyph.filter(|_| self.style != Style::Battery);
                let (bw, bh) = self.cell(dc, f);
                // (a taskbar can be thinner than a battery that stands up)
                let bh = if self.upright { bh.min(gfx::height(r) - s(4)) } else { bh };
                if glyph.is_some() && !self.upright && self.wide(dc, f) > gfx::width(r) {
                    let bw = bw.min(gfx::width(r));
                    gfx::glyph(dc, f.icon, glyph.unwrap_or(' '), &gfx::rc(r.left, cy - s(21), r.right, cy - s(1)), sign);
                    self.battery(dc, &gfx::rcw(cx - bw / 2, cy + s(1), bw, bh), f, t, fill);
                    return;
                }
                let mut x = left;
                if let Some(g) = glyph {
                    gfx::glyph(dc, f.icon, g, &gfx::rcw(x, r.top, s(18), gfx::height(r)), sign);
                    x += s(22);
                }
                self.battery(dc, &gfx::rcw(x, cy - bh / 2, left + w - x, bh), f, t, fill);
            }
            Style::Bar | Style::Text => {
                let stacked = self.wide(dc, f) > gfx::width(r) && self.glyph.is_some();
                // where the text goes, and the symbol
                let (mut tr, gr) = if stacked {
                    (gfx::rc(r.left, cy - s(1), r.right, cy + s(17)), gfx::rc(r.left, cy - s(21), r.right, cy - s(1)))
                } else {
                    let from = left + if self.glyph.is_some() { s(22) } else { 0 };
                    (gfx::rc(from, cy - s(9), left + w, cy + s(9)), gfx::rcw(left, r.top, s(18), gfx::height(r)))
                };
                if let Some(g) = self.glyph {
                    gfx::glyph(dc, f.icon, g, &gr, sign);
                }
                let bar = self.style == Style::Bar;
                if bar {
                    tr = gfx::rc(tr.left, tr.top - s(3), tr.right, tr.bottom - s(3));
                }
                let font = if stacked { f.small } else { f.ui };
                let bolt = self.bolt(f);
                let tw = if self.text.is_empty() { 0 } else { gfx::measure(dc, font, &self.text) };
                let x = (tr.left + tr.right - tw - bolt) / 2;
                if tw > 0 {
                    gfx::text(dc, &self.text, &gfx::rc(x, tr.top, x + tw + s(1), tr.bottom), text, font, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_NOCLIP);
                }
                if bolt > 0 {
                    gfx::glyph(dc, f.icon_sm, BOLT, &gfx::rc(x + tw, tr.top, x + tw + bolt, tr.bottom), fill);
                }
                if bar {
                    let (a, b) = if stacked { (cx - s(13), cx + s(13)) } else { (tr.left, tr.right) };
                    let track = gfx::rcw(a, tr.bottom + s(1), b - a, s(3).max(2));
                    gfx::progress_bar(dc, &track, self.value.unwrap_or(0.0) as f64, t, fill);
                }
            }
        }
    }
    /// The battery alone, without the symbol: its width and height.
    fn cell(&self, dc: HDC, f: &Fonts) -> (i32, i32) {
        let s = |v| sc(v, f.dpi);
        let words = self.words();
        let tw = if words.is_empty() { 0 } else { gfx::measure(dc, f.small, words) };
        if self.upright {
            return if tw > 0 { (s(22).max(tw + s(6)), s(34)) } else { (s(17), s(32)) };
        }
        let w = s(BODY.0 + 3).max(if tw > 0 { tw + self.bolt(f) + s(13) } else { 0 });
        (w, if self.style == Style::Outline { s(16) } else { s(BODY.1) })
    }
    /// What is inside the battery. Standing up it is narrow: without the %.
    fn words(&self) -> &str {
        match self.style {
            Style::Outline => "",
            _ if self.upright => self.text.trim_end_matches('%'),
            _ => &self.text,
        }
    }
    fn battery(&self, dc: HDC, r: &RECT, f: &Fonts, t: &Theme, fill: COLORREF) {
        let s = |v| sc(v, f.dpi);
        let (up, tip, gap) = (self.upright, s(3), s(1).min(s(3) - 1));
        let body = if up { gfx::rc(r.left, r.top + tip, r.right, r.bottom) } else { gfx::rc(r.left, r.top, r.right - tip, r.bottom) };
        let line = if self.dim { t.border } else { t.dim };
        gfx::round_frame(dc, &body, s(5), line);
        let (w, h) = (gfx::width(&body), gfx::height(&body));
        let end = if up { gfx::rc(body.left + w / 3, r.top, body.right - w / 3, body.top - gap) } else { gfx::rc(body.right + gap, body.top + h / 3, r.right, body.bottom - h / 3) };
        gfx::round_fill(dc, &end, s(1), line);
        // the room for the level, and what there is
        let m = s(2).max(2);
        let room = gfx::inflate(&body, -m, -m);
        gfx::round_fill(dc, &room, s(3), gfx::blend(fill, gfx::rgb(0, 0, 0), 0.25));
        let v = self.value.unwrap_or(0.0);
        let long = if up { gfx::height(&room) } else { gfx::width(&room) };
        let much = if v > 0.0 { ((long as f32 * v).round() as i32).max(s(3)) } else { 0 };
        let (full, empty) = if up {
            let y = room.bottom - much;
            (gfx::rc(room.left, y, room.right, room.bottom), gfx::rc(room.left, room.top, room.right, y))
        } else {
            let x = room.left + much;
            (gfx::rc(room.left, room.top, x, room.bottom), gfx::rc(x, room.top, room.right, room.bottom))
        };
        if much > 0 {
            gfx::round_fill(dc, &full, s(3), fill);
        }
        let words = self.words();
        let tw = if words.is_empty() { 0 } else { gfx::measure(dc, f.small, words) };
        let mut bolt = self.bolt(f);
        // where the text and the bolt go: side by side, or one under the other when it stands up
        let (tr, br) = if up {
            let x = (room.left + room.right - tw) / 2;
            let (th, bh) = (s(13), s(11));
            if tw > 0 && bolt > 0 && gfx::height(&room) >= th + bh {
                let y = (room.top + room.bottom - th - bh) / 2;
                (gfx::rc(x, y, x + tw + s(1), y + th), gfx::rc(room.left, y + th, room.right, y + th + bh))
            } else {
                // (a thin taskbar has no room for both)
                if tw > 0 {
                    bolt = 0;
                }
                (gfx::rc(x, room.top, x + tw + s(1), room.bottom), room)
            }
        } else {
            let x = (room.left + room.right - tw - bolt) / 2;
            (gfx::rc(x, room.top, x + tw + s(1), room.bottom), gfx::rc(x + tw, room.top, x + tw + bolt, room.bottom))
        };
        // what is over the level needs another color than the rest
        for (part, color) in [(full, ink(fill)), (empty, gfx::rgb(255, 255, 255))] {
            if part.left >= part.right || part.top >= part.bottom || tw + bolt == 0 {
                continue;
            }
            unsafe {
                let sv = SaveDC(dc);
                IntersectClipRect(dc, part.left, part.top, part.right, part.bottom);
                if tw > 0 {
                    gfx::text(dc, words, &tr, color, f.small, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_NOCLIP);
                }
                if bolt > 0 {
                    gfx::glyph(dc, f.icon_sm, BOLT, &br, color);
                }
                RestoreDC(dc, sv);
            }
        }
    }
    /// From the top, clockwise.
    fn ring(&self, dc: HDC, r: &RECT, on: COLORREF, off: COLORREF) {
        let d = gfx::width(r);
        let (c, line) = (d as f32 / 2.0, (d as f32 / 10.0).max(2.0));
        let to = self.value.unwrap_or(0.0);
        let px: Vec<u32> = (0..d * d)
            .map(|i| {
                let (x, y) = ((i % d) as f32 + 0.5 - c, (i / d) as f32 + 0.5 - c);
                let far = x.hypot(y);
                let cover = (c - far + 0.5).clamp(0.0, 1.0) * (far - (c - line) + 0.5).clamp(0.0, 1.0);
                let at = (x.atan2(-y) / std::f32::consts::TAU).rem_euclid(1.0);
                let col = if at < to { on } else { off };
                let part = |n: u32| ((col >> n & 0xFF) as f32 * cover) as u32;
                ((255.0 * cover) as u32) << 24 | part(0) << 16 | part(8) << 8 | part(16)
            })
            .collect();
        gfx::blend_pixels(dc, r.left, r.top, d, d, &px);
    }
}
