//! An edit: what was changed, as numbers. The picture itself is never touched; the preview and the
//! saved file are both drawn from it by `Painter`.
//!
//! Three sets of coordinates: the full size picture; the canvas, which is the picture flipped,
//! turned by quarters and straightened around its middle; and the output, a view of the canvas.

use crate::pic::{rows, Matrix, Mips, Pic};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub l: f64,
    pub t: f64,
    pub r: f64,
    pub b: f64,
}

impl Rect {
    pub fn new(l: f64, t: f64, r: f64, b: f64) -> Rect {
        Rect { l, t, r, b }
    }
    pub fn w(&self) -> f64 {
        self.r - self.l
    }
    pub fn h(&self) -> f64 {
        self.b - self.t
    }
    fn center(&self) -> (f64, f64) {
        ((self.l + self.r) / 2.0, (self.t + self.b) / 2.0)
    }
    fn around(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0)
    }
}

/// The adjustments, each from -100 to 100, in the order they are shown.
pub const ADJUSTMENTS: [&str; 8] = ["Brightness", "Exposure", "Contrast", "Highlights", "Shadows", "Saturation", "Warmth", "Vignette"];

pub const FILTERS: [&str; 8] = ["Original", "Vivid", "Warm", "Cool", "Mono", "Noir", "Sepia", "Faded"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Pen,
    Highlighter,
}

/// A line drawn on the picture; points and width are in full size pixels.
#[derive(Clone, PartialEq, Debug)]
pub struct Stroke {
    pub tool: Tool,
    /// 0xRRGGBB
    pub color: u32,
    pub width: f64,
    pub points: Vec<(f64, f64)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Edit {
    /// The size of the picture.
    pub size: (u32, u32),
    /// Mirrored first, then turned by quarters clockwise.
    pub flip: bool,
    pub turn: u8,
    /// Straightening, in degrees.
    pub angle: f64,
    /// On the canvas, as the user drew it. `crop()` is what is kept.
    pub frame: Rect,
    pub adjust: [i32; 8],
    pub filter: usize,
    /// 0 to 100
    pub strength: i32,
    pub strokes: Vec<Arc<Stroke>>,
}

impl Edit {
    pub fn new(size: (u32, u32)) -> Edit {
        Edit { size, flip: false, turn: 0, angle: 0.0, frame: Rect::new(0.0, 0.0, size.0 as f64, size.1 as f64), adjust: [0; 8], filter: 0, strength: 100, strokes: vec![] }
    }

