//! The picture of the snipping editor: what is drawn on it (pen, highlighter, shapes), cropping,
//! undo and redo. No windows and no Windows API in here: strokes are drawn by measuring each
//! pixel's distance to the line, so they are smooth, and a pixel is covered once per stroke, so
//! a highlighter doesn't get darker where it crosses itself.
use crate::sys::RECT;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}
pub fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}
fn mid(a: Pt, b: Pt) -> Pt {
    pt((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Pen,
    Highlighter,
    Rect,
    Ellipse,
    Line,
    Arrow,
}

/// One thing drawn on the picture. Colours are 0xRRGGBB.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub kind: Kind,
    /// Every point of a stroke; the two corners or ends of a shape.
    pub pts: Vec<Pt>,
    pub size: f32,
    pub line: Option<u32>,
    pub fill: Option<u32>,
}

/// How much of the picture a highlighter hides, of 255.
const HIGHLIGHT: u32 = 110;

fn r4(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT { left: l, top: t, right: r, bottom: b }
}
pub fn is_empty(r: &RECT) -> bool {
    r.right <= r.left || r.bottom <= r.top
}
pub fn both(a: &RECT, b: &RECT) -> RECT {
    r4(a.left.max(b.left), a.top.max(b.top), a.right.min(b.right), a.bottom.min(b.bottom))
}
/// The smallest rectangle around both; an empty one doesn't count.
pub fn around(a: &RECT, b: &RECT) -> RECT {
    if is_empty(a) {
        *b
    } else if is_empty(b) {
        *a
    } else {
        r4(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom))
    }
}

fn dist(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 { (((p.x - a.x) * dx + (p.y - a.y) * dy) / len).clamp(0.0, 1.0) } else { 0.0 };
    ((p.x - a.x - t * dx).powi(2) + (p.y - a.y - t * dy).powi(2)).sqrt()
}

/// A stroke as the short straight lines it is drawn with: through the middle of every two
/// points of the mouse, bent by the point between them.
fn smooth(p: &[Pt]) -> Vec<Pt> {
    let Some(&first) = p.first() else { return vec![] };
    let mut out = vec![first];
    if p.len() < 3 {
        out.extend(p.iter().skip(1));
        return out;
    }
    out.push(mid(p[0], p[1]));
    for i in 1..p.len() - 1 {
        let (a, c, b) = (mid(p[i - 1], p[i]), p[i], mid(p[i], p[i + 1]));
        // as many steps as the bend is long, about one every three pixels
        let len = ((c.x - a.x).hypot(c.y - a.y) + (b.x - c.x).hypot(b.y - c.y)) / 3.0;
        let n = (len.ceil() as i32).clamp(1, 32);
        for k in 1..=n {
            let t = k as f32 / n as f32;
            let u = 1.0 - t;
            out.push(pt(u * u * a.x + 2.0 * u * t * c.x + t * t * b.x, u * u * a.y + 2.0 * u * t * c.y + t * t * b.y));
        }
    }
    out.push(p[p.len() - 1]);
    out
}

/// The middle and half the size of the box a shape was dragged over.
fn oval(a: Pt, b: Pt) -> (Pt, f32, f32) {
    (mid(a, b), (a.x - b.x).abs() / 2.0, (a.y - b.y).abs() / 2.0)
}

