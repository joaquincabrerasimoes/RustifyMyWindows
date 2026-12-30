//! The gallery: folders on the left, pictures by date on the right. Only what is on the screen is
//! laid out and decoded, so its size doesn't matter.

use super::*;
use crate::files::{self, Item};
use crate::work::Thumb;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    All,
    Favorites,
    Folder(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Newest,
    Oldest,
    Name,
}

/// Pictures of one month, or all of them when they are sorted by name.
struct Section {
    title: String,
    /// Of `shown`.
    first: usize,
    count: usize,
    y: i32,
}

/// A folder in the side bar.
struct Node {
    path: PathBuf,
    name: String,
    depth: i32,
    parent: bool,
    open: bool,
}

pub struct Gallery {
    items: Vec<Item>,
    /// Positions in `items`, in the order on the screen.
    shown: Vec<usize>,
    sections: Vec<Section>,
    pub source: Source,
    pub sort: Sort,
    /// Thumbnail size: 0, 1 or 2.
    pub cell: usize,
    pub query: String,
    pub typing: bool,
    pub scroll: i32,
    /// The grid as it was laid out last.
    grid: RECT,
    cols: i32,
    gap: i32,
    side: i32,
    total: i32,
    side_scroll: i32,
    side_total: i32,
    nodes: Vec<Node>,
    expanded: HashSet<PathBuf>,
    /// Folders the user added to the Pictures folder.
    folders: Vec<PathBuf>,
    /// Only this folder, given on the command line or dropped.
    only: Option<PathBuf>,
    pub selected: HashSet<PathBuf>,
    /// Keyboard position, and where a Shift selection starts (of `shown`).
    cursor: Option<usize>,
    anchor: usize,
    newest: Arc<AtomicU64>,
    scanning: bool,
    dating: bool,
}

const HEADER: i32 = 44;

impl Gallery {
    pub fn new(settings: &HashMap<String, String>) -> Gallery {
        let get = |k: &str| settings.get(k).map(String::as_str);
        Gallery {
            items: vec![],
            shown: vec![],
            sections: vec![],
            source: Source::All,
            sort: match get("sort") {
                Some("oldest") => Sort::Oldest,
                Some("name") => Sort::Name,
                _ => Sort::Newest,
            },
            cell: get("thumbnails").and_then(|v| v.parse().ok()).filter(|n| *n < 3).unwrap_or(1),
            query: String::new(),
            typing: false,
            scroll: 0,
            grid: RECT::default(),
            cols: 1,
            gap: 0,
            side: 1,
            total: 0,
            side_scroll: 0,
            side_total: 0,
            nodes: vec![],
            expanded: HashSet::new(),
            folders: library::read_paths("folders.txt"),
            only: None,
            selected: HashSet::new(),
            cursor: None,
            anchor: 0,
            newest: Arc::default(),
            scanning: false,
            dating: false,
        }
    }

    /// Changed in the Control Panel.
    pub fn set(&mut self, settings: &HashMap<String, String>) {
        let new = Gallery::new(settings);
        (self.sort, self.cell) = (new.sort, new.cell);
    }

