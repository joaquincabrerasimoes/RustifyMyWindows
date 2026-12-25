//! Pictures in memory: 64x64 tiles shared between copies. Copying a picture copies no pixels, and a
//! change replaces only the tiles it touches. Undo keeps old copies, so it costs what changed.

use std::sync::{Arc, OnceLock};

/// Blue, green, red, alpha (not premultiplied).
pub type Px = [u8; 4];
pub const CLEAR: Px = [0; 4];
pub const WHITE: Px = [255; 4];
pub const TILE: i32 = 64;
const N: usize = (TILE * TILE) as usize;
pub type Tile = [Px; N];
pub const TILE_BYTES: usize = N * 4;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    /// From two corners, both included.
    pub fn corners(a: (i32, i32), b: (i32, i32)) -> Rect {
        Rect::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs() + 1, (a.1 - b.1).abs() + 1)
    }
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }
    pub fn empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    pub fn and(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect::new(x, y, (self.right().min(o.right()) - x).max(0), (self.bottom().min(o.bottom()) - y).max(0))
    }
    pub fn or(&self, o: &Rect) -> Rect {
        if self.empty() {
            return *o;
        }
        if o.empty() {
            return *self;
        }
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
}

/// The one fully transparent tile, shared by every empty area.
pub fn blank() -> &'static Arc<Tile> {
    static BLANK: OnceLock<Arc<Tile>> = OnceLock::new();
    BLANK.get_or_init(|| Arc::new([CLEAR; N]))
}

#[derive(Clone)]
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    /// Tiles in a row.
    pub cols: i32,
    pub tiles: Arc<Vec<Arc<Tile>>>,
}

/// Run a job for 0..n on all processors, results in order.
pub fn parallel<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(16).min(n / 8);
    if threads < 2 {
        return (0..n).map(f).collect();
    }
    let chunk = n.div_ceil(threads);
    std::thread::scope(|s| {
        let f = &f;
        let jobs: Vec<_> = (0..threads).map(|t| s.spawn(move || (t * chunk..((t + 1) * chunk).min(n)).map(f).collect::<Vec<T>>())).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    })
}

/// Share the blank tile, and one tile of a single colour, instead of storing copies.
fn pack(t: Box<Tile>) -> Arc<Tile> {
    if t.iter().all(|p| p[3] == 0) && t.iter().all(|p| *p == CLEAR) {
        blank().clone()
    } else {
        Arc::from(t)
    }
}

impl Bitmap {
    pub fn new(w: i32, h: i32, color: Px) -> Bitmap {
        let (w, h) = (w.max(1), h.max(1));
        let (cols, rows) = ((w + TILE - 1) / TILE, (h + TILE - 1) / TILE);
        let t = if color == CLEAR { blank().clone() } else { Arc::new([color; N]) };
        Bitmap { w, h, cols, tiles: Arc::new(vec![t; cols as usize * rows as usize]) }
    }

