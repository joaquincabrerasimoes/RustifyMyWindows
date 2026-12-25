//! Undo and redo after random actions, the drawing itself, and files.

use crate::doc::*;
use crate::files::{self, Format};
use crate::ops::Turn;
use crate::pix::*;
use crate::shape::{self, Nib, Shape, Stroke, Style};
use crate::text::{Edit, TextDraft};
use std::path::PathBuf;

/// xorshift: the same actions on every run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, a: i32, b: i32) -> i32 {
        a + ((self.next() >> 16) % (b - a).max(1) as u64) as i32
    }
    fn color(&mut self) -> Px {
        let c = (self.next() >> 9) as u32;
        let a = if c & 1 == 0 { 255 } else { (c >> 24) as u8 };
        [c as u8, (c >> 8) as u8, (c >> 16) as u8, a]
    }
    fn yes(&mut self) -> bool {
        self.next() >> 20 & 1 == 1
    }
}

type LayerCopy = (u64, String, bool, u8, Blend, bool, Vec<Px>);

/// A full copy of a state, sharing nothing with it.
#[derive(PartialEq)]
struct Snap {
    size: (i32, i32),
    active: usize,
    dpi: (f64, f64),
    layers: Vec<LayerCopy>,
    sel: Option<(Rect, Option<Vec<u8>>, Option<Px>, Option<Vec<Px>>)>,
    draft: Option<Draft>,
    rev: u64,
}

fn pixels(b: &Bitmap) -> Vec<Px> {
    (0..b.h).flat_map(|y| (0..b.w).map(move |x| b.get(x, y))).collect()
}

fn snap(s: &State) -> Snap {
    Snap {
        size: (s.w, s.h),
        active: s.active,
        dpi: s.dpi,
        layers: s.layers.iter().map(|l| (l.id, l.name.to_string(), l.visible, l.opacity, l.blend, l.opaque, pixels(&l.px))).collect(),
        sel: s.sel.as_ref().map(|x| (x.r, x.mask.as_ref().map(|m| m.to_vec()), x.key, x.float.as_ref().map(pixels))),
        // an open text box with nothing in it isn't in the picture
        draft: s.draft.clone().filter(|d| !matches!(d, Draft::Text(t) if t.edit.text.is_empty())),
        rev: s.rev,
    }
}

const ACTIONS: i32 = 38;

/// One random action through the same calls the window makes.
fn act(e: &mut Editor, r: &mut Rng, what: i32) {
    let (w, h) = (e.cur.w, e.cur.h);
    let (x, y) = (r.range(-10, w + 10), r.range(-10, h + 10));
    let area = Rect::new(x, y, r.range(1, 60), r.range(1, 60));
    let bg = r.color();
    let key = r.yes().then(|| r.color());
    let pts: Vec<(f32, f32)> = (0..r.range(2, 7)).map(|_| (r.range(-10, w + 10) as f32 + 0.5, r.range(-10, h + 10) as f32 + 0.5)).collect();
    let style = Style { outline: Some(r.color()), fill: r.yes().then(|| r.color()), width: r.range(1, 9) as f32 };
    let pick = r.range(0, e.cur.layers.len() as i32) as usize;
    let pick2 = r.range(0, e.cur.layers.len() as i32) as usize;
    let stroke = |e: &mut Editor, nib, color| {
        e.begin();
        e.cur.deselect();
        let l = e.cur.layer();
        let mut s = Stroke::new(nib, style.width, color, l.px.clone());
        for (i, p) in pts.iter().enumerate() {
            s.to(&mut l.px, p.0, p.1, 0.3 + i as f32 * 0.1);
        }
        s.finish(&mut l.px);
        e.end("Stroke");
    };
    match what {
        0 => stroke(e, Nib::Pencil, Some(bg)),
        1 => stroke(e, Nib::Brush, Some(bg)),
        2 => stroke(e, Nib::Square, None),
        3 => {
            let kind = [Shape::Line, Shape::Arrow, Shape::Curve, Shape::Rect, Shape::RoundRect, Shape::Ellipse, Shape::Polygon][r.range(0, 7) as usize];
            // a drag draws the shape again and again from the start
            e.begin();
            for _ in 0..3 {
                e.restart();
                e.cur.deselect();
                shape::draw(&mut e.cur.layer().px, kind, &pts, &style);
            }
            e.end("Shape");
        }
        4 | 5 => e.apply("Fill", |s| s.fill(x, y, bg, area.w as u8)),
        6 => e.apply("Text", |s| {
            s.deselect();
            s.draft = Some(Draft::Text(TextDraft { x, y, edit: Edit::new("Undo\nme"), face: "Segoe UI".into(), size: area.w.max(8), bold: r.yes(), italic: r.yes(), color: bg, back: key }));
        }),
        7 => e.apply_key("Text", Some(7), |s| {
            if let Some(Draft::Text(t)) = &mut s.draft {
                t.edit.insert("x");
            }
        }),
        8 => e.apply("Polygon", |s| {
            s.deselect();
            s.draft = Some(Draft::Shape(Shape::Polygon, pts.clone(), style));
        }),
        9 | 10 => e.apply("Select", |s| s.select(area)),
        11 => e.apply("Select", |s| s.select_shape(&pts)),
        12 => e.apply("Select all", |s| s.select(s.rect())),
        13 => e.apply("Deselect", |s| s.deselect()),
        14 | 15 => {
            e.begin();
            for _ in 0..3 {
                e.cur.lift(bg, key, false);
                let at = Rect::new(r.range(-20, w), r.range(-20, h), area.w, area.h);
                e.cur.move_selection(at);
            }
            e.end("Move");
        }
        16 => e.apply("Copy by dragging", |s| {
            s.lift(bg, key, true);
            s.move_selection(area);
        }),
        17 => e.apply_key("Nudge", Some(1), |s| {
            s.lift(bg, key, false);
            if let Some(r) = s.sel.as_ref().map(|s| s.r) {
                s.move_selection(Rect { x: r.x + 1, ..r });
            }
        }),
        18 => e.apply("Delete", |s| s.delete_selection(bg)),
        19 | 20 => {
            let px = Bitmap::build(area.w, area.h, |x, y| [x as u8 * 3, y as u8 * 3, bg[2], (x * y) as u8]);
            e.apply("Paste", |s| s.paste(px, x, y, key));
        }
        21 => {
            let t = [Turn::Right, Turn::Left, Turn::Half, Turn::FlipH, Turn::FlipV][r.range(0, 5) as usize];
            e.apply("Turn", |s| s.turn(t, bg, key));
        }
        22 => {
            let (w, h, smooth) = (r.range(20, 220), r.range(20, 220), r.yes());
            e.apply("Resize", |s| s.resize(w, h, smooth, bg, key));
        }
        23 if w < 400 && h < 400 => {
            let (a, b) = (r.range(-30, 30) as f64, r.range(-30, 30) as f64);
            e.apply("Skew", |s| s.skew(a, b, bg, key));
        }
        24 => e.apply("Invert", |s| s.invert(bg, key)),
        25 => {
            let (w, h) = (r.range(20, 220), r.range(20, 220));
            e.apply("Canvas", |s| s.set_canvas(w, h, (x.min(20), y.min(20)), bg));
        }
        26 => e.apply("Crop", |s| s.crop(bg)),
        27 | 28 if e.cur.layers.len() < 6 => e.apply("Add layer", |s| s.add_layer()),
        29 if e.cur.layers.len() < 6 => e.apply("Duplicate layer", |s| s.duplicate_layer()),
        30 => e.apply("Delete layer", |s| s.delete_layer()),
        31 => e.apply("Move layer", |s| s.move_layer(pick, pick2)),
        32 => e.apply("Merge down", |s| s.merge_down()),
        33 if r.yes() => e.apply("Flatten", |s| s.flatten()),
        34 => e.apply("Select layer", |s| s.activate(pick)),
        35 => e.apply("Show or hide", |s| s.layers[pick].visible ^= true),
        36 => e.apply("Look", |s| {
            s.layers[pick].opacity = bg[0];
            s.layers[pick].blend = BLENDS[bg[1] as usize % BLENDS.len()].0;
            s.layers[pick].name = format!("L{}", bg[2]).into();
        }),
        37 => e.apply("Background", |s| s.set_opaque(bg[0] > 127, bg)),
        _ => {}
    }
}

