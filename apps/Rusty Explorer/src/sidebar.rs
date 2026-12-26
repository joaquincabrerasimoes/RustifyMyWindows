//! The file manager's navigation pane. Fully user customizable: any number of
//! sections (rename, reorder, hide, collapse, delete), user items (any folder,
//! drive, UNC path or FTP location; rename, reorder, move between sections, drag
//! and drop to pin), plus automatic Drives and Network sections.
use crate::config::{Config, SectionKind};
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::icons;
use crate::sys::*;
use crate::util::*;
use crate::vfs::{self, Loc};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Extra {
    None,
    Drive(String),
    Mapped(String),
    NetLoc(usize),
    Ftp(String),
    /// From a plugin (its id).
    Plugin(String),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub header: bool,
    pub section: usize,
    /// Index into the section's user items (custom sections only).
    pub custom: Option<usize>,
    pub label: String,
    pub target: Option<Loc>,
    pub key: String,
    pub icon: i32,
    pub glyph: char,
    pub extra: Extra,
    pub dim: bool,
    pub collapsed: bool,
    /// Tree level (0 = top) and whether it can be expanded (plugin items and their folders).
    pub depth: u8,
    pub expandable: bool,
    pub expanded: bool,
}

#[derive(Default)]
pub struct Data {
    pub drives: Vec<(String, String, i32, u32)>,
    pub mapped: Vec<(String, String, bool, i32)>,
    pub icons: HashMap<String, i32>,
    /// Items plugins add to the Cloud section.
    pub plugin_items: Vec<crate::plugins::SideItem>,
    /// Expanded tree nodes (lower-case paths) and the subfolders read for them: (name, path).
    pub open: std::collections::HashSet<String>,
    pub children: HashMap<String, Vec<(String, String)>>,
}

/// Subfolders of a tree node, read on a worker thread and posted as Box<(path, folders)>.
pub fn fetch_children(hwnd: HWND, msg: u32, path: String) {
    std::thread::spawn(move || {
        let mut v: Vec<(String, String)> = vec![];
        if let Ok(rd) = std::fs::read_dir(&path) {
            for e in rd.flatten().take(2000) {
                let Ok(md) = e.metadata() else { continue };
                if !md.is_dir() {
                    continue;
                }
                use std::os::windows::fs::MetadataExt;
                // hidden and system folders stay out of the tree, like Explorer's
                if md.file_attributes() & 0x6 != 0 {
                    continue;
                }
                v.push((e.file_name().to_string_lossy().to_string(), e.path().display().to_string()));
            }
        }
        v.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        post_box(hwnd, msg, 0, (path, v));
    });
}

/// Gather drives, mapped drives and item icons on a worker thread.
pub fn fetch(hwnd: HWND, msg: u32, targets: Vec<String>) {
    std::thread::spawn(move || {
        com_init();
        let mut d = Data::default();
        for di in vfs::drives(false) {
            d.drives.push((di.label, di.root, di.icon, di.dtype));
        }
        for m in vfs::mapped_drives() {
            let icon = if m.connected { icons::path_icon_sync(&format!("{}\\", m.local)) } else { -1 };
            d.mapped.push((m.local, m.remote, m.connected, icon));
        }
        d.plugin_items = crate::plugins::sidebar_items();
        for it in &d.plugin_items {
            let of = if it.icon.is_empty() { &it.path } else { &it.icon };
            if !it.icon.is_empty() || std::path::Path::new(of).is_dir() {
                d.icons.insert(it.path.clone(), icons::path_icon_sync(of));
            }
        }
        // also shown on tabs and in the details pane, so always read
        for l in [Loc::ThisPc, Loc::Network, Loc::Recycle] {
            if let Some(i) = vfs::place_icon(&l) {
                d.icons.insert(l.key(), i);
            }
        }
        for t in targets {
            let loc = Loc::parse(&t);
            if let Some(i) = loc.as_ref().and_then(|l| d.icons.get(&l.key())).copied() {
                d.icons.insert(t, i);
                continue;
            }
            if let Some(Loc::Local(p)) = loc {
                // Avoid hanging on unreachable network paths.
                if !p.starts_with("\\\\") {
                    d.icons.insert(t.clone(), icons::path_icon_sync(&p));
                }
            }
        }
        post_box(hwnd, msg, 0, d);
    });
}