    /// A picture computed pixel by pixel.
    pub fn build(w: i32, h: i32, f: impl Fn(i32, i32) -> Px + Sync) -> Bitmap {
        let mut b = Bitmap::new(w, h, CLEAR);
        let (cols, bw, bh) = (b.cols, b.w, b.h);
        b.tiles = Arc::new(parallel(b.tiles.len(), |i| {
            let (tx, ty) = (i as i32 % cols * TILE, i as i32 / cols * TILE);
            let mut t = Box::new([CLEAR; N]);
            for y in 0..TILE.min(bh - ty) {
                for x in 0..TILE.min(bw - tx) {
                    t[(y * TILE + x) as usize] = f(tx + x, ty + y);
                }
            }
            pack(t)
        }));
        b
    }

    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }
    pub fn get(&self, x: i32, y: i32) -> Px {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return CLEAR;
        }
        self.tiles[(y / TILE * self.cols + x / TILE) as usize][(y % TILE * TILE + x % TILE) as usize]
    }
    pub fn tile_rect(&self, i: usize) -> Rect {
        Rect::new(i as i32 % self.cols * TILE, i as i32 / self.cols * TILE, TILE, TILE).and(&self.rect())
    }

    /// Change the pixels of an area. A tile that comes out the same stays shared.
    pub fn edit(&mut self, r: Rect, mut f: impl FnMut(i32, i32, Px) -> Px) {
        let r = r.and(&self.rect());
        if r.empty() {
            return;
        }
        let mut tiles: Option<Vec<Arc<Tile>>> = None;
        for ty in r.y / TILE..=(r.bottom() - 1) / TILE {
            for tx in r.x / TILE..=(r.right() - 1) / TILE {
                let i = (ty * self.cols + tx) as usize;
                let a = r.and(&Rect::new(tx * TILE, ty * TILE, TILE, TILE));
                let old = &self.tiles[i];
                let mut t: Option<Box<Tile>> = None;
                for y in a.y..a.bottom() {
                    for x in a.x..a.right() {
                        let j = ((y - ty * TILE) * TILE + x - tx * TILE) as usize;
                        let p = old[j];
                        let q = f(x, y, p);
                        if q != p {
                            t.get_or_insert_with(|| Box::new(**old))[j] = q;
                        }
                    }
                }
                if let Some(t) = t {
                    tiles.get_or_insert_with(|| self.tiles.to_vec())[i] = pack(t);
                }
            }
        }
        if let Some(t) = tiles {
            self.tiles = Arc::new(t);
        }
    }

    /// Copy a row of pixels into `out`, starting at x = 0.
    pub fn row(&self, y: i32, out: &mut [Px]) {
        for (k, part) in out.chunks_mut(TILE as usize).enumerate() {
            let t = &self.tiles[(y / TILE * self.cols) as usize + k];
            let o = (y % TILE * TILE) as usize;
            part.copy_from_slice(&t[o..o + part.len()]);
        }
    }

    pub fn is_opaque(&self) -> bool {
        parallel(self.tiles.len(), |i| {
            let r = self.tile_rect(i);
            (0..r.h).all(|y| self.tiles[i][(y * TILE) as usize..(y * TILE + r.w) as usize].iter().all(|p| p[3] == 255))
        })
        .into_iter()
        .all(|x| x)
    }

    /// The area that isn't fully transparent.
    pub fn content(&self) -> Rect {
        let mut all = Rect::default();
        for i in 0..self.tiles.len() {
            if Arc::ptr_eq(&self.tiles[i], blank()) {
                continue;
            }
            let r = self.tile_rect(i);
            // whole tiles inside what is already known add nothing
            if all.and(&r) == r {
                continue;
            }
            for y in 0..r.h {
                for x in 0..r.w {
                    if self.tiles[i][(y * TILE + x) as usize][3] != 0 {
                        all = all.or(&Rect::new(r.x + x, r.y + y, 1, 1));
                    }
                }
            }
        }
        all
    }

    pub fn same(&self, o: &Bitmap) -> bool {
        self.w == o.w && self.h == o.h && (Arc::ptr_eq(&self.tiles, &o.tiles) || self.tiles.iter().zip(o.tiles.iter()).all(|(a, b)| Arc::ptr_eq(a, b)))
    }

    /// Bytes held by this picture and not by `next`.
    pub fn cost(&self, next: Option<&Bitmap>) -> usize {
        match next {
            Some(n) if Arc::ptr_eq(&n.tiles, &self.tiles) => 0,
            Some(n) if n.w == self.w && n.h == self.h => {
                let own = self.tiles.iter().zip(n.tiles.iter()).filter(|(a, b)| !Arc::ptr_eq(a, b) && !Arc::ptr_eq(a, blank())).count();
                own * TILE_BYTES + self.tiles.len() * 8
            }
            _ => self.tiles.iter().filter(|a| !Arc::ptr_eq(a, blank())).count() * TILE_BYTES + self.tiles.len() * 8,
        }
    }
}

// ---- scaling -----------------------------------------------------------------------------------

/// Weights of the source pixels for each destination pixel, one per axis.
pub struct Scaler {
    x: Vec<(i32, Vec<f32>)>,
    y: Vec<(i32, Vec<f32>)>,
}

