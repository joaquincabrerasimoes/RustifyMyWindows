//! What can be done to a picture. `bg` is the background colour, left behind on layers without
//! transparency.

use crate::doc::*;
use crate::pix::*;
use crate::shape;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Turn {
    Right,
    Left,
    Half,
    FlipH,
    FlipV,
}

pub fn turn(b: &Bitmap, t: Turn) -> Bitmap {
    let (w, h) = (b.w, b.h);
    match t {
        Turn::Right => Bitmap::build(h, w, |x, y| b.get(y, h - 1 - x)),
        Turn::Left => Bitmap::build(h, w, |x, y| b.get(w - 1 - y, x)),
        Turn::Half => Bitmap::build(w, h, |x, y| b.get(w - 1 - x, h - 1 - y)),
        Turn::FlipH => Bitmap::build(w, h, |x, y| b.get(w - 1 - x, y)),
        Turn::FlipV => Bitmap::build(w, h, |x, y| b.get(x, h - 1 - y)),
    }
}

pub fn scale(b: &Bitmap, w: i32, h: i32, smooth: bool) -> Bitmap {
    if (w, h) == (b.w, b.h) {
        return b.clone();
    }
    let sc = Scaler::new((b.w, b.h), (w, h), smooth);
    Bitmap::build(w, h, |x, y| sc.at(x, y, |x, y| b.get(x, y)))
}

/// Size of a picture after a skew by these angles (degrees).
pub fn skew_size(w: i32, h: i32, dx: f64, dy: f64) -> (f64, f64) {
    let nw = w as f64 + (h - 1) as f64 * dx.to_radians().tan().abs();
    (nw, h as f64 + (nw - 1.0) * dy.to_radians().tan().abs())
}

/// Slant by `dx` degrees sideways and then `dy` degrees up; `empty` fills the new corners.
pub fn skew(b: &Bitmap, dx: f64, dy: f64, empty: Px) -> Bitmap {
    // a row or column is moved by a part of a pixel: mix two neighbours
    let shift = |v: f64, get: &dyn Fn(i32) -> Px| {
        let i = v.floor();
        let f = (v - i) as f32;
        if f == 0.0 {
            return get(i as i32);
        }
        let mut acc = [0f32; 4];
        add(&mut acc, get(i as i32), 1.0 - f);
        add(&mut acc, get(i as i32 + 1), f);
        done(acc)
    };
    let (tx, ty) = (dx.to_radians().tan(), dy.to_radians().tan());
    let (h, get) = (b.h, |b: &Bitmap, x: i32, y: i32| if b.rect().contains(x, y) { b.get(x, y) } else { empty });
    let mut a = b.clone();
    if tx != 0.0 {
        let extra = (h - 1) as f64 * tx.abs();
        let w = b.w + extra.ceil() as i32;
        a = Bitmap::build(w, h, |x, y| {
            let off = if tx > 0.0 { (h - 1 - y) as f64 * tx } else { y as f64 * -tx };
            shift(x as f64 - off, &|x| get(b, x, y))
        });
    }
    if ty != 0.0 {
        let w = a.w;
        let extra = (w - 1) as f64 * ty.abs();
        a = Bitmap::build(w, h + extra.ceil() as i32, |x, y| {
            let off = if ty > 0.0 { (w - 1 - x) as f64 * ty } else { x as f64 * -ty };
            shift(y as f64 - off, &|y| get(&a, x, y))
        });
    }
    a
}

fn invert(b: &Bitmap) -> Bitmap {
    let mut b = b.clone();
    let r = b.rect();
    b.edit(r, |_, _, p| if p[3] == 0 { p } else { [255 - p[0], 255 - p[1], 255 - p[2], p[3]] });
    b
}

/// The picture on a canvas of another size; `at` is where its corner goes.
fn canvas(b: &Bitmap, w: i32, h: i32, at: (i32, i32), empty: Px) -> Bitmap {
    let r = Rect::new(at.0, at.1, b.w, b.h);
    Bitmap::build(w, h, |x, y| if r.contains(x, y) { b.get(x - at.0, y - at.1) } else { empty })
}

