//! The picture in the window: zoom, scrolling, the checkerboard behind transparent parts, and the
//! pixels of the canvas area. Only what changed is drawn again.

use crate::doc::State;
use crate::pix::*;
use std::sync::Arc;

pub const MIN_ZOOM: f64 = 0.02;
pub const MAX_ZOOM: f64 = 32.0;

#[derive(PartialEq, Clone, Copy, Default)]
struct Key {
    zoom: f64,
    origin: (i32, i32),
    size: (i32, i32),
    back: Px,
    grid: bool,
    check: i32,
}

pub struct View {
    pub zoom: f64,
    pub scroll: (i32, i32),
    /// The canvas area in the window.
    pub area: Rect,
    /// Room around the picture.
    pub margin: i32,
    pub grid: bool,
    pub back: Px,
    /// Size of the checkerboard's squares.
    pub check: i32,
    /// The state `shown` was made from.
    from: Option<State>,
    /// The state on the screen, with everything placed.
    shown: Option<State>,
    /// Finished tiles, made when they are first seen.
    tiles: Vec<Option<Arc<Tile>>>,
    key: Key,
    px: Vec<Px>,
}

impl View {
    pub fn new() -> View {
        View { zoom: 1.0, scroll: (0, 0), area: Rect::default(), margin: 16, grid: false, back: WHITE, check: 8, from: None, shown: None, tiles: Vec::new(), key: Key::default(), px: Vec::new() }
    }

    fn scaled(&self, s: &State) -> (i32, i32) {
        ((s.w as f64 * self.zoom).round().max(1.0) as i32, (s.h as f64 * self.zoom).round().max(1.0) as i32)
    }
    /// How far it can scroll.
    pub fn max_scroll(&self, s: &State) -> (i32, i32) {
        let z = self.scaled(s);
        ((z.0 + self.margin * 2 - self.area.w).max(0), (z.1 + self.margin * 2 - self.area.h).max(0))
    }
    pub fn clamp(&mut self, s: &State) {
        let m = self.max_scroll(s);
        self.scroll = (self.scroll.0.clamp(0, m.0), self.scroll.1.clamp(0, m.1));
    }
    /// The picture's corner in the window.
    pub fn origin(&self, s: &State) -> (i32, i32) {
        let (z, m) = (self.scaled(s), self.max_scroll(s));
        let at = |area: i32, len: i32, z: i32, max: i32, scroll: i32| if max > 0 { area + self.margin - scroll } else { area + (len - z) / 2 };
        (at(self.area.x, self.area.w, z.0, m.0, self.scroll.0), at(self.area.y, self.area.h, z.1, m.1, self.scroll.1))
    }
    pub fn to_picture(&self, s: &State, x: i32, y: i32) -> (f32, f32) {
        let o = self.origin(s);
        (((x - o.0) as f64 / self.zoom) as f32, ((y - o.1) as f64 / self.zoom) as f32)
    }
    pub fn to_window(&self, s: &State, x: f64, y: f64) -> (i32, i32) {
        let o = self.origin(s);
        (o.0 + (x * self.zoom).round() as i32, o.1 + (y * self.zoom).round() as i32)
    }
    pub fn window_rect(&self, s: &State, r: Rect) -> Rect {
        let (a, b) = (self.to_window(s, r.x as f64, r.y as f64), self.to_window(s, r.right() as f64, r.bottom() as f64));
        Rect::new(a.0, a.1, b.0 - a.0, b.1 - a.1)
    }
    /// Zoom, keeping the point under (x, y) of the window where it is.
    pub fn zoom_at(&mut self, s: &State, zoom: f64, x: i32, y: i32) {
        let p = self.to_picture(s, x, y);
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let m = self.margin;
        self.scroll = ((p.0 as f64 * self.zoom) as i32 + m - (x - self.area.x), (p.1 as f64 * self.zoom) as i32 + m - (y - self.area.y));
        self.clamp(s);
    }
    pub fn fit(&mut self, s: &State) {
        let k = |a: i32, n: i32| (a - self.margin * 2).max(1) as f64 / n as f64;
        self.zoom = k(self.area.w, s.w).min(k(self.area.h, s.h)).clamp(MIN_ZOOM, 1.0);
        self.scroll = (0, 0);
    }

