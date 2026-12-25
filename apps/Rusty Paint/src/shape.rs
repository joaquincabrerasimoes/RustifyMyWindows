//! Shapes and brush strokes.

use crate::pix::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Line,
    Arrow,
    Curve,
    Rect,
    RoundRect,
    Ellipse,
    Polygon,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style {
    pub outline: Option<Px>,
    pub fill: Option<Px>,
    pub width: f32,
}

type Pts = Vec<(f32, f32)>;

pub fn bounds(pts: &[(f32, f32)], grow: f32) -> Rect {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in pts {
        b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
    }
    if pts.is_empty() {
        return Rect::default();
    }
    let lo = |v: f32| (v - grow).floor().clamp(-1e6, 1e6) as i32;
    let hi = |v: f32| (v + grow).ceil().clamp(-1e6, 1e6) as i32;
    Rect::new(lo(b[0]), lo(b[1]), hi(b[2]) - lo(b[0]), hi(b[3]) - lo(b[1]))
}

/// The outline of a box, rounded box (radius) or ellipse.
fn outline(kind: Shape, l: f32, t: f32, r: f32, b: f32, radius: f32) -> Pts {
    let (w, h) = (r - l, b - t);
    if w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let (rx, ry) = match kind {
        Shape::Ellipse => (w / 2.0, h / 2.0),
        Shape::RoundRect => (radius.min(w / 2.0), radius.min(h / 2.0)),
        _ => (0.0, 0.0),
    };
    if rx <= 0.0 || ry <= 0.0 {
        return vec![(l, t), (r, t), (r, b), (l, b)];
    }
    let n = ((rx.max(ry)).sqrt() * 4.0).clamp(8.0, 128.0) as i32;
    let mut out = Vec::new();
    for (q, (cx, cy)) in [(r - rx, b - ry), (l + rx, b - ry), (l + rx, t + ry), (r - rx, t + ry)].into_iter().enumerate() {
        for i in 0..=n {
            let a = (q as f32 + i as f32 / n as f32) * std::f32::consts::FRAC_PI_2;
            out.push((cx + rx * a.cos(), cy + ry * a.sin()));
        }
    }
    out
}

/// The points of a curve: two ends, then the points that bend it.
fn curve(p: &[(f32, f32)]) -> Pts {
    let (a, b) = (p[0], p[1]);
    let (c, d) = match p.len() {
        2 => return vec![a, b],
        3 => (p[2], p[2]),
        _ => (p[2], p[3]),
    };
    (0..=64)
        .map(|i| {
            let t = i as f32 / 64.0;
            let u = 1.0 - t;
            let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (k0 * a.0 + k1 * c.0 + k2 * d.0 + k3 * b.0, k0 * a.1 + k1 * c.1 + k2 * d.1 + k3 * b.1)
        })
        .collect()
}

fn paint(px: &mut Bitmap, m: &Mask, c: Px) {
    px.edit(m.r, |x, y, p| over(p, c, m.at(x, y)));
}

