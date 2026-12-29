//! Where desktop icons go: a grid on each screen, with the measures of Windows Explorer's, and placement for the
//! three arrangements (auto arrange; free placement on the grid; free placement anywhere). No Win32 calls here;
//! desktop.rs supplies the work areas and draws, deskreg.rs keeps the places.
use crate::sys::RECT;
use std::collections::{HashMap, HashSet};

/// The place of an icon as Explorer has it: in columns and rows from the top left of a screen's work area; not whole
/// numbers when icons aren't aligned to the grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub screen: usize,
    pub col: f32,
    pub row: f32,
}

/// Screen, column and row.
pub type Cell = (usize, i32, i32);

/// The work area of a screen and its cells.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub rect: RECT,
    pub px: i32,
    pub py: i32,
    pub cols: i32,
    pub rows: i32,
}
impl Area {
    /// `cell`: the measures by the rules. `known`: how many columns and rows Explorer had there, which settles what
    /// rounding leaves open.
    pub fn new(rect: RECT, cell: (i32, i32), known: Option<(u32, u32)>) -> Area {
        let one = |len: i32, guess: i32, known: Option<u32>| {
            let guess = guess.max(1);
            let n = (len / guess).max(1);
            let Some(k) = known.map(|k| k as i32).filter(|&k| k > 0 && k != n) else { return (guess, n) };
            // the largest cell that gives as many; one of another size means that the screen changed
            let exact = len / k;
            if exact > 0 && (exact - guess).abs() * 100 <= guess * 15 {
                (exact, k)
            } else {
                (guess, n)
            }
        };
        let (px, cols) = one(rect.right - rect.left, cell.0, known.map(|k| k.0));
        let (py, rows) = one(rect.bottom - rect.top, cell.1, known.map(|k| k.1));
        Area { rect, px, py, cols, rows }
    }
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.rect.left && x < self.rect.right && y >= self.rect.top && y < self.rect.bottom
    }
    fn at(&self, col: f32, row: f32) -> RECT {
        let (x, y) = (self.rect.left + (col * self.px as f32).round() as i32, self.rect.top + (row * self.py as f32).round() as i32);
        // a line between one and the next
        RECT { left: x, top: y, right: x + self.px - 1, bottom: y + self.py - 2 }
    }
}

/// The areas, the primary screen's first. There is always one.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub areas: Vec<Area>,
}

impl Grid {
    pub fn cell(&self, c: Cell) -> RECT {
        self.areas[c.0].at(c.1 as f32, c.2 as f32)
    }
    /// The area with the middle of an icon at (x, y), or None when it is off every screen.
    fn area_of(&self, x: i32, y: i32) -> Option<usize> {
        self.areas.iter().position(|a| a.contains(x + a.px / 2, y + a.py / 2))
    }
    fn near(&self, a: usize, x: i32, y: i32) -> Cell {
        let v = &self.areas[a];
        let n = |d: i32, p: i32, max: i32| ((d as f64 / p as f64).round() as i32).clamp(0, (max - 1).max(0));
        (a, n(x - v.rect.left, v.px, v.cols), n(y - v.rect.top, v.py, v.rows))
    }
    /// The cell nearest to an icon at (x, y).
    pub fn nearest(&self, x: i32, y: i32) -> Cell {
        self.near(self.area_of(x, y).unwrap_or(0), x, y)
    }
    pub fn place(&self, x: i32, y: i32) -> Place {
        let screen = self.area_of(x, y).unwrap_or(0);
        let a = &self.areas[screen];
        Place { screen, col: (x - a.rect.left) as f32 / a.px as f32, row: (y - a.rect.top) as f32 / a.py as f32 }
    }
    /// Every cell, column by column from the top left, the primary screen first, like Windows fills the desktop.
    fn cells(&self) -> impl Iterator<Item = Cell> + '_ {
        self.areas.iter().enumerate().flat_map(|(i, a)| (0..a.cols).flat_map(move |c| (0..a.rows).map(move |r| (i, c, r))))
    }
}

/// Auto arrange: icon `i` goes in the i-th cell. Past the last cell on screen, columns continue to the right of the
/// primary area.
pub fn auto(n: usize, g: &Grid) -> Vec<RECT> {
    let rows = g.areas[0].rows.max(1) as usize;
    (0..n).map(|i| g.cell((0, (i / rows) as i32, (i % rows) as i32))).collect()
}