    /// The colour the picture shows at a point.
    pub fn color_at(&self, x: i32, y: i32) -> Px {
        let Some(s) = self.shown.as_ref().filter(|s| s.rect().contains(x, y)) else { return CLEAR };
        s.compose_tile((y / TILE * s.layers[0].px.cols + x / TILE) as usize)[(y % TILE * TILE + x % TILE) as usize]
    }

    /// The canvas area's pixels, up to date.
    pub fn pixels(&mut self, cur: &State) -> &[Px] {
        self.clamp(cur);
        let o = self.origin(cur);
        let key = Key { zoom: self.zoom, origin: (o.0 - self.area.x, o.1 - self.area.y), size: (self.area.w, self.area.h), back: self.back, grid: self.grid, check: self.check };
        let mut dirty: Vec<Rect> = Vec::new();
        let mut all = key != self.key;
        if self.from.as_ref().is_none_or(|f| !f.same(cur)) {
            let now = cur.resolved();
            match self.shown.as_ref().and_then(|s| now.changed_tiles(s)) {
                Some(list) => {
                    for i in list {
                        self.tiles[i] = None;
                        dirty.push(now.layers[0].px.tile_rect(i));
                    }
                }
                None => {
                    self.tiles = vec![None; now.layers[0].px.tiles.len()];
                    all = true;
                }
            }
            self.from = Some(cur.clone());
            self.shown = Some(now);
        }
        self.key = key;
        let (w, h) = (self.area.w.max(0), self.area.h.max(0));
        if all {
            self.px.resize(w as usize * h as usize, CLEAR);
            self.render(Rect::new(0, 0, w, h));
        } else {
            // neighbours in one go: the area around all of them
            let mut sum = Rect::default();
            let pad = if self.zoom < 1.0 { 1 } else { 0 };
            for r in dirty {
                let a = self.window_rect(cur, r);
                let a = Rect::new(a.x - self.area.x - pad, a.y - self.area.y - pad, a.w + pad * 2, a.h + pad * 2).and(&Rect::new(0, 0, w, h));
                sum = sum.or(&a);
            }
            self.render(sum);
        }
        &self.px
    }

    /// Draw a part of the canvas area.
    fn render(&mut self, r: Rect) {
        let Some(s) = &self.shown else { return };
        if r.empty() {
            return;
        }
        let (zoom, k) = (self.zoom, self.key);
        let cols = s.layers[0].px.cols;
        // tiles that can be seen
        let inv = |v: i32, o: i32, max: i32| (((v - o) as f64 / zoom).floor() as i32).clamp(0, max - 1);
        let (x0, x1) = (inv(r.x, k.origin.0, s.w) / TILE, inv(r.right(), k.origin.0, s.w) / TILE);
        let (y0, y1) = (inv(r.y, k.origin.1, s.h) / TILE, inv(r.bottom(), k.origin.1, s.h) / TILE);
        let want: Vec<usize> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (y * cols + x) as usize)).filter(|&i| self.tiles[i].is_none()).collect();
        for (i, t) in want.iter().zip(parallel(want.len(), |j| s.compose_tile(want[j]))) {
            self.tiles[*i] = Some(t);
        }
        let tiles = &self.tiles;
        let get = |x: i32, y: i32| tiles[(y / TILE * cols + x / TILE) as usize].as_ref().map_or(CLEAR, |t| t[(y % TILE * TILE + x % TILE) as usize]);
        // samples per pixel when the picture is shown smaller
        let n = if zoom < 1.0 { (1.0 / zoom).ceil().min(5.0) as i32 } else { 1 };
        let at = |v: i32, o: i32, sub: i32, len: i32| {
            let p = ((v - o) as f64 + (sub as f64 + 0.5) / n as f64) / zoom;
            if p >= 0.0 && p < len as f64 { p as i32 } else { -1 }
        };
        let xs: Vec<i32> = (r.x..r.right()).flat_map(|x| (0..n).map(move |i| at(x, k.origin.0, i, s.w))).collect();
        let grid = k.grid && zoom >= 4.0;
        let light: [Px; 2] = [[255; 4], [208, 208, 208, 255]];
        let rows = parallel(r.h as usize, |j| {
            let y = r.y + j as i32;
            let ys: Vec<i32> = (0..n).map(|i| at(y, k.origin.1, i, s.h)).collect();
            let mut line = Vec::with_capacity(r.w as usize);
            for i in 0..r.w {
                let x = r.x + i;
                let xs = &xs[(i * n) as usize..((i + 1) * n) as usize];
                if (xs[0] < 0 && xs[n as usize - 1] < 0) || (ys[0] < 0 && ys[n as usize - 1] < 0) {
                    line.push(k.back);
                    continue;
                }
                let p = if n == 1 {
                    get(xs[0], ys[0])
                } else {
                    let (mut acc, mut c) = ([0f32; 4], 0f32);
                    for &y in ys.iter().filter(|y| **y >= 0) {
                        for &x in xs.iter().filter(|x| **x >= 0) {
                            add(&mut acc, get(x, y), 1.0);
                            c += 1.0;
                        }
                    }
                    done(acc.map(|v| v / c.max(1.0)))
                };
                let mut p = if p[3] == 255 { p } else { over(light[(((x - k.origin.0) / k.check + (y - k.origin.1) / k.check) & 1) as usize], p, 255) };
                if grid && (at(x - 1, k.origin.0, 0, s.w) != xs[0] || at(y - 1, k.origin.1, 0, s.h) != ys[0]) {
                    p = over(p, [128, 128, 128, 255], 110);
                }
                line.push(p);
            }
            line
        });
        for (j, line) in rows.into_iter().enumerate() {
            let o = (r.y as usize + j) * self.area.w as usize + r.x as usize;
            self.px[o..o + line.len()].copy_from_slice(&line);
        }
    }
}