fn glyph_for(target: &str) -> char {
    let l = target.to_ascii_lowercase();
    if l == "shell:thispc" {
        g::PC
    } else if l == "shell:network" {
        g::NETWORK
    } else if l == "shell:recycle" {
        g::RECYCLE
    } else if l.starts_with("ftp://") {
        g::GLOBE
    } else if l.starts_with("\\\\") {
        g::NETWORK
    } else {
        g::FOLDER
    }
}

pub fn build(cfg: &Config, data: &Data) -> Vec<Entry> {
    let mut v = Vec::new();
    for (si, s) in cfg.sections.iter().enumerate() {
        if !s.visible {
            continue;
        }
        // the Cloud section only shows when a plugin adds something
        if s.kind == SectionKind::Cloud && data.plugin_items.is_empty() {
            continue;
        }
        v.push(Entry {
            header: true,
            section: si,
            custom: None,
            label: s.title.clone(),
            target: None,
            key: String::new(),
            icon: -1,
            glyph: '\0',
            extra: Extra::None,
            dim: false,
            collapsed: s.collapsed,
            depth: 0,
            expandable: false,
            expanded: false,
        });
        if s.collapsed {
            continue;
        }
        let mut item = |label: String, target: Option<Loc>, icon: i32, glyph: char, extra: Extra, custom: Option<usize>, dim: bool| {
            let key = target.as_ref().map(|t| t.key()).unwrap_or_default();
            v.push(Entry { header: false, section: si, custom, label, target, key, icon, glyph, extra, dim, collapsed: false, depth: 0, expandable: false, expanded: false });
        };
        match s.kind {
            SectionKind::Custom => {
                for (ii, it) in s.items.iter().enumerate() {
                    let target = Loc::parse(&it.target);
                    let icon = data.icons.get(&it.target).copied().unwrap_or(-1);
                    item(it.label.clone(), target, icon, glyph_for(&it.target), Extra::None, Some(ii), false);
                }
            }
            SectionKind::Drives => {
                for (label, root, icon, dtype) in &data.drives {
                    if *dtype == DRIVE_REMOTE {
                        continue;
                    }
                    item(label.clone(), Some(Loc::Local(root.clone())), *icon, g::DRIVE, Extra::Drive(root.clone()), None, false);
                }
            }
            SectionKind::Network => {
                for (local, remote, connected, icon) in &data.mapped {
                    let r = remote.trim_start_matches('\\');
                    let (srv, share) = r.split_once('\\').unwrap_or((r, ""));
                    let label = format!("{} ({}) ({})", if share.is_empty() { srv } else { share }, srv, local);
                    item(label, Some(Loc::Local(format!("{local}\\"))), *icon, g::MAP_DRIVE, Extra::Mapped(local.clone()), None, !connected);
                }
                for (ni, n) in cfg.netlocs.iter().enumerate() {
                    item(n.name.clone(), Loc::parse(&n.path), -1, g::NETWORK, Extra::NetLoc(ni), None, false);
                }
                for f in &cfg.ftp {
                    item(f.name.clone(), Some(Loc::Ftp(f.id.clone(), if f.path.is_empty() { "/".into() } else { f.path.clone() })), -1, g::GLOBE, Extra::Ftp(f.id.clone()), None, false);
                }
            }
            SectionKind::Cloud => {
                for it in &data.plugin_items {
                    let icon = data.icons.get(&it.path).copied().unwrap_or(-1);
                    let target = Some(Loc::Local(it.path.clone()));
                    let key = Loc::Local(it.path.clone()).key();
                    let open = data.open.contains(&it.path.to_lowercase());
                    v.push(Entry {
                        header: false,
                        section: si,
                        custom: None,
                        label: it.label.clone(),
                        target,
                        key,
                        icon,
                        glyph: it.glyph,
                        extra: Extra::Plugin(it.plugin.clone()),
                        dim: it.dim,
                        collapsed: false,
                        depth: 0,
                        expandable: it.expandable,
                        expanded: it.expandable && open,
                    });
                    if it.expandable && open {
                        add_tree(&mut v, si, &it.path, 1, data);
                    }
                }
            }
        }
    }
    v
}

/// The open subfolders of an expanded node, depth first.
fn add_tree(v: &mut Vec<Entry>, si: usize, path: &str, depth: u8, data: &Data) {
    let Some(kids) = data.children.get(&path.to_lowercase()) else { return };
    for (name, p) in kids {
        let open = data.open.contains(&p.to_lowercase());
        v.push(Entry {
            header: false,
            section: si,
            custom: None,
            label: name.clone(),
            target: Some(Loc::Local(p.clone())),
            key: Loc::Local(p.clone()).key(),
            icon: -1,
            glyph: g::FOLDER,
            extra: Extra::None,
            dim: false,
            collapsed: false,
            depth,
            expandable: depth < 12,
            expanded: open,
        });
        if open {
            add_tree(v, si, p, depth + 1, data);
        }
    }
}