impl Item {
    pub fn is_shape(&self) -> bool {
        !matches!(self.kind, Kind::Pen | Kind::Highlighter)
    }
    /// The lines to draw, joined end to end.
    fn outline(&self) -> Vec<Pt> {
        if !self.is_shape() {
            return smooth(&self.pts);
        }
        let (Some(&a), Some(&b)) = (self.pts.first(), self.pts.last()) else { return vec![] };
        match self.kind {
            Kind::Rect => vec![a, pt(b.x, a.y), b, pt(a.x, b.y), a],
            Kind::Ellipse => {
                let (c, rx, ry) = oval(a, b);
                let n = ((rx + ry) / 2.0).clamp(16.0, 240.0) as i32;
                (0..=n).map(|i| (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos()).map(|(s, k)| pt(c.x + rx * k, c.y + ry * s)).collect()
            }
            Kind::Arrow => {
                // the line ends inside the head, so it doesn't stick out of the tip
                let [_, l, r] = self.head(a, b);
                vec![a, mid(l, r)]
            }
            _ => vec![a, b],
        }
    }
    /// The tip and the two back corners of an arrow's head.
    fn head(&self, a: Pt, b: Pt) -> [Pt; 3] {
        let len = (b.x - a.x).hypot(b.y - a.y).max(0.01);
        let (ux, uy) = ((b.x - a.x) / len, (b.y - a.y) / len);
        let h = (self.size * 3.0 + 8.0).min(len.max(self.size));
        let w = h * 0.5;
        [b, pt(b.x - ux * h - uy * w, b.y - uy * h + ux * w), pt(b.x - ux * h + uy * w, b.y - uy * h - ux * w)]
    }
    /// Every pixel it may touch.
    pub fn bounds(&self) -> RECT {
        let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &self.pts {
            (l, t, r, b) = (l.min(p.x), t.min(p.y), r.max(p.x), b.max(p.y));
        }
        if self.pts.is_empty() {
            return RECT::default();
        }
        let m = self.size / 2.0 + 2.0 + if self.kind == Kind::Arrow { self.size * 2.0 + 8.0 } else { 0.0 };
        r4((l - m).floor() as i32, (t - m).floor() as i32, (r + m).ceil() as i32, (b + m).ceil() as i32)
    }
    /// Whether an eraser `reach` pixels wide at `p` touches it.
    pub fn touched(&self, p: Pt, reach: f32) -> bool {
        let line = self.outline();
        let near = reach + self.size / 2.0;
        let on_line = match line.len() {
            1 => dist(p, line[0], line[0]) <= near,
            _ => line.windows(2).any(|s| dist(p, s[0], s[1]) <= near),
        };
        if on_line {
            return true;
        }
        let (Some(&a), Some(&b)) = (self.pts.first(), self.pts.last()) else { return false };
        match self.kind {
            Kind::Arrow => inside(&self.head(a, b), p),
            Kind::Rect if self.fill.is_some() => p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y),
            Kind::Ellipse if self.fill.is_some() => inside(&line, p),
            _ => false,
        }
    }
}

/// Whether a point is inside a closed outline (also where it crosses itself).
fn inside(poly: &[Pt], p: Pt) -> bool {
    let mut wind = 0;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a.y <= p.y) != (b.y <= p.y) && a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) > p.x {
            wind += if b.y > a.y { 1 } else { -1 };
        }
    }
    wind != 0
}

