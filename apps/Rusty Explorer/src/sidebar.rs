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
    /// Folders synced with a cloud: where their content is.
    pub cloud: Cloud,
}

/// `Entry::section` of what Folder Options adds, which isn't a section of the user.
pub const RECENT: usize = usize::MAX;
pub const ALL_FOLDERS: usize = usize::MAX - 1;
pub const LIBRARIES: usize = usize::MAX - 2;
/// Key of such a part in the config's `collapsed_groups`.
pub fn part_key(section: usize) -> &'static str {
    if section == LIBRARIES { "side-libraries" } else { "side-folders" }
}

/// Where the content of a folder in a cloud is, as far as its attributes say.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Cloud {
    /// Not a cloud folder.
    #[default]
    None,
    Here,
    Online,
    Syncing,
}

/// Placeholders (Cloud Files) show themselves to this thread as what they are: Windows hides their
/// tag from programs that don't ask.
fn expose_placeholders() {
    type Set = unsafe extern "system" fn(i8) -> i8;
    unsafe {
        let p = GetProcAddress(LoadLibraryW(wz("ntdll.dll").as_ptr()), b"RtlSetThreadPlaceholderCompatibilityMode\0".as_ptr());
        // (Windows 10 1709)
        if !p.is_null() {
            std::mem::transmute::<*const core::ffi::c_void, Set>(p)(2 /*PHCM_EXPOSE_PLACEHOLDERS*/);
        }
    }
}
/// From the attributes and the reparse tag of a folder.
fn cloud_of(attrs: u32, tag: u32) -> Cloud {
    const PINNED: u32 = 0x80000;
    const UNPINNED: u32 = 0x100000;
    // IO_REPARSE_TAG_CLOUD..CLOUD_F
    let placeholder = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 && tag & 0xFFFF_0FFF == 0x9000_001A;
    if crate::cloudfiles::online_only(attrs) || attrs & UNPINNED != 0 {
        return Cloud::Online;
    }
    if placeholder && !in_sync(attrs, tag) {
        return Cloud::Syncing;
    }
    if placeholder || attrs & PINNED != 0 { Cloud::Here } else { Cloud::None }
}
fn in_sync(attrs: u32, tag: u32) -> bool {
    type State = unsafe extern "system" fn(u32, u32) -> u32;
    static F: std::sync::OnceLock<Option<State>> = std::sync::OnceLock::new();
    // missing on Windows without the cloud files feature
    let f = F.get_or_init(|| unsafe {
        let m = LoadLibraryW(wz("cldapi.dll").as_ptr());
        if m == 0 {
            return None;
        }
        let p = GetProcAddress(m, b"CfGetPlaceholderStateFromAttributeTag\0".as_ptr());
        if p.is_null() { None } else { Some(std::mem::transmute::<*const core::ffi::c_void, State>(p)) }
    });
    let Some(f) = f else { return true };
    let s = unsafe { f(attrs, tag) };
    // CF_PLACEHOLDER_STATE_INVALID, or not a placeholder: nothing is known
    s == u32::MAX || s & 1 == 0 || s & 8 /*IN_SYNC*/ != 0
}
/// The same for one path. Reads the disk.
fn cloud_at(path: &str) -> Cloud {
    if is_root_path(path) {
        return Cloud::None;
    }
    let mut fd: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let p = long_path(path.trim_end_matches('\\'));
    let h = unsafe { FindFirstFileExW(p.as_ptr(), FIND_EX_INFO_BASIC, &mut fd, FIND_EX_SEARCH_NAME_MATCH, std::ptr::null_mut(), 0) };
    if h == INVALID_HANDLE_VALUE {
        return Cloud::None;
    }
    unsafe { FindClose(h) };
    cloud_of(fd.dwFileAttributes, fd.dwReserved0)
}

/// A folder of a tree.
#[derive(Clone, Debug)]
pub struct Child {
    pub name: String,
    pub path: String,
    pub cloud: Cloud,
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
    pub children: HashMap<String, Vec<Child>>,
    /// Libraries of Windows: name, path, icon.
    pub libraries: Vec<(String, String, i32)>,
    /// Cloud state of the user's items and those of plugins, by path in lower case.
    pub cloud: HashMap<String, Cloud>,
}