#[test]
fn undo_and_redo_everything() {
    let mut done = [0; ACTIONS as usize];
    for seed in 1..=40u64 {
        let mut r = Rng(seed * 0x9E37_79B9_7F4A_7C15);
        let mut e = Editor::new(State::new(150, 110, if seed % 2 == 0 { WHITE } else { CLEAR }), usize::MAX);
        let mut snaps = vec![snap(&e.cur)];
        let mut steps = 0;
        for _ in 0..60 {
            let what = r.range(0, ACTIONS);
            act(&mut e, &mut r, what);
            assert!(!e.busy());
            let now = snap(&e.cur);
            let n = e.undo_steps();
            assert!(n == steps || n == steps + 1);
            if n == steps {
                // nothing happened, or it was joined to the last step
                if now != *snaps.last().unwrap() {
                    assert!(matches!(what, 7 | 17), "action {what} changed the picture without a step");
                    *snaps.last_mut().unwrap() = now;
                }
            } else {
                assert!(now != *snaps.last().unwrap());
                snaps.push(now);
                done[what as usize] += 1;
            }
            steps = n;
            // go back and forth in the middle too
            if r.range(0, 6) == 0 {
                let k = r.range(1, 5).min(steps as i32);
                for i in 1..=k {
                    assert!(e.undo());
                    assert!(snap(&e.cur) == snaps[steps - i as usize], "undo after action {what}");
                }
                for i in (0..k).rev() {
                    assert!(e.redo());
                    assert!(snap(&e.cur) == snaps[steps - i as usize], "redo after action {what}");
                }
            }
        }
        for want in snaps.iter().rev().skip(1) {
            assert!(e.undo());
            assert!(snap(&e.cur) == *want, "seed {seed}: undo of everything");
        }
        assert!(!e.undo() && !e.dirty());
        for want in &snaps[1..] {
            assert!(e.redo());
            assert!(snap(&e.cur) == *want, "seed {seed}: redo of everything");
        }
        assert!(!e.redo());
    }
    for (i, n) in done.iter().enumerate() {
        assert!(*n > 0 || i == 7, "action {i} was never tried");
    }
}

/// What the window draws again (only changed tiles) is always the whole truth.
#[test]
fn changed_tiles_are_enough() {
    let mut r = Rng(77);
    let mut e = Editor::new(State::new(200, 150, WHITE), usize::MAX);
    let mut shown = e.cur.resolved();
    let mut flat = e.cur.flat();
    for i in 0..300 {
        if i % 5 == 4 {
            e.undo();
        } else {
            let what = r.range(0, ACTIONS);
            act(&mut e, &mut r, what);
        }
        let now = e.cur.resolved();
        match now.changed_tiles(&shown) {
            None => flat = now.flat(),
            Some(list) => {
                let t = std::sync::Arc::make_mut(&mut flat.tiles);
                list.iter().for_each(|&i| t[i] = now.compose_tile(i));
            }
        }
        assert!(pixels(&flat) == pixels(&e.cur.flat()));
        shown = now;
    }
}

#[test]
fn history_is_bounded() {
    let mut e = Editor::new(State::new(640, 640, WHITE), 10 << 20);
    for i in 0..60 {
        // each invert replaces every tile: 1.6 MB
        e.apply("Invert", |s| s.invert(WHITE, None));
        assert!(e.held() <= 10 << 20 && e.can_undo().is_some(), "{i}");
    }
    assert!(e.undo_steps() < 10);
    // one step larger than the limit can still be undone
    e.limit = 1000;
    e.apply("Invert", |s| s.invert(WHITE, None));
    assert!(e.undo_steps() == 1 && e.undo() && !e.undo());
    // a dot costs its tile, not the picture
    let mut e = Editor::new(State::new(6400, 6400, WHITE), usize::MAX);
    e.begin();
    let l = e.cur.layer();
    Stroke::new(Nib::Brush, 5.0, Some([0, 0, 0, 255]), l.px.clone()).to(&mut l.px, 30.0, 30.0, 1.0);
    e.end("Brush");
    assert!(e.held() < 200_000, "{}", e.held());
}