fn weights(from: i32, to: i32, smooth: bool) -> Vec<(i32, Vec<f32>)> {
    let scale = from as f32 / to as f32;
    let support = scale.max(1.0);
    (0..to)
        .map(|d| {
            let c = (d as f64 + 0.5) * from as f64 / to as f64;
            if !smooth || from == to {
                return ((c as i32).min(from - 1), vec![1.0]);
            }
            let a = ((c - support as f64).floor() as i32).max(0);
            let b = ((c + support as f64).ceil() as i32).min(from);
            let mut w: Vec<f32> = (a..b).map(|s| (1.0 - ((s as f64 + 0.5 - c).abs() as f32 / support)).max(0.0)).collect();
            let sum: f32 = w.iter().sum();
            w.iter_mut().for_each(|v| *v /= sum);
            (a, w)
        })
        .collect()
}

impl Scaler {
    pub fn new(from: (i32, i32), to: (i32, i32), smooth: bool) -> Scaler {
        Scaler { x: weights(from.0, to.0, smooth), y: weights(from.1, to.1, smooth) }
    }
    pub fn at(&self, x: i32, y: i32, get: impl Fn(i32, i32) -> Px) -> Px {
        let ((x0, wx), (y0, wy)) = (&self.x[x as usize], &self.y[y as usize]);
        if wx.len() == 1 && wy.len() == 1 {
            return get(*x0, *y0);
        }
        let mut acc = [0f32; 4];
        for (j, b) in wy.iter().enumerate() {
            for (i, a) in wx.iter().enumerate() {
                let p = get(x0 + i as i32, y0 + j as i32);
                add(&mut acc, p, a * b);
            }
        }
        done(acc)
    }
}

/// Add a pixel to a premultiplied sum, and turn the sum (weights of 1 in total) into a pixel.
pub fn add(acc: &mut [f32; 4], p: Px, w: f32) {
    let a = p[3] as f32 * w;
    for c in 0..3 {
        acc[c] += p[c] as f32 * a;
    }
    acc[3] += a;
}
pub fn done(acc: [f32; 4]) -> Px {
    if acc[3] < 0.5 {
        return CLEAR;
    }
    let c = |i: usize| (acc[i] / acc[3] + 0.5) as u8;
    [c(0), c(1), c(2), (acc[3] + 0.5) as u8]
}

// ---- blending ----------------------------------------------------------------------------------

/// The blend modes of OpenRaster, under its names.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Hue,
    Saturation,
    Color,
    Luminosity,
    Plus,
    DstIn,
    DstOut,
    SrcAtop,
    DstAtop,
}

pub const BLENDS: &[(Blend, &str, &str)] = &[
    (Blend::Normal, "Normal", "svg:src-over"),
    (Blend::Multiply, "Multiply", "svg:multiply"),
    (Blend::Screen, "Screen", "svg:screen"),
    (Blend::Overlay, "Overlay", "svg:overlay"),
    (Blend::Darken, "Darken", "svg:darken"),
    (Blend::Lighten, "Lighten", "svg:lighten"),
    (Blend::ColorDodge, "Colour dodge", "svg:color-dodge"),
    (Blend::ColorBurn, "Colour burn", "svg:color-burn"),
    (Blend::HardLight, "Hard light", "svg:hard-light"),
    (Blend::SoftLight, "Soft light", "svg:soft-light"),
    (Blend::Difference, "Difference", "svg:difference"),
    (Blend::Hue, "Hue", "svg:hue"),
    (Blend::Saturation, "Saturation", "svg:saturation"),
    (Blend::Color, "Colour", "svg:color"),
    (Blend::Luminosity, "Luminosity", "svg:luminosity"),
    (Blend::Plus, "Add", "svg:plus"),
    (Blend::DstIn, "Keep inside", "svg:dst-in"),
    (Blend::DstOut, "Cut out", "svg:dst-out"),
    (Blend::SrcAtop, "Only over the picture", "svg:src-atop"),
    (Blend::DstAtop, "Only under the picture", "svg:dst-atop"),
];

impl Blend {
    pub fn info(self) -> &'static (Blend, &'static str, &'static str) {
        BLENDS.iter().find(|b| b.0 == self).unwrap_or(&BLENDS[0])
    }
    pub fn from_svg(s: &str) -> Option<Blend> {
        BLENDS.iter().find(|b| b.2 == s).map(|b| b.0)
    }
    /// Does a fully transparent source change what is under it?
    pub fn clears(self) -> bool {
        matches!(self, Blend::DstIn | Blend::DstAtop)
    }
}

