//! Drawings of plugins in their panels (`canvas`, docs/plugins.md): shapes, texts and pictures in 96-dpi units,
//! and the places that can be clicked. The colors have names, so a drawing follows the theme.
//!
//! The shapes are painted here, pixel by pixel with smooth edges, and then put on the window as one picture: it looks
//! the same with GDI and with the graphics card.
use crate::gfx::{self, Theme};
use crate::json::Json;
use crate::pics::Pic;
use crate::sys::*;

const MOST_OPS: usize = 800;
const MOST_POINTS: usize = 400;
const LARGEST: f32 = 900.0;
/// The least and the most it can be scaled.
pub const SCALES: (f32, f32) = (0.5, 3.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    Text,
    Dim,
    Accent,
    /// Over the accent color.
    OnAccent,
    Border,
    Card,
    Back,
    Danger,
    Rgb(COLORREF),
}
/// And how solid it is, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Color(Ink, f32);

type Point = (f32, f32);
/// Left, top, width, height.
type Area = [f32; 4];

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Rect { at: Area, radius: f32, fill: Option<Color>, line: Option<Color>, width: f32 },
    Line { points: Vec<Point>, width: f32, color: Color },
    Poly { points: Vec<Point>, color: Color },
    /// Turns from the top, clockwise.
    Arc { center: Point, radius: f32, from: f32, to: f32, width: f32, color: Color },
    Text { at: Area, text: String, size: f32, weight: i32, align: u32, wrap: bool, color: Color },
    Glyph { at: Area, glyph: char, size: f32, color: Color },
    /// `cut`: the part of the picture to show, in 0..1.
    Picture { at: Area, picture: Pic, cut: Area },
}
#[derive(Clone, Debug, PartialEq)]
struct Place {
    id: String,
    at: Area,
    /// Lights up under the mouse.
    hover: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Canvas {
    w: f32,
    h: f32,
    scale: f32,
    ops: Vec<Op>,
    places: Vec<Place>,
}

// ------------------------------------------------------------------ reading

fn number(j: &Json, key: &str) -> Option<f32> {
    j.num(key).map(|v| v as f32).filter(|v| v.is_finite()).map(|v| v.clamp(-10_000.0, 10_000.0))
}
fn area(j: &Json) -> Option<Area> {
    let n = |k| number(j, k);
    Some([n("x")?, n("y")?, n("w")?.max(0.0), n("h")?.max(0.0)])
}
fn numbers(j: &Json) -> Vec<f32> {
    j.arr().iter().take(2 * MOST_POINTS).map(|v| if let Json::Num(n) = v { (*n as f32).clamp(-10_000.0, 10_000.0) } else { 0.0 }).collect()
}
fn points(j: &Json) -> Vec<Point> {
    numbers(j.at("points")).chunks_exact(2).map(|p| (p[0], p[1])).collect()
}
/// A name, "#RRGGBB" or "#RRGGBBAA"; "accent/40" is a name with its percentage.
fn color(j: &Json, key: &str) -> Option<Color> {
    let s = j.str(key)?;
    if let Some(hex) = s.strip_prefix('#') {
        let v = u32::from_str_radix(hex, 16).ok()?;
        let (rgb, a) = match hex.len() {
            6 => (v, 255),
            8 => (v >> 8, v & 0xFF),
            _ => return None,
        };
        return Some(Color(Ink::Rgb(gfx::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)), a as f32 / 255.0));
    }
    let (name, a) = s.split_once('/').unwrap_or((s, "100"));
    let ink = match name {
        "dim" => Ink::Dim,
        "accent" => Ink::Accent,
        "on_accent" => Ink::OnAccent,
        "border" => Ink::Border,
        "card" => Ink::Card,
        "back" => Ink::Back,
        "danger" => Ink::Danger,
        _ => Ink::Text,
    };
    Some(Color(ink, a.parse::<f32>().unwrap_or(100.0).clamp(0.0, 100.0) / 100.0))
}
fn op(j: &Json) -> Option<Op> {
    let ink = || color(j, "color").unwrap_or(Color(Ink::Text, 1.0));
    let width = || number(j, "width").unwrap_or(1.0).clamp(0.2, 200.0);
    Some(match j.str("op")? {
        "rect" => Op::Rect { at: area(j)?, radius: number(j, "radius").unwrap_or(0.0).max(0.0), fill: color(j, "fill"), line: color(j, "line"), width: width() },
        "line" => Op::Line { points: points(j), width: width(), color: ink() },
        "poly" => Op::Poly { points: points(j), color: ink() },
        "arc" => Op::Arc { center: (number(j, "x")?, number(j, "y")?), radius: number(j, "radius")?.max(0.0), from: number(j, "from").unwrap_or(0.0), to: number(j, "to").unwrap_or(1.0), width: width(), color: ink() },
        "text" => Op::Text {
            at: area(j)?,
            text: j.str("text").unwrap_or("").chars().take(400).collect(),
            size: number(j, "size").unwrap_or(12.0).clamp(4.0, 200.0),
            weight: number(j, "weight").unwrap_or(400.0).clamp(100.0, 900.0) as i32,
            align: match j.str("align") {
                Some("center") => DT_CENTER,
                Some("right") => DT_RIGHT,
                _ => 0,
            },
            wrap: j.bool("wrap"),
            color: ink(),
        },
        "glyph" => Op::Glyph { at: area(j)?, glyph: j.str("glyph").and_then(|g| u32::from_str_radix(g, 16).ok()).and_then(char::from_u32)?, size: number(j, "size").unwrap_or(16.0).clamp(4.0, 200.0), color: ink() },
        "picture" => {
            let cut = numbers(j.at("cut"));
            let cut = if cut.len() == 4 && cut[2] > 0.001 && cut[3] > 0.001 { [cut[0].clamp(0.0, 1.0), cut[1].clamp(0.0, 1.0), cut[2].min(1.0), cut[3].min(1.0)] } else { [0.0, 0.0, 1.0, 1.0] };
            Op::Picture { at: area(j)?, picture: Pic::read(j.str("picture")?)?, cut }
        }
        _ => return None,
    })
}