#[test]
fn saved_and_dirty() {
    let mut e = Editor::new(State::new(50, 50, WHITE), usize::MAX);
    let b = [0, 0, 0, 255];
    assert!(!e.dirty());
    e.apply("Select", |s| s.select(Rect::new(1, 1, 9, 9)));
    assert!(!e.dirty(), "selecting changes nothing in the file");
    e.apply("Fill", |s| s.fill(3, 3, b, 0));
    assert!(e.dirty());
    e.mark_saved(e.cur.rev);
    e.undo();
    assert!(e.dirty());
    e.redo();
    assert!(!e.dirty());
    e.undo();
    e.apply("Fill", |s| s.fill(3, 3, [1, 0, 0, 255], 0));
    assert!(e.dirty());
    // selecting something keeps what can be redone
    e.undo();
    e.apply("Select", |s| s.select(Rect::new(1, 1, 5, 5)));
    assert!(e.redo() && e.cur.flat().get(3, 3) == [1, 0, 0, 255] && e.undo() && e.cur.sel.as_ref().unwrap().r.w == 5);
    // a cancelled drag leaves no trace
    let (n, before) = (e.undo_steps(), snap(&e.cur));
    e.begin();
    e.cur.invert(b, None);
    e.undo();
    assert!(e.undo_steps() == n && snap(&e.cur) == before);
    // a floating selection is part of the picture
    e.mark_saved(e.cur.rev);
    e.apply("Paste", |s| s.paste(Bitmap::new(5, 5, b), 2, 2, None));
    assert!(e.dirty() && e.cur.flat().get(3, 3) == b);
}

#[test]
fn selections() {
    let mut s = State::new(40, 40, WHITE);
    let red = [0, 0, 255, 255];
    s.layer().px.edit(Rect::new(5, 5, 10, 10), |_, _, _| red);
    s.select(Rect::new(5, 5, 10, 10));
    s.lift([1, 2, 3, 255], None, false);
    s.move_selection(Rect::new(20, 20, 10, 10));
    s.deselect();
    // the background colour stays behind, and the pixels arrive unchanged
    assert_eq!((s.flat().get(6, 6), s.flat().get(20, 20), s.flat().get(29, 29), s.flat().get(30, 30)), ([1, 2, 3, 255], red, red, WHITE));
    // on a layer with transparency nothing stays behind
    s.add_layer();
    s.layer().px.edit(Rect::new(0, 0, 4, 4), |_, _, _| red);
    s.select_shape(&[(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)]);
    s.delete_selection(WHITE);
    assert_eq!((s.layers[1].px.get(0, 0), s.layers[1].px.get(3, 3)), (CLEAR, red));
    // transparent selection: white isn't placed
    let px = Bitmap::build(4, 4, |x, _| if x < 2 { WHITE } else { [9, 9, 9, 255] });
    s.paste(px, 20, 20, Some(WHITE));
    assert_eq!((s.flat().get(20, 20), s.flat().get(23, 23)), (red, [9, 9, 9, 255]));
    // larger, from the same pixels
    s.move_selection(Rect::new(0, 0, 40, 40));
    s.sel.as_mut().unwrap().key = None;
    assert_eq!(s.flat().get(39, 5), [9, 9, 9, 255]);
}

#[test]
fn layers_and_blending() {
    let mut s = State::new(10, 10, WHITE);
    s.add_layer();
    s.layer().px = Bitmap::new(10, 10, [0, 0, 200, 255]);
    s.layer().opacity = 128;
    assert_eq!(s.flat().get(1, 1), [127, 127, 227, 255]);
    s.layer().blend = Blend::Multiply;
    let before = s.flat();
    s.merge_down();
    assert!(s.layers.len() == 1 && pixels(&s.flat()) == pixels(&before) && s.layers[0].opaque);
    // a merge into a half transparent layer looks the same
    let mut s = State::new(10, 10, CLEAR);
    s.layer().px = Bitmap::new(10, 10, [0, 200, 0, 255]);
    s.layer().opacity = 100;
    s.add_layer();
    s.layer().px = Bitmap::new(10, 10, [200, 0, 0, 77]);
    let a = s.flat().get(0, 0);
    s.merge_down();
    let b = s.flat().get(0, 0);
    assert!((0..4).all(|i| a[i].abs_diff(b[i]) <= 1), "{a:?} {b:?}");
    // known values of the W3C formulas
    let px = |v: u8| [v, v, v, 255];
    for (mode, b, t, want) in [(Blend::Multiply, 128, 128, 64), (Blend::Screen, 128, 128, 192), (Blend::Overlay, 64, 128, 64), (Blend::Darken, 9, 80, 9), (Blend::Lighten, 9, 80, 80), (Blend::Difference, 9, 80, 71), (Blend::ColorDodge, 100, 255, 255), (Blend::ColorBurn, 100, 0, 0), (Blend::HardLight, 64, 128, 65), (Blend::Plus, 200, 100, 255), (Blend::Luminosity, 9, 80, 80)] {
        let r = blend(mode, px(b), px(t), 255);
        assert!(r[0].abs_diff(want) <= 1 && r[3] == 255, "{mode:?} {r:?}");
    }
    assert_eq!(blend(Blend::DstOut, px(50), [0, 0, 0, 255], 255), CLEAR);
    assert_eq!(blend(Blend::DstIn, px(50), CLEAR, 255), CLEAR);
    assert_eq!(blend(Blend::SrcAtop, CLEAR, px(9), 255), CLEAR);
    for m in BLENDS {
        // nothing over something is that something, except for the modes that cut
        let r = blend(m.0, [10, 20, 30, 200], CLEAR, 255);
        assert!(r == [10, 20, 30, 200] || m.0.clears(), "{m:?} {r:?}");
    }
}

