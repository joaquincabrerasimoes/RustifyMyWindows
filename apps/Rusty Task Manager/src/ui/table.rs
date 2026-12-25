//! Generic virtualised tree/table widget: sortable, resizable & selectable columns, heat-map
//! cells, expandable groups, checkboxes. Only visible rows are drawn.
use super::gfx::*;
use super::theme::Theme;
use crate::ffi::*;
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct ColDef {
    pub id: u16,
    pub title: &'static str,
    pub width: i32,
    pub right: bool,
    pub numeric: bool,
    pub heat: bool,
    pub default_on: bool,
}

pub const fn col(id: u16, title: &'static str, width: i32, right: bool, numeric: bool, heat: bool, default_on: bool) -> ColDef {
    ColDef { id, title, width, right, numeric, heat, default_on }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowKind {
    Section,
    Normal,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowStyle {
    Normal,
    Dim,
    Accent,
    Warn,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub key: u64,
    pub depth: u8,
    pub kind: RowKind,
    pub expandable: bool,
    pub expanded: bool,
    pub icon: isize,
    pub cells: Vec<String>,
    pub sort: Vec<f64>,
    pub heat: Vec<f32>,
    pub style: RowStyle,
    pub pids: Vec<u32>,
    pub data: usize,
    pub has_check: bool,
}

impl Row {
    pub fn new(key: u64, ncols: usize) -> Row {
        Row {
            key,
            depth: 0,
            kind: RowKind::Normal,
            expandable: false,
            expanded: false,
            icon: 0,
            cells: vec![String::new(); ncols],
            sort: vec![0.0; ncols],
            heat: vec![-1.0; ncols],
            style: RowStyle::Normal,
            pids: Vec::new(),
            data: 0,
            has_check: false,
        }
    }
    pub fn set(&mut self, c: usize, text: impl Into<String>, sort: f64) {
        self.cells[c] = text.into();
        self.sort[c] = sort;
    }
    pub fn txt(&mut self, c: usize, text: impl Into<String>) {
        self.cells[c] = text.into();
    }
}

pub struct Node {
    pub row: Row,
    pub children: Vec<Node>,
}

impl Node {
    pub fn leaf(row: Row) -> Node {
        Node { row, children: Vec::new() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drag {
    None,
    Resize { col: usize, start_x: i32, start_w: i32 },
    VThumb { start_y: i32, start_scroll: i32 },
    HThumb { start_x: i32, start_scroll: i32 },
}

pub struct Table {
    pub cols: Vec<ColDef>,
    pub visible: Vec<usize>,
    pub widths: Vec<i32>,
    pub sort_col: Option<usize>,
    pub sort_desc: bool,
    pub scroll: i32,
    pub hscroll: i32,
    pub selected: Option<u64>,
    pub toggled: HashSet<u64>,
    pub default_expanded: bool,
    pub checked: HashSet<u64>,
    pub checks: bool,
    pub rows: Vec<Row>,
    pub totals: Vec<String>,
    pub tall_header: bool,
    pub tree_lines: bool,
    pub drag: Drag,
    // layout of last paint
    pub body: Rect,
    pub header: Rect,
    pub row_h: i32,
    pub vbar: Rect,
    pub vthumb: Rect,
    pub hbar: Rect,
    pub hthumb: Rect,
    pub content_w: i32,
    pub empty_text: &'static str,
    pub checked_first: bool,
}

impl Table {
    pub fn new(cols: Vec<ColDef>) -> Table {
        let visible = (0..cols.len()).filter(|&i| cols[i].default_on).collect();
        let widths = cols.iter().map(|c| c.width).collect();
        let n = cols.len();
        Table {
            cols,
            visible,
            widths,
            sort_col: None,
            sort_desc: false,
            scroll: 0,
            hscroll: 0,
            selected: None,
            toggled: HashSet::new(),
            default_expanded: false,
            checked: HashSet::new(),
            checks: false,
            rows: Vec::new(),
            totals: vec![String::new(); n],
            tall_header: false,
            tree_lines: false,
            drag: Drag::None,
            body: Rect::default(),
            header: Rect::default(),
            row_h: 24,
            vbar: Rect::default(),
            vthumb: Rect::default(),
            hbar: Rect::default(),
            hthumb: Rect::default(),
            content_w: 0,
            empty_text: "",
            checked_first: false,
        }
    }

    pub fn col_index(&self, id: u16) -> Option<usize> {
        self.cols.iter().position(|c| c.id == id)
    }

    pub fn is_expanded(&self, key: u64) -> bool {
        self.default_expanded ^ self.toggled.contains(&key)
    }

    pub fn toggle(&mut self, key: u64) {
        if !self.toggled.remove(&key) {
            self.toggled.insert(key);
        }
    }

    pub fn set_sort(&mut self, c: usize) {
        if self.sort_col == Some(c) {
            if self.sort_desc == self.cols[c].numeric {
                self.sort_desc = !self.sort_desc;
            } else {
                self.sort_col = None;
                self.sort_desc = false;
                return;
            }
        } else {
            self.sort_col = Some(c);
            self.sort_desc = self.cols[c].numeric;
        }
    }

    fn cmp(&self, a: &Row, b: &Row) -> std::cmp::Ordering {
        if self.checked_first {
            let ca = self.checked.contains(&a.key);
            let cb = self.checked.contains(&b.key);
            if ca != cb {
                return cb.cmp(&ca);
            }
        }
        let Some(c) = self.sort_col else { return std::cmp::Ordering::Equal };
        let o = if self.cols[c].numeric {
            // total_cmp: a NaN must not compare "equal" to everything (sort_by panics on that)
            let (x, y) = (a.sort.get(c).copied().unwrap_or(0.0), b.sort.get(c).copied().unwrap_or(0.0));
            let (x, y) = (if x.is_nan() { f64::NEG_INFINITY } else { x }, if y.is_nan() { f64::NEG_INFINITY } else { y });
            x.total_cmp(&y)
        } else {
            let (x, y) = (a.cells.get(c).map(|s| s.as_str()).unwrap_or(""), b.cells.get(c).map(|s| s.as_str()).unwrap_or(""));
            let o = x.bytes().map(|b| b.to_ascii_lowercase()).cmp(y.bytes().map(|b| b.to_ascii_lowercase()));
            o
        };
        if self.sort_desc {
            o.reverse()
        } else {
            o
        }
    }

    fn sort_nodes(&self, nodes: &mut [Node]) {
        if self.sort_col.is_some() || self.checked_first {
            // Section headers stay where they are; only the runs of rows between them are sorted.
            // (Treating a section as "equal" to every row is not a total order, and sort_by
            // panics when it detects that.)
            let mut start = 0;
            while start < nodes.len() {
                if nodes[start].row.kind == RowKind::Section {
                    start += 1;
                    continue;
                }
                let end = nodes[start..].iter().position(|n| n.row.kind == RowKind::Section).map(|i| start + i).unwrap_or(nodes.len());
                nodes[start..end].sort_by(|a, b| self.cmp(&a.row, &b.row));
                start = end;
            }
        }
        for n in nodes.iter_mut() {
            if !n.children.is_empty() {
                self.sort_nodes(&mut n.children);
            }
        }
    }

    /// Replace the model; sorts siblings and flattens according to expansion state.
    pub fn set_nodes(&mut self, mut nodes: Vec<Node>) {
        self.sort_nodes(&mut nodes);
        let mut rows = Vec::with_capacity(self.rows.len().max(64));
        fn flatten(t: &Table, nodes: Vec<Node>, out: &mut Vec<Row>) {
            for mut n in nodes {
                let section = n.row.kind == RowKind::Section;
                let exp = section || t.is_expanded(n.row.key);
                n.row.expandable = !section && !n.children.is_empty();
                n.row.expanded = exp && n.row.expandable;
                out.push(n.row);
                if exp {
                    flatten(t, n.children, out);
                }
            }
        }
        flatten(self, nodes, &mut rows);
        self.rows = rows;
        let max = (self.rows.len() as i32 - 1).max(0);
        self.scroll = self.scroll.clamp(0, max);
    }

    pub fn selected_row(&self) -> Option<&Row> {
        let k = self.selected?;
        self.rows.iter().find(|r| r.key == k)
    }

    pub fn visible_rows(&self) -> i32 {
        if self.row_h <= 0 {
            return 1;
        }
        (self.body.h() / self.row_h).max(1)
    }

    pub fn ensure_visible(&mut self, idx: usize) {
        let idx = idx as i32;
        let vis = self.visible_rows();
        if idx < self.scroll {
            self.scroll = idx;
        } else if idx >= self.scroll + vis {
            self.scroll = idx - vis + 1;
        }
    }

    pub fn scroll_by(&mut self, d: i32) {
        let max = (self.rows.len() as i32 - self.visible_rows()).max(0);
        self.scroll = (self.scroll + d).clamp(0, max);
    }

    /// Type-ahead: select the next row whose first column starts with `prefix` (case-insensitive).
    /// `include_current` keeps the current row when it still matches (a word being extended);
    /// otherwise the search starts after it. Wraps around; section headers are skipped.
    pub fn type_find(&mut self, prefix: &str, include_current: bool) -> bool {
        let n = self.rows.len();
        if n == 0 || prefix.is_empty() {
            return false;
        }
        let col = self.visible.first().copied().unwrap_or(0);
        let cur = self.selected.and_then(|k| self.rows.iter().position(|r| r.key == k));
        let start = match cur {
            Some(i) if include_current => i,
            Some(i) => i + 1,
            None => 0,
        };
        for off in 0..n {
            let i = (start + off) % n;
            let r = &self.rows[i];
            if r.kind == RowKind::Section {
                continue;
            }
            let matches = r.cells.get(col).map(|c| c.trim_start().to_lowercase().starts_with(prefix)).unwrap_or(false);
            if matches {
                self.selected = Some(r.key);
                self.ensure_visible(i);
                return true;
            }
        }
        false
    }

    pub fn move_sel(&mut self, d: i32) {
        if self.rows.is_empty() {
            return;
        }
        let cur = self.selected.and_then(|k| self.rows.iter().position(|r| r.key == k)).map(|i| i as i32).unwrap_or(-1);
        let mut i = (cur + d).clamp(0, self.rows.len() as i32 - 1);
        // skip section headers
        while (i as usize) < self.rows.len() && self.rows[i as usize].kind == RowKind::Section {
            i += if d < 0 { -1 } else { 1 };
            if i < 0 {
                i = cur.max(0);
                break;
            }
        }
        let i = i.clamp(0, self.rows.len() as i32 - 1) as usize;
        self.selected = Some(self.rows[i].key);
        self.ensure_visible(i);
    }

    /// Visible columns -> (col index, x offset, width) in device pixels relative to table left.
    pub fn layout_cols(&self, g: &Gfx, avail: i32) -> Vec<(usize, i32, i32)> {
        let mut out = Vec::with_capacity(self.visible.len());
        let mut x = 0;
        for (n, &c) in self.visible.iter().enumerate() {
            let mut w = g.s(self.widths[c]);
            if n == self.visible.len() - 1 {
                // the last column stretches to fill
                w = w.max(avail - x);
            }
            out.push((c, x, w));
            x += w;
        }
        out
    }
}

pub struct TableStyle {
    pub row_h: i32,
    pub header_h: i32,
    pub heat: bool,
    pub section_font: Font,
    pub icon: i32,
    pub zebra: bool,
}

pub enum TableHit {
    None,
    Header(usize),
    Resize(usize),
    Row(usize),
    Expander(usize),
    Check(usize),
    VBar,
    HBar,
}

/// Draws the table into `r`. Returns nothing; layout is stored in the table for hit testing.
pub fn draw_table(g: &Gfx, t: &mut Table, r: Rect, th: &Theme, st: &TableStyle, hover: Option<usize>, focused: bool) {
    let header_h = st.header_h;
    t.row_h = st.row_h;
    let sb = g.s(10);
    let cols_total: i32 = t.visible.iter().map(|&c| g.s(t.widths[c])).sum();
    let need_h = cols_total > r.w() - sb;
    let hb_h = if need_h { sb } else { 0 };
    t.header = rc(r.left, r.top, r.right, r.top + header_h);
    t.body = rc(r.left, r.top + header_h, r.right - sb, r.bottom - hb_h);
    let avail = t.body.w();
    t.content_w = cols_total.max(avail);
    t.hscroll = t.hscroll.clamp(0, (t.content_w - avail).max(0));
    let cols = t.layout_cols(g, avail);
    let x0 = r.left - t.hscroll;

    g.fill(r, th.content);

    // ---- header ----
    let n0 = g.clip(t.header);
    for (i, &(c, x, w)) in cols.iter().enumerate() {
        let cr = rc(x0 + x, t.header.top, x0 + x + w, t.header.bottom);
        let def = &t.cols[c];
        let pad = g.s(8);
        let tr = rc(cr.left + pad, cr.top, cr.right - pad, cr.bottom - g.s(4));
        let al = if def.right { AL_RIGHT } else { AL_LEFT };
        let sorted = t.sort_col == Some(c);
        if th.classic {
            g.fill(cr, if sorted { rgbc(234, 243, 252) } else { th.content });
        }
        if t.tall_header && !t.totals[c].is_empty() {
            let top = rc(tr.left, cr.top + g.s(6), tr.right, cr.top + header_h / 2 + g.s(2));
            g.text(top, &t.totals[c], F_HEAD_PCT, th.text, (al & !DT_VCENTER) | DT_BOTTOM);
            let bot = rc(tr.left, cr.top + header_h / 2, tr.right, cr.bottom - g.s(2));
            g.text(bot, def.title, F_UI, th.text2, al);
        } else if t.tall_header {
            let bot = rc(tr.left, cr.top + header_h / 2, tr.right, cr.bottom - g.s(2));
            g.text(bot, def.title, F_UI, th.text2, al);
        } else {
            g.text(tr, def.title, F_UI, if sorted { th.text } else { th.text2 }, al);
        }
        if sorted {
            let glyph = if t.sort_desc { '\u{E70D}' } else { '\u{E70E}' };
            let ar = rc(cr.left, cr.top, cr.right, cr.top + g.s(12));
            g.icon_glyph(ar, glyph, 8, th.text3);
        }
        if i + 1 < cols.len() || th.classic {
            g.vline(cr.right - 1, cr.top + if th.classic { 0 } else { g.s(4) }, cr.bottom, th.grid);
        }
    }
    g.hline(r.left, r.right, t.header.bottom - 1, if th.classic { th.content_border } else { th.grid });
    g.unclip(n0);

    // ---- rows ----
    let n0 = g.clip(t.body);
    let vis = t.visible_rows() + 1;
    let start = t.scroll.max(0) as usize;
    let end = (start + vis as usize).min(t.rows.len());
    let icon_sz = st.icon;
    for (vi, ri) in (start..end).enumerate() {
        let row = &t.rows[ri];
        let y = t.body.top + vi as i32 * st.row_h;
        let rr = rc(r.left, y, t.body.right, y + st.row_h);
        let selected = t.selected == Some(row.key);
        let hovered = hover == Some(ri);
        if row.kind == RowKind::Section {
            // heat background continues across sections (Task Manager style)
            for &(c, x, w) in &cols {
                if st.heat && t.cols[c].heat {
                    g.fill(rc(x0 + x, y, x0 + x + w, y + st.row_h), th.heat_lo);
                }
            }
            let tr = rc(x0 + g.s(14), y, x0 + cols[0].2 + g.s(600), y + st.row_h);
            g.text(tr, &row.cells[0], st.section_font, th.text, AL_LEFT);
            continue;
        }
        if st.zebra && ri % 2 == 1 {
            g.fill(rr, blend_c(th.content, th.text, 0.025));
        }
        // heat cells
        for &(c, x, w) in &cols {
            let hv = row.heat.get(c).copied().unwrap_or(-1.0);
            if st.heat && t.cols[c].heat && hv >= 0.0 {
                g.fill(rc(x0 + x, y, x0 + x + w, y + st.row_h), th.heat(hv));
            }
        }
        if selected {
            if th.classic {
                g.fill(rr, if focused { th.selected } else { rgbc(205, 205, 205) });
            } else {
                let sel = th.selected;
                // translucent selection over heat cells
                g.fill(rr, sel);
                for &(c, x, w) in &cols {
                    let hv = row.heat.get(c).copied().unwrap_or(-1.0);
                    if st.heat && t.cols[c].heat && hv >= 0.0 {
                        g.fill(rc(x0 + x, y, x0 + x + w, y + st.row_h), blend_c(th.heat(hv), sel, 0.6));
                    }
                }
                g.frame(rr, th.selected_border);
            }
        } else if hovered {
            if th.classic {
                g.fill(rr, th.hover);
            } else {
                g.fill(rr, th.hover);
                for &(c, x, w) in &cols {
                    let hv = row.heat.get(c).copied().unwrap_or(-1.0);
                    if st.heat && t.cols[c].heat && hv >= 0.0 {
                        g.fill(rc(x0 + x, y, x0 + x + w, y + st.row_h), blend_c(th.heat(hv), th.hover, 0.5));
                    }
                }
            }
        }
        let txt_color = if selected && th.classic && focused {
            0xffffff
        } else {
            match row.style {
                RowStyle::Normal => th.text,
                RowStyle::Dim => th.text3,
                RowStyle::Accent => th.suspended,
                RowStyle::Warn => th.danger,
            }
        };
        for (i, &(c, x, w)) in cols.iter().enumerate() {
            let pad = g.s(8);
            let mut cr = rc(x0 + x + pad, y, x0 + x + w - pad, y + st.row_h);
            if i == 0 {
                let mut lx = x0 + x + g.s(6) + row.depth as i32 * g.s(18);
                if t.checks && row.has_check {
                    let cb = g.s(13);
                    let cbr = rwh(lx, y + (st.row_h - cb) / 2, cb, cb);
                    let on = t.checked.contains(&row.key);
                    if on {
                        g.round_rect(cbr, g.s(2), th.accent, None);
                        g.icon_glyph(cbr, '\u{E73E}', 9, th.accent_text);
                    } else {
                        g.round_rect(cbr, g.s(2), th.content, Some(th.text3));
                    }
                    lx += cb + g.s(6);
                }
                if row.expandable {
                    let er = rwh(lx, y, g.s(16), st.row_h);
                    let glyph = if row.expanded { '\u{E70D}' } else { '\u{E76C}' };
                    g.icon_glyph(er, glyph, 9, th.text2);
                }
                if t.tree_lines || row.expandable || row.depth > 0 || cols_has_expanders(&t.rows) {
                    lx += g.s(18);
                }
                if row.icon != 0 {
                    g.draw_icon(row.icon, lx, y + (st.row_h - icon_sz) / 2, icon_sz);
                    lx += icon_sz + g.s(6);
                }
                cr.left = lx;
            }
            let al = if t.cols[c].right { AL_RIGHT } else { AL_LEFT };
            let tc = if t.cols[c].heat && st.heat && !selected { th.heat_text } else { txt_color };
            g.text(cr, &row.cells[c], F_UI, tc, al);
        }
        if th.classic && !st.zebra {
            g.hline(r.left, t.body.right, y + st.row_h - 1, rgbc(245, 245, 245));
        }
    }
    if t.rows.is_empty() && !t.empty_text.is_empty() {
        g.text(rc(t.body.left, t.body.top + g.s(20), t.body.right, t.body.top + g.s(60)), t.empty_text, F_UI, th.text3, AL_CENTER);
    }
    // column separators in body (classic look)
    if th.classic {
        for &(_, x, w) in &cols {
            g.vline(x0 + x + w - 1, t.body.top, t.body.bottom, rgbc(240, 240, 240));
        }
    }
    g.unclip(n0);

    // ---- scrollbars ----
    let total = t.rows.len() as i32;
    let visn = t.visible_rows();
    t.vbar = rc(r.right - sb, t.body.top, r.right, t.body.bottom);
    g.fill(t.vbar, th.content);
    if total > visn {
        let track = t.vbar.inset(g.s(3), g.s(2));
        let th_h = ((track.h() as f32 * visn as f32 / total as f32) as i32).max(g.s(24));
        let maxs = (total - visn).max(1);
        let ty = track.top + ((track.h() - th_h) as f32 * t.scroll as f32 / maxs as f32) as i32;
        t.vthumb = rc(track.left, ty, track.right, ty + th_h);
        g.round_rect(t.vthumb, g.s(2), if th.classic { rgbc(205, 205, 205) } else { blend_c(th.content, th.text, 0.35) }, None);
    } else {
        t.vthumb = Rect::default();
    }
    if need_h {
        t.hbar = rc(r.left, r.bottom - hb_h, r.right - sb, r.bottom);
        g.fill(t.hbar, th.content);
        let track = t.hbar.inset(g.s(2), g.s(3));
        let tw = ((track.w() as f32 * avail as f32 / t.content_w as f32) as i32).max(g.s(24));
        let maxs = (t.content_w - avail).max(1);
        let tx = track.left + ((track.w() - tw) as f32 * t.hscroll as f32 / maxs as f32) as i32;
        t.hthumb = rc(tx, track.top, tx + tw, track.bottom);
        g.round_rect(t.hthumb, g.s(2), if th.classic { rgbc(205, 205, 205) } else { blend_c(th.content, th.text, 0.35) }, None);
    } else {
        t.hbar = Rect::default();
        t.hthumb = Rect::default();
        t.hscroll = 0;
    }
}

fn cols_has_expanders(rows: &[Row]) -> bool {
    rows.iter().take(64).any(|r| r.expandable || r.depth > 0)
}

fn rgbc(r: u8, g: u8, b: u8) -> u32 {
    crate::util::rgb(r, g, b)
}
fn blend_c(a: u32, b: u32, t: f32) -> u32 {
    crate::util::blend(a, b, t)
}

pub fn hit_table(g: &Gfx, t: &Table, x: i32, y: i32) -> TableHit {
    if t.vbar.contains(x, y) {
        return TableHit::VBar;
    }
    if t.hbar.contains(x, y) {
        return TableHit::HBar;
    }
    let avail = t.body.w();
    let cols = t.layout_cols(g, avail);
    let x0 = t.header.left - t.hscroll;
    if t.header.contains(x, y) {
        let grip = g.s(4);
        for (i, &(c, cx, w)) in cols.iter().enumerate() {
            let right = x0 + cx + w;
            if (x - right).abs() <= grip && i + 1 < cols.len() {
                return TableHit::Resize(c);
            }
        }
        for &(c, cx, w) in &cols {
            if x >= x0 + cx && x < x0 + cx + w {
                return TableHit::Header(c);
            }
        }
        return TableHit::None;
    }
    if t.body.contains(x, y) {
        let idx = t.scroll + (y - t.body.top) / t.row_h.max(1);
        if idx < 0 || idx as usize >= t.rows.len() {
            return TableHit::None;
        }
        let idx = idx as usize;
        let row = &t.rows[idx];
        let mut lx = x0 + g.s(6) + row.depth as i32 * g.s(18);
        if t.checks && row.has_check {
            let cb = g.s(13);
            if x >= lx - g.s(3) && x < lx + cb + g.s(3) {
                return TableHit::Check(idx);
            }
            lx += cb + g.s(6);
        }
        if row.expandable && x >= lx - g.s(2) && x < lx + g.s(18) {
            return TableHit::Expander(idx);
        }
        return TableHit::Row(idx);
    }
    TableHit::None
}

/// Handles a drag in progress. Returns true if a repaint is needed.
pub fn drag_table(g: &Gfx, t: &mut Table, x: i32, y: i32) -> bool {
    match t.drag {
        Drag::None => false,
        Drag::Resize { col, start_x, start_w } => {
            let nw = ((start_w as f32 + (x - start_x) as f32 / g.scale) as i32).max(30);
            if t.widths[col] != nw {
                t.widths[col] = nw;
                return true;
            }
            false
        }
        Drag::VThumb { start_y, start_scroll } => {
            let total = t.rows.len() as i32;
            let visn = t.visible_rows();
            let track_h = (t.vbar.h() - t.vthumb.h()).max(1);
            let maxs = (total - visn).max(0);
            let ns = (start_scroll as f32 + (y - start_y) as f32 * maxs as f32 / track_h as f32) as i32;
            let ns = ns.clamp(0, maxs);
            if ns != t.scroll {
                t.scroll = ns;
                return true;
            }
            false
        }
        Drag::HThumb { start_x, start_scroll } => {
            let avail = t.body.w();
            let track_w = (t.hbar.w() - t.hthumb.w()).max(1);
            let maxs = (t.content_w - avail).max(0);
            let ns = (start_scroll as f32 + (x - start_x) as f32 * maxs as f32 / track_w as f32) as i32;
            let ns = ns.clamp(0, maxs);
            if ns != t.hscroll {
                t.hscroll = ns;
                return true;
            }
            false
        }
    }
}

pub fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b.to_ascii_lowercase() as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[allow(dead_code)]
pub fn _unused(_: POINT) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(names: &[&str]) -> Table {
        let mut t = Table::new(vec![col(0, "Name", 100, false, false, false, true)]);
        t.rows = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut r = Row::new(i as u64 + 1, 1);
                r.txt(0, *n);
                if n.starts_with('#') {
                    r.kind = RowKind::Section;
                }
                r
            })
            .collect();
        t
    }

    #[test]
    fn type_find_words_and_cycling() {
        let mut t = table(&["#Apps", "svchost.exe", "Steam", "explorer.exe", "System", "steamwebhelper"]);
        assert!(t.type_find("s", false));
        assert_eq!(t.selected, Some(2)); // svchost, section skipped
        // extending the word keeps the current row while it still matches, else moves on
        assert!(t.type_find("st", true));
        assert_eq!(t.selected, Some(3)); // Steam
        assert!(t.type_find("steamw", true));
        assert_eq!(t.selected, Some(6));
        // cycling one letter wraps around
        assert!(t.type_find("s", false));
        assert_eq!(t.selected, Some(2));
        assert!(t.type_find("s", false));
        assert_eq!(t.selected, Some(3));
        assert!(!t.type_find("zzz", true));
        assert_eq!(t.selected, Some(3)); // no match keeps the selection
    }
}

#[cfg(test)]
mod sort_tests {
    use super::*;

    #[test]
    fn sort_with_sections_and_nan_does_not_panic() {
        let mut t = Table::new(vec![col(0, "Name", 100, false, false, false, true), col(1, "Mem", 100, true, true, true, true)]);
        let mut nodes = Vec::new();
        for i in 0..200u64 {
            let mut r = Row::new(i + 1, 2);
            if i % 37 == 0 {
                r.kind = RowKind::Section;
            }
            let v = if i % 11 == 0 { f64::NAN } else { ((i * 7919) % 101) as f64 };
            r.set(1, "", v);
            nodes.push(Node::leaf(r));
        }
        t.sort_col = Some(1);
        t.sort_desc = true;
        t.set_nodes(nodes);
        // sections keep their positions
        for (i, r) in t.rows.iter().enumerate() {
            assert_eq!(r.kind == RowKind::Section, i % 37 == 0);
        }
    }
}