/// How far apart two pixels are, 0..=255.
fn distance(a: Px, b: Px) -> u8 {
    if a[3] == 0 && b[3] == 0 {
        return 0;
    }
    (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)
}

impl State {
    fn empty_px(l: &Layer, bg: Px) -> Px {
        if l.opaque {
            [bg[0], bg[1], bg[2], 255]
        } else {
            CLEAR
        }
    }
    pub fn floating(&self) -> bool {
        self.sel.as_ref().is_some_and(|s| s.float.is_some())
    }
    pub fn next_id(&self) -> u64 {
        self.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1
    }

    // ---- selection ----

    pub fn deselect(&mut self) {
        self.place();
        self.sel = None;
    }
    pub fn select(&mut self, r: Rect) {
        self.deselect();
        let r = r.and(&self.rect());
        self.sel = (!r.empty()).then(|| Selection::area(r));
    }
    /// Free-form: the inside of the outline.
    pub fn select_shape(&mut self, pts: &[(f32, f32)]) {
        self.deselect();
        let r = shape::bounds(pts, 1.0).and(&self.rect());
        if pts.len() < 3 || r.empty() {
            return;
        }
        let mut m = Mask::new(r);
        m.fill(&[pts.to_vec()]);
        // whole pixels, so moving the area leaves no faint edge
        m.a.iter_mut().for_each(|v| *v = if *v >= 128 { 255 } else { 0 });
        let mut tight = Rect::default();
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                if m.at(x, y) > 0 && !tight.contains(x, y) {
                    tight = tight.or(&Rect::new(x, y, 1, 1));
                }
            }
        }
        if tight.empty() {
            return;
        }
        let mut a = Vec::with_capacity((tight.w * tight.h) as usize);
        for y in tight.y..tight.bottom() {
            a.extend((tight.x..tight.right()).map(|x| m.at(x, y)));
        }
        self.sel = Some(Selection { mask: Some(Arc::new(a)), ..Selection::area(tight) });
    }

    /// The selected pixels of the active layer.
    pub fn selected(&self) -> Option<Bitmap> {
        let s = self.sel.as_ref()?;
        if let Some(f) = &s.float {
            return Some(scale(f, s.r.w, s.r.h, s.key.is_none()));
        }
        let (r, l) = (s.r, &self.layers[self.active]);
        Some(Bitmap::build(r.w, r.h, |x, y| match &s.mask {
            Some(m) if m[y as usize * r.w as usize + x as usize] == 0 => CLEAR,
            _ => l.px.get(r.x + x, r.y + y),
        }))
    }
    /// Empty the selected area, or drop the floating pixels.
    pub fn delete_selection(&mut self, bg: Px) {
        let Some(s) = self.sel.take() else { return };
        if s.float.is_some() {
            return;
        }
        let l = self.layer();
        let e = Self::empty_px(l, bg);
        let r = s.r;
        l.px.edit(r, |x, y, p| match &s.mask {
            Some(m) if m[(y - r.y) as usize * r.w as usize + (x - r.x) as usize] == 0 => p,
            _ => e,
        });
    }
    /// Take the selected pixels off the layer, so they can move. `copy` leaves them there too.
    pub fn lift(&mut self, bg: Px, key: Option<Px>, copy: bool) {
        if self.floating() {
            if copy {
                // leave a copy where they are now and go on with the same pixels
                let s = self.sel.clone();
                self.place();
                self.sel = s;
            }
            return;
        }
        let Some(px) = self.selected() else { return };
        let mut s = self.sel.clone().unwrap();
        if !copy {
            self.delete_selection(bg);
        }
        s.float = Some(px);
        s.mask = None;
        s.key = key;
        self.sel = Some(s);
    }
    pub fn paste(&mut self, px: Bitmap, x: i32, y: i32, key: Option<Px>) {
        self.deselect();
        self.sel = Some(Selection { r: Rect::new(x, y, px.w, px.h), mask: None, float: Some(px), key });
    }
    pub fn move_selection(&mut self, r: Rect) {
        if let Some(s) = &mut self.sel {
            s.r = Rect::new(r.x, r.y, r.w.max(1), r.h.max(1));
        }
    }

    // ---- the whole picture, or the selection when there is one ----

    fn transform(&mut self, bg: Px, key: Option<Px>, f: impl Fn(&Bitmap, Px) -> Bitmap) {
        if self.sel.is_some() {
            self.lift(bg, key, false);
            let px = self.selected();
            if let (Some(s), Some(px)) = (&mut self.sel, px) {
                let n = f(&px, CLEAR);
                // around the same centre
                let (x, y) = (s.r.x + (s.r.w - n.w) / 2, s.r.y + (s.r.h - n.h) / 2);
                s.r = Rect::new(x, y, n.w, n.h);
                s.float = Some(n);
            }
            return;
        }
        self.place();
        for l in &mut self.layers {
            l.px = f(&l.px, Self::empty_px(l, bg));
        }
        (self.w, self.h) = (self.layers[0].px.w, self.layers[0].px.h);
    }
    pub fn turn(&mut self, t: Turn, bg: Px, key: Option<Px>) {
        self.transform(bg, key, |b, _| turn(b, t));
        if self.sel.is_none() && matches!(t, Turn::Left | Turn::Right) {
            self.dpi = (self.dpi.1, self.dpi.0);
        }
    }
    pub fn resize(&mut self, w: i32, h: i32, smooth: bool, bg: Px, key: Option<Px>) {
        self.transform(bg, key, |b, _| scale(b, w.max(1), h.max(1), smooth));
    }
    pub fn skew(&mut self, dx: f64, dy: f64, bg: Px, key: Option<Px>) {
        self.transform(bg, key, |b, empty| skew(b, dx, dy, empty));
    }
    /// The active layer, or the selection.
    pub fn invert(&mut self, bg: Px, key: Option<Px>) {
        if self.sel.is_some() {
            return self.transform(bg, key, |b, _| invert(b));
        }
        self.place();
        let l = self.layer();
        l.px = invert(&l.px);
    }
    pub fn set_canvas(&mut self, w: i32, h: i32, at: (i32, i32), bg: Px) {
        self.deselect();
        let (w, h) = (w.max(1), h.max(1));
        if (w, h, at) == (self.w, self.h, (0, 0)) {
            return;
        }
        for l in &mut self.layers {
            l.px = canvas(&l.px, w, h, at, Self::empty_px(l, bg));
        }
        (self.w, self.h) = (w, h);
    }
    pub fn crop(&mut self, bg: Px) {
        self.place();
        let Some(r) = self.sel.take().map(|s| s.r.and(&self.rect())).filter(|r| !r.empty()) else { return };
        self.set_canvas(r.w, r.h, (-r.x, -r.y), bg);
    }

    // ---- layers ----

    pub fn activate(&mut self, i: usize) {
        if i != self.active && i < self.layers.len() {
            self.place();
            self.active = i;
        }
    }
    pub fn add_layer(&mut self) {
        self.place();
        let id = self.next_id();
        let name = (self.layers.len() + 1..).map(|n| tf!("Layer {0}", n)).find(|n| self.layers.iter().all(|l| *l.name != **n)).unwrap_or_default();
        self.active += 1;
        self.layers.insert(self.active, Layer::new(id, &name, Bitmap::new(self.w, self.h, CLEAR)));
    }
    pub fn duplicate_layer(&mut self) {
        self.place();
        let mut l = self.layers[self.active].clone();
        l.id = self.next_id();
        l.name = tf!("{0} copy", l.name).into();
        l.opaque = false;
        self.active += 1;
        self.layers.insert(self.active, l);
    }
    /// The last layer stays.
    pub fn delete_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        self.sel = None;
        self.draft = None;
        self.layers.remove(self.active);
        self.active = self.active.saturating_sub(1);
    }
    pub fn move_layer(&mut self, from: usize, to: usize) {
        if from == to || from >= self.layers.len() || to >= self.layers.len() {
            return;
        }
        self.place();
        let id = self.layers[self.active].id;
        let l = self.layers.remove(from);
        self.layers.insert(to, l);
        self.active = self.layers.iter().position(|l| l.id == id).unwrap_or(0);
    }
    /// Can the active layer be merged with the one below without a visible change going missing?
    pub fn can_merge(&self) -> bool {
        self.active > 0 && self.layers[self.active].visible && self.layers[self.active - 1].visible
    }
    pub fn merge_down(&mut self) {
        if !self.can_merge() {
            return;
        }
        self.place();
        let top = self.layers.remove(self.active);
        self.active -= 1;
        let low = self.layer();
        let (a, b, k) = (low.px.clone(), top.px, low.opacity);
        low.px = Bitmap::build(a.w, a.h, |x, y| blend(top.blend, over(CLEAR, a.get(x, y), k), b.get(x, y), top.opacity));
        low.opacity = 255;
        // still without transparency?
        low.opaque = low.opaque && k == 255 && !matches!(top.blend, Blend::DstIn | Blend::DstOut | Blend::DstAtop);
    }
    pub fn flatten(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let px = self.flat();
        self.deselect();
        let mut l = Layer::new(self.next_id(), tr!("Background"), px);
        l.opaque = self.layers[0].opaque && l.px.is_opaque();
        self.layers = vec![l];
        self.active = 0;
    }
    /// Give the active layer a solid background, or let it have transparent areas.
    pub fn set_opaque(&mut self, on: bool, bg: Px) {
        self.place();
        let l = self.layer();
        if l.opaque != on {
            l.opaque = on;
            if on {
                let r = l.px.rect();
                l.px.edit(r, |_, _, p| over([bg[0], bg[1], bg[2], 255], p, 255));
            }
        }
    }

    // ---- painting ----

    /// Pour a colour over the pixels like this one that touch it. Tolerance 0..=255.
    pub fn fill(&mut self, x: i32, y: i32, color: Px, tolerance: u8) {
        self.deselect();
        if !self.rect().contains(x, y) {
            return;
        }
        let (w, h) = (self.w, self.h);
        let px = &mut self.layer().px;
        let from = px.get(x, y);
        let src = px.clone();
        let mut seen = vec![0u64; (w as usize * h as usize).div_ceil(64)];
        let bit = |x: i32, y: i32| y as usize * w as usize + x as usize;
        let is = |seen: &[u64], x: i32, y: i32| seen[bit(x, y) / 64] >> (bit(x, y) % 64) & 1 == 1;
        let ok = |x: i32, y: i32| distance(src.get(x, y), from) <= tolerance;
        let mut area = Rect::default();
        let mut todo = vec![(x, y)];
        while let Some((x, y)) = todo.pop() {
            if is(&seen, x, y) {
                continue;
            }
            let (mut l, mut r) = (x, x);
            while l > 0 && !is(&seen, l - 1, y) && ok(l - 1, y) {
                l -= 1;
            }
            while r + 1 < w && !is(&seen, r + 1, y) && ok(r + 1, y) {
                r += 1;
            }
            for x in l..=r {
                seen[bit(x, y) / 64] |= 1 << (bit(x, y) % 64);
            }
            area = area.or(&Rect::new(l, y, r - l + 1, 1));
            for ny in [y - 1, y + 1] {
                if ny < 0 || ny >= h {
                    continue;
                }
                let mut inside = false;
                for x in l..=r {
                    let open = !is(&seen, x, ny) && ok(x, ny);
                    if open && !inside {
                        todo.push((x, ny));
                    }
                    inside = open;
                }
            }
        }
        px.edit(area, |x, y, p| if is(&seen, x, y) { over(p, color, 255) } else { p });
    }
}