    pub fn canvas(&self) -> (f64, f64) {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        if self.turn % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// From the full size picture to the canvas.
    pub fn to_canvas(&self) -> Matrix {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        let flip = if self.flip { Matrix([-1.0, 0.0, 0.0, 1.0, w, 0.0]) } else { Matrix::ONE };
        let turned = flip.then(&Matrix::quarters(self.turn, w, h));
        if self.angle == 0.0 {
            return turned;
        }
        let (cw, ch) = self.canvas();
        turned.then(&Matrix::shift(-cw / 2.0, -ch / 2.0)).then(&Matrix::turn(self.angle)).then(&Matrix::shift(cw / 2.0, ch / 2.0))
    }

    fn inside(&self, back: &Matrix, r: &Rect) -> bool {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        [(r.l, r.t), (r.r, r.t), (r.l, r.b), (r.r, r.b)].iter().all(|&(x, y)| {
            let (x, y) = back.apply(x, y);
            x >= -1e-6 && y >= -1e-6 && x <= w + 1e-6 && y <= h + 1e-6
        })
    }

    /// The part of the canvas that is kept: the user's frame, made smaller around its middle
    /// until it has no empty corners.
    pub fn crop(&self) -> Rect {
        let back = self.to_canvas().inverse();
        if self.inside(&back, &self.frame) {
            return self.frame;
        }
        let (cw, ch) = self.canvas();
        let (mut x, mut y) = self.frame.center();
        let (w, h) = (self.frame.w(), self.frame.h());
        // a middle outside the picture moves towards the picture's
        let mut n = 0;
        while !self.inside(&back, &Rect::around(x, y, 2.0f64.min(w), 2.0f64.min(h))) && n < 50 {
            x += (cw / 2.0 - x) * 0.1;
            y += (ch / 2.0 - y) * 0.1;
            n += 1;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..40 {
            let k = (lo + hi) / 2.0;
            if self.inside(&back, &Rect::around(x, y, w * k, h * k)) {
                lo = k;
            } else {
                hi = k;
            }
        }
        Rect::around(x, y, w * lo, h * lo)
    }

    /// The size of the saved picture.
    pub fn output(&self) -> (u32, u32) {
        let c = self.crop();
        ((c.w().round() as u32).max(1), (c.h().round() as u32).max(1))
    }

    pub fn rotate(&mut self, clockwise: bool) {
        let (cw, ch) = self.canvas();
        let f = self.frame;
        self.frame = if clockwise { Rect::new(ch - f.b, f.l, ch - f.t, f.r) } else { Rect::new(f.t, cw - f.r, f.b, cw - f.l) };
        self.turn = (self.turn + if clockwise { 1 } else { 3 }) % 4;
    }

    pub fn flip(&mut self, horizontal: bool) {
        let (cw, ch) = self.canvas();
        let f = &mut self.frame;
        if horizontal {
            (f.l, f.r) = (cw - f.r, cw - f.l);
        } else {
            (f.t, f.b) = (ch - f.b, ch - f.t);
        }
        // mirroring what is seen, after a turn, is turning the other way after mirroring
        self.flip = !self.flip;
        self.turn = (4 - self.turn) % 4;
        if !horizontal {
            self.turn = (self.turn + 2) % 4;
        }
        self.angle = -self.angle;
    }

    /// The largest frame of that shape (width / height) around the middle of the current one.
    pub fn set_ratio(&mut self, ratio: f64) {
        let (cw, ch) = self.canvas();
        let c = self.crop();
        let (x, y) = c.center();
        // about as large as before, but not out of the canvas
        let (mut w, mut h) = if c.w() / c.h() > ratio { (c.w(), c.w() / ratio) } else { (c.h() * ratio, c.h()) };
        let k = (cw / w).min(ch / h).min(1.0);
        (w, h) = (w * k, h * k);
        let (x, y) = (x.clamp(w / 2.0, cw - w / 2.0), y.clamp(h / 2.0, ch - h / 2.0));
        self.frame = Rect::around(x, y, w, h);
        self.frame = self.crop();
    }

    /// Drag an edge or corner of the frame (-1, 0 or 1 in each direction), or all of it (0, 0).
    /// `start` is the frame when the drag began, dx and dy how far the mouse went, on the canvas.
    pub fn drag_frame(&mut self, start: Rect, (hx, hy): (i32, i32), dx: f64, dy: f64, ratio: Option<f64>) {
        let (cw, ch) = self.canvas();
        let min = (cw.min(ch) * 0.02).max(8.0).min(cw.min(ch));
        let mut r = start;
        if (hx, hy) == (0, 0) {
            let (dx, dy) = (dx.clamp(-r.l, cw - r.r), dy.clamp(-r.t, ch - r.b));
            r = Rect::new(r.l + dx, r.t + dy, r.r + dx, r.b + dy);
            let back = self.to_canvas().inverse();
            if self.inside(&back, &r) {
                self.frame = r;
            }
            return;
        }
        match hx {
            -1 => r.l = (r.l + dx).clamp(0.0, (r.r - min).max(0.0)),
            1 => r.r = (r.r + dx).clamp((r.l + min).min(cw), cw),
            _ => {}
        }
        match hy {
            -1 => r.t = (r.t + dy).clamp(0.0, (r.b - min).max(0.0)),
            1 => r.b = (r.b + dy).clamp((r.t + min).min(ch), ch),
            _ => {}
        }
        if let Some(q) = ratio {
            // the side opposite the dragged one stays where it is
            let (mut w, mut h) = if hy == 0 || hx != 0 && r.w() / r.h() > q { (r.w(), r.w() / q) } else { (r.h() * q, r.h()) };
            let (cx, cy) = start.center();
            let room_w = match hx {
                -1 => start.r,
                1 => cw - start.l,
                _ => 2.0 * cx.min(cw - cx),
            };
            let room_h = match hy {
                -1 => start.b,
                1 => ch - start.t,
                _ => 2.0 * cy.min(ch - cy),
            };
            let k = (room_w / w).min(room_h / h).min(1.0);
            (w, h) = (w * k, h * k);
            (r.l, r.r) = match hx {
                -1 => (start.r - w, start.r),
                1 => (start.l, start.l + w),
                _ => (cx - w / 2.0, cx + w / 2.0),
            };
            (r.t, r.b) = match hy {
                -1 => (start.b - h, start.b),
                1 => (start.t, start.t + h),
                _ => (cy - h / 2.0, cy + h / 2.0),
            };
        }
        // on a straightened picture the corners stop at its edge
        let back = self.to_canvas().inverse();
        if self.inside(&back, &r) {
            self.frame = r;
            return;
        }
        let now = self.crop();
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let (mut lo, mut hi) = (0.0, 1.0);
        let between = |t: f64| Rect::new(mix(now.l, r.l, t), mix(now.t, r.t, t), mix(now.r, r.r, t), mix(now.b, r.b, t));
        for _ in 0..30 {
            let t = (lo + hi) / 2.0;
            if self.inside(&back, &between(t)) {
                lo = t;
            } else {
                hi = t;
            }
        }
        self.frame = between(lo);
    }

    /// The topmost line within `reach` of a point (all in full size pixels).
    pub fn stroke_at(&self, x: f64, y: f64, reach: f64) -> Option<usize> {
        self.strokes.iter().rposition(|s| {
            let r = reach + s.width / 2.0;
            s.points.windows(2).any(|p| distance(p[0], p[1], (x, y)) <= r) || s.points.len() == 1 && distance(s.points[0], s.points[0], (x, y)) <= r
        })
    }
}

/// From a point to a segment.
fn distance(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

// ---- undo ----

pub struct History {
    past: Vec<Edit>,
    pub now: Edit,
    future: Vec<Edit>,
}

impl History {
    pub fn new(e: Edit) -> History {
        History { past: vec![], now: e, future: vec![] }
    }
    /// `now` was changed; `before` is how it was.
    pub fn done(&mut self, before: Edit) {
        if before != self.now {
            self.past.push(before);
            self.future.clear();
            if self.past.len() > 200 {
                self.past.remove(0);
            }
        }
    }
    pub fn undo(&mut self) {
        if let Some(e) = self.past.pop() {
            self.future.push(std::mem::replace(&mut self.now, e));
        }
    }
    pub fn redo(&mut self) {
        if let Some(e) = self.future.pop() {
            self.past.push(std::mem::replace(&mut self.now, e));
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

// ---- colors ----

/// Rows of red, green and blue out: factors of red, green, blue, and an amount added.
type ColorMatrix = [[f32; 4]; 3];

const LUMA: [f32; 3] = [0.299, 0.587, 0.114];

fn saturate(k: f32) -> ColorMatrix {
    let mut m = [[0.0; 4]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for j in 0..3 {
            row[j] = LUMA[j] * (1.0 - k) + if i == j { k } else { 0.0 };
        }
    }
    m
}

/// First a, then b.
fn chain(a: &ColorMatrix, b: &ColorMatrix) -> ColorMatrix {
    let mut m = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..4 {
            m[i][j] = (0..3).map(|k| b[i][k] * a[k][j]).sum::<f32>() + if j == 3 { b[i][3] } else { 0.0 };
        }
    }
    m
}

/// Channel factors, contrast around the middle, and light added.
fn tint(r: f32, g: f32, b: f32, contrast: f32, add: f32) -> ColorMatrix {
    let a = 0.5 - 0.5 * contrast + add;
    [[r * contrast, 0.0, 0.0, a], [0.0, g * contrast, 0.0, a], [0.0, 0.0, b * contrast, a]]
}

fn filter(i: usize, strength: f32) -> ColorMatrix {
    let m = match i {
        1 => chain(&saturate(1.4), &tint(1.0, 1.0, 1.0, 1.12, 0.01)),
        2 => chain(&saturate(1.08), &tint(1.09, 1.01, 0.86, 1.02, 0.01)),
        3 => chain(&saturate(0.95), &tint(0.9, 1.0, 1.1, 1.03, 0.0)),
        4 => saturate(0.0),
        5 => chain(&saturate(0.0), &tint(1.0, 1.0, 1.0, 1.45, -0.05)),
        6 => [[0.393, 0.769, 0.189, 0.0], [0.349, 0.686, 0.168, 0.0], [0.272, 0.534, 0.131, 0.0]],
        7 => chain(&saturate(0.72), &tint(1.02, 1.0, 0.96, 0.8, 0.05)),
        _ => saturate(1.0),
    };
    let one = saturate(1.0);
    let mut out = m;
    for i in 0..3 {
        for j in 0..4 {
            out[i][j] = one[i][j] + (m[i][j] - one[i][j]) * strength;
        }
    }
    out
}

fn smooth(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

/// The adjustments and the filter as tables, applied to one color at a time.
struct Colors {
    /// Nothing to do, but for the vignette.
    plain: bool,
    red: [f32; 256],
    green: [f32; 256],
    blue: [f32; 256],
    /// Light added by how light the pixel is.
    light: [f32; 256],
    matrix: ColorMatrix,
    vignette: f32,
}

impl Colors {
    fn new(e: &Edit) -> Colors {
        let a = e.adjust.map(|v| v as f32 / 100.0);
        let [brightness, exposure, contrast, highlights, shadows, saturation, warmth, vignette] = a;
        let tone = |i: usize, gain: f32| {
            let mut v = i as f32 / 255.0;
            // two stops each way; the values are gamma encoded
            v *= 2f32.powf(exposure * 2.0 / 2.2) * gain;
            v = v.clamp(0.0, 1.0).powf(2f32.powf(-brightness * 0.9));
            if contrast >= 0.0 {
                v + (smooth(v) - v) * contrast * 1.3
            } else {
                v + (0.5 - v) * -contrast * 0.6
            }
        };
        let light = |i: usize| {
            let y = i as f32 / 255.0;
            let h = if highlights < 0.0 { smooth((y - 0.45) / 0.55) } else { y.powi(3) * (1.0 - y) * 9.48 };
            let s = y * (1.0 - y).powi(3) * 9.48;
            highlights * 0.25 * h + shadows * 0.25 * s
        };
        let table = |f: &dyn Fn(usize) -> f32| std::array::from_fn(f);
        let filtered = e.filter != 0 && e.strength > 0;
        let matrix = chain(&saturate(1.0 + saturation), &filter(e.filter, e.strength as f32 / 100.0));
        Colors {
            plain: !filtered && e.adjust[..7].iter().all(|&v| v == 0),
            red: table(&|i| tone(i, 1.0 + warmth * 0.16)),
            green: table(&|i| tone(i, 1.0 + warmth * 0.02)),
            blue: table(&|i| tone(i, 1.0 - warmth * 0.18)),
            light: table(&light),
            matrix,
            vignette,
        }
    }

    /// `shade`: what the vignette leaves of the light here.
    #[inline]
    fn apply(&self, p: u32, shade: f32) -> u32 {
        let a = p >> 24;
        if a == 0 || self.plain && shade == 1.0 {
            return p;
        }
        let (mut r, mut g, mut b) = ((p >> 16 & 255) as usize, (p >> 8 & 255) as usize, (p & 255) as usize);
        if a < 255 {
            let up = |v: usize| (v * 255 / a as usize).min(255);
            (r, g, b) = (up(r), up(g), up(b));
        }
        let mut c = if self.plain {
            [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
        } else {
            let (r, g, b) = (self.red[r], self.green[g], self.blue[b]);
            let y = r * LUMA[0] + g * LUMA[1] + b * LUMA[2];
            let d = self.light[(y * 255.0) as usize & 255];
            let (r, g, b) = (r + d, g + d, b + d);
            self.matrix.map(|m| m[0] * r + m[1] * g + m[2] * b + m[3])
        };
        if shade <= 1.0 {
            c = c.map(|v| v * shade);
        } else {
            c = c.map(|v| v + (1.0 - v) * (shade - 1.0));
        }
        let k = a as f32;
        let part = |v: f32| (v.clamp(0.0, 1.0) * k + 0.5) as u32;
        a << 24 | part(c[0]) << 16 | part(c[1]) << 8 | part(c[2])
    }
}

// ---- drawing ----

/// Draws an edited picture, or a part of it, at any size.
pub struct Painter<'a> {
    mips: &'a Mips,
    colors: Colors,
    crop: Rect,
    /// From the output to the canvas, and to the picture.
    canvas: Matrix,
    picture: Matrix,
    lines: Vec<Line>,
}

/// A stroke in the output's coordinates.
struct Line {
    tool: Tool,
    color: u32,
    /// Half its width.
    r: f64,
    points: Vec<(f64, f64)>,
    top: f64,
    bottom: f64,
}

impl<'a> Painter<'a> {
    /// `canvas` takes a point of the output to one of the canvas.
    pub fn new(mips: &'a Mips, e: &Edit, canvas: Matrix) -> Painter<'a> {
        let to_canvas = e.to_canvas();
        let forward = to_canvas.then(&canvas.inverse());
        let k = forward.size();
        let lines = e.strokes.iter().map(|s| {
            let points: Vec<(f64, f64)> = s.points.iter().map(|&(x, y)| forward.apply(x, y)).collect();
            let r = (s.width * k / 2.0).max(0.4);
            let ys = |f: fn(f64, f64) -> f64, z: f64| points.iter().map(|p| p.1).fold(z, f);
            Line { tool: s.tool, color: s.color, r, top: ys(f64::min, f64::MAX) - r - 1.0, bottom: ys(f64::max, f64::MIN) + r + 1.0, points }
        });
        Painter { mips, colors: Colors::new(e), crop: e.crop(), canvas, picture: canvas.then(&to_canvas.inverse()), lines: lines.collect() }
    }

    /// The whole result at the size it is saved with.
    pub fn result(mips: &'a Mips, e: &Edit) -> (Painter<'a>, u32, u32) {
        let c = e.crop();
        let (w, h) = e.output();
        let m = Matrix([c.w() / w as f64, 0.0, 0.0, c.h() / h as f64, c.l, c.t]);
        (Painter::new(mips, e, m), w, h)
    }

    /// Fill rows of the output, from row y0. Where there is no picture the result is transparent.
    pub fn draw(&self, w: usize, y0: usize, out: &mut [u32]) {
        let s = self.mips.sampler(&self.picture);
        let (cx, cy) = self.crop.center();
        let (kx, ky) = (2.0 / self.crop.w().max(1.0), 2.0 / self.crop.h().max(1.0));
        let v = self.colors.vignette;
        rows(out, w, |y, row| {
            let py = (y0 + y) as f64 + 0.5;
            for (x, d) in row.iter_mut().enumerate() {
                let px = x as f64 + 0.5;
                let (sx, sy) = self.picture.apply(px, py);
                let shade = if v == 0.0 {
                    1.0
                } else {
                    let (x, y) = self.canvas.apply(px, py);
                    let (dx, dy) = ((x - cx) * kx, (y - cy) * ky);
                    // 0 in the middle, 1 in the corners
                    let far = smooth(((dx * dx + dy * dy) as f32 / 2.0).sqrt() * 1.35 - 0.35);
                    1.0 - v * 0.85 * far
                };
                *d = self.colors.apply(s.at(sx, sy), shade);
            }
        });
        let h = out.len() / w.max(1);
        for l in &self.lines {
            l.draw(w, h, y0, out);
        }
    }
}

impl Line {
    fn draw(&self, w: usize, h: usize, y0: usize, out: &mut [u32]) {
        let (top, bottom) = (self.top.max(y0 as f64), self.bottom.min((y0 + h) as f64));
        if top >= bottom || self.points.is_empty() {
            return;
        }
        let (top, bottom) = (top as usize - y0, (bottom.ceil() as usize - y0).min(h));
        rows(&mut out[top * w..bottom * w], w, |i, row| {
            let y = (y0 + top + i) as f64 + 0.5;
            // the most any segment covers of each pixel, so that crossings aren't darker
            let mut cover: Vec<f32> = vec![];
            let mut span = (w, 0);
            for i in 0..self.points.len().max(2) - 1 {
                let (a, b) = (self.points[i], *self.points.get(i + 1).unwrap_or(&self.points[i]));
                let r = self.r + 1.0;
                if y < a.1.min(b.1) - r || y > a.1.max(b.1) + r {
                    continue;
                }
                let x0 = (a.0.min(b.0) - r).max(0.0) as usize;
                let x1 = ((a.0.max(b.0) + r).ceil().max(0.0) as usize).min(w);
                if x0 >= x1 {
                    continue;
                }
                if cover.is_empty() {
                    cover = vec![0.0; w];
                }
                span = (span.0.min(x0), span.1.max(x1));
                for (x, c) in cover[x0..x1].iter_mut().enumerate() {
                    let d = distance(a, b, ((x0 + x) as f64 + 0.5, y));
                    *c = c.max((self.r + 0.5 - d).clamp(0.0, 1.0) as f32);
                }
            }
            for x in span.0..span.1 {
                if cover[x] > 0.0 {
                    row[x] = self.blend(row[x], cover[x]);
                }
            }
        });
    }

    fn blend(&self, d: u32, c: f32) -> u32 {
        let part = |s: u32| {
            let (ink, under) = ((self.color >> s & 255) as f32, (d >> s & 255) as f32);
            let v = match self.tool {
                Tool::Pen => under + (ink - under) * c,
                // like ink on paper: light shows the color, dark stays dark
                Tool::Highlighter => under * (1.0 + (ink / 255.0 - 1.0) * c * 0.85),
            };
            (v + 0.5) as u32
        };
        let a = d >> 24;
        let a = if self.tool == Tool::Pen { a + ((255 - a) as f32 * c + 0.5) as u32 } else { a };
        a << 24 | part(16) << 16 | part(8) << 8 | part(0)
    }
}

/// The picture cut to a small square with a filter, for the list of filters.
pub fn filter_sample(square: &Pic, i: usize) -> Pic {
    let mut e = Edit::new((square.w, square.h));
    e.filter = i;
    let c = Colors::new(&e);
    Pic { w: square.w, h: square.h, px: square.px.iter().map(|&p| c.apply(p, 1.0)).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> Mips {
        let px = (0..w * h).map(|i| 0xFF00_0000 | (i % w * 255 / w) << 16 | (i / w * 255 / h) << 8 | 0x40).collect();
        Mips::new(Pic { w, h, px }, (w, h)).unwrap()
    }

    fn render(m: &Mips, e: &Edit) -> Pic {
        let (p, w, h) = Painter::result(m, e);
        let mut out = vec![0; (w * h) as usize];
        p.draw(w as usize, 0, &mut out);
        Pic { w, h, px: out }
    }

    #[test]
    fn nothing_changed_is_the_same_picture() {
        let m = gradient(60, 40);
        assert_eq!(render(&m, &Edit::new((60, 40))), **m.top());
    }

    #[test]
    fn turns_and_flips() {
        let m = gradient(60, 40);
        let src = m.top().as_ref().clone();
        let mut e = Edit::new((60, 40));
        e.rotate(true);
        assert_eq!(render(&m, &e), src.clone().oriented(6).unwrap());
        e.flip(true);
        assert_eq!(render(&m, &e), src.clone().oriented(6).unwrap().oriented(2).unwrap());
        e.flip(false);
        assert_eq!(render(&m, &e), src.clone().oriented(6).unwrap().oriented(3).unwrap());
        e.rotate(false);
        assert_eq!(render(&m, &e), src.clone().oriented(3).unwrap());
        // four turns and two flips come back to the start, also with a frame
        let mut e = Edit::new((60, 40));
        e.frame = Rect::new(5.0, 6.0, 30.0, 20.0);
        let start = e.clone();
        for _ in 0..4 {
            e.rotate(true);
        }
        e.flip(true);
        e.flip(true);
        assert_eq!(e, start);
    }

    #[test]
    fn the_frame_follows_the_picture() {
        let m = gradient(60, 40);
        let mut e = Edit::new((60, 40));
        e.frame = Rect::new(10.0, 5.0, 30.0, 20.0);
        let cut = render(&m, &e);
        assert_eq!((cut.w, cut.h), (20, 15));
        assert_eq!(cut.px[0], m.top().px[5 * 60 + 10]);
        e.rotate(true);
        assert_eq!(render(&m, &e), cut.clone().oriented(6).unwrap());
        e.flip(true);
        assert_eq!(render(&m, &e), cut.oriented(6).unwrap().oriented(2).unwrap());
    }

    #[test]
    fn straightening_leaves_no_empty_corners() {
        let m = gradient(300, 200);
        for angle in [-45.0, -12.5, -0.3, 3.0, 20.0, 45.0] {
            for frame in [Rect::new(0.0, 0.0, 300.0, 200.0), Rect::new(0.0, 0.0, 60.0, 50.0), Rect::new(250.0, 20.0, 300.0, 200.0)] {
                let mut e = Edit::new((300, 200));
                e.angle = angle;
                e.frame = frame;
                let c = e.crop();
                assert!(c.w() > 1.0 && c.h() > 1.0, "{angle} {c:?}");
                assert!((c.w() / c.h() - frame.w() / frame.h()).abs() < 1e-6);
                let p = render(&m, &e);
                assert!(p.px.iter().all(|p| p >> 24 == 255), "{angle} {frame:?}");
            }
        }
    }

    #[test]
    fn dragging_keeps_the_ratio_and_the_edges() {
        let mut e = Edit::new((300, 200));
        for handle in [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)] {
            for (dx, dy) in [(500.0, 500.0), (-500.0, -500.0), (13.0, -40.0), (0.0, 0.0)] {
                for angle in [0.0, 10.0] {
                    e.angle = angle;
                    e.frame = Rect::new(80.0, 60.0, 180.0, 160.0);
                    let start = e.frame;
                    e.drag_frame(start, handle, dx, dy, Some(1.0));
                    let c = e.crop();
                    assert!((c.w() - c.h()).abs() < 1e-3, "{handle:?} {dx} {dy} {c:?}");
                    assert!(c.w() > 3.0 && c.l > -1e-6 && c.t > -1e-6 && c.r < 300.001 && c.b < 200.001, "{handle:?} {c:?}");
                    e.frame = start;
                    e.drag_frame(start, handle, dx, dy, None);
                    let c = e.crop();
                    assert!(c.w() > 3.0 && c.h() > 3.0 && c.l > -1e-6 && c.t > -1e-6 && c.r < 300.001 && c.b < 200.001, "{handle:?} {c:?}");
                }
            }
        }
        e.angle = 0.0;
        e.set_ratio(16.0 / 9.0);
        assert!((e.crop().w() / e.crop().h() - 16.0 / 9.0).abs() < 1e-6);
    }

    #[test]
    fn adjustments_do_what_they_say() {
        let gray = |v: u32| Mips::new(Pic { w: 1, h: 1, px: vec![0xFF00_0000 | v * 0x010101] }, (1, 1)).unwrap();
        let with = |v: u32, i: usize, n: i32| {
            let mut e = Edit::new((1, 1));
            e.adjust[i] = n;
            let p = render(&gray(v), &e).px[0];
            ((p >> 16 & 255) as i32, (p >> 8 & 255) as i32, (p & 255) as i32)
        };
        for i in 0..5 {
            assert!(with(if i == 3 { 200 } else { 60 }, i, 60).0 != if i == 3 { 200 } else { 60 }, "{}", ADJUSTMENTS[i]);
        }
        assert!(with(120, 0, 50).0 > 130 && with(120, 0, -50).0 < 110);
        assert!(with(120, 1, 50).0 > 130 && with(120, 1, -50).0 < 110);
        assert!(with(200, 2, 50).0 > 200 && with(50, 2, 50).0 < 50 && with(200, 2, -50).0 < 200);
        assert!(with(240, 3, -80).0 < 225 && (with(20, 3, -80).0 - 20).abs() < 3);
        assert!(with(50, 4, 80).0 > 65 && (with(250, 4, 80).0 - 250).abs() < 3);
        let warm = with(128, 6, 80);
        assert!(warm.0 > 128 && warm.2 < 128);
        // no light is lost or added at the ends
        assert_eq!(with(0, 2, 100).0, 0);
        assert_eq!(with(255, 2, 100).0, 255);
        // saturation: gray stays gray, color goes to gray
        assert_eq!(with(128, 5, -100), (128, 128, 128));
        let red = Mips::new(Pic { w: 1, h: 1, px: vec![0xFFC0_4040] }, (1, 1)).unwrap();
        let mut e = Edit::new((1, 1));
        e.adjust[5] = -100;
        let p = render(&red, &e).px[0];
        assert_eq!(p >> 16 & 255, p & 255);
    }

    #[test]
    fn vignette_darkens_corners_only() {
        let m = Mips::new(Pic { w: 101, h: 101, px: vec![0xFFFF_FFFF; 101 * 101] }, (101, 101)).unwrap();
        let mut e = Edit::new((101, 101));
        e.adjust[7] = 100;
        let p = render(&m, &e);
        assert_eq!(p.px[50 * 101 + 50], 0xFFFF_FFFF);
        assert!(p.px[0] & 255 < 80);
    }

    #[test]
    fn filters() {
        let m = gradient(20, 20);
        for i in 0..FILTERS.len() {
            let mut e = Edit::new((20, 20));
            e.filter = i;
            assert_eq!(render(&m, &e) == **m.top(), i == 0, "{}", FILTERS[i]);
            e.strength = 0;
            assert!(render(&m, &e) == **m.top());
        }
        let mut e = Edit::new((20, 20));
        e.filter = 4;
        assert!(render(&m, &e).px.iter().all(|p| p >> 16 & 255 == p & 255));
    }

    #[test]
    fn transparency_is_kept() {
        let m = Mips::new(Pic { w: 2, h: 1, px: vec![0, 0x8040_4040] }, (2, 1)).unwrap();
        let mut e = Edit::new((2, 1));
        e.adjust[0] = 40;
        let p = render(&m, &e).px;
        assert_eq!((p[0], p[1] >> 24), (0, 0x80));
        assert!(p[1] & 255 <= 0x80);
    }

    #[test]
    fn lines_stay_on_the_picture() {
        let m = Mips::new(Pic { w: 100, h: 50, px: vec![0xFFFF_FFFF; 5000] }, (100, 50)).unwrap();
        let mut e = Edit::new((100, 50));
        e.strokes.push(Arc::new(Stroke { tool: Tool::Pen, color: 0xFF0000, width: 6.0, points: vec![(10.0, 10.0), (30.0, 10.0)] }));
        e.strokes.push(Arc::new(Stroke { tool: Tool::Highlighter, color: 0xFFFF00, width: 4.0, points: vec![(80.0, 40.0)] }));
        let p = render(&m, &e);
        assert_eq!(p.px[10 * 100 + 20], 0xFFFF_0000);
        assert_eq!(p.px[30 * 100 + 20], 0xFFFF_FFFF);
        let y = p.px[40 * 100 + 80];
        assert!(y >> 16 & 255 == 255 && y & 255 < 60, "{y:08X}");
        assert_eq!(e.stroke_at(20.0, 12.0, 1.0), Some(0));
        assert_eq!(e.stroke_at(80.0, 41.0, 1.0), Some(1));
        assert_eq!(e.stroke_at(50.0, 30.0, 1.0), None);
        e.rotate(true);
        assert_eq!(render(&m, &e), p.oriented(6).unwrap());
    }

    #[test]
    fn bands_join_up() {
        let m = gradient(80, 200);
        let mut e = Edit::new((80, 200));
        e.angle = 7.0;
        e.adjust = [10, 5, 20, -30, 40, 20, 10, 50];
        e.strokes.push(Arc::new(Stroke { tool: Tool::Pen, color: 0x00FF00, width: 9.0, points: vec![(10.0, 10.0), (70.0, 190.0)] }));
        let whole = render(&m, &e);
        let (p, w, h) = Painter::result(&m, &e);
        let mut out = vec![0; (w * h) as usize];
        for (i, band) in out.chunks_mut(w as usize * 64).enumerate() {
            p.draw(w as usize, i * 64, band);
        }
        assert_eq!(out, whole.px);
    }

    #[test]
    fn undo_and_redo() {
        let mut h = History::new(Edit::new((10, 10)));
        for i in 1..=3 {
            let before = h.now.clone();
            h.now.adjust[0] = i;
            h.done(before);
        }
        h.undo();
        h.undo();
        assert_eq!(h.now.adjust[0], 1);
        h.redo();
        assert_eq!(h.now.adjust[0], 2);
        let before = h.now.clone();
        h.done(before);
        assert!(h.can_redo(), "nothing changed: nothing forgotten");
        let before = h.now.clone();
        h.now.filter = 2;
        h.done(before);
        assert!(!h.can_redo());
    }
}
