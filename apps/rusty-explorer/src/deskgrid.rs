//! Where desktop icons go: the icon grid, the saved positions file, and placement for the three
//! arrangements (auto arrange; free placement on the grid; free placement anywhere). No Win32
//! calls here, so it is unit-tested; desktop.rs supplies the work areas and draws.
//!
//! Positions are saved in 96-DPI units relative to the top-left corner of the primary monitor's
//! work area, so they survive DPI changes and a taskbar moving to the left or top.
use crate::sys::RECT;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug)]
pub struct Grid {
    /// Top-left of cell (0, 0), in desktop window coordinates.
    pub ox: i32,
    pub oy: i32,
    /// Distance between cells.
    pub px: i32,
    pub py: i32,
    /// Size of an icon's rectangle.
    pub w: i32,
    pub h: i32,
    pub dpi: u32,
}

pub type Cell = (i32, i32);

fn rcw(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

fn div_round(a: i32, b: i32) -> i32 {
    (a as f64 / b.max(1) as f64).round() as i32
}

fn div_ceil(a: i32, b: i32) -> i32 {
    (a as f64 / b.max(1) as f64).ceil() as i32
}

impl Grid {
    pub fn cell(&self, c: Cell) -> RECT {
        rcw(self.ox + c.0 * self.px, self.oy + c.1 * self.py, self.w, self.h)
    }
    /// The cell whose rectangle starts nearest to (x, y).
    pub fn nearest(&self, x: i32, y: i32) -> Cell {
        (div_round(x - self.ox, self.px), div_round(y - self.oy, self.py))
    }
    pub fn to_logical(&self, x: i32, y: i32) -> (i32, i32) {
        let f = |v: i32| (v as f64 * 96.0 / self.dpi.max(1) as f64).round() as i32;
        (f(x - self.ox), f(y - self.oy))
    }
    pub fn from_logical(&self, lx: i32, ly: i32) -> (i32, i32) {
        let f = |v: i32| (v as f64 * self.dpi.max(1) as f64 / 96.0).round() as i32;
        (self.ox + f(lx), self.oy + f(ly))
    }
}

fn fits(areas: &[RECT], r: &RECT) -> bool {
    areas.iter().any(|a| r.left >= a.left && r.top >= a.top && r.right <= a.right && r.bottom <= a.bottom)
}

fn center_inside(areas: &[RECT], r: &RECT) -> bool {
    let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    areas.iter().any(|a| x >= a.left && x < a.right && y >= a.top && y < a.bottom)
}

/// Whole cells of each work area (the first one is the primary), column by column from the top
/// left, like Windows fills the desktop.
fn cells_in_order(g: &Grid, areas: &[RECT]) -> Vec<Cell> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for a in areas {
        let (c0, r0) = (div_ceil(a.left - g.ox, g.px), div_ceil(a.top - g.oy, g.py));
        let mut c = c0;
        while g.cell((c, r0)).right <= a.right {
            let mut r = r0;
            while g.cell((c, r)).bottom <= a.bottom {
                if seen.insert((c, r)) {
                    out.push((c, r));
                }
                r += 1;
            }
            if r == r0 {
                break; // area too short for even one row
            }
            c += 1;
        }
    }
    out
}

/// Auto arrange: icon `i` goes in the i-th cell. Past the last cell on screen, columns continue to
/// the right of the primary area (as before free placement existed).
pub fn auto(n: usize, g: &Grid, areas: &[RECT]) -> Vec<RECT> {
    let primary = areas.first().copied().unwrap_or_default();
    let cells: Vec<Cell> = cells_in_order(g, &areas[..areas.len().min(1)]);
    let rows = ((primary.bottom - g.oy) / g.py.max(1)).max(1);
    (0..n)
        .map(|i| match cells.get(i) {
            Some(&c) => g.cell(c),
            None => {
                let k = i as i32;
                g.cell((k / rows, k % rows))
            }
        })
        .collect()
}

/// The free cell nearest to `want` that lies wholly inside a work area.
pub fn nearest_free(g: &Grid, areas: &[RECT], taken: &HashSet<Cell>, want: Cell) -> Option<Cell> {
    for d in 0i32..400 {
        let mut best: Option<(i64, Cell)> = None;
        for dc in -d..=d {
            for dr in -d..=d {
                if dc.abs().max(dr.abs()) != d {
                    continue;
                }
                let c = (want.0 + dc, want.1 + dr);
                if taken.contains(&c) || !fits(areas, &g.cell(c)) {
                    continue;
                }
                let dist = (dc as i64).pow(2) * g.px as i64 * g.px as i64 + (dr as i64).pow(2) * g.py as i64 * g.py as i64;
                if best.is_none_or(|b| dist < b.0) {
                    best = Some((dist, c));
                }
            }
        }
        if let Some((_, c)) = best {
            return Some(c);
        }
    }
    None
}