#[test]
fn geometry() {
    let b = Bitmap::build(70, 30, |x, y| [x as u8, y as u8, 0, 255]);
    use crate::ops::{scale, skew, turn};
    assert_eq!(turn(&b, Turn::Right).get(29, 0), b.get(0, 0));
    assert_eq!(turn(&b, Turn::Left).get(0, 69), b.get(0, 0));
    assert!(pixels(&turn(&turn(&b, Turn::Right), Turn::Left)) == pixels(&b));
    assert!(pixels(&turn(&turn(&b, Turn::FlipV), Turn::FlipV)) == pixels(&b));
    // flat colour stays exactly flat
    let f = Bitmap::new(70, 30, [10, 20, 30, 40]);
    for to in [(35, 15), (140, 60), (33, 77), (1, 1)] {
        assert!(pixels(&scale(&f, to.0, to.1, true)).iter().all(|p| *p == [10, 20, 30, 40]));
    }
    assert_eq!(scale(&b, 140, 60, false).get(139, 59), b.get(69, 29));
    let k = skew(&b, 45.0, 0.0, WHITE);
    assert_eq!((k.w, k.h, k.get(0, 0), k.get(0, 29)), (99, 30, WHITE, b.get(0, 29)));
    // the opaque background fills what a larger canvas adds
    let mut s = State::new(10, 10, WHITE);
    s.set_canvas(20, 5, (2, 0), [7, 7, 7, 255]);
    assert_eq!((s.w, s.h, s.flat().get(0, 0), s.flat().get(5, 0), s.flat().get(19, 4)), (20, 5, [7, 7, 7, 255], WHITE, [7, 7, 7, 255]));
}

#[test]
fn painting() {
    let k = [0, 0, 0, 255];
    let mut s = State::new(60, 60, WHITE);
    shape::draw(&mut s.layer().px, Shape::Rect, &[(10.0, 10.0), (29.0, 29.0)], &Style { outline: Some(k), fill: None, width: 1.0 });
    let f = s.flat();
    assert_eq!((f.get(10, 10), f.get(29, 29), f.get(9, 10), f.get(30, 29), f.get(11, 11)), (k, k, WHITE, WHITE, WHITE));
    // the fill stays inside
    s.fill(15, 15, [0, 0, 255, 255], 0);
    let f = s.flat();
    assert_eq!((f.get(28, 28), f.get(10, 15), f.get(35, 35)), ([0, 0, 255, 255], k, WHITE));
    // a half transparent stroke over itself is one coat
    let mut s = State::new(60, 60, CLEAR);
    let l = s.layer();
    let mut t = Stroke::new(Nib::Brush, 10.0, Some([0, 0, 0, 100]), l.px.clone());
    for x in [10.0, 50.0, 10.0, 50.0] {
        t.to(&mut l.px, x, 30.0, 1.0);
    }
    t.finish(&mut l.px);
    assert_eq!((s.flat().get(30, 30), s.flat().get(50, 30)), ([0, 0, 0, 100], [0, 0, 0, 100]));
    // the eraser leaves transparency
    let l = s.layer();
    Stroke::new(Nib::Square, 4.0, None, l.px.clone()).to(&mut l.px, 30.0, 30.0, 1.0);
    assert_eq!(s.flat().get(30, 30), CLEAR);
    // a one pixel pencil line has no gaps
    let mut s = State::new(60, 60, WHITE);
    let l = s.layer();
    let mut t = Stroke::new(Nib::Pencil, 1.0, Some(k), l.px.clone());
    t.to(&mut l.px, 0.5, 0.5, 1.0);
    t.to(&mut l.px, 59.5, 20.5, 1.0);
    assert!((0..60).all(|x| (0..60).filter(|&y| l.px.get(x, y) == k).count() == 1));
}

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Temp {
        let d = std::env::temp_dir().join(format!("rusty-paint-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Temp(d)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn files_round_trip() {
    let d = Temp::new("files");
    let mut s = State::new(130, 70, CLEAR);
    s.layer().px = Bitmap::build(130, 70, |x, y| if x < 20 { CLEAR } else { [x as u8, y as u8 * 3, 90, if y < 35 { 255 } else { 128 }] });
    s.dpi = (150.0, 150.0);
    for f in files::FORMATS {
        let p = d.0.join(format!("a.{}", f.2[0]));
        std::fs::write(&p, "old").unwrap();
        files::save(&s, &p, f.0, 0.95).unwrap_or_else(|e| panic!("{}: {e}", f.1));
        let l = files::open(&p).unwrap();
        assert_eq!((l.state.w, l.state.h, l.format), (130, 70, Some(f.0)));
        assert!((l.state.dpi.0 - 150.0).abs() < 1.0 || f.0 == Format::Gif, "{f:?} {:?}", l.state.dpi);
        let (a, b) = (s.flat(), l.state.flat());
        match f.0 {
            Format::Png | Format::Tiff | Format::Ora => assert!(pixels(&a) == pixels(&b), "{f:?}"),
            Format::Bmp => assert!(pixels(&b).iter().zip(pixels(&a)).all(|(b, a)| *b == over(WHITE, a, 255))),
            Format::Gif => assert!(b.get(5, 5)[3] == 0 && b.get(60, 10)[3] == 255),
            Format::Jpeg => assert!(b.get(5, 5)[0] > 245 && l.state.layers[0].opaque),
        }
    }
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), files::FORMATS.len(), "temporary files left");
}