fn lum(c: [f32; 3]) -> f32 {
    0.11 * c[0] + 0.59 * c[1] + 0.3 * c[2]
}
fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    let c = c.map(|v| v + d);
    let (l, n, x) = (lum(c), c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    c.map(|v| {
        if n < 0.0 {
            l + (v - l) * l / (l - n)
        } else if x > 1.0 {
            l + (v - l) * (1.0 - l) / (x - l)
        } else {
            v
        }
    })
}
fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let (n, d) = (c[0].min(c[1]).min(c[2]), sat(c));
    c.map(|v| if d > 0.0 { (v - n) * s / d } else { 0.0 })
}

/// B(backdrop, source) of W3C Compositing and Blending Level 1.
fn mix(mode: Blend, b: [f32; 3], s: [f32; 3]) -> [f32; 3] {
    let hard = |b: f32, s: f32| if s <= 0.5 { b * 2.0 * s } else { b + (2.0 * s - 1.0) - b * (2.0 * s - 1.0) };
    let each = |f: &dyn Fn(f32, f32) -> f32| [f(b[0], s[0]), f(b[1], s[1]), f(b[2], s[2])];
    match mode {
        Blend::Multiply => each(&|b, s| b * s),
        Blend::Screen => each(&|b, s| b + s - b * s),
        Blend::Overlay => each(&|b, s| hard(s, b)),
        Blend::Darken => each(&f32::min),
        Blend::Lighten => each(&f32::max),
        Blend::ColorDodge => each(&|b, s| if b <= 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) }),
        Blend::ColorBurn => each(&|b, s| if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) }),
        Blend::HardLight => each(&hard),
        Blend::SoftLight => each(&|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        Blend::Difference => each(&|b, s| (b - s).abs()),
        Blend::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        Blend::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        Blend::Color => set_lum(s, lum(b)),
        Blend::Luminosity => set_lum(b, lum(s)),
        _ => s,
    }
}

/// Put `s` over `b`, with `k` (0..=255) as extra opacity.
pub fn over(b: Px, s: Px, k: u8) -> Px {
    let a = (s[3] as u32 * k as u32 + 127) / 255;
    if a == 0 {
        return b;
    }
    if a == 255 {
        return s;
    }
    if b[3] == 255 {
        let c = |i: usize| ((s[i] as u32 * a + b[i] as u32 * (255 - a) + 127) / 255) as u8;
        return [c(0), c(1), c(2), 255];
    }
    // in 1/65025
    let ba = b[3] as u32 * (255 - a);
    let total = a * 255 + ba;
    let c = |i: usize| ((s[i] as u32 * a * 255 + b[i] as u32 * ba + total / 2) / total) as u8;
    [c(0), c(1), c(2), ((total + 127) / 255) as u8]
}