/// The free cell nearest to an icon at (x, y).
pub fn nearest_free(g: &Grid, taken: &HashSet<Cell>, x: i32, y: i32) -> Option<Cell> {
    g.cells().filter(|c| !taken.contains(c)).min_by_key(|&c| {
        let r = g.cell(c);
        ((r.left - x) as i64).pow(2) + ((r.top - y) as i64).pow(2)
    })
}

/// Free placement. Icons with a place go there (to the grid when `snap`); one whose cell is taken or isn't there any
/// more goes to the nearest free cell; icons without a place take the first free cells in column order.
pub fn free(keys: &[String], places: &HashMap<String, Place>, g: &Grid, snap: bool) -> Vec<RECT> {
    let mut out: Vec<Option<RECT>> = vec![None; keys.len()];
    let mut taken: HashSet<Cell> = HashSet::new();
    for (i, k) in keys.iter().enumerate() {
        let Some(p) = places.get(k) else { continue };
        let Some(a) = g.areas.get(p.screen) else { continue };
        let r = a.at(p.col, p.row);
        let c = g.near(p.screen, r.left, r.top);
        if !snap && a.contains((r.left + r.right) / 2, (r.top + r.bottom) / 2) {
            taken.insert(c);
            out[i] = Some(r);
        } else if !taken.contains(&c) {
            taken.insert(c);
            out[i] = Some(g.cell(c));
        } else if let Some(c) = nearest_free(g, &taken, r.left, r.top) {
            taken.insert(c);
            out[i] = Some(g.cell(c));
        }
    }
    let mut order = g.cells().filter(|c| !taken.contains(c));
    out.into_iter().map(|r| r.unwrap_or_else(|| g.cell(order.next().unwrap_or((0, 0, 0))))).collect()
}

/// Dropping the icons `moving` after dragging them by (dx, dy). Returns the new rectangle of each icon that moves;
/// one dropped off every screen stays where it was.
pub fn drop(rects: &[RECT], moving: &[usize], dx: i32, dy: i32, g: &Grid, snap: bool) -> Vec<(usize, RECT)> {
    let mut taken: HashSet<Cell> = rects.iter().enumerate().filter(|(i, _)| !moving.contains(i)).map(|(_, r)| g.nearest(r.left, r.top)).collect();
    let mut out = Vec::new();
    for &i in moving {
        let Some(r) = rects.get(i) else { continue };
        let (x, y) = (r.left + dx, r.top + dy);
        let Some(a) = g.area_of(x, y) else { continue };
        if !snap {
            // (the size of the cells there)
            let a = &g.areas[a];
            out.push((i, RECT { left: x, top: y, right: x + a.px - 1, bottom: y + a.py - 2 }));
        } else if let Some(c) = nearest_free(g, &taken, x, y) {
            taken.insert(c);
            out.push((i, g.cell(c)));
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

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT { left: 0, top: 0, right: 3440, bottom: 1392 };
    fn grid() -> Grid {
        Grid { areas: vec![Area::new(SCREEN, (75, 98), Some((45, 14)))] }
    }

    #[test]
    fn same_measures_as_explorer() {
        let g = grid();
        assert_eq!((g.areas[0].px, g.areas[0].py, g.areas[0].cols, g.areas[0].rows), (75, 98, 45, 14));
        assert_eq!((g.cell((0, 44, 13)).left, g.cell((0, 44, 13)).top), (3300, 1274));
        // one row more than by the rules: a bit lower cells
        let a = Area::new(RECT { bottom: 1370, ..SCREEN }, (75, 98), Some((45, 14)));
        assert_eq!((a.py, a.rows), (97, 14));
    }

    #[test]
    fn free_uses_places_and_fills_gaps() {
        let g = grid();
        let keys: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let at = |col: f32, row: f32| Place { screen: 0, col, row };
        let places = HashMap::from([("b".to_string(), at(5.0, 2.0)), ("c".to_string(), at(0.0, 0.0)), ("d".to_string(), at(5.0, 2.0))]);
        let r = free(&keys, &places, &g, true);
        assert_eq!(r[1], g.cell((0, 5, 2)));
        assert_eq!(r[2], g.cell((0, 0, 0)));
        assert_eq!(r[0], g.cell((0, 0, 1)));
        assert_ne!(r[3], r[1]);
    }

    #[test]
    fn drop_avoids_others() {
        let g = grid();
        let rects = vec![g.cell((0, 0, 0)), g.cell((0, 3, 0))];
        assert_ne!(drop(&rects, &[0], 225, 0, &g, true)[0].1, rects[1]);
        assert!(drop(&rects, &[0], 9000, 0, &g, true).is_empty());
    }
}
