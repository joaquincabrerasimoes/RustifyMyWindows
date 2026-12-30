//! The picture (layers, selection, text or shape being placed) and its history.
//!
//! Undo keeps whole copies of the picture's state. They share every tile that didn't change (see
//! pix.rs), so any action, whatever it does, is undone by going back to the copy made before it.

use crate::pix::*;
use crate::shape::{self, Shape, Style};
use crate::text::TextDraft;
use std::sync::Arc;

#[derive(Clone)]
pub struct Layer {
    /// Follows the layer when it moves in the list.
    pub id: u64,
    pub name: Arc<str>,
    pub visible: bool,
    pub opacity: u8,
    pub blend: Blend,
    /// A background without transparency: erasing or moving pixels away leaves the background colour.
    pub opaque: bool,
    pub px: Bitmap,
}

impl Layer {
    pub fn new(id: u64, name: &str, px: Bitmap) -> Layer {
        Layer { id, name: name.into(), visible: true, opacity: 255, blend: Blend::Normal, opaque: false, px }
    }
    fn same(&self, o: &Layer) -> bool {
        self.same_look(o) && self.name == o.name && self.opaque == o.opaque && self.px.same(&o.px)
    }
    fn same_look(&self, o: &Layer) -> bool {
        self.id == o.id && self.visible == o.visible && self.opacity == o.opacity && self.blend == o.blend
    }
}

#[derive(Clone)]
pub struct Selection {
    pub r: Rect,
    /// Free-form selection: 255 inside, 0 outside, for each pixel of `r`.
    pub mask: Option<Arc<Vec<u8>>>,
    /// The pixels, once they are taken off the layer (moved, resized or pasted).
    pub float: Option<Bitmap>,
    /// Transparent selection: this colour isn't placed.
    pub key: Option<Px>,
}

impl Selection {
    pub fn area(r: Rect) -> Selection {
        Selection { r, mask: None, float: None, key: None }
    }
    fn same(&self, o: &Selection) -> bool {
        let float = match (&self.float, &o.float) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        let mask = match (&self.mask, &o.mask) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.r == o.r && self.key == o.key && float && mask
    }
}

/// Something on the picture that can still be changed before it is placed.
#[derive(Clone, PartialEq)]
pub enum Draft {
    /// A curve or polygon that isn't finished.
    Shape(Shape, Vec<(f32, f32)>, Style),
    Text(TextDraft),
}

#[derive(Clone)]
pub struct State {
    pub w: i32,
    pub h: i32,
    /// From the bottom up.
    pub layers: Vec<Layer>,
    pub active: usize,
    pub sel: Option<Selection>,
    pub draft: Option<Draft>,
    /// Pixels per inch.
    pub dpi: (f64, f64),
    /// Changes with the content: equal numbers are equal pictures.
    pub rev: u64,
}