/// Subfolders of a tree node, read on a worker thread and posted as Box<(path, folders)>.
pub fn fetch_children(hwnd: HWND, msg: u32, path: String) {
    std::thread::spawn(move || {
        expose_placeholders();
        let (hidden, system, cloud) = {
            let c = crate::config::get();
            (c.show_hidden, c.show_system, c.nav_cloud_status)
        };
        let mut v: Vec<Child> = vec![];
        let _ = vfs::for_each_entry(&path, |fd| {
            let a = fd.dwFileAttributes;
            let name = from_wz(&fd.cFileName);
            if a & FILE_ATTRIBUTE_DIRECTORY == 0 || name == "." || name == ".." {
                return true;
            }
            // hidden and system folders stay out of the tree, like Explorer's, unless they are shown
            if if hidden { !crate::fm::attrs_shown(a, hidden, system) } else { a & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 } {
                return true;
            }
            v.push(Child { path: join_path(&path, &name), name, cloud: if cloud { cloud_of(a, fd.dwReserved0) } else { Cloud::None } });
            v.len() < 2000
        });
        v.sort_by_cached_key(|c| c.name.to_lowercase());
        post_box(hwnd, msg, 0, (path, v));
    });
}

/// Gather drives, mapped drives and item icons on a worker thread.
pub fn fetch(hwnd: HWND, msg: u32, targets: Vec<String>) {
    std::thread::spawn(move || {
        com_init();
        expose_placeholders();
        let (libraries, cloud) = {
            let c = crate::config::get();
            (c.nav_libraries, c.nav_cloud_status)
        };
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
                let dll = it.icon.to_ascii_lowercase().ends_with(".dll");
                let icon = if dll { crate::appicons::inside(of) } else { None };
                d.icons.insert(it.path.clone(), icon.unwrap_or_else(|| icons::path_icon_sync(of)));
            }
        }
        if libraries {
            for (name, path) in vfs::libraries() {
                let icon = icons::path_icon_sync(&path);
                d.libraries.push((name, path, icon));
            }
        }
        if cloud {
            let plugins = d.plugin_items.iter().map(|i| i.path.clone());
            for p in plugins.chain(targets.iter().filter(|t| t.as_bytes().get(1) == Some(&b':')).cloned()).collect::<Vec<_>>() {
                let c = cloud_at(&p);
                if c != Cloud::None {
                    d.cloud.insert(p.to_lowercase(), c);
                }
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

pub const RECENT_GLYPH: char = '\u{E81C}';
pub const LIBRARY_GLYPH: char = '\u{E8F1}';

fn glyph_for(target: &str) -> char {
    let l = target.to_ascii_lowercase();
    if l == "shell:thispc" {
        g::PC
    } else if l == "shell:network" {
        g::NETWORK
    } else if l == "shell:recycle" {
        g::RECYCLE
    } else if l == "shell:recent" {
        RECENT_GLYPH
    } else if l.ends_with(".library-ms") {
        LIBRARY_GLYPH
    } else if l.starts_with("ftp://") {
        g::GLOBE
    } else if l.starts_with("\\\\") {
        g::NETWORK
    } else {
        g::FOLDER
    }
}

/// An entry with only the usual in it.
fn plain(section: usize, label: String, target: Option<Loc>, icon: i32, glyph: char) -> Entry {
    let key = target.as_ref().map(|t| t.key()).unwrap_or_default();
    Entry {
        header: false,
        section,
        custom: None,
        label,
        target,
        key,
        icon,
        glyph,
        extra: Extra::None,
        dim: false,
        collapsed: false,
        depth: 0,
        expandable: false,
        expanded: false,
        cloud: Cloud::None,
    }
}

pub fn build(cfg: &Config, data: &Data) -> Vec<Entry> {
    let mut v = Vec::new();
    let shut = |section: usize| cfg.collapsed_groups.split(',').any(|k| k.trim() == part_key(section));
    if cfg.recent_files || cfg.frequent_folders {
        v.push(plain(RECENT, tr!("Recent").into(), Some(Loc::Recent), -1, RECENT_GLYPH));
    }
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
            cloud: Cloud::None,
        });
        if s.collapsed {
            continue;
        }
        let mut item = |label: String, target: Option<Loc>, icon: i32, glyph: char, extra: Extra, custom: Option<usize>, dim: bool| {
            let key = target.as_ref().map(|t| t.key()).unwrap_or_default();
            v.push(Entry { header: false, section: si, custom, label, target, key, icon, glyph, extra, dim, collapsed: false, depth: 0, expandable: false, expanded: false, cloud: Cloud::None });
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
                    // the tree that follows the current folder, when there is no tree of its own
                    if cfg.nav_follow && !cfg.nav_all_folders {
                        add_root(&mut v, si, label.clone(), root, *icon, Extra::Drive(root.clone()), data);
                        continue;
                    }
                    v.push(Entry { extra: Extra::Drive(root.clone()), ..plain(si, label.clone(), Some(Loc::Local(root.clone())), *icon, g::DRIVE) });
                }
            }
            SectionKind::Network => {
                for (local, remote, connected, icon) in &data.mapped {
                    let r = remote.trim_start_matches('\\');
                    let (srv, share) = r.split_once('\\').unwrap_or((r, ""));
                    let mut label = format!("{} ({})", if share.is_empty() { srv } else { share }, srv);
                    if cfg.drive_letters {
                        label += &format!(" ({local})");
                    }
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
                        cloud: Cloud::None,
                    });
                    if it.expandable && open {
                        add_tree(&mut v, si, &it.path, 1, data);
                    }
                }
            }
        }
    }
    let header = |v: &mut Vec<Entry>, section: usize, title: &str| {
        let collapsed = shut(section);
        v.push(Entry { header: true, collapsed, ..plain(section, title.into(), None, -1, '\0') });
        !collapsed
    };
    if cfg.nav_libraries && !data.libraries.is_empty() && header(&mut v, LIBRARIES, tr!("Libraries")) {
        for (name, path, icon) in &data.libraries {
            v.push(plain(LIBRARIES, name.clone(), Some(Loc::Library(path.clone())), *icon, LIBRARY_GLYPH));
        }
    }
    if cfg.nav_all_folders && header(&mut v, ALL_FOLDERS, tr!("All folders")) {
        for (label, root, icon, _) in &data.drives {
            add_root(&mut v, ALL_FOLDERS, label.clone(), root, *icon, Extra::None, data);
        }
    }
    if cfg.nav_cloud_status {
        for e in v.iter_mut().filter(|e| e.cloud == Cloud::None) {
            if let Some(Loc::Local(p)) = &e.target {
                e.cloud = data.cloud.get(&p.to_lowercase()).copied().unwrap_or_default();
            }
        }
    }
    v
}

