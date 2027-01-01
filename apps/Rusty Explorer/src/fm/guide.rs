//! The file manager's window with made-up cloud folders, for the pictures of the guides (`--guide-shot`).
use super::*;
use crate::plugins::{Cell, ColumnDef, SideItem};

/// What a plugin adds: its items of the sidebar, and a folder with its column. The texts and symbols are the plugin's own.
struct Scene {
    id: &'static str,
    /// Label, path, glyph.
    side: &'static [(&'static str, &'static str, &'static str)],
    /// The open folder, and the folders of the tree under it.
    root: &'static str,
    folders: &'static [&'static str],
    /// Name, KB (0: a folder), status, glyph, tone.
    items: &'static [(&'static str, u64, &'static str, &'static str, &'static str)],
}
const HERE: (&str, &str) = ("E930", "ok");
const KEPT: (&str, &str) = ("EC61", "ok");
const SYNCING: (&str, &str) = ("E895", "accent");
const ONLINE: (&str, &str) = ("E753", "accent");
macro_rules! item {
    ($name:expr, $kb:expr, $text:expr, $k:expr) => {
        ($name, $kb, $text, $k.0, $k.1)
    };
}
const SCENES: &[Scene] = &[
    Scene {
        id: "onedrive",
        side: &[("OneDrive", r"C:\Users\Sam\OneDrive", "E753")],
        root: r"C:\Users\Sam\OneDrive",
        folders: &["Documents", "Pictures", "Projects"],
        items: &[
            item!("Documents", 0, "Available on this device", HERE),
            item!("Pictures", 0, "Online-only", ONLINE),
            item!("Projects", 0, "Always on this device", KEPT),
            item!("Budget 2027.xlsx", 48, "Available on this device", HERE),
            item!("Holiday plan.docx", 312, "Syncing", SYNCING),
            item!("House photos.zip", 184_320, "Online-only", ONLINE),
            item!("Presentation.pptx", 5_420, "Always on this device", KEPT),
            item!("Shopping list.txt", 2, "Available on this device", HERE),
        ],
    },
    Scene {
        id: "onedrive-sync",
        side: &[("OneDrive", r"C:\Users\Sam\OneDrive", "E753")],
        root: r"C:\Users\Sam\OneDrive",
        folders: &["Documents", "Pictures", "Projects"],
        items: &[
            item!("Documents", 0, "On this device", HERE),
            item!("Pictures", 0, "Online-only", ONLINE),
            item!("Projects", 0, "Always on this device", KEPT),
            item!("Budget 2027.xlsx", 48, "On this device", HERE),
            item!("Holiday plan.docx", 312, "Waiting to sync", SYNCING),
            item!("House photos.zip", 184_320, "Online-only", ONLINE),
            item!("Presentation.pptx", 5_420, "Downloading", SYNCING),
            item!("Shopping list.txt", 2, "On this device", HERE),
        ],
    },
    Scene {
        id: "google-drive",
        side: &[("Google Drive (G:)", r"G:\My Drive", "E753"), ("Shared drives", r"G:\Shared drives", "E716")],
        root: r"G:\My Drive",
        folders: &["Documents", "Photos", "Recipes"],
        items: &[
            item!("Documents", 0, "Synced", HERE),
            item!("Photos", 0, "In Google Drive", ("E753", "dim")),
            item!("Recipes", 0, "Available offline", KEPT),
            item!("Budget 2027.xlsx", 48, "Synced", HERE),
            item!("Holiday plan.docx", 312, "Syncing", SYNCING),
            item!("House photos.zip", 184_320, "In Google Drive", ("E753", "dim")),
            item!("Presentation.pptx", 5_420, "Available offline", KEPT),
            item!("Shopping list.txt", 2, "Synced", HERE),
        ],
    },
];
pub const IDS: [&str; 3] = ["onedrive", "onedrive-sync", "google-drive"];