/// Draw a shape. Boxes and ellipses take two corners in whole pixels, both included; the others take
/// points in picture coordinates.
pub fn draw(px: &mut Bitmap, kind: Shape, pts: &[(f32, f32)], s: &Style) {
    if pts.len() < 2 {
        return;
    }
    let clip = |p: &[(f32, f32)], grow: f32| bounds(p, grow).and(&px.rect());
    match kind {
        Shape::Line | Shape::Arrow | Shape::Curve => {
            let Some(c) = s.outline.or(s.fill) else { return };
            let mut line = if kind == Shape::Curve { curve(pts) } else { pts[..2].to_vec() };
            let mut head = Vec::new();
            if kind == Shape::Arrow {
                let (a, b) = (pts[0], pts[1]);
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                if len > 0.0 {
                    let (dx, dy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
                    let size = (s.width * 4.0 + 6.0).min(len);
                    let base = (b.0 - dx * size, b.1 - dy * size);
                    let half = size * 0.45;
                    head = vec![b, (base.0 - dy * half, base.1 + dx * half), (base.0 + dy * half, base.1 - dx * half)];
                    // the line ends inside the head, so the tip stays sharp
                    line = vec![a, (b.0 - dx * size * 0.9, b.1 - dy * size * 0.9)];
                }
            }
            let mut all = line.clone();
            all.extend(&head);
            let mut m = Mask::new(clip(&all, s.width + 2.0));
            m.stroke(&line, s.width, false);
            if !head.is_empty() {
                m.fill(&[head]);
            }
            paint(px, &m, c);
        }
        Shape::Polygon => {
            let r = clip(pts, s.width + 2.0);
            if let Some(c) = s.fill.filter(|_| pts.len() > 2) {
                let mut m = Mask::new(r);
                m.fill(&[pts.to_vec()]);
                paint(px, &m, c);
            }
            if let Some(c) = s.outline {
                let mut m = Mask::new(r);
                m.stroke(pts, s.width, pts.len() > 2);
                paint(px, &m, c);
            }
        }
        Shape::Rect | Shape::RoundRect | Shape::Ellipse => {
            let (a, b) = (pts[0], pts[1]);
            let (l, t, r, b) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0) + 1.0, a.1.max(b.1) + 1.0);
            let radius = ((r - l).min(b - t) * 0.2).max(s.width);
            let whole = outline(kind, l, t, r, b, radius);
            let area = clip(&whole, 1.0);
            if let Some(c) = s.fill {
                let mut m = Mask::new(area);
                // under the middle of the outline, so none of it shows outside
                let d = if s.outline.is_some() { s.width / 2.0 } else { 0.0 };
                m.fill(&[outline(kind, l + d, t + d, r - d, b - d, radius - d)]);
                paint(px, &m, c);
            }
            if let Some(c) = s.outline {
                let w = s.width;
                let mut m = Mask::new(area);
                m.fill(&[whole, outline(kind, l + w, t + w, r - w, b - w, radius - w)]);
                paint(px, &m, c);
            }
        }
    }
}

/// A second corner or end that keeps squares square and lines at steps of 45 degrees (Shift).
pub fn constrain(kind: Shape, a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    if matches!(kind, Shape::Rect | Shape::RoundRect | Shape::Ellipse) || dx.abs().min(dy.abs()) * 2.4 > dx.abs().max(dy.abs()) {
        let d = dx.abs().max(dy.abs());
        return (a.0 + d.copysign(dx), a.1 + d.copysign(dy));
    }
    if dx.abs() > dy.abs() {
        (b.0, a.1)
    } else {
        (a.0, b.1)
    }
}

// ---- strokes -----------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nib {
    /// Whole pixels.
    Pencil,
    /// Round, smooth edges.
    Brush,
    /// Square, whole pixels.
    Square,
}

/// A stroke in progress. It is one coat: crossing itself doesn't make it darker.
pub struct Stroke {
    nib: Nib,
    size: f32,
    /// None erases to transparent.
    color: Option<Px>,
    before: Bitmap,
    cover: HashMap<(i32, i32), Box<[u8; (TILE * TILE) as usize]>>,
    pts: Vec<(f32, f32, f32)>,
}

impl Stroke {
    pub fn new(nib: Nib, size: f32, color: Option<Px>, before: Bitmap) -> Stroke {
        Stroke { nib, size: size.max(1.0), color, before, cover: HashMap::new(), pts: Vec::new() }
    }

    fn stamp(&mut self, px: &mut Bitmap, m: &Mask) {
        let (cover, before, color) = (&mut self.cover, &self.before, self.color);
        px.edit(m.r, |x, y, p| {
            let v = m.at(x, y);
            if v == 0 {
                return p;
            }
            let t = cover.entry((x / TILE, y / TILE)).or_insert_with(|| Box::new([0; (TILE * TILE) as usize]));
            let c = &mut t[(y % TILE * TILE + x % TILE) as usize];
            if v <= *c {
                return p;
            }
            *c = v;
            let b = before.get(x, y);
            match color {
                Some(s) => over(b, s, v),
                None => {
                    let a = (b[3] as u32 * (255 - v as u32) + 127) / 255;
                    if a == 0 {
                        CLEAR
                    } else {
                        [b[0], b[1], b[2], a as u8]
                    }
                }
            }
        });
    }