#[test]
fn failed_saves_keep_the_old_file() {
    let d = Temp::new("failed");
    let p = d.0.join("a.png");
    files::save(&State::new(9, 9, WHITE), &p, Format::Png, 1.0).unwrap();
    let old = std::fs::read(&p).unwrap();
    {
        // another program has it open and shares nothing
        use std::os::windows::fs::OpenOptionsExt;
        let _busy = std::fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
        assert!(files::save(&State::new(5, 5, WHITE), &p, Format::Png, 1.0).is_err());
    }
    assert_eq!(std::fs::read(&p).unwrap(), old);
    let mut perm = std::fs::metadata(&p).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&p, perm.clone()).unwrap();
    assert!(files::save(&State::new(5, 5, WHITE), &p, Format::Png, 1.0).is_err());
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&p, perm).unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), old);
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 1);
    assert!(files::save(&State::new(5, 5, WHITE), &d.0.join("no").join("a.png"), Format::Png, 1.0).is_err());
}

#[test]
fn damaged_and_huge_files() {
    let d = Temp::new("damaged");
    let p = d.0.join("a.png");
    let s = State::new(200, 200, [1, 2, 3, 255]);
    for f in files::FORMATS {
        files::save(&s, &p, f.0, 1.0).unwrap();
        let good = std::fs::read(&p).unwrap();
        for n in [0, 3, 30, good.len() / 3] {
            std::fs::write(&p, &good[..n]).unwrap();
            // some decoders show what there is; none may crash
            let r = files::open(&p);
            assert!(n > 30 || r.is_err(), "{f:?} {n}");
        }
    }
    std::fs::write(&p, "just text").unwrap();
    assert!(files::open(&p).err().unwrap().contains("isn't a picture"));
    std::fs::write(&p, b"\0\0\0\x20ftypavif\0\0\0\0avifmif1miaf").unwrap();
    assert!(files::open(&p).err().unwrap().contains("AVIF"));
    // a bitmap header that promises 60000 x 60000 pixels
    let mut h = b"BM".to_vec();
    h.extend_from_slice(&[0; 8]);
    h.extend_from_slice(&54u32.to_le_bytes());
    for v in [40u32, 60000, 60000, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
        h.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(&p, h).unwrap();
    assert!(files::open(&p).is_err());
    assert!(files::check_size(65_001, 1).is_err() && files::check_size(0, 5).is_err() && files::check_size(4000, 3000).is_ok());
}

/// A JPEG with an EXIF orientation, made from ours.
#[test]
fn exif_orientation() {
    let d = Temp::new("exif");
    let p = d.0.join("a.jpg");
    let mut s = State::new(64, 32, WHITE);
    s.layer().px.edit(Rect::new(0, 0, 16, 16), |_, _, _| [0, 0, 0, 255]);
    files::save(&s, &p, Format::Jpeg, 1.0).unwrap();
    let plain = std::fs::read(&p).unwrap();
    // where the dark corner ends up: (orientation, right, bottom)
    for (o, right, bottom) in [(1u8, false, false), (2, true, false), (3, true, true), (4, false, true), (5, false, false), (6, true, false), (7, true, true), (8, false, true)] {
        let mut app1 = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
        app1.extend_from_slice(&[o, 0, 0, 0, 0, 0, 0]);
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE1, 0, app1.len() as u8 + 2];
        j.extend_from_slice(&app1);
        j.extend_from_slice(&plain[2..]);
        std::fs::write(&p, j).unwrap();
        let s = files::open(&p).unwrap();
        assert!(s.lost.iter().any(|l| l.contains("camera")));
        let f = s.state.flat();
        assert_eq!((f.w, f.h), if o >= 5 { (32, 64) } else { (64, 32) });
        let at = f.get(if right { f.w - 5 } else { 4 }, if bottom { f.h - 5 } else { 4 });
        assert!(at[0] < 20, "orientation {o}: {at:?}");
    }
}

#[test]
fn recovery() {
    let d = Temp::new("recovery");
    let r = files::Recovery::start(&d.0).unwrap();
    let mut s = State::new(30, 30, WHITE);
    s.add_layer();
    s.paste(Bitmap::new(5, 5, [1, 2, 3, 255]), 3, 3, None);
    files::save_copy(&s, &r.target(), Some(std::path::Path::new(r"C:\x\y.png"))).unwrap();
    // still running: not offered
    assert!(files::abandoned(&d.0).is_empty());
    drop(r); // as after a crash: the lock is released, the files stay
    let f = files::abandoned(&d.0);
    assert_eq!((f.len(), f[0].from.clone()), (1, Some(PathBuf::from(r"C:\x\y.png"))));
    let l = files::open(&f[0].ora).unwrap().state;
    assert!(l.layers.len() == 2 && pixels(&l.flat()) == pixels(&s.flat()));
    files::forget(&f[0].ora);
    let r = files::Recovery::start(&d.0).unwrap();
    files::save_copy(&s, &r.target(), None).unwrap();
    r.finish();
    assert!(files::abandoned(&d.0).is_empty());
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 0);
}

// ---- the window, driven by mouse and keys ----------------------------------------------------------

use crate::gui::{App, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};
use crate::shot::Stage;
use crate::ui::{Cmd, Hit, Opt, Tool, MENUS, TOOLS};

fn ctrl(s: &mut Stage, key: char, shift: bool) {
    s.ui.key_pressed(key as usize, shift, true, false);
}
fn type_text(s: &mut Stage, t: &str) {
    t.encode_utf16().for_each(|c| s.ui.typed(c));
}
fn on(s: &Stage, pts: &[(i32, i32)]) -> Vec<(i32, i32)> {
    pts.iter().map(|p| s.at(p.0, p.1)).collect()
}

/// Ctrl+Z back to the start and Ctrl+Y to the end, comparing every state.
fn back_and_forth(s: &mut Stage, snaps: &[Snap]) {
    for want in snaps.iter().rev().skip(1) {
        ctrl(s, 'Z', false);
        s.paint();
        assert!(snap(&s.ui.ed.cur) == *want);
    }
    for want in &snaps[1..] {
        ctrl(s, 'Y', false);
        s.paint();
        assert!(snap(&s.ui.ed.cur) == *want);
    }
}