/// The expand chevron of a tree entry, as an x range inside the row.
pub fn chevron_x(e: &Entry, left: i32, dpi: u32) -> (i32, i32) {
    let x = left + sc(6, dpi) + e.depth as i32 * sc(14, dpi);
    (x, x + sc(16, dpi))
}

pub fn header_h(dpi: u32) -> i32 {
    sc(30, dpi)
}
pub fn item_h(dpi: u32) -> i32 {
    sc(30, dpi)
}
pub fn entry_h(e: &Entry, dpi: u32) -> i32 {
    if e.header {
        header_h(dpi)
    } else {
        item_h(dpi)
    }
}
pub fn content_height(entries: &[Entry], dpi: u32) -> i32 {
    entries.iter().map(|e| entry_h(e, dpi)).sum::<i32>() + sc(8, dpi)
}
/// Entry index at a y offset inside the pane (already including scroll).
pub fn hit(entries: &[Entry], y: i32, dpi: u32) -> Option<usize> {
    let mut top = sc(4, dpi);
    for (i, e) in entries.iter().enumerate() {
        let h = entry_h(e, dpi);
        if y >= top && y < top + h {
            return Some(i);
        }
        top += h;
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub fn draw(dc: HDC, r: &RECT, entries: &[Entry], scroll: i32, cur_key: &str, hover: Option<usize>, drop_hint: Option<usize>, f: &Fonts, t: &Theme) {
    let dpi = f.dpi;
    gfx::fill(dc, r, t.sidebar);
    let mut y = r.top + sc(4, dpi) - scroll;
    for (i, e) in entries.iter().enumerate() {
        let h = entry_h(e, dpi);
        let row = gfx::rc(r.left + sc(6, dpi), y, r.right - sc(6, dpi), y + h);
        y += h;
        if row.bottom < r.top || row.top > r.bottom {
            continue;
        }
        if e.header {
            if hover == Some(i) {
                gfx::round_fill(dc, &row, sc(4, dpi), t.hover);
            }
            let chev = gfx::rcw(row.left + sc(2, dpi), row.top, sc(16, dpi), h);
            gfx::glyph(dc, f.icon_sm, if e.collapsed { g::CHEVRON_RIGHT } else { g::CHEVRON_DOWN }, &chev, t.dim);
            let lr = gfx::rc(chev.right + sc(4, dpi), row.top, row.right - sc(4, dpi), row.bottom);
            gfx::label(dc, &e.label, &lr, t.dim, f.bold);
        } else {
            let selected = !e.key.is_empty() && e.key.eq_ignore_ascii_case(cur_key);
            if drop_hint == Some(i) {
                gfx::round_fill(dc, &row, sc(4, dpi), t.sel_hover);
                gfx::round_frame(dc, &row, sc(4, dpi), t.accent);
            } else if selected {
                gfx::round_fill(dc, &row, sc(4, dpi), if hover == Some(i) { t.sel_hover } else { t.sel });
                gfx::round_fill(dc, &gfx::rc(row.left, row.top + sc(8, dpi), row.left + sc(3, dpi), row.bottom - sc(8, dpi)), sc(1, dpi), t.accent);
            } else if hover == Some(i) {
                gfx::round_fill(dc, &row, sc(4, dpi), t.hover);
            }
            let indent = e.depth as i32 * sc(14, dpi);
            if e.expandable {
                let (cx0, cx1) = chevron_x(e, r.left, dpi);
                gfx::glyph(dc, f.icon_sm, if e.expanded { g::CHEVRON_DOWN } else { g::CHEVRON_RIGHT }, &gfx::rc(cx0, row.top, cx1, row.bottom), t.dim);
            }
            let ir = gfx::rcw(row.left + sc(18, dpi) + indent, row.top, sc(20, dpi), h);
            if e.icon >= 0 {
                icons::draw_centered(dc, e.icon, &ir, icons::Size::Small);
            } else {
                gfx::glyph(dc, f.icon, e.glyph, &ir, if e.dim { t.dim } else { t.accent });
            }
            let lr = gfx::rc(ir.right + sc(8, dpi), row.top, row.right - sc(4, dpi), row.bottom);
            gfx::label(dc, &e.label, &lr, if e.dim { t.dim } else { t.text }, f.ui);
        }
    }
}