// ------------------------------------------------------------------ drawing

/// The shapes since the last text or picture, premultiplied.
struct Layer {
    w: i32,
    h: i32,
    px: Vec<u32>,
    /// The part that has something: left, top, right, bottom.
    used: Option<[i32; 4]>,
}
impl Layer {
    /// `far`: how far a pixel is from the shape, negative inside. Only the pixels of `within` are asked.
    fn shape(&mut self, within: [f32; 4], c: COLORREF, solid: f32, far: impl Fn(f32, f32) -> f32) {
        let l = (within[0].floor() as i32 - 1).max(0);
        let t = (within[1].floor() as i32 - 1).max(0);
        let r = (within[2].ceil() as i32 + 1).min(self.w);
        let b = (within[3].ceil() as i32 + 1).min(self.h);
        if l >= r || t >= b {
            return;
        }
        let part = [(c >> 16 & 0xFF) as f32, (c >> 8 & 0xFF) as f32, (c & 0xFF) as f32];
        for y in t..b {
            for x in l..r {
                let a = (0.5 - far(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0) * solid;
                if a <= 0.0 {
                    continue;
                }
                let p = &mut self.px[(y * self.w + x) as usize];
                let rest = 1.0 - a;
                let mix = |n: u32, v: f32| ((v * a + (*p >> n & 0xFF) as f32 * rest + 0.5) as u32).min(255) << n;
                *p = mix(24, 255.0) | mix(16, part[2]) | mix(8, part[1]) | mix(0, part[0]);
            }
        }
        let u = self.used.unwrap_or([l, t, r, b]);
        self.used = Some([u[0].min(l), u[1].min(t), u[2].max(r), u[3].max(b)]);
    }
    fn flush(&mut self, dc: HDC, x: i32, y: i32) {
        let Some([l, t, r, b]) = self.used.take() else { return };
        let (w, h) = (r - l, b - t);
        let mut cut = Vec::with_capacity((w * h) as usize);
        for row in t..b {
            let line = (row * self.w + l) as usize..(row * self.w + r) as usize;
            cut.extend_from_slice(&self.px[line.clone()]);
            self.px[line].fill(0);
        }
        gfx::blend_pixels(dc, x + l, y + t, w, h, &cut);
    }
}

fn from_segment(x: f32, y: f32, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let k = if len > 0.0 { (((x - a.0) * dx + (y - a.1) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
    (x - a.0 - k * dx).hypot(y - a.1 - k * dy)
}
fn around(points: &[Point], more: f32) -> [f32; 4] {
    points.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.0 - more), b[1].min(p.1 - more), b[2].max(p.0 + more), b[3].max(p.1 + more)])
}

impl Canvas {
    /// (Reads the pictures: not on a UI thread.)
    pub fn read(j: &Json) -> Option<Canvas> {
        let (w, h) = (number(j, "w")?.clamp(8.0, LARGEST), number(j, "h")?.clamp(8.0, LARGEST));
        let places = j.at("places").arr().iter().take(256).filter_map(|p| Some(Place { id: p.str("id").filter(|i| !i.is_empty())?.to_string(), at: area(p)?, hover: p.bool("hover") })).collect();
        Some(Canvas { w, h, scale: number(j, "scale").unwrap_or(1.0).clamp(SCALES.0, SCALES.1), ops: j.at("ops").arr().iter().take(MOST_OPS).filter_map(op).collect(), places })
    }
    fn k(&self, dpi: f32) -> f32 {
        dpi / 96.0 * self.scale
    }
    /// How large the plugin wants it.
    pub fn scale(&self) -> f32 {
        self.scale
    }
    /// In pixels.
    pub fn size(&self, dpi: f32) -> (i32, i32) {
        let k = self.k(dpi);
        ((self.w * k).round() as i32, (self.h * k).round() as i32)
    }
    /// On the taskbar: the dpi to draw it with so that it is as high as the bar, and its size then. (Not much larger
    /// than the rest of a bar that is very high.)
    pub fn fit(&self, high: i32, dpi: u32) -> (f32, (i32, i32)) {
        let d = (high as f32 * 96.0 / (self.h * self.scale)).min(dpi as f32 * 1.25);
        (d, self.size(d))
    }
    /// What can be clicked, from the corner of the drawing.
    pub fn places(&self, dpi: f32) -> Vec<(String, RECT)> {
        self.places.iter().map(|p| (p.id.clone(), pixels(&p.at, self.k(dpi)))).collect()
    }
    /// `hot`: the place the mouse is over, or "".
    pub fn draw(&self, dc: HDC, x: i32, y: i32, dpi: f32, t: &Theme, hot: &str) {
        let k = self.k(dpi);
        let (w, h) = self.size(dpi);
        let ink = |c: &Color| match c.0 {
            Ink::Text => t.text,
            Ink::Dim => t.dim,
            Ink::Accent => t.accent,
            Ink::OnAccent => t.accent_text,
            Ink::Border => t.border,
            Ink::Card => crate::panelview::card_color(t),
            Ink::Back => crate::panelview::bg_color(t),
            Ink::Danger => t.danger,
            Ink::Rgb(c) => c,
        };
        // (texts have no transparency of their own)
        let solid = |c: &Color| if c.1 < 1.0 { gfx::blend(ink(c), crate::panelview::bg_color(t), c.1) } else { ink(c) };
        let mut layer = Layer { w, h, px: vec![0; (w * h) as usize], used: None };
        let clip = unsafe { SaveDC(dc) };
        unsafe { IntersectClipRect(dc, x, y, x + w, y + h) };
        let put = |r: &Area| {
            let r = pixels(r, k);
            gfx::rc(r.left + x, r.top + y, r.right + x, r.bottom + y)
        };
        for op in &self.ops {
            match op {
                Op::Rect { at, radius, fill, line, width } => {
                    if let Some(c) = fill {
                        rect(&mut layer, at, *radius, 0.0, ink(c), c.1, k);
                    }
                    if let Some(c) = line {
                        rect(&mut layer, at, *radius, *width, ink(c), c.1, k);
                    }
                }
                Op::Line { points, width, color } => {
                    let p: Vec<Point> = points.iter().map(|p| (p.0 * k, p.1 * k)).collect();
                    let half = width * k / 2.0;
                    if p.len() > 1 {
                        layer.shape(around(&p, half), ink(color), color.1, |x, y| p.windows(2).map(|s| from_segment(x, y, s[0], s[1])).fold(f32::MAX, f32::min) - half);
                    }
                }
                Op::Poly { points, color } => {
                    let p: Vec<Point> = points.iter().map(|p| (p.0 * k, p.1 * k)).collect();
                    if p.len() > 2 {
                        layer.shape(around(&p, 0.0), ink(color), color.1, |x, y| {
                            let (mut far, mut inside) = (f32::MAX, false);
                            for i in 0..p.len() {
                                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                                far = far.min(from_segment(x, y, a, b));
                                if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                                    inside = !inside;
                                }
                            }
                            if inside { -far } else { far }
                        });
                    }
                }
                Op::Arc { center, radius, from, to, width, color } => {
                    let (c, r, half) = ((center.0 * k, center.1 * k), radius * k, width * k / 2.0);
                    let turn = (to - from).clamp(0.0, 1.0);
                    let end = |a: f32| {
                        let (s, o) = (a * std::f32::consts::TAU).sin_cos();
                        (c.0 + r * s, c.1 - r * o)
                    };
                    let (a, b) = (end(*from), end(*from + turn));
                    if turn > 0.0 {
                        layer.shape(around(&[c], r + half), ink(color), color.1, |x, y| {
                            let (dx, dy) = (x - c.0, y - c.1);
                            let at = (dx.atan2(-dy) / std::f32::consts::TAU - from).rem_euclid(1.0);
                            // (round ends)
                            let far = if at <= turn { (dx.hypot(dy) - r).abs() } else { (x - a.0).hypot(y - a.1).min((x - b.0).hypot(y - b.1)) };
                            far - half
                        });
                    }
                }
                Op::Text { at, text, size, weight, align, wrap, color } => {
                    layer.flush(dc, x, y);
                    let font = gfx::mkfont((size * k).round() as i32, *weight, "Segoe UI");
                    let flags = align | if *wrap { DT_WORDBREAK | DT_END_ELLIPSIS } else { DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS };
                    gfx::text(dc, text, &put(at), solid(color), font, flags);
                    drop_font(dc, font);
                }
                Op::Glyph { at, glyph, size, color } => {
                    layer.flush(dc, x, y);
                    let font = gfx::mkfont((size * k).round() as i32, 400, gfx::icon_face());
                    gfx::glyph(dc, font, *glyph, &put(at), solid(color));
                    drop_font(dc, font);
                }
                Op::Picture { at, picture, cut } => {
                    layer.flush(dc, x, y);
                    picture.draw_part(dc, &put(at), ((at[2] * k / cut[2]).round() as i32, (at[3] * k / cut[3]).round() as i32), (cut[0], cut[1]));
                }
            }
        }
        if let Some(p) = self.places.iter().find(|p| p.hover && p.id == hot) {
            rect(&mut layer, &p.at, 5.0, 0.0, t.text, 0.12, k);
        }
        layer.flush(dc, x, y);
        unsafe { RestoreDC(dc, clip) };
    }
}
/// It can't be deleted while it is the one of the DC (17: Windows' own font).
fn drop_font(dc: HDC, font: HFONT) {
    unsafe {
        SelectObject(dc, GetStockObject(17));
        DeleteObject(font);
    }
}
fn pixels(r: &Area, k: f32) -> RECT {
    let n = |v: f32| (v * k).round() as i32;
    gfx::rc(n(r[0]), n(r[1]), n(r[0] + r[2]), n(r[1] + r[3]))
}
/// Filled, or with `line` > 0 its outline, inside of it.
fn rect(layer: &mut Layer, at: &Area, radius: f32, line: f32, c: COLORREF, solid: f32, k: f32) {
    let [x, y, w, h] = at.map(|v| v * k);
    let (hw, hh, line) = (w / 2.0, h / 2.0, line * k);
    let radius = (radius * k).min(hw).min(hh);
    let (cx, cy) = (x + hw, y + hh);
    layer.shape([x, y, x + w, y + h], c, solid, |px, py| {
        let (qx, qy) = ((px - cx).abs() - (hw - radius), (py - cy).abs() - (hh - radius));
        let far = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
        if line > 0.0 { far.max(-line - far) } else { far }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_shapes() {
        let j = crate::json::parse(r##"{"w": 40, "h": 40, "ops": [{"op": "rect", "x": 0, "y": 0, "w": 40, "h": 40, "radius": 20, "fill": "#FF000080"}, {"op": "none"}], "places": [{"id": "a", "x": 1, "y": 2, "w": 3, "h": 4}]}"##).unwrap();
        let c = Canvas::read(&j).unwrap();
        assert_eq!((c.ops.len(), c.size(192.0)), (1, (80, 80)));
        let mut l = Layer { w: 40, h: 40, px: vec![0; 1600], used: None };
        rect(&mut l, &[0.0, 0.0, 40.0, 40.0], 20.0, 0.0, 0xFF, 1.0, 1.0);
        assert_eq!((l.px[0], l.px[20 * 40 + 20]), (0, 0xFFFF_0000));
    }
}