#[test]
fn every_tool_with_the_mouse() {
    let mut s = Stage::new(1240, 820);
    // grey, so that the eraser shows
    s.ui.ed = Editor::new(State::new(920, 580, [128, 128, 128, 255]), usize::MAX);
    s.paint();
    let mut snaps = vec![snap(&s.ui.ed.cur)];
    for (i, t) in TOOLS.iter().map(|t| t.0).enumerate() {
        assert!(s.click(Hit::Tool(t)));
        assert_eq!(s.ui.tool, t);
        let n = s.ui.ed.undo_steps();
        if n == snaps.len() {
            // changing the tool placed what was floating
            snaps.push(snap(&s.ui.ed.cur));
        }
        s.ui.colors[0] = [i as u8 * 9, 50, 90, 255];
        let x = 20 + i as i32 * 40;
        let p = on(&s, &[(x, 40), (x + 30, 60), (x + 60, 90)]);
        s.drag(&p);
        if t == Tool::Text {
            type_text(&mut s, "ab");
        }
        let changes = !matches!(t, Tool::Hand | Tool::Picker);
        // the two letters are one step
        assert_eq!(s.ui.ed.undo_steps(), n + changes as usize, "{t:?}");
        if changes {
            snaps.push(snap(&s.ui.ed.cur));
        }
    }
    s.ui.finish();
    if s.ui.ed.undo_steps() == snaps.len() {
        snaps.push(snap(&s.ui.ed.cur));
    }
    back_and_forth(&mut s, &snaps);
}

#[test]
fn curve_polygon_and_escape() {
    let mut s = Stage::new(1240, 820);
    s.ui.set_tool(Tool::Curve);
    s.paint();
    let mut snaps = vec![snap(&s.ui.ed.cur)];
    for d in [[(50, 50), (250, 50)], [(100, 60), (100, 150)], [(200, 60), (200, 10)]] {
        let p = on(&s, &d);
        s.drag(&p);
        snaps.push(snap(&s.ui.ed.cur));
    }
    assert!(s.ui.ed.cur.draft.is_none() && s.ui.ed.undo_steps() == 3);
    s.ui.set_tool(Tool::Polygon);
    for d in [[(300, 50), (400, 50)], [(400, 150), (400, 150)], [(300, 150), (300, 150)]] {
        let p = on(&s, &d);
        s.drag(&p);
        snaps.push(snap(&s.ui.ed.cur));
    }
    // Enter closes it
    s.ui.key_pressed(0x0D, false, false, false);
    snaps.push(snap(&s.ui.ed.cur));
    assert!(s.ui.ed.cur.draft.is_none() && s.ui.ed.cur.flat().get(300, 100) != WHITE);
    back_and_forth(&mut s, &snaps);

    // Esc and Ctrl+Z in the middle of a stroke only stop the stroke
    s.ui.set_tool(Tool::Brush);
    for esc in [true, false] {
        let (a, b) = (s.at(500, 100), s.at(600, 200));
        s.mouse(WM_LBUTTONDOWN, a.0, a.1);
        s.mouse(WM_MOUSEMOVE, b.0, b.1);
        assert!(s.ui.ed.busy() && snap(&s.ui.ed.cur) != *snaps.last().unwrap());
        if esc {
            s.ui.key_pressed(0x1B, false, false, false);
        } else {
            ctrl(&mut s, 'Z', false);
        }
        s.mouse(WM_LBUTTONUP, b.0, b.1);
        assert!(!s.ui.ed.busy() && snap(&s.ui.ed.cur) == *snaps.last().unwrap());
    }
}

#[test]
fn text_with_the_keyboard() {
    let mut s = Stage::new(1240, 820);
    s.ui.set_tool(Tool::Text);
    let p = on(&s, &[(100, 100)]);
    s.drag(&p);
    let p = on(&s, &[(100, 100)]);
    s.paint();
    s.ui.finish();
    s.drag(&p);
    type_text(&mut s, "one two");
    let t = |s: &Stage| s.ui.text_draft().map(|t| t.edit.string());
    assert_eq!(t(&s).as_deref(), Some("one two"));
    ctrl(&mut s, 'Z', false);
    assert_eq!(t(&s).as_deref(), Some("one "));
    ctrl(&mut s, 'Y', false);
    // its look can still change
    s.click(Hit::Check(Opt::Bold));
    assert!(s.ui.text_draft().unwrap().bold);
    ctrl(&mut s, 'Z', false);
    assert!(!s.ui.text_draft().unwrap().bold && !s.ui.text.bold);
    // Esc places it, undo makes it editable again
    s.ui.key_pressed(0x1B, false, false, false);
    assert!(t(&s).is_none() && pixels(&s.ui.ed.cur.flat()).iter().any(|p| *p != WHITE));
    ctrl(&mut s, 'Z', false);
    assert_eq!(t(&s).as_deref(), Some("one two"));
    // an emoji comes in two halves
    type_text(&mut s, "\u{1F600}");
    assert_eq!(t(&s).as_deref(), Some("one two\u{1F600}"));
    // an empty box leaves nothing behind
    s.ui.finish();
    let n = s.ui.ed.undo_steps();
    let p = on(&s, &[(400, 400)]);
    s.drag(&p);
    s.ui.finish();
    assert_eq!(s.ui.ed.undo_steps(), n);
}