impl State {
    pub fn new(w: i32, h: i32, color: Px) -> State {
        let mut l = Layer::new(1, tr!("Background"), Bitmap::new(w, h, color));
        l.opaque = color[3] == 255;
        State { w: l.px.w, h: l.px.h, layers: vec![l], active: 0, sel: None, draft: None, dpi: (96.0, 96.0), rev: 0 }
    }
    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }
    pub fn layer(&mut self) -> &mut Layer {
        let i = self.active;
        &mut self.layers[i]
    }

    /// Is the picture itself the same (not only what is selected)?
    pub fn same_content(&self, o: &State) -> bool {
        let float = |s: &State| s.sel.as_ref().is_some_and(|s| s.float.is_some());
        let sel = match (float(self), float(o)) {
            (false, false) => true,
            (true, true) => self.sel.as_ref().zip(o.sel.as_ref()).is_some_and(|(a, b)| a.same(b)) && self.active == o.active,
            _ => false,
        };
        sel && self.w == o.w && self.h == o.h && self.dpi == o.dpi && self.draft == o.draft && self.layers.len() == o.layers.len() && self.layers.iter().zip(&o.layers).all(|(a, b)| a.same(b))
    }
    pub fn same(&self, o: &State) -> bool {
        let sel = match (&self.sel, &o.sel) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        sel && self.active == o.active && self.same_content(o)
    }

    /// The picture with the floating selection and the draft placed.
    pub fn resolved(&self) -> State {
        let mut s = self.clone();
        s.place();
        s.sel = None;
        s
    }

    /// Place the floating selection and the draft on their layer. The selected area stays.
    pub fn place(&mut self) {
        if let Some(sel) = &mut self.sel {
            if let Some(f) = sel.float.take() {
                let l = &mut self.layers[self.active];
                let (r, key) = (sel.r, sel.key);
                let sc = Scaler::new((f.w, f.h), (r.w, r.h), key.is_none());
                l.px.edit(r, |x, y, p| {
                    let s = sc.at(x - r.x, y - r.y, |x, y| f.get(x, y));
                    if Some(s) == key {
                        p
                    } else {
                        over(p, s, 255)
                    }
                });
                sel.mask = None;
                sel.r = r.and(&Rect::new(0, 0, self.w, self.h));
                if sel.r.empty() {
                    self.sel = None;
                }
            }
        }
        match self.draft.take() {
            Some(Draft::Shape(kind, pts, style)) => shape::draw(&mut self.layer().px, kind, &pts, &style),
            Some(Draft::Text(t)) if t.edit.text.is_empty() => {}
            Some(Draft::Text(t)) => {
                let m = t.mask();
                let l = self.layer();
                if let Some(b) = t.back {
                    l.px.edit(t.frame(), |_, _, p| over(p, b, 255));
                }
                l.px.edit(m.r, |x, y, p| over(p, t.color, m.at(x, y)));
            }
            None => {}
        }
    }

    /// One tile of the finished picture. `self` must be resolved.
    pub fn compose_tile(&self, i: usize) -> Arc<Tile> {
        let shown = |l: &&Layer| l.visible && l.opacity > 0 && (l.blend.clears() || !Arc::ptr_eq(&l.px.tiles[i], blank()));
        let mut it = self.layers.iter().filter(shown);
        let Some(first) = it.next() else { return blank().clone() };
        let mut out = first.px.tiles[i].clone();
        if first.opacity < 255 || matches!(first.blend, Blend::DstIn | Blend::DstOut | Blend::SrcAtop) {
            for p in Arc::make_mut(&mut out).iter_mut() {
                *p = blend(first.blend, CLEAR, *p, first.opacity);
            }
        }
        for l in it {
            let src = &l.px.tiles[i];
            for (p, s) in Arc::make_mut(&mut out).iter_mut().zip(src.iter()) {
                *p = blend(l.blend, *p, *s, l.opacity);
            }
        }
        out
    }

    /// The finished picture as one layer.
    pub fn flat(&self) -> Bitmap {
        let s = self.resolved();
        let mut b = Bitmap::new(s.w, s.h, CLEAR);
        b.tiles = Arc::new(parallel(b.tiles.len(), |i| s.compose_tile(i)));
        b
    }

    /// Tiles of the finished picture that differ from `o`'s; None = all. Both must be resolved.
    pub fn changed_tiles(&self, o: &State) -> Option<Vec<usize>> {
        if self.w != o.w || self.h != o.h || self.layers.len() != o.layers.len() || !self.layers.iter().zip(&o.layers).all(|(a, b)| a.same_look(b)) {
            return None;
        }
        let mut hit = vec![false; self.layers[0].px.tiles.len()];
        for (a, b) in self.layers.iter().zip(&o.layers) {
            if !Arc::ptr_eq(&a.px.tiles, &b.px.tiles) {
                for (i, (a, b)) in a.px.tiles.iter().zip(b.px.tiles.iter()).enumerate() {
                    hit[i] |= !Arc::ptr_eq(a, b);
                }
            }
        }
        Some(hit.iter().enumerate().filter(|h| *h.1).map(|h| h.0).collect())
    }

    /// Bytes this state holds that `next` doesn't.
    fn cost(&self, next: &State) -> usize {
        let layers: usize = self.layers.iter().map(|l| l.px.cost(next.layers.iter().find(|n| n.id == l.id).map(|n| &n.px))).sum();
        let float = |s: &State| s.sel.as_ref().and_then(|s| s.float.clone());
        let float = float(self).map_or(0, |f| f.cost(float(next).as_ref()));
        let mask = self.sel.as_ref().and_then(|s| s.mask.as_ref()).map_or(0, |m| m.len());
        layers + float + mask + 1024
    }
}

struct Step {
    /// What was done after `state`.
    label: &'static str,
    state: State,
    cost: usize,
}

pub struct Editor {
    pub cur: State,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The state before the action in progress (a stroke, a drag).
    before: Option<State>,
    /// Consecutive small actions with the same key are one step.
    key: Option<u32>,
    saved: u64,
    next_rev: u64,
    /// Bytes the history may hold.
    pub limit: usize,
}