/// How much of each pixel of a rectangle is covered, 0 to 255.
pub struct Mask {
    pub r: RECT,
    pub cov: Vec<u8>,
}
impl Mask {
    pub fn new(r: RECT) -> Mask {
        Mask { r, cov: if is_empty(&r) { vec![] } else { vec![0; (r.right - r.left) as usize * (r.bottom - r.top) as usize] } }
    }
    fn line(&mut self, a: Pt, b: Pt, rad: f32) {
        let m = rad + 1.0;
        let bx = both(&self.r, &r4((a.x.min(b.x) - m).floor() as i32, (a.y.min(b.y) - m).floor() as i32, (a.x.max(b.x) + m).ceil() as i32, (a.y.max(b.y) + m).ceil() as i32));
        if is_empty(&bx) {
            return;
        }
        let w = (self.r.right - self.r.left) as usize;
        for y in bx.top..bx.bottom {
            let row = (y - self.r.top) as usize * w;
            for x in bx.left..bx.right {
                let c = &mut self.cov[row + (x - self.r.left) as usize];
                if *c < 255 {
                    let d = dist(pt(x as f32 + 0.5, y as f32 + 0.5), a, b);
                    *c = (*c).max(((rad - d + 0.5).clamp(0.0, 1.0) * 255.0) as u8);
                }
            }
        }
    }
    /// Everything inside a closed outline, with smooth edges.
    pub fn polygon(&mut self, poly: &[Pt]) {
        const SUB: i32 = 4;
        if poly.len() < 3 || self.cov.is_empty() {
            return;
        }
        let w = (self.r.right - self.r.left) as usize;
        let mut sum = vec![0f32; w];
        let mut cuts: Vec<(f32, i32)> = vec![];
        for y in self.r.top..self.r.bottom {
            sum.fill(0.0);
            let mut any = false;
            for s in 0..SUB {
                let fy = y as f32 + (s as f32 + 0.5) / SUB as f32;
                cuts.clear();
                for i in 0..poly.len() {
                    let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                    if (a.y <= fy) != (b.y <= fy) {
                        cuts.push((a.x + (fy - a.y) / (b.y - a.y) * (b.x - a.x) - self.r.left as f32, if b.y > a.y { 1 } else { -1 }));
                    }
                }
                cuts.sort_by(|p, q| p.0.total_cmp(&q.0));
                let mut wind = 0;
                for i in 0..cuts.len().saturating_sub(1) {
                    wind += cuts[i].1;
                    if wind != 0 {
                        let (x0, x1) = (cuts[i].0.clamp(0.0, w as f32), cuts[i + 1].0.clamp(0.0, w as f32));
                        if x1 > x0 {
                            any = true;
                            for x in x0 as usize..(x1.ceil() as usize).min(w) {
                                sum[x] += (x1.min(x as f32 + 1.0) - x0.max(x as f32)).max(0.0);
                            }
                        }
                    }
                }
            }
            if any {
                let row = (y - self.r.top) as usize * w;
                for (c, s) in self.cov[row..row + w].iter_mut().zip(&sum) {
                    *c = (*c).max((s / SUB as f32 * 255.0 + 0.5).min(255.0) as u8);
                }
            }
        }
    }
}

/// Part of a picture: BGRA, alpha not multiplied in.
pub struct Piece {
    pub r: RECT,
    pub px: Vec<u8>,
}
impl Piece {
    /// Copy a rectangle, which must be inside, out of a picture `w` pixels wide.
    pub fn cut(from: &[u8], w: i32, r: RECT) -> Piece {
        let mut px = Vec::new();
        if !is_empty(&r) {
            px.reserve((r.right - r.left) as usize * (r.bottom - r.top) as usize * 4);
            for y in r.top as usize..r.bottom as usize {
                let row = y * w as usize;
                px.extend_from_slice(&from[(row + r.left as usize) * 4..(row + r.right as usize) * 4]);
            }
        }
        Piece { r, px }
    }
    pub fn paste(&self, to: &mut [u8], w: i32) {
        let n = (self.r.right - self.r.left).max(0) as usize * 4;
        if n == 0 {
            return;
        }
        for (i, row) in self.px.chunks_exact(n).enumerate() {
            let at = ((self.r.top as usize + i) * w as usize + self.r.left as usize) * 4;
            to[at..at + n].copy_from_slice(row);
        }
    }
    fn blend(&mut self, m: &Mask, color: u32, alpha: u32) {
        // the mask is inside this piece
        let w = (self.r.right - self.r.left) as usize;
        let mw = (m.r.right - m.r.left) as usize;
        if mw == 0 {
            return;
        }
        let c = [color & 255, color >> 8 & 255, color >> 16 & 255];
        for (i, row) in m.cov.chunks_exact(mw).enumerate() {
            let at = ((m.r.top - self.r.top) as usize + i) * w + (m.r.left - self.r.left) as usize;
            for (p, &cov) in self.px[at * 4..(at + mw) * 4].chunks_exact_mut(4).zip(row) {
                let a = cov as u32 * alpha / 255;
                if a == 0 {
                    continue;
                }
                let under = p[3] as u32 * (255 - a) / 255;
                let out = a + under;
                for k in 0..3 {
                    p[k] = ((c[k] * a + p[k] as u32 * under + out / 2) / out) as u8;
                }
                p[3] = out as u8;
            }
        }
    }
    pub fn draw(&mut self, it: &Item) {
        let r = both(&self.r, &it.bounds());
        if is_empty(&r) {
            return;
        }
        let line = it.outline();
        let (Some(&a), Some(&b)) = (it.pts.first(), it.pts.last()) else { return };
        if let (Some(c), Kind::Rect | Kind::Ellipse) = (it.fill, it.kind) {
            let mut m = Mask::new(r);
            m.polygon(&line);
            self.blend(&m, c, 255);
        }
        if let Some(c) = it.line {
            let mut m = Mask::new(r);
            let rad = (it.size / 2.0).max(0.5);
            if line.len() == 1 {
                m.line(line[0], line[0], rad);
            }
            for s in line.windows(2) {
                m.line(s[0], s[1], rad);
            }
            if it.kind == Kind::Arrow {
                m.polygon(&it.head(a, b));
            }
            self.blend(&m, c, if it.kind == Kind::Highlighter { HIGHLIGHT } else { 255 });
        }
    }
}