/// Draws the window at 0, 0 of the DC; where the plugin's part of the sidebar and its column are in it.
pub fn draw(dc: HDC, id: &str, w: i32, h: i32) -> Option<(RECT, RECT)> {
    let scene = SCENES.iter().find(|s| s.id == id)?;
    let glyph = |hex: &str| u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    // never shown: the layout asks it for its size
    let hwnd = unsafe { CreateWindowExW(0, wz("STATIC").as_ptr(), wz("").as_ptr(), WS_POPUP, 0, 0, w, h, 0, 0, hinst(), std::ptr::null_mut()) };
    if hwnd == 0 {
        return None;
    }
    let mut e = Explorer::new(Loc::Local(scene.root.into()), None);
    (e.hwnd, e.dpi, e.fonts) = (hwnd, 96, Fonts::new(96));
    // nothing of this PC's
    let mut cfg = Config::default();
    let places = [("Desktop", r"C:\Users\Sam\Desktop"), ("Downloads", r"C:\Users\Sam\Downloads"), ("Music", r"C:\Users\Sam\Music")];
    for s in cfg.sections.iter_mut().filter(|s| s.title == "Quick access") {
        s.items = places.iter().map(|(l, p)| SidebarItem { label: l.to_string(), target: p.to_string() }).collect();
    }
    cfg.view_mode = View::Details.to_u8();
    cfg.col_widths = vec![270, 230, 160, 110];
    (cfg.show_ext, cfg.sort_col, cfg.sort_asc) = (true, 0, true);
    e.cfg = cfg;
    let d = &mut e.side_data;
    d.drives = vec![("Local Disk (C:)".into(), r"C:\".into(), -1, DRIVE_FIXED)];
    d.plugin_items = scene.side.iter().map(|(label, path, g)| SideItem { plugin: id.into(), label: label.to_string(), path: path.to_string(), glyph: glyph(g).unwrap_or(g::CLOUD), expandable: true, ..Default::default() }).collect();
    d.open.insert(scene.root.to_lowercase());
    let kids = scene.folders.iter().map(|n| sidebar::Child { name: n.to_string(), path: join_path(scene.root, n), cloud: sidebar::Cloud::None }).collect();
    d.children.insert(scene.root.to_lowercase(), kids);
    e.side = sidebar::build(&e.cfg, &e.side_data);
    e.plugin_col = Some((scene.root.into(), ColumnDef { plugin: id.into(), id: "status".into(), title: "Status".into() }));
    // December 2026, in the units of Windows
    const DAY: u64 = 864_000_000_000;
    let start = (1_796_083_200 + 11_644_473_600) * 10_000_000u64;
    for (i, (name, kb, text, g, tone)) in scene.items.iter().enumerate() {
        let mut it = Item::new(name, if *kb == 0 { Kind::Dir } else { Kind::File });
        (it.size, it.mtime) = (kb * 1024, start + (i as u64 * 7 % 25) * DAY + (i as u64 * 53 % 600) * (DAY / 1440));
        e.tabs[0].items.push(it);
        e.plugin_cells.insert(name.to_string(), Cell { text: text.to_string(), glyph: glyph(g), tone: tone.to_string() });
    }
    e.tabs[0].free = Some((212 << 30, 476 << 30));
    e.rebuild_view(0);
    e.layout();
    let all = gfx::rc(0, 0, w, h);
    e.paint_rc = all;
    let t = gfx::theme();
    e.draw(dc, &all);
    // the box itself is a window of its own
    let sr = e.r_search;
    gfx::label(dc, tr!("Search"), &gfx::rc(sr.left + 36, sr.top, sr.right - 8, sr.bottom), t.dim, e.fonts.ui);
    let ours: Vec<usize> = (0..e.side.len()).filter(|&i| matches!(e.side[i].extra, sidebar::Extra::Plugin(_))).collect();
    let section = e.side.get(*ours.first()?)?.section;
    let last = (0..e.side.len()).filter(|&i| e.side[i].section == section).max()?;
    let (top, bottom) = (sidebar::span(&e.side, ours[0], 96).0, sidebar::span(&e.side, last, 96).1);
    let side = gfx::rc(e.r_side.left + 4, e.r_side.top + top, e.r_side.right - 4, e.r_side.top + bottom);
    let (l, r) = e.col_x(1);
    let rows = e.item_rect(e.tabs[0].view.len().checked_sub(1)?);
    let column = gfx::rc(l + 2, e.r_header.top + 2, r - 2, rows.bottom + 4);
    e.drop_fonts();
    unsafe { DestroyWindow(hwnd) };
    Some((side, column))
}