/// Free placement. Icons with a saved position go there (snapped to the grid when `snap`); a
/// position that is off every screen, or a grid cell another icon already took, moves to the
/// nearest free cell; icons without one take the first free cells in column order.
pub fn free(keys: &[String], saved: &HashMap<String, (i32, i32)>, g: &Grid, areas: &[RECT], snap: bool) -> Vec<RECT> {
    let mut out: Vec<Option<RECT>> = vec![None; keys.len()];
    let mut taken: HashSet<Cell> = HashSet::new();
    for (i, k) in keys.iter().enumerate() {
        let Some(&(lx, ly)) = saved.get(k) else { continue };
        let (x, y) = g.from_logical(lx, ly);
        if snap {
            let c = g.nearest(x, y);
            if !fits(areas, &g.cell(c)) && !center_inside(areas, &g.cell(c)) {
                continue; // that screen is gone: place it like a new icon
            }
            if let Some(c) = nearest_free(g, areas, &taken, c) {
                taken.insert(c);
                out[i] = Some(g.cell(c));
            }
        } else {
            let r = rcw(x, y, g.w, g.h);
            if center_inside(areas, &r) {
                taken.insert(g.nearest(x, y));
                out[i] = Some(r);
            }
        }
    }
    let mut order = cells_in_order(g, areas).into_iter().filter(|c| !taken.contains(c));
    out.into_iter()
        .map(|r| r.unwrap_or_else(|| order.next().map(|c| g.cell(c)).unwrap_or_else(|| g.cell((0, 0)))))
        .collect()
}

/// Dropping the icons `moving` after dragging them by (dx, dy). Returns the new rectangle of each
/// icon that moves; one dropped off every screen stays where it was.
pub fn drop(rects: &[RECT], moving: &[usize], dx: i32, dy: i32, g: &Grid, areas: &[RECT], snap: bool) -> Vec<(usize, RECT)> {
    let mut taken: HashSet<Cell> = rects.iter().enumerate().filter(|(i, _)| !moving.contains(i)).map(|(_, r)| g.nearest(r.left, r.top)).collect();
    // nearest the cursor first, so the icon under it gets the cell under it
    let mut order: Vec<usize> = moving.to_vec();
    order.sort_by_key(|&i| (rects[i].left.abs_diff(rects[moving[0]].left) as u64).pow(2) + (rects[i].top.abs_diff(rects[moving[0]].top) as u64).pow(2));
    let mut out = Vec::new();
    for i in order {
        let Some(r) = rects.get(i) else { continue };
        let t = rcw(r.left + dx, r.top + dy, g.w, g.h);
        if !center_inside(areas, &t) {
            continue;
        }
        if snap {
            if let Some(c) = nearest_free(g, areas, &taken, g.nearest(t.left, t.top)) {
                taken.insert(c);
                out.push((i, g.cell(c)));
            }
        } else {
            out.push((i, t));
        }
    }
    out
}

/// Nearest icon from `from` in an arrow-key direction (dx, dy each -1, 0 or 1).
pub fn neighbour(rects: &[RECT], from: usize, dx: i32, dy: i32) -> Option<usize> {
    let c = |r: &RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (fx, fy) = c(rects.get(from)?);
    rects
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != from)
        .filter_map(|(i, r)| {
            let (x, y) = c(r);
            let (along, across) = if dx != 0 { ((x - fx) * dx, (y - fy).abs()) } else { ((y - fy) * dy, (x - fx).abs()) };
            (along > 0).then_some((along as i64 + 2 * across as i64, i))
        })
        .min()
        .map(|(_, i)| i)
}

/// `key=x,y` per line. Keys are file names (lower case), which may contain '=', so the value is
/// what follows the last '='.
pub fn parse(text: &str) -> HashMap<String, (i32, i32)> {
    let mut m = HashMap::new();
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.rsplit_once('=') else { continue };
        let Some((x, y)) = v.split_once(',') else { continue };
        if let (Ok(x), Ok(y)) = (x.trim().parse(), y.trim().parse()) {
            if !k.is_empty() {
                m.insert(k.to_string(), (x, y));
            }
        }
    }
    m
}