    pub fn settings(&self, out: &mut Vec<(&'static str, String)>) {
        let sort = match self.sort {
            Sort::Newest => "newest",
            Sort::Oldest => "oldest",
            Sort::Name => "name",
        };
        out.extend([("sort", sort.to_string()), ("thumbnails", self.cell.to_string())]);
    }

    pub fn show_only(&mut self, p: PathBuf) {
        self.only = Some(p);
        self.source = Source::All;
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        if let Some(p) = &self.only {
            return vec![p.clone()];
        }
        let mut v = vec![library::pictures()];
        v.extend(self.folders.iter().cloned());
        v
    }

    pub fn scan(&mut self, post: Post, roots: Vec<PathBuf>) {
        let id = self.newest.fetch_add(1, Ordering::Relaxed) + 1;
        self.scanning = true;
        library::scan(post, id, self.newest.clone(), roots);
    }

    /// The files of a scan. False when a newer scan is running.
    pub fn loaded(&mut self, id: u64, items: Vec<Item>, favorites: &HashSet<PathBuf>) -> bool {
        if id != self.newest.load(Ordering::Relaxed) {
            return false;
        }
        self.items = items;
        self.scanning = false;
        self.dating = true;
        self.find_folders();
        if !self.selected.is_empty() {
            let there: HashSet<&PathBuf> = self.items.iter().map(|i| &i.path).collect();
            self.selected.retain(|p| there.contains(p));
        }
        self.arrange(favorites);
        true
    }

    pub fn dated(&mut self, id: u64, dates: Vec<(usize, i64)>, done: bool, favorites: &HashSet<PathBuf>) {
        if id != self.newest.load(Ordering::Relaxed) {
            return;
        }
        self.dating = !done;
        let any = !dates.is_empty();
        for (i, d) in dates {
            if let Some(x) = self.items.get_mut(i) {
                x.date = d;
            }
        }
        if any {
            self.arrange(favorites);
        }
    }

    pub fn removed(&mut self, gone: &[PathBuf], favorites: &HashSet<PathBuf>) {
        if gone.is_empty() || self.items.is_empty() {
            return;
        }
        let gone: HashSet<&PathBuf> = gone.iter().collect();
        // dates that are still being read are given by position: that scan is over
        if self.dating {
            self.newest.fetch_add(1, Ordering::Relaxed);
            self.dating = false;
        }
        self.items.retain(|i| !gone.contains(&i.path));
        self.selected.retain(|p| !gone.contains(p));
        self.find_folders();
        self.arrange(favorites);
    }

    /// Choose and sort what is shown.
    pub fn arrange(&mut self, favorites: &HashSet<PathBuf>) {
        let keep = self.cursor.and_then(|c| self.item(c)).map(|i| i.path.clone());
        let top = self.first_visible().and_then(|n| self.item(n)).map(|i| i.path.clone());
        let query = self.query.trim().to_lowercase();
        let wanted = |i: &Item| {
            (match &self.source {
                Source::All => true,
                Source::Favorites => favorites.contains(&i.path),
                Source::Folder(f) => i.path.starts_with(f),
            }) && (query.is_empty() || files::name(&i.path).to_lowercase().contains(&query))
        };
        let mut shown: Vec<usize> = (0..self.items.len()).filter(|&n| wanted(&self.items[n])).collect();
        let items = &self.items;
        match self.sort {
            Sort::Name => files::sort_natural(&mut shown, |&n| files::name(&items[n].path)),
            Sort::Newest => shown.sort_by(|&a, &b| items[b].date.cmp(&items[a].date).then_with(|| items[a].path.cmp(&items[b].path))),
            Sort::Oldest => shown.sort_by(|&a, &b| items[a].date.cmp(&items[b].date).then_with(|| items[a].path.cmp(&items[b].path))),
        }
        self.shown = shown;
        self.sections.clear();
        if self.sort == Sort::Name {
            if !self.shown.is_empty() {
                self.sections.push(Section { title: tr!("By name").into(), first: 0, count: self.shown.len(), y: 0 });
            }
        } else {
            let mut month = None;
            for (n, &i) in self.shown.iter().enumerate() {
                let (y, m, _) = files::civil(self.items[i].date.div_euclid(86400));
                if month != Some((y, m)) {
                    month = Some((y, m));
                    self.sections.push(Section { title: files::month_text(self.items[i].date), first: n, count: 0, y: 0 });
                }
                self.sections.last_mut().unwrap().count += 1;
            }
        }
        let find = |p: Option<PathBuf>| p.and_then(|p| self.shown.iter().position(|&i| self.items[i].path == p));
        self.cursor = find(keep);
        let top = find(top);
        self.place();
        if let (Some(n), true) = (top, self.scroll > 0) {
            self.scroll = self.cell_rect(n).top - self.grid.top + self.scroll;
        }
        self.clamp();
    }

    pub fn item(&self, n: usize) -> Option<&Item> {
        self.shown.get(n).map(|&i| &self.items[i])
    }

    pub fn list(&self) -> Vec<Item> {
        self.shown.iter().map(|&i| self.items[i].clone()).collect()
    }

    fn selected_items(&self) -> Vec<Item> {
        self.items.iter().filter(|i| self.selected.contains(&i.path)).cloned().collect()
    }

    // ---- folders ----

    fn find_folders(&mut self) {
        let mut dirs: HashSet<PathBuf> = HashSet::new();
        for i in &self.items {
            let mut d = i.path.parent();
            while let Some(p) = d {
                // its parents are known then too
                if dirs.contains(p) {
                    break;
                }
                dirs.insert(p.to_path_buf());
                d = p.parent();
            }
        }
        let mut children: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for d in &dirs {
            if let Some(p) = d.parent() {
                children.entry(p.to_path_buf()).or_default().push(d.clone());
            }
        }
        for c in children.values_mut() {
            files::sort_natural(c, |p| files::name(p));
        }
        self.nodes.clear();
        let mut todo: Vec<(PathBuf, i32)> = self.roots().into_iter().rev().map(|r| (r, 0)).collect();
        while let Some((path, depth)) = todo.pop() {
            let below = children.get(&path).cloned().unwrap_or_default();
            let open = !below.is_empty() && (depth == 0 && !self.expanded.contains(&path) || depth > 0 && self.expanded.contains(&path));
            self.nodes.push(Node { name: files::name(&path), depth, parent: !below.is_empty(), open, path });
            if open {
                todo.extend(below.into_iter().rev().map(|p| (p, depth + 1)));
            }
        }
    }

    // ---- layout ----

    /// Where every section starts, for the grid's width.
    fn place(&mut self) {
        let mut y = 0;
        let header = self.header();
        for s in &mut self.sections {
            s.y = y;
            let lines = (s.count as i32 + self.cols - 1) / self.cols;
            y += header + lines * (self.side + self.gap);
        }
        self.total = y;
    }

    fn header(&self) -> i32 {
        // `side` is in pixels already: so is this, by the same scale
        self.gap.max(1) * HEADER / 6
    }

    fn clamp(&mut self) {
        self.scroll = self.scroll.clamp(0, (self.total - self.grid.h()).max(0));
    }

    fn section_of(&self, n: usize) -> Option<&Section> {
        self.sections.get(self.sections.partition_point(|s| s.first <= n).checked_sub(1)?)
    }

    fn cell_rect(&self, n: usize) -> RECT {
        let Some(s) = self.section_of(n) else { return RECT::default() };
        let i = (n - s.first) as i32;
        let x = self.grid.left + i % self.cols * (self.side + self.gap);
        let y = self.grid.top - self.scroll + s.y + self.header() + i / self.cols * (self.side + self.gap);
        RECT::new(x, y, x + self.side, y + self.side)
    }

    /// The first picture on the screen.
    fn first_visible(&self) -> Option<usize> {
        self.visible(0).0.first().copied()
    }

    /// The pictures on the screen and up to `extra` pixels after, and the sections.
    fn visible(&self, extra: i32) -> (Vec<usize>, Vec<usize>) {
        let (top, bottom) = (self.scroll, self.scroll + self.grid.h() + extra);
        let (mut cells, mut heads) = (vec![], vec![]);
        let start = self.sections.partition_point(|s| s.y <= top).saturating_sub(1);
        let step = self.side + self.gap;
        for (k, s) in self.sections.iter().enumerate().skip(start) {
            if s.y >= bottom {
                break;
            }
            heads.push(k);
            let y0 = s.y + self.header();
            let first = ((top - y0) / step).max(0) as usize * self.cols as usize;
            let last = (((bottom - y0) / step + 1).max(0) as usize * self.cols as usize).min(s.count);
            cells.extend((first..last.max(first)).map(|i| s.first + i).filter(|&n| n < s.first + s.count));
        }
        (cells, heads)
    }

    fn show_cell(&mut self, n: usize) {
        let r = self.cell_rect(n);
        if r.top < self.grid.top + self.header() {
            self.scroll -= self.grid.top + self.header() - r.top;
        } else if r.bottom > self.grid.bottom {
            self.scroll += r.bottom - self.grid.bottom + self.gap;
        }
        self.clamp();
    }

    /// The picture one line up or down, keeping its column across months.
    fn vertical(&self, n: usize, down: bool) -> usize {
        let Some(k) = self.sections.partition_point(|s| s.first <= n).checked_sub(1) else { return n };
        let (s, cols) = (&self.sections[k], self.cols as usize);
        let i = n - s.first;
        let (line, col) = (i / cols, i % cols);
        let at = |s: &Section, line: usize| s.first + (line * cols + col).min(s.count - 1);
        let lines = |s: &Section| s.count.div_ceil(cols);
        match (down, line) {
            (true, l) if l + 1 < lines(s) => at(s, l + 1),
            (true, _) => self.sections.get(k + 1).map_or(n, |s| at(s, 0)),
            (false, 0) => k.checked_sub(1).map_or(n, |k| at(&self.sections[k], lines(&self.sections[k]) - 1)),
            (false, l) => at(s, l - 1),
        }
    }
}

impl Ui {
    /// The size of a thumbnail at 96 DPI.
    fn cell_size(&self) -> i32 {
        [116, 168, 248][self.gallery.cell]
    }