    /// Pencil and eraser: a round or square stamp at every pixel of the way.
    fn hard(&mut self, px: &mut Bitmap, a: (f32, f32), b: (f32, f32)) {
        let n = self.size.round().max(1.0) as i32;
        let lo = |v: f32| (v - (n - 1) as f32 / 2.0).floor() as i32;
        let (mut x, mut y) = (lo(a.0), lo(a.1));
        let (x1, y1) = (lo(b.0), lo(b.1));
        let r = Rect::corners((x, y), (x1, y1));
        let mut m = Mask::new(Rect::new(r.x, r.y, r.w + n - 1, r.h + n - 1).and(&px.rect()));
        let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
        let mut e = dx + dy;
        // half-width of each row of the stamp
        let round = self.nib == Nib::Pencil && n > 2;
        let c = (n - 1) as f32 / 2.0;
        let inside = |i: i32, j: i32| !round || (i as f32 - c).powi(2) + (j as f32 - c).powi(2) <= (n as f32 / 2.0).powi(2);
        loop {
            for j in 0..n {
                for i in 0..n {
                    if inside(i, j) {
                        m.put(x + i, y + j, 255);
                    }
                }
            }
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * e;
            if e2 >= dy {
                e += dy;
                x += (x1 - x).signum();
            }
            if e2 <= dx {
                e += dx;
                y += (y1 - y).signum();
            }
        }
        self.stamp(px, &m);
    }

    fn soft(&mut self, px: &mut Bitmap, a: (f32, f32, f32), b: (f32, f32, f32)) {
        let k = self.size / 2.0;
        let r = bounds(&[(a.0, a.1), (b.0, b.1)], k + 1.0).and(&px.rect());
        let mut m = Mask::new(r);
        segment(r, (a.0, a.1), a.2 * k, (b.0, b.1), b.2 * k, |x, y, c| m.put(x, y, c));
        self.stamp(px, &m);
    }

    /// Go on to a point (picture coordinates; pressure 0..=1).
    pub fn to(&mut self, px: &mut Bitmap, x: f32, y: f32, pressure: f32) {
        let p = (x, y, pressure.clamp(0.05, 1.0));
        let last = self.pts.last().copied();
        if last.is_some_and(|l| (l.0, l.1) == (x, y)) {
            return;
        }
        self.pts.push(p);
        if self.nib != Nib::Brush {
            let l = last.unwrap_or(p);
            return self.hard(px, (l.0, l.1), (x, y));
        }
        let mid = |a: (f32, f32, f32), b: (f32, f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0);
        let n = self.pts.len();
        match n {
            1 => self.soft(px, p, p),
            2 => self.soft(px, self.pts[0], mid(self.pts[0], p)),
            // a curve between the middles of the last two pieces
            _ => {
                let (a, c) = (self.pts[n - 3], self.pts[n - 2]);
                let (from, to) = (mid(a, c), mid(c, p));
                let steps = (((to.0 - from.0).abs() + (to.1 - from.1).abs()) / 4.0).clamp(1.0, 24.0) as i32;
                let mut prev = from;
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let q = |a: f32, c: f32, b: f32| (1.0 - t) * (1.0 - t) * a + 2.0 * t * (1.0 - t) * c + t * t * b;
                    let next = (q(from.0, c.0, to.0), q(from.1, c.1, to.1), q(from.2, c.2, to.2));
                    self.soft(px, prev, next);
                    prev = next;
                }
            }
        }
    }

    /// The last half piece of a smooth stroke.
    pub fn finish(&mut self, px: &mut Bitmap) {
        let n = self.pts.len();
        if self.nib == Nib::Brush && n > 1 {
            let (a, b) = (self.pts[n - 2], self.pts[n - 1]);
            self.soft(px, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0), b);
        }
    }
}