pub fn format(m: &HashMap<String, (i32, i32)>) -> String {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    let mut s = String::from("# Rusty Explorer desktop icon positions (96-DPI units from the top left of the main screen's work area)\n");
    for k in keys {
        let (x, y) = m[k];
        s += &format!("{k}={x},{y}\n");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(dpi: u32) -> Grid {
        let s = |v: i32| v * dpi as i32 / 96;
        Grid { ox: s(6), oy: s(6), px: s(88), py: s(96), w: s(86), h: s(92), dpi }
    }
    const SCREEN: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };

    #[test]
    fn logical_round_trip_is_stable() {
        for dpi in [96, 120, 144, 168, 192] {
            let g = grid(dpi);
            for v in -300..300 {
                let (x, y) = g.from_logical(v, v * 3);
                assert_eq!(g.to_logical(x, y), (v, v * 3), "dpi {dpi} v {v}");
            }
        }
    }

    #[test]
    fn auto_fills_columns() {
        let g = grid(96);
        let r = auto(12, &g, &[SCREEN]);
        assert_eq!(r[0], g.cell((0, 0)));
        assert_eq!(r[1], g.cell((0, 1)));
        // 1032 tall: rows 0..=9 fit (6 + 10 * 96 = 966 + 92 <= 1032... row 10 bottom = 6+960+92 = 1058 > 1032)
        assert_eq!(r[10], g.cell((1, 0)));
        assert!(r.iter().all(|x| x.bottom <= SCREEN.bottom));
    }

    #[test]
    fn free_uses_saved_and_fills_gaps() {
        let g = grid(96);
        let keys: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let mut saved = HashMap::new();
        saved.insert("b".to_string(), (88 * 5, 96 * 2)); // cell (5, 2)
        saved.insert("c".to_string(), (0, 0)); // cell (0, 0)
        let r = free(&keys, &saved, &g, &[SCREEN], true);
        assert_eq!(r[1], g.cell((5, 2)));
        assert_eq!(r[2], g.cell((0, 0)));
        assert_eq!(r[0], g.cell((0, 1)), "new icon takes the first free cell");
    }

    #[test]
    fn free_snaps_and_resolves_collisions() {
        let g = grid(96);
        let keys: Vec<String> = ["a", "b"].iter().map(|s| s.to_string()).collect();
        let mut saved = HashMap::new();
        saved.insert("a".to_string(), (300, 300));
        saved.insert("b".to_string(), (305, 305)); // same nearest cell
        let r = free(&keys, &saved, &g, &[SCREEN], true);
        assert_ne!(r[0], r[1]);
        assert_eq!(r[0], g.cell(g.nearest(306, 306)));
        // without the grid both keep their exact spots
        let r = free(&keys, &saved, &g, &[SCREEN], false);
        assert_eq!((r[0].left, r[0].top), (306, 306));
        assert_eq!((r[1].left, r[1].top), (311, 311));
    }

    #[test]
    fn free_rescues_offscreen_icons() {
        let g = grid(96);
        let keys = vec!["a".to_string()];
        let mut saved = HashMap::new();
        saved.insert("a".to_string(), (5000, 100)); // a monitor that is gone
        for snap in [true, false] {
            let r = free(&keys, &saved, &g, &[SCREEN], snap);
            assert_eq!(r[0], g.cell((0, 0)));
        }
    }

    #[test]
    fn drop_moves_group_and_avoids_others() {
        let g = grid(96);
        let rects = vec![g.cell((0, 0)), g.cell((0, 1)), g.cell((3, 0))];
        // drag icons 0 and 1 three cells right: icon 0 lands on (3,0), which icon 2 holds
        let moved = drop(&rects, &[0, 1], 3 * 88, 0, &g, &[SCREEN], true);
        let m: HashMap<usize, RECT> = moved.into_iter().collect();
        assert_eq!(m[&1], g.cell((3, 1)));
        assert_ne!(m[&0], g.cell((3, 0)));
        assert_ne!(m[&0], m[&1]);
        // free placement keeps the exact offset
        let moved = drop(&rects, &[0], 10, 7, &g, &[SCREEN], false);
        assert_eq!(moved, vec![(0, rcw(16, 13, 86, 92))]);
        // dropped off screen: stays
        assert!(drop(&rects, &[0], 5000, 0, &g, &[SCREEN], true).is_empty());
    }

    #[test]
    fn arrow_neighbours() {
        let g = grid(96);
        let rects = vec![g.cell((0, 0)), g.cell((0, 1)), g.cell((1, 0)), g.cell((4, 4))];
        assert_eq!(neighbour(&rects, 0, 0, 1), Some(1));
        assert_eq!(neighbour(&rects, 0, 1, 0), Some(2));
        assert_eq!(neighbour(&rects, 0, -1, 0), None);
        assert_eq!(neighbour(&rects, 1, 0, -1), Some(0));
    }

    #[test]
    fn positions_file() {
        let mut m = HashMap::new();
        m.insert("a=b.txt".to_string(), (10, -4));
        m.insert("::recycle".to_string(), (0, 96));
        let back = parse(&format(&m));
        assert_eq!(back, m);
        assert!(parse("junk\n=1,2\nx=1\ny=a,b\n").is_empty());
    }
}