// ---- marks over the picture ----------------------------------------------------------------------

/// The canvas area's pixels, to draw selections and handles on.
pub struct Canvas<'a> {
    pub px: &'a mut [Px],
    pub area: Rect,
}

impl Canvas<'_> {
    pub fn put(&mut self, x: i32, y: i32, c: Px) {
        if self.area.contains(x, y) {
            self.px[(y - self.area.y) as usize * self.area.w as usize + (x - self.area.x) as usize] = c;
        }
    }
    fn dash(&mut self, x: i32, y: i32) {
        self.put(x, y, if ((x + y) / 4) & 1 == 0 { [0, 0, 0, 255] } else { [255; 4] });
    }
    /// A dashed frame just outside the area.
    pub fn frame(&mut self, r: Rect) {
        let a = self.area;
        let (l, t, rr, b) = (r.x - 1, r.y - 1, r.right(), r.bottom());
        for x in l.max(a.x)..=rr.min(a.right()) {
            self.dash(x, t);
            self.dash(x, b);
        }
        for y in t.max(a.y)..=b.min(a.bottom()) {
            self.dash(l, y);
            self.dash(rr, y);
        }
    }
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32)) {
        let n = (b.0 - a.0).abs().max((b.1 - a.1).abs()).clamp(1, 20_000);
        for i in 0..=n {
            self.dash(a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n);
        }
    }
    pub fn circle(&mut self, c: (i32, i32), r: f64) {
        let n = (r * 7.0) as i32;
        for i in 0..n {
            let a = i as f64 / n as f64 * std::f64::consts::TAU;
            self.dash(c.0 + (r * a.cos()).round() as i32, c.1 + (r * a.sin()).round() as i32);
        }
    }
    pub fn handle(&mut self, c: (i32, i32), half: i32) {
        for y in -half..=half {
            for x in -half..=half {
                let edge = x.abs() == half || y.abs() == half;
                self.put(c.0 + x, c.1 + y, if edge { [60, 60, 60, 255] } else { [255; 4] });
            }
        }
    }
    /// The outline of a free-form selection: `inside` answers for window points.
    pub fn outline(&mut self, r: Rect, inside: impl Fn(i32, i32) -> bool) {
        let a = Rect::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2).and(&self.area);
        for y in a.y..a.bottom() {
            let mut left = inside(a.x - 1, y);
            for x in a.x..a.right() {
                let me = inside(x, y);
                if me != left || me != inside(x, y - 1) {
                    self.dash(x, y);
                }
                left = me;
            }
        }
    }
}

/// The eight handles of an area: corners and middles of the sides, clockwise from the top left.
pub fn handles(r: Rect) -> [(i32, i32); 8] {
    let (l, t, rr, b) = (r.x - 1, r.y - 1, r.right(), r.bottom());
    let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
    [(l, t), (cx, t), (rr, t), (rr, cy), (rr, b), (cx, b), (l, b), (l, cy)]
}