/// What undo goes back to.
#[derive(Clone)]
pub struct State {
    pub items: Vec<Rc<Item>>,
    pub crop: RECT,
}
impl State {
    pub fn same(&self, o: &State) -> bool {
        self.crop == o.crop && self.items.len() == o.items.len() && self.items.iter().zip(&o.items).all(|(a, b)| Rc::ptr_eq(a, b))
    }
}

/// A picture being edited. Everything is in pixels of the original picture; cropping only
/// changes which part is shown and saved.
pub struct Doc {
    pub w: i32,
    pub h: i32,
    base: Vec<u8>,
    /// The picture with everything on it.
    flat: Vec<u8>,
    pub now: State,
    undo: Vec<State>,
    redo: Vec<State>,
    /// As it is in the file; None when it is in none.
    saved: Option<State>,
}
impl Doc {
    /// `px`: BGRA, top row first.
    pub fn new(w: i32, h: i32, px: Vec<u8>, in_file: bool) -> Doc {
        let now = State { items: vec![], crop: r4(0, 0, w, h) };
        Doc { w, h, flat: px.clone(), base: px, saved: in_file.then(|| now.clone()), now, undo: vec![], redo: vec![] }
    }
    pub fn full(&self) -> RECT {
        r4(0, 0, self.w, self.h)
    }
    pub fn modified(&self) -> bool {
        !self.saved.as_ref().is_some_and(|s| s.same(&self.now))
    }
    /// `s` was written to a file.
    pub fn set_saved(&mut self, s: State) {
        self.saved = Some(s);
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    /// Go to a state; returns the part of the picture that looks different.
    fn go(&mut self, s: State) -> RECT {
        let mut dirty = RECT::default();
        for (a, b) in [(&self.now, &s), (&s, &self.now)] {
            for it in a.items.iter().filter(|x| !b.items.iter().any(|y| Rc::ptr_eq(x, y))) {
                dirty = around(&dirty, &both(&it.bounds(), &self.full()));
            }
        }
        self.now = s;
        if !is_empty(&dirty) {
            let mut p = Piece::cut(&self.base, self.w, dirty);
            for it in &self.now.items {
                p.draw(it);
            }
            p.paste(&mut self.flat, self.w);
        }
        dirty
    }
    /// A new step. Returns what looks different.
    pub fn change(&mut self, s: State) -> RECT {
        if s.same(&self.now) {
            return RECT::default();
        }
        self.undo.push(self.now.clone());
        self.redo.clear();
        self.go(s)
    }
    pub fn add(&mut self, it: Item) -> RECT {
        let mut s = self.now.clone();
        s.items.push(Rc::new(it));
        self.change(s)
    }
    pub fn undo(&mut self) -> RECT {
        let Some(s) = self.undo.pop() else { return RECT::default() };
        self.redo.push(self.now.clone());
        self.go(s)
    }
    pub fn redo(&mut self) -> RECT {
        let Some(s) = self.redo.pop() else { return RECT::default() };
        self.undo.push(self.now.clone());
        self.go(s)
    }
    /// Take away without a step of its own (while the eraser is down); `end_erase` makes the step.
    pub fn erase_at(&mut self, p: Pt, reach: f32) -> RECT {
        let mut s = self.now.clone();
        s.items.retain(|i| !i.touched(p, reach));
        if s.items.len() == self.now.items.len() {
            return RECT::default();
        }
        self.go(s)
    }
    pub fn end_erase(&mut self, before: State) {
        if !before.same(&self.now) {
            self.undo.push(before);
            self.redo.clear();
        }
    }
    /// Part of the picture as it looks now, with something still being drawn on top.
    pub fn piece(&self, r: &RECT, live: Option<&Item>) -> Piece {
        let mut p = Piece::cut(&self.flat, self.w, both(r, &self.full()));
        if let Some(it) = live {
            p.draw(it);
        }
        p
    }
    /// The finished picture.
    pub fn export(&self) -> (u32, u32, Vec<u8>) {
        let c = self.now.crop;
        ((c.right - c.left) as u32, (c.bottom - c.top) as u32, Piece::cut(&self.flat, self.w, c).px)
    }
}

/// Cut everything outside a closed outline out of a picture (a free-form snip).
pub fn keep_inside(px: &mut [u8], w: i32, h: i32, poly: &[Pt]) {
    let mut m = Mask::new(r4(0, 0, w, h));
    m.polygon(poly);
    for (p, &c) in px.chunks_exact_mut(4).zip(&m.cov) {
        p[3] = c;
        if c == 0 {
            p[..3].fill(255);
        }
    }
}
pub fn has_alpha(px: &[u8]) -> bool {
    px.iter().skip(3).step_by(4).any(|&a| a != 255)
}
/// On white, for what knows no transparency (JPEG, the clipboard, paper).
pub fn on_white(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4).filter(|p| p[3] != 255) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 255 * (255 - a)) / 255) as u8;
        }
        p[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 120;
    const H: i32 = 80;
    fn doc() -> Doc {
        Doc::new(W, H, vec![255; (W * H * 4) as usize], true)
    }
    fn item(kind: Kind, pts: &[(f32, f32)], size: f32) -> Item {
        Item { kind, pts: pts.iter().map(|p| pt(p.0, p.1)).collect(), size, line: Some(0xFF0000), fill: None }
    }
    fn at(d: &Doc, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
        d.flat[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn highlighter_does_not_darken_itself() {
        let mut d = doc();
        // over the same place three times
        d.add(item(Kind::Highlighter, &[(20.0, 40.0), (100.0, 40.0), (20.0, 40.0), (100.0, 41.0)], 16.0));
        let once = at(&d, 60, 40);
        assert_eq!(once[2], 255);
        assert!((140..152).contains(&once[1]), "{once:?}");
        // a second stroke does
        d.add(item(Kind::Highlighter, &[(60.0, 10.0), (60.0, 70.0)], 16.0));
        assert!(at(&d, 60, 40)[1] < once[1]);
        assert_eq!(at(&d, 100, 40)[1], once[1]);
    }

    #[test]
    fn strokes_have_smooth_edges_and_stay_in_their_bounds() {
        for k in [Kind::Pen, Kind::Highlighter, Kind::Rect, Kind::Ellipse, Kind::Line, Kind::Arrow] {
            for pts in [&[(30.0, 20.0), (50.0, 60.0), (90.0, 55.0)][..], &[(90.0, 60.0), (31.0, 21.0)], &[(40.0, 40.0)]] {
                let mut d = doc();
                let mut it = item(k, pts, 7.0);
                it.fill = Some(0x00FF00);
                let b = it.bounds();
                let clean = d.flat.clone();
                d.add(it);
                assert_ne!(d.flat, clean, "{k:?} {pts:?}");
                for y in 0..H {
                    for x in 0..W {
                        if x < b.left || x >= b.right || y < b.top || y >= b.bottom {
                            assert_eq!(at(&d, x, y), [255; 4]);
                        }
                    }
                }
                // drawn whole or in parts, it is the same
                let whole = d.flat.clone();
                let mut parts = clean;
                for r in [r4(0, 0, 50, H), r4(50, 0, W, 33), r4(50, 33, W, H)] {
                    let mut p = Piece::cut(&parts, W, r);
                    p.draw(&d.now.items[0]);
                    p.paste(&mut parts, W);
                }
                assert!(whole == parts, "{k:?} {pts:?}");
            }
        }
        let mut d = doc();
        d.add(item(Kind::Line, &[(10.0, 10.0), (110.0, 47.0)], 5.0));
        assert!(d.flat.chunks_exact(4).filter(|p| p[1] > 20 && p[1] < 235).count() > 50);
    }

    #[test]
    fn undo_redo_and_modified() {
        let mut d = doc();
        let clean = d.flat.clone();
        assert!(!d.modified());
        d.add(item(Kind::Pen, &[(10.0, 10.0), (50.0, 50.0)], 4.0));
        let one = d.flat.clone();
        d.add(item(Kind::Pen, &[(50.0, 10.0), (10.0, 50.0)], 4.0));
        let two = d.flat.clone();
        assert!(d.modified());
        d.undo();
        assert!(d.flat == one);
        d.undo();
        assert!(d.flat == clean && !d.modified() && !d.can_undo());
        d.redo();
        d.redo();
        assert!(d.flat == two && !d.can_redo());
        // saved here: going back is a change again
        d.set_saved(d.now.clone());
        assert!(!d.modified());
        d.undo();
        assert!(d.modified());
        // a new step forgets what was undone
        d.add(item(Kind::Pen, &[(5.0, 5.0)], 4.0));
        assert!(!d.can_redo());
        assert!(Doc::new(1, 1, vec![0; 4], false).modified());
    }

    #[test]
    fn eraser_takes_whole_strokes_in_one_step() {
        let mut d = doc();
        let clean = d.flat.clone();
        d.add(item(Kind::Pen, &[(10.0, 10.0), (100.0, 10.0)], 4.0));
        d.add(item(Kind::Rect, &[(20.0, 30.0), (100.0, 70.0)], 4.0));
        let before = d.now.clone();
        assert!(is_empty(&d.erase_at(pt(60.0, 50.0), 3.0)), "an empty rectangle is only its outline");
        assert!(!is_empty(&d.erase_at(pt(60.0, 12.0), 3.0)));
        assert!(!is_empty(&d.erase_at(pt(20.0, 50.0), 3.0)));
        d.end_erase(before);
        assert!(d.now.items.is_empty() && d.flat == clean);
        d.undo();
        assert_eq!(d.now.items.len(), 2);
        let mut filled = item(Kind::Ellipse, &[(20.0, 30.0), (100.0, 70.0)], 2.0);
        filled.fill = Some(0);
        assert!(filled.touched(pt(60.0, 50.0), 1.0) && !filled.touched(pt(22.0, 32.0), 1.0));
    }

    #[test]
    fn crop_and_export() {
        let mut d = doc();
        d.add(item(Kind::Line, &[(0.0, 40.0), (120.0, 40.0)], 6.0));
        let s = State { crop: r4(10, 38, 30, 48), ..d.now.clone() };
        assert!(is_empty(&d.change(s)), "nothing to draw again");
        let (w, h, px) = d.export();
        assert_eq!((w, h, px.len()), (20, 10, 800));
        assert_eq!(px[..4], [0, 0, 255, 255]);
        assert_eq!(px[796..], [255; 4]);
        d.undo();
        assert_eq!(d.export().0, W as u32);
    }

    #[test]
    fn free_form_and_transparency() {
        let mut px = vec![40u8; 40 * 40 * 4];
        px.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        keep_inside(&mut px, 40, 40, &[pt(0.0, 0.0), pt(40.0, 0.0), pt(0.0, 40.0)]);
        assert_eq!(px[3], 255);
        assert_eq!(px[px.len() - 1], 0);
        assert!(has_alpha(&px));
        // drawing on what isn't there makes it visible, in the full colour
        let mut d = Doc::new(40, 40, px.clone(), true);
        d.add(item(Kind::Pen, &[(35.0, 35.0)], 6.0));
        let i = (35 * 40 + 35) * 4;
        assert_eq!(d.flat[i..i + 4], [0, 0, 255, 255]);
        on_white(&mut px);
        assert!(!has_alpha(&px));
        assert_eq!(px[..3], [40; 3]);
        assert_eq!(px[px.len() - 4..], [255; 4]);
    }
}