/// A drive that can be expanded, and what is open in it.
fn add_root(v: &mut Vec<Entry>, si: usize, label: String, root: &str, icon: i32, extra: Extra, data: &Data) {
    let open = data.open.contains(&root.to_lowercase());
    v.push(Entry { extra, expandable: true, expanded: open, ..plain(si, label, Some(Loc::Local(root.to_string())), icon, g::DRIVE) });
    if open {
        add_tree(v, si, root, 1, data);
    }
}

/// The open subfolders of an expanded node, depth first.
fn add_tree(v: &mut Vec<Entry>, si: usize, path: &str, depth: u8, data: &Data) {
    let Some(kids) = data.children.get(&path.to_lowercase()) else { return };
    for Child { name, path: p, cloud } in kids {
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
            expandable: depth < 60,
            expanded: open,
            cloud: *cloud,
        });
        if open {
            add_tree(v, si, p, depth + 1, data);
        }
    }
}

/// Deep folders stop moving to the right, or there would be no room for their names.
fn indent(e: &Entry, dpi: u32) -> i32 {
    e.depth.min(12) as i32 * sc(14, dpi)
}

/// The expand chevron of a tree entry, as an x range inside the row.
pub fn chevron_x(e: &Entry, left: i32, dpi: u32) -> (i32, i32) {
    let x = left + sc(6, dpi) + indent(e, dpi);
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
/// Top and bottom of an entry inside the content.
pub fn span(entries: &[Entry], i: usize, dpi: u32) -> (i32, i32) {
    let top = sc(4, dpi) + entries[..i].iter().map(|e| entry_h(e, dpi)).sum::<i32>();
    (top, top + entry_h(&entries[i], dpi))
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
            let indent = indent(e, dpi);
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
            let mut lr = gfx::rc(ir.right + sc(8, dpi), row.top, row.right - sc(4, dpi), row.bottom);
            let mark = match e.cloud {
                Cloud::None => None,
                Cloud::Here => Some((g::CHECK, t.dim)),
                Cloud::Online => Some((g::CLOUD, t.accent)),
                Cloud::Syncing => Some(('\u{E895}', t.accent)),
            };
            if let Some((ch, col)) = mark {
                lr.right -= sc(20, dpi);
                gfx::glyph(dc, f.icon_sm, ch, &gfx::rcw(lr.right + sc(2, dpi), row.top, sc(18, dpi), h), col);
            }
            gfx::label(dc, &e.label, &lr, if e.dim { t.dim } else { t.text }, f.ui);
        }
    }
}