/// Combine a layer's pixel with what is under it.
pub fn blend(mode: Blend, b: Px, s: Px, k: u8) -> Px {
    if mode == Blend::Normal {
        return over(b, s, k);
    }
    let f = |p: Px| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0];
    let (cb, cs) = (f(b), f(s));
    let (ab, a) = (b[3] as f32 / 255.0, s[3] as f32 / 255.0 * k as f32 / 255.0);
    let (fa, fb) = match mode {
        Blend::Plus => (1.0, 1.0),
        Blend::DstIn => (0.0, a),
        Blend::DstOut => (0.0, 1.0 - a),
        Blend::SrcAtop => (ab, 1.0 - a),
        Blend::DstAtop => (1.0 - ab, a),
        _ => (1.0, 1.0 - a),
    };
    let m = mix(mode, cb, cs);
    let ao = (a * fa + ab * fb).min(1.0);
    if ao < 0.5 / 255.0 {
        return CLEAR;
    }
    let c = |i: usize| {
        let s = (1.0 - ab) * cs[i] + ab * m[i];
        (((a * fa * s + ab * fb * cb[i]) / ao).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    [c(0), c(1), c(2), (ao * 255.0 + 0.5) as u8]
}

// ---- coverage masks ----------------------------------------------------------------------------

/// How much of each pixel a shape covers.
pub struct Mask {
    pub r: Rect,
    pub a: Vec<u8>,
}

impl Mask {
    pub fn new(r: Rect) -> Mask {
        Mask { r, a: vec![0; r.w.max(0) as usize * r.h.max(0) as usize] }
    }
    pub fn at(&self, x: i32, y: i32) -> u8 {
        if self.r.contains(x, y) {
            self.a[((y - self.r.y) as usize) * self.r.w as usize + (x - self.r.x) as usize]
        } else {
            0
        }
    }
    pub fn put(&mut self, x: i32, y: i32, v: u8) {
        if self.r.contains(x, y) {
            let i = ((y - self.r.y) as usize) * self.r.w as usize + (x - self.r.x) as usize;
            self.a[i] = self.a[i].max(v);
        }
    }

    /// Lines with round joins through the points.
    pub fn stroke(&mut self, pts: &[(f32, f32)], width: f32, closed: bool) {
        let r = width / 2.0;
        let n = pts.len();
        for i in 0..if closed { n } else { n.saturating_sub(1).max(1) } {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            segment(self.r, a, r, b, r, |x, y, c| self.put(x, y, c));
        }
    }

    /// The inside of closed outlines (even-odd rule), smooth edges.
    pub fn fill(&mut self, polys: &[Vec<(f32, f32)>]) {
        const SUB: i32 = 8;
        let w = self.r.w.max(0) as usize;
        let mut line = vec![0f32; w + 1];
        for y in 0..self.r.h {
            line.iter_mut().for_each(|v| *v = 0.0);
            let mut any = false;
            for sub in 0..SUB {
                let sy = (self.r.y + y) as f32 + (sub as f32 + 0.5) / SUB as f32;
                let mut xs: Vec<f32> = Vec::new();
                for p in polys {
                    for i in 0..p.len() {
                        let (a, b) = (p[i], p[(i + 1) % p.len()]);
                        if (a.1 <= sy) != (b.1 <= sy) {
                            xs.push(a.0 + (sy - a.1) * (b.0 - a.0) / (b.1 - a.1) - self.r.x as f32);
                        }
                    }
                }
                xs.sort_by(f32::total_cmp);
                for s in xs.chunks_exact(2) {
                    let (l, r) = (s[0].clamp(0.0, w as f32), s[1].clamp(0.0, w as f32));
                    if r > l {
                        any = true;
                        let (i, j) = (l as usize, r as usize);
                        if i == j {
                            line[i] += r - l;
                        } else {
                            line[i] += (i + 1) as f32 - l;
                            line[i + 1..j].iter_mut().for_each(|v| *v += 1.0);
                            line[j] += r - j as f32;
                        }
                    }
                }
            }
            if any {
                for x in 0..w {
                    let v = (line[x] * 255.0 / SUB as f32 + 0.5).min(255.0) as u8;
                    let i = y as usize * w + x;
                    self.a[i] = self.a[i].max(v);
                }
            }
        }
    }
}

/// Coverage of a round-ended line from a (radius ra) to b (radius rb).
pub fn segment(clip: Rect, a: (f32, f32), ra: f32, b: (f32, f32), rb: f32, mut f: impl FnMut(i32, i32, u8)) {
    let r = ra.max(rb) + 1.0;
    let (x0, x1) = (a.0.min(b.0) - r, a.0.max(b.0) + r);
    let (y0, y1) = (a.1.min(b.1) - r, a.1.max(b.1) + r);
    let x0 = (x0.floor() as i32).max(clip.x);
    let x1 = (x1.ceil() as i32).min(clip.right());
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    for y in (y0.floor() as i32).max(clip.y)..(y1.ceil() as i32).min(clip.bottom()) {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
            let t = if len2 > 0.0 { ((px * dx + py * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let d = ((px - t * dx).powi(2) + (py - t * dy).powi(2)).sqrt();
            let rad = ra + (rb - ra) * t;
            // a line thinner than a pixel gets fainter, not narrower
            let c = if rad < 0.5 { (1.0 - d).max(0.0) * rad * 2.0 } else { rad - d + 0.5 }.clamp(0.0, 1.0);
            if c > 0.0 {
                f(x, y, (c * 255.0 + 0.5) as u8);
            }
        }
    }
}