#[test]
fn selection_layers_and_canvas_with_the_mouse() {
    let mut s = Stage::new(1240, 820);
    s.ui.ed.apply("Fill", |s| s.layer().px.edit(Rect::new(100, 100, 50, 50), |_, _, _| [0, 0, 255, 255]));
    let mut snaps = vec![snap(&s.ui.ed.start().clone())];
    s.ui.set_tool(Tool::Select);
    let step = |s: &mut Stage, snaps: &mut Vec<Snap>, d: &[(i32, i32)]| {
        s.paint();
        let p = on(s, d);
        s.drag(&p);
        snaps.push(snap(&s.ui.ed.cur));
    };
    step(&mut s, &mut snaps, &[(100, 100), (120, 120), (149, 149)]);
    assert_eq!(s.ui.ed.cur.sel.as_ref().unwrap().r, Rect::new(100, 100, 50, 50));
    step(&mut s, &mut snaps, &[(120, 120), (200, 130), (320, 220)]);
    assert_eq!((s.ui.ed.cur.flat().get(301, 201), s.ui.ed.cur.flat().get(110, 110)), ([0, 0, 255, 255], WHITE));
    // the handle at the lower right corner
    step(&mut s, &mut snaps, &[(350, 250), (360, 300), (399, 349)]);
    assert_eq!(s.ui.ed.cur.sel.as_ref().unwrap().r, Rect::new(300, 200, 100, 150));
    assert_eq!(s.ui.ed.cur.flat().get(395, 345), [0, 0, 255, 255]);
    // arrow keys: one step however often
    for _ in 0..5 {
        s.ui.key_pressed(0x27, false, false, false);
    }
    snaps.push(snap(&s.ui.ed.cur));
    assert_eq!(s.ui.ed.cur.sel.as_ref().unwrap().r.x, 305);
    s.ui.key_pressed(0x1B, false, false, false);
    snaps.push(snap(&s.ui.ed.cur));

    // layers: add two, drag the top one below, half transparent with the slider, hide
    for _ in 0..2 {
        assert!(s.click(Hit::Cmd(Cmd::AddLayer)));
        snaps.push(snap(&s.ui.ed.cur));
    }
    s.paint();
    let mid = |s: &Stage, h| {
        let r = s.ui.rect_of(h);
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    };
    let (a, b) = (mid(&s, Hit::Layer(2)), mid(&s, Hit::Layer(0)));
    s.drag(&[a, (a.0, (a.1 + b.1) / 2), b]);
    snaps.push(snap(&s.ui.ed.cur));
    assert_eq!(s.ui.ed.cur.layers.iter().map(|l| l.name.to_string()).collect::<Vec<_>>(), ["Layer 3", "Background", "Layer 2"]);
    s.paint();
    let r = s.ui.rect_of(Hit::Opacity);
    s.drag(&[(r.right - 5, r.top + 5), (r.left + 50, r.top + 5), ((r.left + r.right) / 2, r.top + 5)]);
    snaps.push(snap(&s.ui.ed.cur));
    assert!((100..156).contains(&s.ui.ed.cur.layers[0].opacity));
    assert!(s.click(Hit::Eye(1)));
    snaps.push(snap(&s.ui.ed.cur));
    assert!(!s.ui.ed.cur.layers[1].visible);

    // the canvas's lower right corner
    s.paint();
    let c = mid(&s, Hit::Edge(2));
    s.drag(&[c, (c.0 - 100, c.1 - 80)]);
    snaps.push(snap(&s.ui.ed.cur));
    assert!((s.ui.ed.cur.w - 820).abs() < 5 && (s.ui.ed.cur.h - 500).abs() < 5);
    back_and_forth(&mut s, &snaps);
}

#[test]
fn unsaved_changes_and_formats() {
    let d = Temp::new("ui");
    let mut s = Stage::new(1240, 820);
    // clean: goes on without a question
    s.ui.command(Cmd::New);
    assert!(s.ui.dialog.as_ref().unwrap().title == "New picture");
    s.ui.key_pressed(0x1B, false, false, false);
    s.ui.command(Cmd::AddLayer);
    s.ui.command(Cmd::New);
    assert!(s.ui.dialog.as_ref().unwrap().title == "Unsaved changes");
    s.ui.key_pressed(0x1B, false, false, false);
    assert!(s.ui.dialog.is_none() && s.ui.ed.cur.layers.len() == 2);
    // a JPEG of two layers: warned first, the layers stay open, and asked for at the end
    let p = d.0.join("a.jpg");
    s.ui.save_to(p.clone(), Format::Jpeg, 1);
    assert!(!p.exists() && s.ui.dialog.as_ref().unwrap().text.contains("merged into one"));
    s.click(Hit::Button(0));
    assert!(p.exists() && s.ui.dialog.is_none() && s.ui.ed.cur.layers.len() == 2 && !s.ui.ed.dirty());
    s.ui.command(Cmd::Save);
    assert!(s.ui.dialog.is_none(), "warned twice");
    s.ui.command(Cmd::New);
    assert!(s.ui.dialog.as_ref().unwrap().text.contains("without its layers"));
    s.ui.key_pressed(0x1B, false, false, false);
    // as .ora there is nothing to say
    let p = d.0.join("a.ora");
    s.ui.save_to(p.clone(), Format::Ora, 1);
    s.ui.command(Cmd::New);
    assert!(s.ui.dialog.as_ref().unwrap().title == "New picture");
    s.ui.key_pressed(0x1B, false, false, false);
    // another program changes the file
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&p, "other").unwrap();
    s.ui.command(Cmd::Invert);
    s.ui.command(Cmd::Save);
    assert!(s.ui.dialog.as_ref().unwrap().text.contains("Another program"));
    assert_eq!(std::fs::read(&p).unwrap(), b"other");
    s.click(Hit::Button(0));
    assert!(files::open(&p).is_ok() && !s.ui.ed.dirty());
    // a file that can't be opened leaves the picture as it was
    std::fs::write(d.0.join("b.png"), "text").unwrap();
    s.ui.open(d.0.join("b.png"));
    assert!(s.ui.dialog.take().unwrap().title.contains("b.png") && s.ui.path.as_ref() == Some(&p));
}