    pub(super) fn paint_gallery(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.look.t;
        fill(dc, &RECT::new(0, 0, w, h), t.bg);
        let bar = self.look.sc(52);
        let side = self.look.sc(220).min(w / 3);
        self.paint_grid(dc, RECT::new(side, bar, w, h));
        self.paint_folders(dc, RECT::new(0, bar, side, h));
        fill(dc, &RECT::new(0, 0, w, bar), t.bg);
        if self.gallery.selected.is_empty() {
            self.paint_tools(dc, side, w, bar);
        } else {
            self.paint_selection_tools(dc, side, w, bar);
        }
    }

    fn paint_tools(&mut self, dc: HDC, side: i32, w: i32, bar: i32) {
        let t = self.look.t;
        let (pad, n) = (self.look.sc(8), self.look.sc(36));
        // search, over the folders
        let r = RECT::new(self.look.sc(12), pad, side - pad, pad + n);
        round_rect(dc, &r, self.look.sc(5), if self.gallery.typing { t.accent } else { t.hover });
        round_rect(dc, &r.inset(1), self.look.sc(5), t.card);
        text(dc, &RECT::new(r.left, r.top, r.left + n, r.bottom), "\u{E721}", self.look.icons(13), t.muted, CENTER);
        let inner = RECT::new(r.left + n, r.top, r.right - if self.gallery.query.is_empty() { pad } else { n }, r.bottom);
        let font = self.look.font(14, 400);
        self.hits.push((r, Hit::Search));
        if self.gallery.query.is_empty() && !self.gallery.typing {
            text(dc, &inner, tr!("Search by name"), font, t.muted, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        } else {
            // the end of a long text stays in sight
            let mut s = self.gallery.query.clone();
            while text_width(dc, &s, font) > inner.w() - 4 && !s.is_empty() {
                s.remove(0);
            }
            text(dc, &inner, &s, font, t.text, DT_VCENTER | DT_SINGLELINE);
            if self.gallery.typing {
                let x = inner.left + text_width(dc, &s, font) + 1;
                fill(dc, &RECT::new(x, r.top + pad, x + self.look.sc(1).max(1), r.bottom - pad), t.text);
            }
        }
        if !self.gallery.query.is_empty() {
            self.icon(dc, RECT::new(r.right - n, r.top, r.right, r.bottom).inset(self.look.sc(5)), "\u{E711}", tr!("Clear"), false, Hit::ClearSearch);
        }
        // the title, and how many
        let title = match &self.gallery.source {
            Source::All => self.gallery.only.as_ref().map_or(tr!("All photos").to_string(), |p| files::name(p)),
            Source::Favorites => tr!("Favorites").into(),
            Source::Folder(p) => files::name(p),
        };
        let mut x = w - pad;
        for (glyph, tip, hit) in [("\u{E72C}", tr!("Refresh (F5)"), Hit::Refresh), ("\u{E80A}", tr!("Thumbnail size"), Hit::CellSize), ("\u{E8CB}", tr!("Sort"), Hit::Sort)] {
            self.icon(dc, RECT::new(x - n, pad, x, pad + n), glyph, tip, false, hit);
            x -= n + self.look.sc(2);
        }
        let font = self.look.font(18, 600);
        let left = side + pad;
        let tw = text_width(dc, &title, font).min((x - left).max(0));
        text(dc, &RECT::new(left, 0, left + tw, bar), &title, font, t.text, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let count = if self.gallery.scanning && self.gallery.items.is_empty() {
            tr!("Looking for pictures…").to_string()
        } else {
            let n = self.gallery.shown.len();
            format!("{n} {}{}", if n == 1 { "item" } else { "items" }, if self.gallery.dating { tr!(", reading dates…") } else { "" })
        };
        text(dc, &RECT::new(left + tw + self.look.sc(12), self.look.sc(4), x, bar), &count, self.look.font(13, 400), t.muted, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }

    fn paint_selection_tools(&mut self, dc: HDC, side: i32, w: i32, bar: i32) {
        let t = self.look.t;
        let (pad, n) = (self.look.sc(8), self.look.sc(36));
        let count = self.gallery.selected.len();
        text(dc, &RECT::new(side + pad, 0, w, bar), &tf!("{0} selected", count), self.look.font(18, 600), t.text, DT_VCENTER | DT_SINGLELINE);
        let mut x = w - pad;
        let all = self.gallery.selected.iter().all(|p| self.favorites.contains(p));
        for (glyph, s, hit) in [
            ("\u{E711}", tr!("Clear"), Hit::ClearSelected),
            ("\u{E74D}", tr!("Delete"), Hit::DeleteSelected),
            (if all { "\u{EB52}" } else { "\u{EB51}" }, if all { tr!("Remove from favorites") } else { tr!("Add to favorites") }, Hit::FavoriteSelected),
            ("\u{E8C8}", tr!("Copy"), Hit::CopySelected),
        ] {
            let bw = text_width(dc, s, self.look.font(13, 400)) + n + self.look.sc(8);
            let r = RECT::new(x - bw, pad, x, pad + n);
            if self.hover == Some(hit) {
                round_rect(dc, &r, self.look.sc(5), t.hover);
            }
            text(dc, &RECT::new(r.left, r.top, r.left + n, r.bottom), glyph, self.look.icons(15), t.text, CENTER);
            text(dc, &RECT::new(r.left + n, r.top, r.right, r.bottom), s, self.look.font(13, 400), t.text, DT_VCENTER | DT_SINGLELINE);
            self.hits.push((r, hit));
            x -= bw + self.look.sc(2);
        }
    }

    fn paint_folders(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        fill(dc, &r, t.bg);
        let line = self.look.sc(34);
        let pad = self.look.sc(8);
        let mut y = r.top + pad - self.gallery.side_scroll;
        let source = self.gallery.source.clone();
        let row = |ui: &mut Ui, y: i32, depth: i32, glyph: &str, name: &str, on: bool, hit: Hit, expand: Option<(usize, bool)>| {
            let b = RECT::new(r.left + pad, y, r.right - pad, y + line - ui.look.sc(2));
            if b.bottom < r.top || b.top > r.bottom {
                return;
            }
            if on || ui.hover == Some(hit) {
                round_rect(dc, &b, ui.look.sc(5), if on { t.card } else { t.hover });
            }
            if on {
                fill(dc, &RECT::new(b.left, b.top + ui.look.sc(8), b.left + ui.look.sc(3), b.bottom - ui.look.sc(8)), t.accent);
            }
            ui.hits.push((b, hit));
            let x = b.left + ui.look.sc(20 + depth * 14);
            if let Some((i, open)) = expand {
                let e = RECT::new(x - ui.look.sc(18), b.top, x + ui.look.sc(2), b.bottom);
                text(dc, &e, if open { "\u{E70D}" } else { "\u{E76C}" }, ui.look.icons(9), t.muted, CENTER);
                ui.hits.push((e, Hit::Expand(i)));
            }
            text(dc, &RECT::new(x, b.top, x + ui.look.sc(28), b.bottom), glyph, ui.look.icons(15), t.text, CENTER);
            text(dc, &RECT::new(x + ui.look.sc(32), b.top, b.right - ui.look.sc(4), b.bottom), name, ui.look.font(13, if on { 600 } else { 400 }), t.text, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        };
        row(self, y, 0, "\u{E8B9}", tr!("All photos"), source == Source::All, Hit::AllPhotos, None);
        y += line;
        row(self, y, 0, "\u{EB51}", tr!("Favorites"), source == Source::Favorites, Hit::Favorites, None);
        y += line + self.look.sc(8);
        for i in 0..self.gallery.nodes.len() {
            let n = &self.gallery.nodes[i];
            let on = matches!(&source, Source::Folder(p) if *p == n.path);
            let (name, depth, expand) = (n.name.clone(), n.depth, n.parent.then_some((i, n.open)));
            row(self, y, depth, "\u{F12B}", &name, on, Hit::Folder(i), expand);
            y += line;
        }
        if self.gallery.only.is_none() {
            row(self, y, 0, "\u{E710}", tr!("Add a folder"), false, Hit::AddFolder, None);
            y += line;
        }
        self.gallery.side_total = y + self.gallery.side_scroll - r.top;
        self.gallery.side_scroll = self.gallery.side_scroll.clamp(0, (self.gallery.side_total - r.h()).max(0));
    }

    fn paint_grid(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        let (pad, bar) = (self.look.sc(8), self.look.sc(14));
        let (cell, gap) = (self.look.sc(self.cell_size()), self.look.sc(6));
        let grid = RECT::new(r.left + pad, r.top, r.right - bar - pad, r.bottom);
        let cols = ((grid.w() + gap) / (cell + gap)).max(1);
        let g = &mut self.gallery;
        if (g.grid.w(), g.cols, g.side, g.gap) != (grid.w(), cols, cell, gap) {
            // another size: the same pictures stay on the screen
            let top = if g.scroll > 0 { g.first_visible() } else { None };
            (g.grid, g.cols, g.side, g.gap) = (grid, cols, cell, gap);
            g.place();
            if let Some(n) = top {
                g.scroll += g.cell_rect(n).top - g.grid.top - g.header();
            }
        }
        g.grid = grid;
        g.clamp();
        if g.shown.is_empty() {
            return self.paint_empty(dc, r);
        }
        let (cells, heads) = self.gallery.visible(0);
        let last = cells.last().copied();
        for n in cells {
            self.paint_cell(dc, n);
        }
        for k in heads {
            let (s, g) = (&self.gallery.sections[k], &self.gallery);
            // the header of the month on the screen stays at the top
            let end = g.sections.get(k + 1).map_or(g.total, |s| s.y) - g.scroll;
            let y = r.top + (s.y - g.scroll).max(0).min(end - g.header());
            let b = RECT::new(r.left, y, r.right - bar, y + g.header() - self.look.sc(6));
            fill(dc, &b, t.bg);
            text(dc, &RECT::new(grid.left, b.top, grid.right, b.bottom), &s.title, self.look.font(15, 600), t.text, DT_VCENTER | DT_SINGLELINE);
        }
        // the next page is decoded once this one is
        for n in self.gallery.visible(self.gallery.grid.h()).0.into_iter().filter(|&n| Some(n) > last) {
            if let Some(&i) = self.gallery.shown.get(n) {
                self.thumbs.get(&self.gallery.items[i], cell as u32);
            }
        }
        self.thumbs.asked();
        self.paint_scroll(dc, RECT::new(r.right - bar, r.top, r.right, r.bottom));
    }

    fn paint_empty(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        let (big, small) = if self.gallery.scanning {
            (tr!("Looking for pictures…"), "")
        } else if !self.gallery.query.trim().is_empty() {
            (tr!("No picture has that in its name"), "")
        } else if self.gallery.source == Source::Favorites {
            (tr!("No favorites yet"), tr!("Select pictures and choose Add to favorites, or press F while viewing one."))
        } else {
            (tr!("No pictures here"), tr!("Rusty Photos shows the Pictures folder and the folders you add on the left."))
        };
        let mid = (r.top + r.bottom) / 2;
        text(dc, &RECT::new(r.left, mid - self.look.sc(80), r.right, mid - self.look.sc(20)), "\u{E8B9}", self.look.icons(44), t.muted, CENTER);
        text(dc, &RECT::new(r.left, mid - self.look.sc(12), r.right, mid + self.look.sc(20)), big, self.look.font(18, 600), t.text, CENTER);
        text(dc, &RECT::new(r.left + 20, mid + self.look.sc(22), r.right - 20, mid + self.look.sc(80)), small, self.look.font(14, 400), t.muted, DT_CENTER | DT_WORDBREAK);
    }

    fn paint_cell(&mut self, dc: HDC, n: usize) {
        let t = self.look.t;
        let r = self.gallery.cell_rect(n);
        let Some(&i) = self.gallery.shown.get(n) else { return };
        let item = &self.gallery.items[i];
        let (video, cloud) = (item.video, item.online_only);
        let selected = self.gallery.selected.contains(&item.path);
        let favorite = self.favorites.contains(&item.path);
        match self.thumbs.get(item, r.w() as u32) {
            Thumb::Ready(p) => {
                if p.w as i32 == r.w() && p.px.iter().all(|p| p >> 24 == 255) {
                    blit(dc, r.left, r.top, p.w as i32, &p.px);
                } else {
                    let back = pixel(t.card);
                    let px: Vec<u32> = p.px.iter().map(|&c| crate::pic::over(c, back)).collect();
                    picture(dc, &r, p.w as i32, p.h as i32, crate::pic::bytes(&px));
                }
            }
            other => {
                fill(dc, &r, t.card);
                if matches!(other, Thumb::Failed) {
                    let name = files::name(&item.path);
                    let glyph = if cloud { "\u{E753}" } else if video { "\u{E714}" } else { "\u{E8B9}" };
                    let mid = (r.top + r.bottom) / 2;
                    text(dc, &RECT::new(r.left, r.top, r.right, mid + self.look.sc(10)), glyph, self.look.icons(26), t.muted, CENTER);
                    text(dc, &RECT::new(r.left + 6, mid + self.look.sc(10), r.right - 6, r.bottom), &name, self.look.font(12, 400), t.muted, DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                }
            }
        }
        let small = self.look.sc(24);
        let badge = |ui: &Ui, x: i32, y: i32, glyph: &str, ink: u32| {
            let b = RECT::new(x, y, x + small, y + small);
            ellipse(dc, &b, rgb(30, 30, 30), rgb(30, 30, 30), 1);
            text(dc, &b, glyph, ui.look.icons(11), ink, CENTER);
        };
        let gap = self.look.sc(6);
        if video {
            badge(self, r.left + gap, r.bottom - small - gap, "\u{E768}", rgb(255, 255, 255));
        }
        if favorite {
            badge(self, r.right - small - gap, r.bottom - small - gap, "\u{EB52}", DARK.accent);
        }
        let line = |r: &RECT, n: i32, c: u32| {
            for e in [RECT::new(r.left, r.top, r.right, r.top + n), RECT::new(r.left, r.bottom - n, r.right, r.bottom), RECT::new(r.left, r.top, r.left + n, r.bottom), RECT::new(r.right - n, r.top, r.right, r.bottom)] {
                fill(dc, &e, c);
            }
        };
        if selected {
            line(&r, self.look.sc(4), t.accent);
        } else if self.gallery.cursor == Some(n) {
            line(&r, self.look.sc(2), t.text);
        }
        // the month's title covers what is under it
        let seen = RECT::new(r.left, r.top.max(self.gallery.grid.top + self.gallery.header() - self.look.sc(6)), r.right, r.bottom);
        self.hits.push((seen, Hit::Cell(n)));
        let hot = matches!(self.hover, Some(Hit::Cell(k) | Hit::Check(k)) if k == n);
        if selected || hot {
            let b = RECT::new(r.right - small - gap, r.top + gap, r.right - gap, r.top + gap + small);
            ellipse(dc, &b, if selected { t.accent } else { rgb(30, 30, 30) }, rgb(255, 255, 255), self.look.sc(1).max(1));
            if selected {
                text(dc, &b, "\u{E73E}", self.look.icons(12), t.on_accent, CENTER);
            }
            self.hits.push((b.inset(-gap / 2), Hit::Check(n)));
        }
    }

    fn paint_scroll(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        let g = &self.gallery;
        if g.total <= r.h() {
            return;
        }
        let bar = self.scroll_thumb(&r);
        let hot = self.hover == Some(Hit::Scroll) || matches!(self.drag, Drag::Scroll(_));
        let n = self.look.sc(if hot { 3 } else { 5 });
        round_rect(dc, &RECT::new(bar.left + n, bar.top, bar.right - n, bar.bottom), self.look.sc(3), t.muted);
        self.hits.push((r, Hit::Scroll));
        if matches!(self.drag, Drag::Scroll(_)) {
            // which month this is, while dragging through years
            let title = self.gallery.first_visible().and_then(|n| self.gallery.section_of(n)).map(|s| s.title.clone()).unwrap_or_default();
            let font = self.look.font(14, 600);
            let w = text_width(dc, &title, font) + self.look.sc(24);
            let y = (bar.top + bar.bottom) / 2 - self.look.sc(16);
            let b = RECT::new(r.left - w - self.look.sc(6), y, r.left - self.look.sc(6), y + self.look.sc(32));
            round_rect(dc, &b, self.look.sc(6), t.text);
            text(dc, &b, &title, font, t.bg, CENTER);
        }
    }

    fn scroll_thumb(&self, r: &RECT) -> RECT {
        let g = &self.gallery;
        let len = (r.h() as i64 * r.h() as i64 / g.total.max(1) as i64).max(self.look.sc(36) as i64) as i32;
        let y = r.top + (g.scroll as i64 * (r.h() - len) as i64 / (g.total - r.h()).max(1) as i64) as i32;
        RECT::new(r.left, y, r.right, y + len)
    }

    // ---- input ----

    pub(super) fn gallery_drag(&mut self) {
        let Drag::Scroll(start) = self.drag else { return };
        let g = &self.gallery;
        let r = RECT::new(0, g.grid.top, 1, g.grid.bottom);
        let len = self.scroll_thumb(&r).h();
        let room = (g.total - r.h()).max(1) as i64;
        let track = (r.h() - len).max(1) as i64;
        let from = self.drag_from.1;
        let y0 = r.top + (start as i64 * track / room) as i32;
        // from beside the thumb, it jumps to the mouse
        let grip = if (y0..y0 + len).contains(&from) { from - y0 } else { len / 2 };
        self.gallery.scroll = ((self.mouse.1 - grip - r.top) as i64 * room / track).clamp(0, room) as i32;
        self.gallery.clamp();
        self.redraw();
    }

    pub(super) fn gallery_wheel(&mut self, x: i32, notches: f64, ctrl: bool) {
        if ctrl {
            let n = self.gallery.cell as i32 + if notches > 0.0 { 1 } else { -1 };
            self.gallery.cell = n.clamp(0, 2) as usize;
            return;
        }
        let d = (notches * self.look.sc(150) as f64) as i32;
        if x < self.gallery.grid.left - self.look.sc(8) {
            self.gallery.side_scroll = (self.gallery.side_scroll - d).max(0);
        } else {
            self.gallery.scroll -= d;
            self.gallery.clamp();
        }
    }

    fn show_source(&mut self, s: Source) {
        self.gallery.source = s;
        self.gallery.scroll = 0;
        self.gallery.cursor = None;
        self.gallery.selected.clear();
        self.gallery.arrange(&self.favorites);
    }

    pub(super) fn gallery_click(&mut self, h: Hit) {
        match h {
            Hit::AllPhotos => self.show_source(Source::All),
            Hit::Favorites => self.show_source(Source::Favorites),
            Hit::Folder(i) => {
                if let Some(p) = self.gallery.nodes.get(i).map(|n| n.path.clone()) {
                    self.show_source(Source::Folder(p));
                }
            }
            Hit::Expand(i) => {
                if let Some(p) = self.gallery.nodes.get(i).map(|n| n.path.clone()) {
                    if !self.gallery.expanded.remove(&p) {
                        self.gallery.expanded.insert(p);
                    }
                    self.gallery.find_folders();
                }
            }
            Hit::AddFolder => {
                if let Some(p) = shell::pick_folder(self.hwnd) {
                    if self.gallery.roots().iter().any(|r| p.starts_with(r)) {
                        self.toast(tr!("That folder is already shown."));
                    } else {
                        self.gallery.folders.push(p);
                        self.folders_changed();
                    }
                }
            }
            Hit::ClearSearch => {
                self.gallery.query.clear();
                self.gallery.arrange(&self.favorites);
            }
            Hit::Sort => {
                let now = self.gallery.sort;
                let order = [Sort::Newest, Sort::Oldest, Sort::Name];
                let names = [tr!("Newest first"), tr!("Oldest first"), tr!("Name")];
                let items: Vec<(&str, bool)> = names.iter().zip(order).map(|(s, o)| (*s, o == now)).collect();
                if let Some(i) = self.menu_at(h, &items) {
                    self.gallery.sort = order[i];
                    self.gallery.scroll = 0;
                    self.gallery.arrange(&self.favorites);
                }
            }
            Hit::CellSize => self.gallery.cell = (self.gallery.cell + 1) % 3,
            Hit::Refresh => self.start_library(),
            Hit::Check(n) => self.select(n, true, false),
            Hit::Cell(n) => {
                let (ctrl, shift) = if self.hwnd == 0 { (false, false) } else { (shell::key_down(0x11), shell::key_down(0x10)) };
                if ctrl || shift || !self.gallery.selected.is_empty() {
                    self.select(n, true, shift);
                } else {
                    self.open_cell(n);
                }
            }
            Hit::ClearSelected => self.gallery.selected.clear(),
            Hit::CopySelected => {
                let paths: Vec<PathBuf> = self.gallery.selected_items().into_iter().map(|i| i.path).collect();
                self.copy_files(&paths);
            }
            Hit::DeleteSelected => self.delete(self.gallery.selected_items()),
            Hit::FavoriteSelected => {
                let paths: Vec<PathBuf> = self.gallery.selected.iter().cloned().collect();
                let all = paths.iter().all(|p| self.favorites.contains(p));
                self.set_favorite(&paths, !all);
            }
            _ => {}
        }
    }

    pub(super) fn copy_files(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() || self.hwnd == 0 {
            return;
        }
        let ok = shell::set_clipboard(self.hwnd, &[(shell::CF_HDROP, shell::file_list(paths))]);
        let n = paths.len();
        self.toast(match (ok, n) {
            (false, _) => tr!("The clipboard is in use by another program. Try again.").to_string(),
            (_, 1) => tr!("File copied").into(),
            _ => tf!("{0} files copied", n),
        });
    }

    fn folders_changed(&mut self) {
        if !self.quiet {
            if let Err(e) = library::write_paths("folders.txt", self.gallery.folders.iter()) {
                self.toast(tf!("The list of folders couldn't be saved: {0}", e));
            }
        }
        self.start_library();
    }

    /// Select a picture, or with `range` everything from the last one selected.
    fn select(&mut self, n: usize, toggle: bool, range: bool) {
        let Some(p) = self.gallery.item(n).map(|i| i.path.clone()) else { return };
        if range {
            let a = self.gallery.anchor.min(self.gallery.shown.len() - 1);
            for k in a.min(n)..=a.max(n) {
                if let Some(p) = self.gallery.item(k).map(|i| i.path.clone()) {
                    self.gallery.selected.insert(p);
                }
            }
        } else {
            if !(toggle && self.gallery.selected.remove(&p)) {
                self.gallery.selected.insert(p);
            }
            self.gallery.anchor = n;
        }
        self.gallery.cursor = Some(n);
    }

    fn open_cell(&mut self, n: usize) {
        self.gallery.cursor = Some(n);
        let list = self.gallery.list();
        self.open_list(list, n);
    }

    pub(super) fn gallery_menu(&mut self, x: i32, y: i32) {
        match self.at(x, y) {
            Some(Hit::Folder(i)) => {
                let Some(p) = self.gallery.nodes.get(i).map(|n| n.path.clone()) else { return };
                let added = self.gallery.folders.contains(&p);
                let items = [(tr!("Open in the file manager"), false), (tr!("Remove from Rusty Photos"), false)];
                match self.menu(x, y, &items[..if added { 2 } else { 1 }]) {
                    Some(0) => {
                        shell::execute(self.hwnd, "open", &p.to_string_lossy());
                    }
                    Some(1) => {
                        self.gallery.folders.retain(|f| *f != p);
                        self.show_source(Source::All);
                        self.folders_changed();
                    }
                    _ => {}
                }
            }
            Some(Hit::Cell(n) | Hit::Check(n)) => {
                let Some(item) = self.gallery.item(n).cloned() else { return };
                self.gallery.cursor = Some(n);
                let favorite = self.favorites.contains(&item.path);
                let r = self.menu(
                    x,
                    y,
                    &[
                        (tr!("Open"), false),
                        (tr!("Select"), self.gallery.selected.contains(&item.path)),
                        (tr!("Favorite"), favorite),
                        ("", false),
                        (tr!("Copy"), false),
                        (tr!("Open with…"), false),
                        (tr!("Show in its folder"), false),
                        ("", false),
                        (tr!("Delete"), false),
                    ],
                );
                match r {
                    Some(0) => self.open_cell(n),
                    Some(1) => self.select(n, true, false),
                    Some(2) => self.set_favorite(&[item.path], !favorite),
                    Some(4) => self.copy_files(&[item.path]),
                    Some(5) => shell::open_with(self.hwnd, &item.path),
                    Some(6) => {
                        shell::show_in_folder(&item.path);
                    }
                    Some(8) => self.delete(vec![item]),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub(super) fn gallery_char(&mut self, c: char) {
        if self.screen != Screen::Gallery || !self.gallery.typing || self.focus.is_some() {
            return;
        }
        match c {
            '\u{8}' => {
                self.gallery.query.pop();
            }
            '\u{16}' => {
                // Ctrl+V: one line of it
                if let Some(s) = paste_text(self.hwnd) {
                    self.gallery.query.extend(s.lines().next().unwrap_or("").chars().take(200));
                }
            }
            c if c >= ' ' && c != '\u{7F}' => self.gallery.query.push(c),
            _ => return,
        }
        self.gallery.scroll = 0;
        self.gallery.arrange(&self.favorites);
        self.redraw();
    }

    pub(super) fn gallery_key(&mut self, vk: usize, ctrl: bool, shift: bool) -> bool {
        if self.gallery.typing {
            match vk {
                0x1B => {
                    self.gallery.typing = false;
                    self.gallery.query.clear();
                    self.gallery.arrange(&self.favorites);
                }
                // Enter or down: on to the results
                0x0D | 0x28 => {
                    self.gallery.typing = false;
                    self.gallery.cursor = (!self.gallery.shown.is_empty()).then_some(0);
                }
                _ => return false,
            }
            return true;
        }
        let n = self.gallery.shown.len();
        let cur = self.gallery.cursor.map(|c| c.min(n.saturating_sub(1)));
        let page = (self.gallery.grid.h() / (self.gallery.side + self.gallery.gap).max(1)).max(1);
        let to = match vk {
            _ if n == 0 => None,
            0x25..=0x28 | 0x21 | 0x22 if cur.is_none() => self.gallery.first_visible(),
            0x25 => cur.map(|c| c.saturating_sub(1)),
            0x27 => cur.map(|c| (c + 1).min(n - 1)),
            0x26 | 0x28 => cur.map(|c| self.gallery.vertical(c, vk == 0x28)),
            0x21 | 0x22 => cur.map(|c| (0..page).fold(c, |c, _| self.gallery.vertical(c, vk == 0x22))),
            0x24 => Some(0),
            0x23 => Some(n - 1),
            _ => None,
        };
        if let Some(to) = to {
            if shift {
                if self.gallery.selected.is_empty() {
                    self.gallery.anchor = cur.unwrap_or(to);
                }
                self.select(to, false, true);
            }
            self.gallery.cursor = Some(to);
            self.gallery.show_cell(to);
            return true;
        }
        match (vk, ctrl) {
            (0x0D, _) => {
                if let Some(c) = cur.filter(|_| n > 0) {
                    self.open_cell(c);
                }
            }
            (0x20, _) => {
                if let Some(c) = cur.filter(|_| n > 0) {
                    self.select(c, true, false);
                }
            }
            (0x1B, _) => self.gallery.selected.clear(),
            (0x74, _) => self.start_library(),
            (0x46, true) => self.gallery.typing = true,
            (0x41, true) => self.gallery.selected = self.gallery.list().into_iter().map(|i| i.path).collect(),
            (0x43, true) => {
                let mut paths: Vec<PathBuf> = self.gallery.selected_items().into_iter().map(|i| i.path).collect();
                if paths.is_empty() {
                    paths.extend(cur.and_then(|c| self.gallery.item(c)).map(|i| i.path.clone()));
                }
                self.copy_files(&paths);
            }
            (0x2E, _) => {
                let mut items = self.gallery.selected_items();
                if items.is_empty() {
                    items.extend(cur.and_then(|c| self.gallery.item(c)).cloned());
                }
                self.delete(items);
            }
            (0xBB | 0x6B, true) => self.gallery.cell = (self.gallery.cell + 1).min(2),
            (0xBD | 0x6D, true) => self.gallery.cell = self.gallery.cell.saturating_sub(1),
            _ => return false,
        }
        true
    }

    /// Put the grid's cursor on the picture the viewer was showing.
    pub(super) fn gallery_follow(&mut self, path: &Path) {
        let g = &mut self.gallery;
        if let Some(n) = g.shown.iter().position(|&i| g.items[i].path == path) {
            g.cursor = Some(n);
            g.show_cell(n);
        }
    }
}

#[cfg(test)]
impl Gallery {
    pub fn replace_items(&mut self, items: Vec<Item>, favorites: &HashSet<PathBuf>) {
        self.items = items;
        self.find_folders();
        self.arrange(favorites);
    }
}