impl Editor {
    pub fn new(mut state: State, limit: usize) -> Editor {
        state.rev = 1;
        Editor { cur: state, undo: Vec::new(), redo: Vec::new(), before: None, key: None, saved: 1, next_rev: 2, limit }
    }

    pub fn dirty(&self) -> bool {
        self.cur.rev != self.saved
    }
    /// The picture was saved with the content numbered `rev`.
    pub fn mark_saved(&mut self, rev: u64) {
        self.saved = rev;
        self.key = None;
    }
    /// Never the same as the file (a recovered picture).
    pub fn mark_unsaved(&mut self) {
        self.saved = 0;
    }
    pub fn busy(&self) -> bool {
        self.before.is_some()
    }

    /// One action, one step back.
    pub fn apply<T>(&mut self, label: &'static str, f: impl FnOnce(&mut State) -> T) -> T {
        self.apply_key(label, None, f)
    }
    /// The same, joined to the step before it when that one has the same key.
    pub fn apply_key<T>(&mut self, label: &'static str, key: Option<u32>, f: impl FnOnce(&mut State) -> T) -> T {
        self.end(label);
        let before = self.cur.clone();
        let r = f(&mut self.cur);
        self.push(label, before, key);
        r
    }
    /// Start an action that goes on over several changes of `cur`.
    pub fn begin(&mut self) {
        if self.before.is_none() {
            self.before = Some(self.cur.clone());
        }
    }
    /// The state before the action in progress.
    pub fn start(&self) -> &State {
        self.before.as_ref().unwrap_or(&self.cur)
    }
    /// Back to the start of the action in progress, to do it again with other values.
    pub fn restart(&mut self) {
        if let Some(b) = &self.before {
            self.cur = b.clone();
        }
    }
    pub fn end(&mut self, label: &'static str) {
        if let Some(b) = self.before.take() {
            self.push(label, b, None);
        }
    }
    pub fn cancel(&mut self) {
        if let Some(b) = self.before.take() {
            self.cur = b;
        }
    }

    fn push(&mut self, label: &'static str, before: State, key: Option<u32>) {
        if self.cur.same(&before) {
            return;
        }
        if !self.cur.same_content(&before) {
            self.cur.rev = self.next_rev;
            self.next_rev += 1;
            // after only selecting something, what was undone can still be redone
            self.redo.clear();
        }
        let joined = key.is_some() && key == self.key && !self.undo.is_empty();
        self.key = key;
        if joined {
            let last = self.undo.last_mut().unwrap();
            last.cost = last.state.cost(&self.cur);
        } else {
            let cost = before.cost(&self.cur);
            self.undo.push(Step { label, state: before, cost });
        }
        self.trim();
    }

    /// Forget the oldest steps when the history holds too much. The last one always stays.
    fn trim(&mut self) {
        let mut total = self.held();
        let mut n = 0;
        while total > self.limit && n + 1 < self.undo.len() {
            total -= self.undo[n].cost;
            n += 1;
        }
        self.undo.drain(..n);
    }
    /// Bytes held by the history.
    pub fn held(&self) -> usize {
        self.undo.iter().chain(&self.redo).map(|s| s.cost).sum()
    }

    #[cfg(test)]
    pub fn undo_steps(&self) -> usize {
        self.undo.len()
    }
    pub fn can_undo(&self) -> Option<&'static str> {
        self.undo.last().map(|s| s.label)
    }
    pub fn can_redo(&self) -> Option<&'static str> {
        self.redo.last().map(|s| s.label)
    }
    /// An action in progress is only cancelled.
    pub fn undo(&mut self) -> bool {
        if self.before.is_some() {
            self.cancel();
            return true;
        }
        self.key = None;
        let Some(s) = self.undo.pop() else { return false };
        let now = std::mem::replace(&mut self.cur, s.state);
        let cost = now.cost(&self.cur);
        self.redo.push(Step { label: s.label, state: now, cost });
        true
    }
    pub fn redo(&mut self) -> bool {
        if self.before.is_some() {
            return false;
        }
        self.key = None;
        let Some(s) = self.redo.pop() else { return false };
        let now = std::mem::replace(&mut self.cur, s.state);
        let cost = now.cost(&self.cur);
        self.undo.push(Step { label: s.label, state: now, cost });
        true
    }
}