/// An icon with small PNGs, as other programs write them.
#[test]
fn icon_of_pngs() {
    let d = Temp::new("ico");
    let mut data = Vec::new();
    let mut dir = vec![0u8, 0, 1, 0, 2, 0];
    for n in [16, 48] {
        let p = d.0.join("x.png");
        files::save(&State::new(n, n, [n as u8, 2, 3, 255]), &p, Format::Png, 1.0).unwrap();
        let png = std::fs::read(&p).unwrap();
        dir.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        dir.extend((png.len() as u32).to_le_bytes());
        dir.extend((38 + data.len() as u32).to_le_bytes());
        data.extend(png);
    }
    let p = d.0.join("x.ico");
    std::fs::write(&p, [&dir[..], &data[..]].concat()).unwrap();
    let l = files::open(&p).unwrap();
    assert_eq!((l.state.w, l.state.flat().get(5, 5), l.lost.len()), (48, [48, 2, 3, 255], 1));
    // cut short: a message, not a crash
    for n in [5, 20, 60, 300] {
        std::fs::write(&p, &[&dir[..], &data[..]].concat()[..n.min(dir.len() + data.len() - 1)]).unwrap();
        let _ = files::open(&p);
    }
}

/// Random clicks, drags, keys and commands: nothing may crash, and undoing everything leads back
/// to an empty picture.
#[test]
fn monkey() {
    for seed in 1..=6u64 {
        let mut r = Rng(seed * 0xDEAD_BEEF_1234_5677);
        let mut s = Stage::new(1000, 640);
        s.ui.ed = Editor::new(State::new(300, 200, WHITE), usize::MAX);
        for _ in 0..250 {
            match r.range(0, 12) {
                0..=4 => {
                    let n = r.range(1, 6);
                    let all = r.range(0, 3) == 0;
                    let p: Vec<(i32, i32)> = (0..n).map(|_| if all { (r.range(0, 1000), r.range(0, 640)) } else { (r.range(0, 750), r.range(100, 620)) }).collect();
                    s.drag(&p);
                }
                5 => {
                    // any clickable part
                    s.paint();
                    let i = r.range(0, s.ui.hits.len() as i32) as usize;
                    let h = s.ui.hits[i].1;
                    s.click(h);
                }
                6 => {
                    let k = [0x1B, 0x0D, 0x2E, 0x08, 0x09, 0x20, 0x25, 0x26, 0x27, 0x28, 0x24, 0x23, 0x71, 0x79][r.range(0, 14) as usize];
                    s.ui.key_pressed(k, r.yes(), false, false);
                }
                7 => {
                    let k = b"ZYXCAWEJMIBGRL0"[r.range(0, 15) as usize];
                    s.ui.key_pressed(k as usize, r.yes(), true, false);
                }
                8 => type_text(&mut s, ["a", "7", " ", "Ab c", "-3", "\r", "\u{8}"][r.range(0, 7) as usize]),
                9 => {
                    let rows = MENUS[r.range(1, 5) as usize].1;
                    if let Some(c) = rows[r.range(0, rows.len() as i32) as usize] {
                        s.ui.command(c.0);
                    }
                }
                10 => {
                    let t = TOOLS[r.range(0, TOOLS.len() as i32) as usize].0;
                    s.click(Hit::Tool(t));
                }
                _ => {
                    let (x, y) = (r.range(0, 1000) as isize, r.range(0, 640) as isize);
                    let msg = [WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_LBUTTONUP, 0x204, 0x205, 0x215, 0x207, 0x208, 0x20A][r.range(0, 9) as usize];
                    s.ui.message(0, msg, if msg == 0x20A { (120 << 16) | 8 } else { 0 }, x | y << 16);
                }
            }
            // keep it quick
            if s.ui.ed.cur.w > 1500 || s.ui.ed.cur.h > 1500 {
                s.ui.ed.undo();
            }
            s.paint();
        }
        s.ui.ed.cancel();
        while s.ui.ed.undo() {}
        let c = &s.ui.ed.cur;
        assert!(c.layers.len() == 1 && c.sel.is_none(), "seed {seed}");
        let p = pixels(&c.flat());
        assert!(p.iter().all(|q| *q == p[0]) && (p[0] == WHITE || p[0] == CLEAR), "seed {seed}");
    }
}

/// Times on a large photo: cargo test --release bench -- --ignored --nocapture
#[test]
#[ignore]
fn bench_large() {
    let time = |name: &str, f: &mut dyn FnMut()| {
        let t = std::time::Instant::now();
        f();
        println!("{name}: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    };
    let mut s = Stage::new(1900, 1000);
    let mut st = State::new(8000, 6000, WHITE);
    st.layer().px = Bitmap::build(8000, 6000, |x, y| [x as u8, y as u8, (x * y >> 9) as u8, 255]);
    s.ui.ed = Editor::new(st, usize::MAX);
    time("first paint", &mut || drop(s.paint()));
    s.ui.view.fit(&s.ui.ed.cur);
    time("paint fitted", &mut || drop(s.paint()));
    time("paint again", &mut || drop(s.paint()));
    time("add layer", &mut || s.ui.command(Cmd::AddLayer));
    time("paint", &mut || drop(s.paint()));
    s.ui.sizes[1] = 100;
    s.ui.set_tool(Tool::Brush);
    let p = on(&s, &[(1000, 1000), (3000, 2000), (5000, 1500), (7000, 5000)]);
    time("stroke", &mut || s.drag(&p));
    time("paint", &mut || drop(s.paint()));
    time("opacity 50%", &mut || s.ui.ed.apply("x", |s| s.layer().opacity = 128));
    time("paint", &mut || drop(s.paint()));
    time("undo", &mut || assert!(s.ui.ed.undo()));
    time("fill", &mut || s.ui.ed.apply("x", |s| s.fill(10, 10, [1, 2, 3, 255], 0)));
    time("rotate", &mut || s.ui.command(Cmd::TurnRight));
    time("resize to half", &mut || s.ui.ed.apply("x", |s| s.resize(3000, 4000, true, WHITE, None)));
    println!("history {} MB", s.ui.ed.held() >> 20);
    let d = Temp::new("bench");
    let st = s.ui.ed.cur.clone();
    time("save ora", &mut || assert!(files::save(&st, &d.0.join("a.ora"), Format::Ora, 1.0).is_ok()));
    time("open ora", &mut || drop(files::open(&d.0.join("a.ora")).unwrap()));
}
