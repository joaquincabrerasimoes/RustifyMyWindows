//! Rusty Explorer's own right-click menu for files, folders, folder backgrounds and
//! the desktop. Drawn by `popmenu` and fully user configurable: built-in actions,
//! user commands with placeholders, native shell verbs promoted to the top level,
//! user submenus and a lazily built "More options" submenu with the native
//! IContextMenu items (the only part that touches shell extensions).
//!
//! The definition is stored in `contextmenu.ini` next to `config.ini` (see
//! `menu_path`). It is a separate file because it is a tree that only this
//! module and its editor touch, it can be reset or shared on its own, and
//! `config.ini` is rewritten by every other setting change.
use crate::fileops::{self, IID_ICONTEXTMENU, IID_ICONTEXTMENU2, IID_ICONTEXTMENU3, IID_IDATAOBJECT, IID_ISHELLFOLDER};
use crate::popmenu::{self, Icon, PItem, Sub};
use crate::sys::*;
use crate::transfer::{self, Ep, Op, Policy};
use crate::util::*;
use crate::vfs::Loc;
use core::ffi::c_void;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

// ------------------------------------------------------------------ model
pub const ON_FILE: u8 = 1;
pub const ON_FOLDER: u8 = 2;
pub const ON_BACKGROUND: u8 = 4;
pub const ON_DESKTOP: u8 = 8;
pub const ON_MULTI: u8 = 16;
/// Only for the commands of the taskbar's menu (tbmenu.rs), which are nowhere else.
pub const ON_TASKBAR: u8 = 32;
pub const ON_ALL: u8 = 31;
const ON_NAMES: [(u8, &str); 6] = [(ON_TASKBAR, "taskbar"), (ON_FILE, "file"), (ON_FOLDER, "folder"), (ON_BACKGROUND, "background"), (ON_DESKTOP, "desktop"), (ON_MULTI, "multi")];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// One of `BUILTINS` (by id).
    Builtin(String),
    /// User command line.
    Custom,
    /// A native shell verb shown at the top level.
    Native,
    /// What a program adds to Windows' menu, by itself (`progmenu.rs`).
    Program,
    /// "More options": the native shell menu as a submenu.
    More,
    Sep,
    /// User submenu (`children`).
    Folder,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    /// Text (empty: the built-in's default).
    pub label: String,
    /// "" (default), a glyph code ("E8A5" / "glyph:E8A5") or "path[,index]".
    pub icon: String,
    pub show: bool,
    /// Where it appears (ON_* flags).
    pub on: u8,
    /// File extensions it is limited to ("txt, md"); empty = all.
    pub exts: String,
    /// Custom: command line with %path% %paths% %dir% %name% %ext%.
    pub cmd: String,
    /// Custom: working directory (empty: the item's folder).
    pub dir: String,
    pub admin: bool,
    /// Native: canonical verb and/or menu text to look for. Program: `verb` says which (`progmenu.rs`); `text`, one
    /// command of it, whose verb is `cmd` (empty: all of it, as a submenu).
    pub verb: String,
    pub text: String,
    pub children: Vec<Entry>,
}
impl Entry {
    pub fn new(kind: Kind) -> Entry {
        let on = match &kind {
            Kind::Builtin(id) => builtin(id).map(|b| b.on).unwrap_or(ON_ALL),
            Kind::Custom | Kind::Native | Kind::Program => ON_FILE | ON_FOLDER | ON_MULTI,
            _ => ON_ALL,
        };
        Entry { kind, label: String::new(), icon: String::new(), show: true, on, exts: String::new(), cmd: String::new(), dir: String::new(), admin: false, verb: String::new(), text: String::new(), children: vec![] }
    }
    pub fn builtin(id: &str) -> Entry {
        Entry::new(Kind::Builtin(id.to_string()))
    }
    /// Text shown in menus and in the editor.
    pub fn display_label(&self) -> String {
        if !self.label.is_empty() {
            return self.label.clone();
        }
        match &self.kind {
            Kind::Builtin(id) => builtin(id).map(|b| crate::i18n::tr(b.label).to_string()).unwrap_or_else(|| id.clone()),
            Kind::More => tr!("More options").into(),
            Kind::Program => if self.text.is_empty() { self.verb.split_once(':').map_or("", |v| v.1).to_string() } else { self.text.clone() },
            Kind::Native => if self.text.is_empty() { self.verb.clone() } else { self.text.clone() },
            Kind::Sep => tr!("Separator").into(),
            Kind::Folder => tr!("Submenu").into(),
            Kind::Custom => tr!("Command").into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuDef {
    pub entries: Vec<Entry>,
    /// Always use the classic native menu.
    pub classic: bool,
    /// Native items never shown under "More options" (verb or text).
    pub hidden: Vec<String>,
}

pub struct Builtin {
    pub id: &'static str,
    pub label: &'static str,
    pub glyph: char,
    /// Where it can work at all.
    pub on: u8,
    pub hint: &'static str,
    /// Built-in extension filter.
    pub exts: &'static str,
}
const FI: u8 = ON_FILE;
const FO: u8 = ON_FOLDER;
const BG: u8 = ON_BACKGROUND;
const DK: u8 = ON_DESKTOP;
const MU: u8 = ON_MULTI;
pub const fn b(id: &'static str, label: &'static str, glyph: char, on: u8, hint: &'static str, exts: &'static str) -> Builtin {
    Builtin { id, label, glyph, on, hint, exts }
}
pub const BUILTINS: &[Builtin] = &[
    b("open", "Open", '\u{E8E5}', FI | FO | MU, "Enter", ""),
    b("open_new_tab", "Open in new tab", '\u{E8A0}', FO | MU, "", ""),
    b("open_new_window", "Open in new window", '\u{E8A7}', FO | MU, "", ""),
    b("open_with", "Open with", '\u{E7AC}', FI, "", ""),
    b("set_background", "Set as desktop background", '\u{EB9F}', FI, "", crate::cpanel::PICTURE_TYPES),
    b("open_location", "Open file location", '\u{ED25}', FI | FO, "", ""),
    b("view", "View", '\u{E890}', BG | DK, "", ""),
    b("sort", "Sort by", '\u{E8CB}', BG | DK, "", ""),
    b("refresh", "Refresh", '\u{E72C}', BG | DK, "F5", ""),
    b("new", "New", '\u{E710}', BG | DK, "", ""),
    b("cut", "Cut", '\u{E8C6}', FI | FO | MU, "Ctrl+X", ""),
    b("copy", "Copy", '\u{E8C8}', FI | FO | MU, "Ctrl+C", ""),
    b("paste", "Paste", '\u{E77F}', FO | BG | DK, "Ctrl+V", ""),
    b("rename", "Rename", '\u{E8AC}', FI | FO, "F2", ""),
    b("delete", "Delete", '\u{E74D}', FI | FO | MU, "Del", ""),
    b("copy_path", "Copy as path", '\u{E71B}', FI | FO | MU | BG | DK, "Ctrl+Shift+C", ""),
    b("shortcut", "Create shortcut", '\u{E8AD}', FI | FO | MU, "", ""),
    b("compress", "Compress to ZIP file", '\u{F012}', FI | FO | MU, "", ""),
    b("extract", "Extract all", '\u{E8B7}', FI, "", "zip"),
    b("send_to", "Send to", '\u{E724}', FI | FO | MU, "", ""),
    b("pin_sidebar", "Pin to sidebar", '\u{E718}', FO | BG | MU, "", ""),
    b("pin_taskbar", "Pin to taskbar", '\u{E840}', FI | MU, "", "exe, lnk"),
    b("terminal", "Open in Terminal", '\u{E756}', FO | BG | DK, "", ""),
    b("cloud_keep", "Always keep on this device", '\u{E718}', FI | FO | MU, "", ""),
    b("cloud_free", "Free up space", '\u{E753}', FI | FO | MU, "", ""),
    b("select_all", "Select all", '\u{E8B3}', BG, "Ctrl+A", ""),
    b("desktop_folder", "Open Desktop folder", '\u{E8B7}', DK, "", ""),
    b("display_settings", "Display settings", '\u{E7F4}', DK, "", ""),
    b("personalize", "Personalize", '\u{E771}', DK, "", ""),
    b("bs_settings", "Rusty Explorer settings", '\u{E713}', DK, "", ""),
    b("properties", "Properties", '\u{E946}', FI | FO | MU | BG | DK, "Alt+Enter", ""),
    b("customize", "Customize this menu...", '\u{E70F}', ON_ALL, "", ""),
];
pub fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().chain(crate::tbmenu::BUILTINS).find(|b| b.id == id)
}

pub fn default_def() -> MenuDef {
    let ids_and_seps = [
        "open", "open_new_tab", "open_new_window", "open_with", "set_background", "open_location", "view", "sort", "refresh", "-", "cloud_keep", "cloud_free", "-", "new", "-", "cut", "copy", "paste", "-", "rename", "delete", "copy_path", "shortcut", "-",
        "compress", "extract", "send_to", "pin_sidebar", "pin_taskbar", "terminal", "select_all", "-", "desktop_folder", "display_settings", "personalize", "bs_settings", "-", "properties", "-", "@more", "customize",
    ];
    let entries = ids_and_seps
        .iter()
        .map(|s| match *s {
            "-" => Entry::new(Kind::Sep),
            "@more" => Entry::new(Kind::More),
            id => Entry::builtin(id),
        })
        .collect();
    MenuDef { entries, classic: false, hidden: vec![] }
}

// ------------------------------------------------------------------ storage
pub fn menu_path() -> String {
    join_path(&crate::config::config_dir(), "contextmenu.ini")
}
pub fn load() -> MenuDef {
    match std::fs::read_to_string(menu_path()) {
        Ok(s) => with_new(parse(&s), &s),
        Err(_) => default_def(),
    }
}
/// Entries that came after the menu was first saved, once: whoever takes them out doesn't get them back.
const NEW: &[(&str, &str)] = &[("set_background", "open_with")];
fn with_new(mut d: MenuDef, text: &str) -> MenuDef {
    let is = |e: &Entry, id: &str| matches!(&e.kind, Kind::Builtin(b) if b == id);
    for (id, after) in NEW {
        if text.lines().any(|l| l.trim() == format!("seen={id}")) || text.lines().any(|l| l.trim() == format!("id={id}")) {
            continue;
        }
        let at = d.entries.iter().position(|e| is(e, after)).map_or(0, |i| i + 1);
        d.entries.insert(at, Entry::builtin(id));
    }
    d
}
pub fn save(d: &MenuDef) -> bool {
    save_to(d, &menu_path())
}
pub fn save_to(d: &MenuDef, p: &str) -> bool {
    let _ = std::fs::create_dir_all(crate::config::config_dir());
    let tmp = format!("{p}.tmp");
    if std::fs::write(&tmp, serialize(d)).is_err() {
        return false;
    }
    unsafe { MoveFileExW(wz(&tmp).as_ptr(), wz(p).as_ptr(), MOVEFILE_REPLACE_EXISTING) != 0 }
}

pub fn on_to_str(on: u8) -> String {
    ON_NAMES.iter().filter(|(f, _)| on & f != 0).map(|(_, n)| *n).collect::<Vec<_>>().join(",")
}
pub fn on_from_str(s: &str) -> u8 {
    let mut on = 0;
    for p in s.split([',', ' ', ';']) {
        let p = p.trim().to_ascii_lowercase();
        if p == "all" {
            on |= ON_ALL;
        }
        for (f, n) in ON_NAMES {
            if p == n || p == format!("{n}s") {
                on |= f;
            }
        }
    }
    on
}
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}
fn bit(v: &str) -> bool {
    matches!(v.trim(), "1" | "true" | "yes")
}

pub fn serialize(d: &MenuDef) -> String {
    let mut s = String::from("# Rusty Explorer context menu. Edited with \"Customize context menu\"; safe to edit by hand.\n");
    s.push_str(tr!("# Items are listed in order; level= nests items inside the submenu above them.\n\n[options]\n"));
    s.push_str(&format!("classic={}\n", if d.classic { 1 } else { 0 }));
    for (id, _) in NEW {
        s.push_str(&format!("seen={id}\n"));
    }
    for h in &d.hidden {
        s.push_str(&format!("hide={}\n", one_line(h)));
    }
    fn walk(s: &mut String, entries: &[Entry], level: usize) {
        for e in entries {
            s.push_str("\n[item]\n");
            let t = match &e.kind {
                Kind::Builtin(_) => "builtin",
                Kind::Custom => "command",
                Kind::Native => "native",
                Kind::Program => "program",
                Kind::More => "more",
                Kind::Sep => "separator",
                Kind::Folder => "submenu",
            };
            s.push_str(&format!("type={t}\n"));
            if let Kind::Builtin(id) = &e.kind {
                s.push_str(&format!("id={id}\n"));
            }
            if level > 0 {
                s.push_str(&format!("level={level}\n"));
            }
            if e.kind != Kind::Sep {
                s.push_str(&format!("label={}\nicon={}\nshow={}\non={}\next={}\n", one_line(&e.label), one_line(&e.icon), if e.show { 1 } else { 0 }, on_to_str(e.on), one_line(&e.exts)));
            } else if !e.show {
                s.push_str("show=0\n");
            }
            match e.kind {
                Kind::Custom => s.push_str(&format!("cmd={}\ndir={}\nadmin={}\n", one_line(&e.cmd), one_line(&e.dir), if e.admin { 1 } else { 0 })),
                Kind::Native => s.push_str(&format!("verb={}\ntext={}\n", one_line(&e.verb), one_line(&e.text))),
                Kind::Program => s.push_str(&format!("verb={}\ntext={}\ncmd={}\n", one_line(&e.verb), one_line(&e.text), one_line(&e.cmd))),
                _ => {}
            }
            if e.kind == Kind::Folder {
                walk(s, &e.children, level + 1);
            }
        }
    }
    walk(&mut s, &d.entries, 0);
    s
}

pub fn parse(text: &str) -> MenuDef {
    let mut blocks: Vec<(String, Vec<(String, String)>)> = vec![];
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        if l.starts_with('[') && l.ends_with(']') {
            blocks.push((l[1..l.len() - 1].trim().to_ascii_lowercase(), vec![]));
            continue;
        }
        if let (Some(i), Some(last)) = (l.find('='), blocks.last_mut()) {
            last.1.push((l[..i].trim().to_ascii_lowercase(), l[i + 1..].trim().to_string()));
        }
    }
    let mut d = MenuDef { entries: vec![], classic: false, hidden: vec![] };
    let mut flat: Vec<(usize, Entry)> = vec![];
    for (name, kv) in blocks {
        match name.as_str() {
            "options" => {
                for (k, v) in kv {
                    match k.as_str() {
                        "classic" => d.classic = bit(&v),
                        "hide" if !v.is_empty() => d.hidden.push(v),
                        _ => {}
                    }
                }
            }
            "item" => {
                let get = |key: &str| kv.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
                let kind = match get("type").unwrap_or_default().to_ascii_lowercase().as_str() {
                    "builtin" => match get("id") {
                        Some(id) if builtin(&id).is_some() => Kind::Builtin(id),
                        _ => continue,
                    },
                    "command" | "custom" => Kind::Custom,
                    "native" => Kind::Native,
                    "program" => Kind::Program,
                    "more" => Kind::More,
                    "separator" | "sep" => Kind::Sep,
                    "submenu" | "folder" => Kind::Folder,
                    _ => continue,
                };
                let mut e = Entry::new(kind);
                let level = get("level").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                for (k, v) in &kv {
                    match k.as_str() {
                        "label" => e.label = v.clone(),
                        "icon" => e.icon = v.clone(),
                        "show" => e.show = bit(v),
                        "on" => e.on = on_from_str(v),
                        "ext" | "exts" => e.exts = v.clone(),
                        "cmd" => e.cmd = v.clone(),
                        "dir" => e.dir = v.clone(),
                        "admin" => e.admin = bit(v),
                        "verb" => e.verb = v.clone(),
                        "text" => e.text = v.clone(),
                        _ => {}
                    }
                }
                flat.push((level, e));
            }
            _ => {}
        }
    }
    fn take(flat: &[(usize, Entry)], i: &mut usize, depth: usize) -> Vec<Entry> {
        let mut out = vec![];
        while *i < flat.len() {
            let (lv, e) = &flat[*i];
            if *lv < depth {
                break;
            }
            let mut e = e.clone();
            *i += 1;
            if e.kind == Kind::Folder {
                e.children = take(flat, i, depth + 1);
            }
            out.push(e);
        }
        out
    }
    let mut i = 0;
    d.entries = take(&flat, &mut i, 0);
    if d.entries.is_empty() {
        d.entries = default_def().entries;
    }
    d
}

// ------------------------------------------------------------------ context
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// Selected files and/or folders.
    Items,
    /// Empty area of a folder.
    Background,
    /// Empty area of the desktop.
    Desktop,
}

/// An entry the host window provides (view / sort choices). id 0 = separator.
#[derive(Clone, Debug)]
pub struct HostItem {
    pub id: u32,
    pub label: String,
    pub checked: bool,
}
impl HostItem {
    pub fn new(id: u32, label: &str, checked: bool) -> HostItem {
        HostItem { id, label: label.to_string(), checked }
    }
    pub fn sep() -> HostItem {
        HostItem { id: 0, label: String::new(), checked: false }
    }
}

#[derive(Clone, Debug)]
pub struct Ctx {
    pub target: Target,
    /// (path, is folder) of the selected items.
    pub items: Vec<(String, bool)>,
    /// Folder the items are in, or the folder whose background was clicked.
    pub dir: String,
    /// The items are search results (offers "Open file location").
    pub in_search: bool,
    pub view: Vec<HostItem>,
    pub sort: Vec<HostItem>,
}
impl Ctx {
    pub fn items(items: Vec<(String, bool)>, dir: &str) -> Ctx {
        Ctx { target: Target::Items, items, dir: dir.to_string(), in_search: false, view: vec![], sort: vec![] }
    }
    pub fn background(dir: &str, desktop: bool) -> Ctx {
        Ctx { target: if desktop { Target::Desktop } else { Target::Background }, items: vec![], dir: dir.to_string(), in_search: false, view: vec![], sort: vec![] }
    }
    /// The selected paths, or the folder for a background.
    pub fn paths(&self) -> Vec<String> {
        if self.target == Target::Items {
            self.items.iter().map(|i| i.0.clone()).collect()
        } else {
            vec![self.dir.clone()]
        }
    }
    fn all_dirs(&self) -> bool {
        self.target != Target::Items || self.items.iter().all(|i| i.1)
    }
}

/// Does an entry with these filters apply to the context?
pub fn applies(on: u8, exts: &str, ctx: &Ctx) -> bool {
    match ctx.target {
        Target::Background => on & ON_BACKGROUND != 0,
        Target::Desktop => on & ON_DESKTOP != 0,
        Target::Items => {
            if ctx.items.is_empty() || (ctx.items.len() > 1 && on & ON_MULTI == 0) {
                return false;
            }
            ctx.items.iter().all(|(p, d)| if *d { on & ON_FOLDER != 0 } else { on & ON_FILE != 0 && ext_match(exts, p) })
        }
    }
}
/// Whether a command (one of ours, or a verb of Windows' own menu) makes sense for these items: a
/// drive can't be deleted, and what This PC shows isn't in a folder it could be cut from.
pub fn makes_sense(id: &str, ctx: &Ctx) -> bool {
    if ctx.target != Target::Items {
        return true;
    }
    let any = |f: fn(&str) -> bool| ctx.items.iter().any(|(p, _)| f(p));
    let this_pc = ctx.dir.is_empty() && !ctx.in_search;
    match id {
        "cut" | "delete" => !this_pc && !any(is_protected),
        "rename" => matches!(&ctx.items[..], [(p, _)] if crate::vfs::can_name(p)) || (!this_pc && !any(is_protected)),
        "compress" | "send_to" => !any(is_root_path),
        // discs
        "paste" => !any(|p| is_root_path(p) && unsafe { GetDriveTypeW(wz(p).as_ptr()) } == DRIVE_CDROM),
        _ => true,
    }
}
/// Extension filter: "txt, .md;*.log". Empty or "*" matches everything.
pub fn ext_match(exts: &str, path: &str) -> bool {
    let list: Vec<String> = exts
        .split([',', ';', ' '])
        .map(|e| e.trim().trim_start_matches('*').trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    if list.is_empty() || list.iter().any(|e| e == "*") {
        return true;
    }
    let e = ext_of(file_name(path));
    list.contains(&e)
}

// ------------------------------------------------------------------ placeholders
fn quote_arg(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    // A trailing backslash would escape the closing quote.
    let body = if s.ends_with('\\') { format!("{s}\\") } else { s.to_string() };
    format!("\"{body}\"")
}

/// Expand %path% %paths% %dir% %name% %ext% (and environment variables) in a
/// command line. Paths with spaces are quoted unless the placeholder already
/// sits inside quotes; %paths% is always a list of quoted paths. `%%` is `%`.
pub fn expand(tpl: &str, paths: &[String], dir: &str) -> String {
    let first = paths.first().cloned().unwrap_or_else(|| dir.to_string());
    let mut out = String::with_capacity(tpl.len() + 64);
    let cs: Vec<char> = tpl.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c != '%' {
            out.push(c);
            i += 1;
            continue;
        }
        let Some(j) = (i + 1..cs.len()).find(|&k| cs[k] == '%') else {
            out.push(c);
            i += 1;
            continue;
        };
        let name: String = cs[i + 1..j].iter().collect();
        if name.is_empty() {
            out.push('%');
            i = j + 1;
            continue;
        }
        let in_quotes = out.matches('"').count() % 2 == 1;
        let q = |s: &str| if in_quotes { s.to_string() } else { quote_arg(s) };
        let val = match name.to_ascii_lowercase().as_str() {
            "path" | "1" => Some(q(&first)),
            "paths" => Some(paths.iter().map(|p| format!("\"{}\"", p.strip_suffix('\\').map(|x| format!("{x}\\\\")).unwrap_or_else(|| p.clone()))).collect::<Vec<_>>().join(" ")),
            "dir" => Some(q(dir)),
            "name" => Some(q(file_name(&first))),
            "ext" => Some(ext_of(file_name(&first))),
            _ => std::env::var(&name).ok(),
        };
        match val {
            Some(v) => {
                out.push_str(&v);
                i = j + 1;
            }
            None => {
                // Not ours: keep the text and continue at the closing '%'.
                out.push('%');
                out.push_str(&name);
                i = j;
            }
        }
    }
    out
}
/// Does the template run once per selected item (uses %path%/%name% but not %paths%)?
pub fn per_item(tpl: &str) -> bool {
    let l = tpl.to_ascii_lowercase();
    !l.contains("%paths%") && (l.contains("%path%") || l.contains("%name%") || l.contains("%ext%") || l.contains("%1"))
}

// ------------------------------------------------------------------ icons
static ICONS: OnceLock<Mutex<HashMap<(String, i32), isize>>> = OnceLock::new();

/// Glyph from "E8A5", "U+E8A5", "glyph:E8A5" or a single non-ASCII character.
pub fn parse_glyph(s: &str) -> Option<char> {
    let t = s.trim();
    let t = t.strip_prefix("glyph:").or_else(|| t.strip_prefix("U+")).or_else(|| t.strip_prefix("u+")).unwrap_or(t);
    if (4..=5).contains(&t.len()) && t.chars().all(|c| c.is_ascii_hexdigit()) {
        return u32::from_str_radix(t, 16).ok().and_then(char::from_u32);
    }
    let mut it = t.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if !c.is_ascii() => Some(c),
        _ => None,
    }
}
#[link(name = "shell32")]
extern "system" {
    fn SHDefExtractIconW(file: *const u16, index: i32, flags: u32, large: *mut HICON, small: *mut HICON, size: u32) -> HRESULT;
    fn SHMultiFileProperties(data: *mut c_void, flags: u32) -> HRESULT;
    fn SHAssocEnumHandlers(ext: *const u16, filter: u32, out: *mut *mut c_void) -> HRESULT;
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "shlwapi")]
extern "system" {
    fn SHLoadIndirectString(src: *const u16, out: *mut u16, cch: u32, reserved: *mut *mut c_void) -> HRESULT;
}
#[link(name = "user32")]
extern "system" {
    fn GetMenuItemInfoW(menu: HMENU, item: u32, by_pos: BOOL, mii: *mut MENUITEMINFOW) -> BOOL;
}
#[link(name = "advapi32")]
extern "system" {
    fn RegEnumKeyExW(k: HKEY, i: u32, name: *mut u16, n: *mut u32, r: *mut u32, cls: *mut u16, ncls: *mut u32, ft: *mut FILETIME) -> i32;
}

/// Icon of a file (exe, ico, dll with index, or anything with a shell icon).
pub fn path_icon(spec: &str, px: i32) -> Icon {
    let spec = expand_env(spec.trim().trim_matches('"'));
    let (path, idx) = match spec.rsplit_once(',') {
        Some((p, i)) if i.trim().parse::<i32>().is_ok() => (p.trim().trim_matches('"').to_string(), i.trim().parse::<i32>().unwrap_or(0)),
        _ => (spec.clone(), 0),
    };
    let map = ICONS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (format!("{path}|{idx}"), px);
    if let Some(&h) = map.lock().unwrap().get(&key) {
        return if h == 0 { Icon::None } else if h < 0 { Icon::Sys((-h - 1) as i32) } else { Icon::HIcon(h) };
    }
    let mut v: isize = 0;
    if !path.is_empty() && path_exists(&path) {
        let e = ext_of(&path);
        unsafe {
            let mut h: HICON = 0;
            if matches!(e.as_str(), "exe" | "dll" | "ico" | "icl" | "cpl" | "ocx") && SHDefExtractIconW(wz(&path).as_ptr(), idx, 0, &mut h, std::ptr::null_mut(), px as u32) == 0 && h != 0 {
                v = h;
            } else {
                let i = crate::icons::path_icon_sync(&path);
                if i >= 0 {
                    v = -(i as isize) - 1;
                }
            }
        }
    }
    map.lock().unwrap().insert(key, v);
    if v == 0 {
        Icon::None
    } else if v < 0 {
        Icon::Sys((-v - 1) as i32)
    } else {
        Icon::HIcon(v)
    }
}
/// Find a program on PATH / App Paths style lookups (for command icons).
fn find_program(p: &str) -> Option<String> {
    let p = expand_env(p.trim().trim_matches('"'));
    if p.is_empty() {
        return None;
    }
    if path_exists(&p) {
        return Some(p);
    }
    let mut buf = [0u16; 1024];
    let n = unsafe { SearchPathW(std::ptr::null(), wz(&p).as_ptr(), wz(".exe").as_ptr(), 1024, buf.as_mut_ptr(), std::ptr::null_mut()) };
    if n > 0 && n < 1024 {
        return Some(from_wz(&buf));
    }
    reg_get_string(HKEY_LOCAL_MACHINE, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{}", if p.to_ascii_lowercase().ends_with(".exe") { p.clone() } else { format!("{p}.exe") }), "")
}
/// The icon for an entry (user icon, built-in glyph, or the command's program).
pub fn entry_icon(e: &Entry, px: i32) -> Icon {
    if !e.icon.trim().is_empty() {
        if let Some(c) = parse_glyph(&e.icon) {
            return Icon::Glyph(c);
        }
        return path_icon(&e.icon, px);
    }
    match &e.kind {
        Kind::Builtin(id) => builtin(id).filter(|b| b.glyph != '\0').map(|b| Icon::Glyph(b.glyph)).unwrap_or(Icon::None),
        Kind::More => Icon::Glyph('\u{E712}'),
        Kind::Folder => Icon::Glyph('\u{E8B7}'),
        Kind::Custom => {
            let prog = split_command_noprobe(&e.cmd).0;
            match find_program(&prog) {
                Some(p) => path_icon(&p, px),
                None => Icon::None,
            }
        }
        _ => Icon::None,
    }
}
/// Program part of a command line without touching the disk for every prefix.
fn split_command_noprobe(cmd: &str) -> (String, String) {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(i) = rest.find('"') {
            return (rest[..i].to_string(), rest[i + 1..].trim().to_string());
        }
    }
    let lower = c.to_ascii_lowercase();
    if let Some(i) = lower.find(".exe") {
        let end = i + 4;
        if end == c.len() || c[end..].starts_with(' ') {
            return (c[..end].to_string(), c[end..].trim().to_string());
        }
    }
    match c.find(' ') {
        Some(i) => (c[..i].to_string(), c[i + 1..].trim().to_string()),
        None => (c.to_string(), String::new()),
    }
}

// ------------------------------------------------------------------ native menus
#[repr(C)]
struct MENUITEMINFOW {
    cb: u32,
    mask: u32,
    ftype: u32,
    state: u32,
    id: u32,
    sub: HMENU,
    bmp_checked: HBITMAP,
    bmp_unchecked: HBITMAP,
    data: usize,
    text: *mut u16,
    cch: u32,
    bmp: HBITMAP,
}
const MIIM_STATE: u32 = 1;
const MIIM_ID: u32 = 2;
const MIIM_SUBMENU: u32 = 4;
const MIIM_STRING: u32 = 0x40;
const MIIM_BITMAP: u32 = 0x80;
const MIIM_FTYPE: u32 = 0x100;
const MFT_SEPARATOR: u32 = 0x800;
const MFS_DISABLED: u32 = 3;
const MFS_CHECKED: u32 = 8;
const WM_INITMENUPOPUP_: u32 = 0x0117;

struct MItem {
    text: String,
    id: u32,
    sub: HMENU,
    sep: bool,
    disabled: bool,
    checked: bool,
    bmp: HBITMAP,
}
unsafe fn read_menu(h: HMENU) -> Vec<MItem> {
    let n = GetMenuItemCount(h).max(0);
    let mut v = Vec::with_capacity(n as usize);
    for i in 0..n as u32 {
        let mut buf = [0u16; 512];
        let mut mii: MENUITEMINFOW = zeroed();
        mii.cb = std::mem::size_of::<MENUITEMINFOW>() as u32;
        mii.mask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP;
        mii.text = buf.as_mut_ptr();
        mii.cch = 511;
        if GetMenuItemInfoW(h, i, 1, &mut mii) == 0 {
            continue;
        }
        let text = if mii.text.is_null() { String::new() } else { from_wz(&buf) };
        v.push(MItem {
            text,
            id: mii.id,
            sub: mii.sub,
            sep: mii.ftype & MFT_SEPARATOR != 0,
            disabled: mii.state & MFS_DISABLED != 0,
            checked: mii.state & MFS_CHECKED != 0,
            bmp: if mii.bmp > 11 { mii.bmp } else { 0 },
        });
    }
    v
}
/// Menu text normalised for matching (no mnemonic, accelerator or ellipsis).
pub fn clean_text(s: &str) -> String {
    let t = popmenu::strip_amp(s.split('\t').next().unwrap_or(""));
    t.trim().trim_end_matches("...").trim_end_matches('\u{2026}').trim().to_string()
}
fn matches_pattern(pat: &str, verb: &str, text: &str) -> bool {
    let p = pat.trim();
    !p.is_empty() && ((!verb.is_empty() && p.eq_ignore_ascii_case(verb)) || clean_text(p).eq_ignore_ascii_case(&clean_text(text)))
}

unsafe fn folder_background_cm(owner: HWND, dir: &str) -> Option<Com> {
    let mut pidl = std::ptr::null_mut();
    if SHParseDisplayName(wz(dir).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) != 0 || pidl.is_null() {
        return None;
    }
    let mut sf = std::ptr::null_mut();
    let hr = SHBindToObject(std::ptr::null_mut(), pidl, std::ptr::null_mut(), &IID_ISHELLFOLDER, &mut sf);
    CoTaskMemFree(pidl);
    if hr != 0 || sf.is_null() {
        return None;
    }
    let sf = Com(sf);
    let cvo: unsafe extern "system" fn(*mut c_void, HWND, *const GUID, *mut *mut c_void) -> HRESULT = sf.f(8);
    let mut out = std::ptr::null_mut();
    if cvo(sf.0, owner, &IID_ICONTEXTMENU, &mut out) != 0 || out.is_null() {
        return None;
    }
    Some(Com(out))
}

/// A native shell context menu (IContextMenu + the HMENU it filled).
struct Native {
    cm: Com,
    alt: Option<(Com, u8)>,
    menu: HMENU,
}
impl Drop for Native {
    fn drop(&mut self) {
        unsafe { DestroyMenu(self.menu) };
    }
}
impl Native {
    unsafe fn create(owner: HWND, ctx: &Ctx) -> Option<Native> {
        let cm = match ctx.target {
            Target::Items => {
                let p = fileops::parse_pidls(&ctx.paths());
                if p.0.is_empty() {
                    return None;
                }
                fileops::ui_object(owner, &p, &IID_ICONTEXTMENU)?
            }
            _ => folder_background_cm(owner, &ctx.dir)?,
        };
        Some(Native::fill(cm, ctx))
    }
    unsafe fn fill(cm: Com, ctx: &Ctx) -> Native {
        let menu = CreatePopupMenu();
        let qcm: unsafe extern "system" fn(*mut c_void, HMENU, u32, u32, u32, u32) -> HRESULT = cm.f(3);
        let mut flags = CMF_NORMAL | CMF_EXPLORE;
        if ctx.target == Target::Items {
            flags |= CMF_CANRENAME;
        }
        if key_down(VK_SHIFT) {
            flags |= CMF_EXTENDEDVERBS;
        }
        qcm(cm.0, menu, 0, 1, 0x7FFF, flags);
        let alt = cm.query(&IID_ICONTEXTMENU3).map(|c| (c, 3u8)).or_else(|| cm.query(&IID_ICONTEXTMENU2).map(|c| (c, 2u8)));
        Native { cm, alt, menu }
    }
    /// The menu of one extension by itself, by its class.
    unsafe fn handler(owner: HWND, clsid: &str, ctx: &Ctx) -> Option<Native> {
        let c = crate::progmenu::parse_clsid(clsid)?;
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&c, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELLEXTINIT, &mut p) != 0 || p.is_null() {
            return None;
        }
        let ext = Com(p);
        let (mut folder, mut data, class) = (std::ptr::null_mut(), None, match ctx.target {
            Target::Items if ctx.items.iter().all(|i| is_root_path(&i.0)) => "Drive",
            Target::Items if ctx.all_dirs() => "Directory",
            Target::Items => "*",
            _ => "Directory\\Background",
        });
        if ctx.target == Target::Items {
            data = Some(data_object(owner, &ctx.paths())?);
        } else {
            SHParseDisplayName(wz(&ctx.dir).as_ptr(), std::ptr::null_mut(), &mut folder, 0, std::ptr::null_mut());
        }
        let mut k: HKEY = 0;
        RegOpenKeyExW(HKEY_CLASSES_ROOT, wz(class).as_ptr(), 0, KEY_READ, &mut k);
        let init: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, HKEY) -> HRESULT = ext.f(3);
        let hr = init(ext.0, folder, data.as_ref().map_or(std::ptr::null_mut(), |d| d.0), k);
        if k != 0 {
            RegCloseKey(k);
        }
        if !folder.is_null() {
            CoTaskMemFree(folder);
        }
        if hr < 0 {
            return None;
        }
        Some(Native::fill(ext.query(&IID_ICONTEXTMENU)?, ctx))
    }
    unsafe fn init_sub(&self, sub: HMENU, pos: u32) {
        if let Some((c, v)) = &self.alt {
            if *v == 3 {
                let f: unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM, *mut LRESULT) -> HRESULT = c.f(7);
                let mut r = 0;
                f(c.0, WM_INITMENUPOPUP_, sub as usize, pos as isize, &mut r);
            } else {
                let f: unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM) -> HRESULT = c.f(6);
                f(c.0, WM_INITMENUPOPUP_, sub as usize, pos as isize);
            }
        }
    }
    unsafe fn verb(&self, id: u32) -> String {
        if id == 0 || id > 0x7FFF {
            return String::new();
        }
        let gcs: unsafe extern "system" fn(*mut c_void, usize, u32, *mut u32, *mut u8, u32) -> HRESULT = self.cm.f(5);
        let mut buf = [0u16; 260];
        if gcs(self.cm.0, (id - 1) as usize, GCS_VERBW, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, 259) == 0 {
            from_wz(&buf).to_ascii_lowercase()
        } else {
            String::new()
        }
    }
    unsafe fn invoke(&self, owner: HWND, id: u32, dir: &str, pt: POINT) {
        let mut ci: CMINVOKECOMMANDINFOEX = zeroed();
        ci.cbSize = std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32;
        ci.fMask = CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE;
        if key_down(VK_SHIFT) {
            ci.fMask |= CMIC_MASK_SHIFT_DOWN;
        }
        if key_down(VK_CONTROL) {
            ci.fMask |= CMIC_MASK_CONTROL_DOWN;
        }
        ci.hwnd = owner;
        ci.lpVerb = (id - 1) as usize as *const u8;
        ci.lpVerbW = (id - 1) as usize as *const u16;
        ci.nShow = SW_SHOWNORMAL;
        ci.ptInvoke = pt;
        let d = wz(dir);
        if !dir.is_empty() {
            ci.lpDirectoryW = d.as_ptr();
        }
        let invoke: unsafe extern "system" fn(*mut c_void, *mut CMINVOKECOMMANDINFOEX) -> HRESULT = self.cm.f(4);
        invoke(self.cm.0, &mut ci);
    }
    /// Find a command by verb or text anywhere in the menu.
    unsafe fn find(&self, h: HMENU, verb: &str, text: &str, depth: u32) -> Option<u32> {
        for (pos, it) in read_menu(h).into_iter().enumerate() {
            if it.sep {
                continue;
            }
            if it.sub != 0 {
                if depth < 3 {
                    self.init_sub(it.sub, pos as u32);
                    if let Some(id) = self.find(it.sub, verb, text, depth + 1) {
                        return Some(id);
                    }
                }
                continue;
            }
            let v = self.verb(it.id);
            if (!verb.is_empty() && v.eq_ignore_ascii_case(verb.trim())) || (!text.trim().is_empty() && clean_text(&it.text).eq_ignore_ascii_case(&clean_text(text))) {
                return Some(it.id);
            }
        }
        None
    }
}

/// One native menu item, for the editor's pickers.
#[derive(Clone, Debug)]
pub struct NativeInfo {
    pub label: String,
    pub verb: String,
    pub children: Vec<NativeInfo>,
}
/// List the native menu for a context (runs the shell extensions' QueryContextMenu, never invokes them).
pub fn enumerate_native(owner: HWND, ctx: &Ctx) -> Vec<NativeInfo> {
    unsafe { enumerate(Native::create(owner, ctx)) }
}
/// The same for the extension of one program.
pub fn enumerate_handler(owner: HWND, clsid: &str, ctx: &Ctx) -> Vec<NativeInfo> {
    unsafe { enumerate(Native::handler(owner, clsid, ctx)) }
}
fn enumerate(n: Option<Native>) -> Vec<NativeInfo> {
    {
        let Some(n) = n else { return vec![] };
        fn walk(n: &Native, h: HMENU, depth: u32) -> Vec<NativeInfo> {
            let mut v = vec![];
            unsafe {
                for (pos, it) in read_menu(h).into_iter().enumerate() {
                    if it.sep || it.text.trim().is_empty() {
                        continue;
                    }
                    let mut children = vec![];
                    if it.sub != 0 && depth < 2 {
                        n.init_sub(it.sub, pos as u32);
                        children = walk(n, it.sub, depth + 1);
                    }
                    let verb = if it.sub == 0 { n.verb(it.id) } else { String::new() };
                    v.push(NativeInfo { label: clean_text(&it.text), verb, children });
                }
            }
            v
        }
        walk(&n, n.menu, 0)
    }
}

// ------------------------------------------------------------------ "New" types
#[derive(Clone, Debug)]
pub struct NewType {
    pub ext: String,
    pub label: String,
    pub icon: i32,
    src: NewSrc,
}
#[derive(Clone, Debug)]
enum NewSrc {
    Empty,
    Data(Vec<u8>),
    File(String),
}
unsafe fn reg_raw(root: HKEY, key: &str, value: &str) -> Option<(u32, Vec<u8>)> {
    let mut k: HKEY = 0;
    if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
        return None;
    }
    let name = wz(value);
    let (mut t, mut n) = (0u32, 0u32);
    let mut out = None;
    if RegQueryValueExW(k, name.as_ptr(), std::ptr::null_mut(), &mut t, std::ptr::null_mut(), &mut n) == 0 {
        let mut buf = vec![0u8; n as usize + 2];
        let mut n2 = n;
        if RegQueryValueExW(k, name.as_ptr(), std::ptr::null_mut(), &mut t, buf.as_mut_ptr(), &mut n2) == 0 {
            buf.truncate(n2 as usize);
            out = Some((t, buf));
        }
    }
    RegCloseKey(k);
    out
}
fn wide_strings(bytes: &[u8]) -> Vec<String> {
    let u: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    u.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}
pub fn reg_key_exists(root: HKEY, key: &str) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) == 0 {
            RegCloseKey(k);
            true
        } else {
            false
        }
    }
}
pub fn indirect(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let mut buf = [0u16; 512];
    unsafe {
        if SHLoadIndirectString(wz(s).as_ptr(), buf.as_mut_ptr(), 512, std::ptr::null_mut()) == 0 {
            return from_wz(&buf);
        }
    }
    String::new()
}

/// Types offered under New (registry ShellNew entries). Cached per process.
pub fn new_types() -> Vec<NewType> {
    static CACHE: OnceLock<Vec<NewType>> = OnceLock::new();
    CACHE
        .get_or_init(|| unsafe {
            let mut exts: Vec<String> = reg_raw(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Discardable\\PostSetup\\ShellNew", "Classes")
                .map(|(_, b)| wide_strings(&b))
                .unwrap_or_default();
            if exts.is_empty() {
                // Scan HKCR for .ext keys with a ShellNew subkey.
                let mut i = 0;
                loop {
                    let mut buf = [0u16; 256];
                    let mut n = 256u32;
                    if RegEnumKeyExW(HKEY_CLASSES_ROOT, i, buf.as_mut_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                        break;
                    }
                    i += 1;
                    let name = from_wz(&buf);
                    if name.starts_with('.') {
                        exts.push(name);
                    } else if !exts.is_empty() {
                        break; // keys are sorted: past the extensions
                    }
                }
            }
            let mut out: Vec<NewType> = vec![];
            for ext in exts {
                let ext = ext.to_ascii_lowercase();
                if !ext.starts_with('.') || ext == ".lnk" || ext == ".library-ms" || out.iter().any(|t| t.ext == ext) {
                    continue;
                }
                let mut key = format!("{ext}\\ShellNew");
                if !reg_key_exists(HKEY_CLASSES_ROOT, &key) {
                    let Some(progid) = reg_get_string(HKEY_CLASSES_ROOT, &ext, "") else { continue };
                    key = format!("{ext}\\{progid}\\ShellNew");
                    if !reg_key_exists(HKEY_CLASSES_ROOT, &key) {
                        continue;
                    }
                }
                let src = if let Some((_, f)) = reg_raw(HKEY_CLASSES_ROOT, &key, "FileName") {
                    NewSrc::File(wide_strings(&f).into_iter().next().unwrap_or_default())
                } else if let Some((t, d)) = reg_raw(HKEY_CLASSES_ROOT, &key, "Data") {
                    if t == REG_BINARY {
                        NewSrc::Data(d)
                    } else {
                        NewSrc::Data(wide_strings(&d).into_iter().next().unwrap_or_default().into_bytes())
                    }
                } else if reg_raw(HKEY_CLASSES_ROOT, &key, "NullFile").is_some() {
                    NewSrc::Empty
                } else {
                    continue; // Command / Directory handlers are not supported
                };
                let (icon, tname) = crate::icons::ext_info(&ext[1..], false);
                let mut label = reg_raw(HKEY_CLASSES_ROOT, &key, "ItemName").map(|(_, b)| indirect(&wide_strings(&b).into_iter().next().unwrap_or_default())).unwrap_or_default();
                if label.is_empty() {
                    label = from_wz(&tname);
                }
                if label.is_empty() {
                    label = tf!("{0} file", ext[1..].to_ascii_uppercase());
                }
                // Some ItemNames already read "New ...": the file name adds it back.
                if let Some(rest) = label.strip_prefix("New ") {
                    label = rest.to_string();
                }
                out.push(NewType { ext, label, icon, src });
            }
            out.sort_by_key(|a| a.label.to_lowercase());
            out
        })
        .clone()
}
/// Create a new item of a type in `dir`. Returns its path.
pub fn create_new(dir: &str, t: &NewType) -> Result<String, String> {
    let base = tf!("New {0}", t.label);
    let mut name = format!("{base}{}", t.ext);
    let mut n = 2;
    while path_exists(&join_path(dir, &name)) {
        name = format!("{base} ({n}){}", t.ext);
        n += 1;
    }
    let full = join_path(dir, &name);
    let data: Vec<u8> = match &t.src {
        NewSrc::Empty => vec![],
        NewSrc::Data(d) => d.clone(),
        NewSrc::File(f) => {
            let f = expand_env(f);
            let mut cands = vec![f.clone()];
            if !f.contains('\\') {
                cands.push(expand_env(&format!("%WINDIR%\\ShellNew\\{f}")));
                cands.push(expand_env(&format!("%APPDATA%\\Microsoft\\Windows\\Templates\\{f}")));
                cands.push(expand_env(&format!("%ProgramData%\\Microsoft\\Windows\\Templates\\{f}")));
            }
            cands.iter().find(|c| c.contains('\\') && path_exists(c)).and_then(|c| std::fs::read(c).ok()).unwrap_or_default()
        }
    };
    std::fs::OpenOptions::new().write(true).create_new(true).open(&full).and_then(|mut fh| std::io::Write::write_all(&mut fh, &data)).map_err(|e| e.to_string())?;
    Ok(full)
}

// ------------------------------------------------------------------ shell helpers
const IID_ISHELLEXTINIT: GUID = guid(0x000214E8, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_IDROPTARGET: GUID = guid(0x00000122, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const CLSID_ZIP_SENDTO: GUID = guid(0x888DCA60, 0xFC0A, 0x11CF, [0x8F, 0x0F, 0x00, 0xC0, 0x4F, 0xD7, 0xD0, 0x62]);
const IID_ISHELLITEM: GUID = guid(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);
const IID_IENUMSHELLITEMS: GUID = guid(0x70629033, 0xE363, 0x4A28, [0xA5, 0x67, 0x0D, 0xB7, 0x80, 0x06, 0xE6, 0xD7]);
const BHID_ENUMITEMS: GUID = guid(0x94F60519, 0x2850, 0x4924, [0xAA, 0x5A, 0xD1, 0x5E, 0x84, 0x86, 0x80, 0x39]);
const CLSID_FILEOPERATION: GUID = guid(0x3AD05575, 0x8857, 0x4850, [0x92, 0x77, 0x11, 0xB8, 0x5B, 0xDB, 0x8E, 0x09]);
const IID_IFILEOPERATION: GUID = guid(0x947AAB5F, 0x0A5C, 0x4C13, [0xB4, 0xD6, 0x4B, 0xF7, 0x83, 0x6F, 0xC9, 0xF8]);
const FOLDERID_SENDTO: GUID = guid(0x8983036C, 0x27C0, 0x404B, [0x8F, 0x08, 0x10, 0x2D, 0x10, 0xDC, 0xFD, 0x74]);

/// Hand a data object to a drop target (like dropping files on it).
unsafe fn drop_data(dt: &Com, data: &Com) -> bool {
    type DragFn = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, POINT, *mut u32) -> HRESULT;
    let enter: DragFn = dt.f(3);
    let leave: unsafe extern "system" fn(*mut c_void) -> HRESULT = dt.f(5);
    let drop_: DragFn = dt.f(6);
    let pt = cursor_pos();
    let mut eff = DROPEFFECT_COPY | DROPEFFECT_LINK;
    if enter(dt.0, data.0, 1, pt, &mut eff) != 0 || eff == 0 {
        leave(dt.0);
        return false;
    }
    let mut eff = eff & (DROPEFFECT_COPY | DROPEFFECT_LINK);
    drop_(dt.0, data.0, 1, pt, &mut eff) == 0
}
fn data_object(owner: HWND, paths: &[String]) -> Option<Com> {
    let p = fileops::parse_pidls(paths);
    unsafe { fileops::ui_object(owner, &p, &IID_IDATAOBJECT) }
}
/// "Send to": drop the items on a file (shortcut, zip target, folder...).
pub fn drop_on(owner: HWND, target: &str, paths: &[String]) -> bool {
    let tp = fileops::parse_pidls(&[target.to_string()]);
    unsafe {
        let Some(dt) = fileops::ui_object(owner, &tp, &IID_IDROPTARGET) else { return false };
        let Some(data) = data_object(owner, paths) else { return false };
        drop_data(&dt, &data)
    }
}
fn send_to_dir() -> Option<String> {
    known_folder(&FOLDERID_SENDTO)
}
/// Compress the items into a zip next to them with Windows' own zip folder
/// ("Compressed (zipped) folder" drop target: it names the file, shows progress).
pub fn compress(owner: HWND, paths: &[String]) -> bool {
    if let Some(dir) = send_to_dir() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path().to_string_lossy().to_string();
                if p.to_ascii_lowercase().ends_with(".zfsendtotarget") && drop_on(owner, &p, paths) {
                    return true;
                }
            }
        }
    }
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_ZIP_SENDTO, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_IDROPTARGET, &mut p) != 0 || p.is_null() {
            return false;
        }
        let dt = Com(p);
        let Some(data) = data_object(owner, paths) else { return false };
        drop_data(&dt, &data)
    }
}
/// Extract a zip into a new folder next to it (shell zip folder + IFileOperation, own thread).
pub fn extract_zip(owner: HWND, zip: &str) {
    let zip = zip.to_string();
    std::thread::spawn(move || unsafe {
        com_init();
        let Some(parent) = parent_path(&zip) else { return };
        let stem = split_ext(file_name(&zip)).0.to_string();
        let mut dest = join_path(&parent, &stem);
        let mut n = 2;
        while path_exists(&dest) {
            dest = join_path(&parent, &format!("{stem} ({n})"));
            n += 1;
        }
        if std::fs::create_dir(&dest).is_err() {
            return;
        }
        let mk = |p: &str| -> Option<Com> {
            let mut out = std::ptr::null_mut();
            if SHCreateItemFromParsingName(wz(p).as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEM, &mut out) == 0 && !out.is_null() {
                Some(Com(out))
            } else {
                None
            }
        };
        let (Some(src), Some(dst)) = (mk(&zip), mk(&dest)) else { return };
        let bind: unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, *const GUID, *mut *mut c_void) -> HRESULT = src.f(3);
        let mut en = std::ptr::null_mut();
        if bind(src.0, std::ptr::null_mut(), &BHID_ENUMITEMS, &IID_IENUMSHELLITEMS, &mut en) != 0 || en.is_null() {
            warn!("extract: cannot open {zip}");
            return;
        }
        let en = Com(en);
        let mut fo = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_FILEOPERATION, std::ptr::null_mut(), CLSCTX_ALL, &IID_IFILEOPERATION, &mut fo) != 0 || fo.is_null() {
            return;
        }
        let fo = Com(fo);
        let set_flags: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = fo.f(5);
        let set_owner: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT = fo.f(9);
        let copy_items: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT = fo.f(17);
        let perform: unsafe extern "system" fn(*mut c_void) -> HRESULT = fo.f(21);
        set_flags(fo.0, 0x0200 /* FOF_NOCONFIRMMKDIR */);
        if owner != 0 {
            set_owner(fo.0, owner);
        }
        if copy_items(fo.0, en.0, dst.0) == 0 {
            let hr = perform(fo.0);
            if hr != 0 {
                warn!("extract: IFileOperation failed {hr:#x}");
            }
        }
    });
}
/// Create "<name> - Shortcut.lnk" next to the target. Returns its path.
pub fn create_shortcut(target: &str) -> Result<String, String> {
    create_shortcut_in(target, None)
}
/// Dropping a drive somewhere makes a shortcut to it, like in Windows. False when none is a drive.
pub fn link_drives(owner: HWND, eps: &[Ep], dest: &Ep) -> bool {
    let Ep::Local(dir) = dest else { return false };
    if !eps.iter().any(|e| matches!(e, Ep::Local(p) if is_root_path(p))) {
        return false;
    }
    for e in eps {
        if let Ep::Local(p) = e {
            if let Err(e) = create_shortcut_in(p, Some(dir)) {
                crate::dialogs::error(owner, &e);
                break;
            }
        }
    }
    crate::app::location_changed(dir);
    true
}
fn create_shortcut_in(target: &str, dir: Option<&str>) -> Result<String, String> {
    let t = target.trim_end_matches('\\');
    let (dir_of, base) = if t.len() <= 2 {
        // Drive root: on the desktop, like Explorer.
        (known_folder(&folders::DESKTOP).unwrap_or_default(), tf!("{0} - Shortcut", t.trim_end_matches(':')))
    } else {
        (parent_path(t).unwrap_or_default(), tf!("{0} - Shortcut", file_name(t)))
    };
    let dir = dir.map(String::from).unwrap_or(dir_of);
    let mut name = format!("{base}.lnk");
    let mut n = 2;
    while path_exists(&join_path(&dir, &name)) {
        name = format!("{base} ({n}).lnk");
        n += 1;
    }
    let full = join_path(&dir, &name);
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&fileops::CLSID_SHELLLINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &fileops::IID_ISHELLLINKW, &mut p) != 0 || p.is_null() {
            return Err(tr!("Cannot create shortcuts.").into());
        }
        let link = Com(p);
        let set_path: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT = link.f(20);
        set_path(link.0, wz(target).as_ptr());
        if let Some(d) = parent_path(target) {
            let set_wd: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT = link.f(9);
            set_wd(link.0, wz(&d).as_ptr());
        }
        let pf = link.query(&fileops::IID_IPERSISTFILE).ok_or(tr!("Cannot save the shortcut."))?;
        let save: unsafe extern "system" fn(*mut c_void, *const u16, BOOL) -> HRESULT = pf.f(6);
        if save(pf.0, wz(&full).as_ptr(), 1) != 0 {
            return Err(tf!("Cannot create {0}", full));
        }
    }
    Ok(full)
}
/// Run a user command for the context.
pub fn run_custom(owner: HWND, e: &Entry, ctx: &Ctx) -> Result<(), String> {
    let all = ctx.paths();
    let groups: Vec<Vec<String>> = if per_item(&e.cmd) { all.iter().map(|p| vec![p.clone()]).collect() } else { vec![all] };
    for grp in groups {
        let dir = if ctx.target == Target::Items { grp.first().and_then(|p| parent_path(p)).unwrap_or_else(|| ctx.dir.clone()) } else { ctx.dir.clone() };
        let line = expand(&e.cmd, &grp, &dir);
        let wd = if e.dir.trim().is_empty() { dir.clone() } else { expand(&e.dir, &grp, &dir).trim().trim_matches('"').to_string() };
        let (file, args) = split_command(&line);
        if file.is_empty() {
            return Err(tr!("The command is empty.").into());
        }
        if !shell_exec(owner, &file, &args, if e.admin { Some("runas") } else { None }, Some(&wd)) {
            let err = unsafe { GetLastError() };
            if err == ERROR_CANCELLED {
                return Ok(());
            }
            return Err(tf!("Could not run \"{0}\":\n{1}", file, error_text(err)));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ building and running
/// What the host window has to do after the menu closed.
#[derive(Debug, PartialEq)]
pub enum Picked {
    None,
    /// Handled here.
    Done,
    /// A built-in the host implements: open, open_new_tab, open_new_window,
    /// open_location, rename, delete, new_folder, refresh, select_all.
    Host(&'static str),
    /// One of the host's view / sort items.
    HostItem(u32),
    /// A new item was created (path, start renaming it).
    Created(String, bool),
}

#[derive(Clone)]
enum Act {
    Builtin(&'static str),
    Custom(Entry),
    Promoted(Entry),
    /// (which of `natives`, id)
    Native(usize, u32),
    Program(Entry),
    Key(crate::progmenu::Key),
    /// One of `commands`.
    Command(usize),
    Host(u32),
    OpenWith(usize),
    ChooseApp,
    SendTo(String),
    New(usize),
    NewFolder,
}
const LZ_MORE: u32 = 1;
const LZ_OPENWITH: u32 = 2;
const LZ_SENDTO: u32 = 3;
const LZ_NEW: u32 = 4;
const LZ_NATIVE: u32 = 1000;
const LZ_LATER: u32 = 1_000_000;

/// A submenu of a program, made when it is opened.
#[derive(Clone)]
enum Later {
    Program(Entry),
    Keys(Vec<crate::progmenu::Key>),
    /// One of `commands`.
    Command(usize),
}

struct Builder<'a> {
    ctx: &'a Ctx,
    def: &'a MenuDef,
    owner: HWND,
    px: i32,
    acts: Vec<Act>,
    /// Windows' menu and the ones of single extensions.
    natives: Vec<Native>,
    /// Which one is Windows' (More options).
    more: Option<usize>,
    /// Their submenus: (which, menu, position).
    subs: Vec<(usize, HMENU, u32)>,
    commands: Vec<crate::progmenu::Command>,
    later: Vec<Later>,
    handlers: Vec<Com>,
    news: Vec<NewType>,
}

impl<'a> Builder<'a> {
    fn new(ctx: &'a Ctx, def: &'a MenuDef, owner: HWND, px: i32) -> Self {
        Builder { ctx, def, owner, px, acts: vec![], natives: vec![], more: None, subs: vec![], commands: vec![], later: vec![], handlers: vec![], news: vec![] }
    }
    fn act(&mut self, a: Act) -> u32 {
        self.acts.push(a);
        self.acts.len() as u32
    }
    fn host_items(&mut self, v: &[HostItem]) -> Vec<PItem> {
        v.iter().map(|h| if h.id == 0 { PItem::sep() } else { PItem::new(self.act(Act::Host(h.id)), &h.label, Icon::None).checked(h.checked) }).collect()
    }
    fn build(&mut self, entries: &[Entry]) -> Vec<PItem> {
        let ctx = self.ctx;
        // asked at most once, only when the menu has those entries
        let mut cloud: Option<(bool, bool)> = None;
        let mut out = vec![];
        for e in entries {
            if !e.show {
                continue;
            }
            let label = e.display_label();
            match &e.kind {
                Kind::Sep => out.push(PItem::sep()),
                Kind::Folder => {
                    if applies(e.on, &e.exts, ctx) {
                        let mut kids = self.build(&e.children);
                        popmenu::tidy(&mut kids);
                        if !kids.is_empty() {
                            out.push(PItem::new(0, &label, entry_icon(e, self.px)).sub(Sub::Items(kids)));
                        }
                    }
                }
                Kind::More => {
                    if applies(e.on, &e.exts, ctx) {
                        out.push(PItem::new(0, &label, entry_icon(e, self.px)).sub(Sub::Lazy(LZ_MORE)));
                    }
                }
                Kind::Custom => {
                    if applies(e.on, &e.exts, ctx) && !e.cmd.trim().is_empty() {
                        let id = self.act(Act::Custom(e.clone()));
                        out.push(PItem::new(id, &label, entry_icon(e, self.px)));
                    }
                }
                Kind::Native => {
                    if applies(e.on, &e.exts, ctx) {
                        let id = self.act(Act::Promoted(e.clone()));
                        out.push(PItem::new(id, &label, entry_icon(e, self.px)));
                    }
                }
                Kind::Program => {
                    if !applies(e.on, &e.exts, ctx) {
                        continue;
                    }
                    let Some(o) = crate::progmenu::offer(e, ctx) else { continue };
                    let icon = if e.icon.is_empty() && !o.icon.is_empty() { path_icon(&o.icon, self.px) } else { entry_icon(e, self.px) };
                    out.push(if o.sub {
                        let s = self.later(Later::Program(e.clone()));
                        PItem::new(0, &o.label, icon).sub(s)
                    } else {
                        PItem::new(self.act(Act::Program(e.clone())), &o.label, icon)
                    });
                }
                Kind::Builtin(bid) => {
                    let Some(spec) = builtin(bid) else { continue };
                    if !applies(e.on & spec.on, &e.exts, ctx) || !applies(spec.on, spec.exts, ctx) || !makes_sense(spec.id, ctx) {
                        continue;
                    }
                    let icon = entry_icon(e, self.px);
                    let mut it = PItem::new(0, &label, icon).hint(spec.hint);
                    match spec.id {
                        "open_location" if !ctx.in_search => continue,
                        "cloud_keep" if !cloud.get_or_insert_with(|| crate::cloudfiles::choices(&ctx.paths())).0 => continue,
                        "cloud_free" if !cloud.get_or_insert_with(|| crate::cloudfiles::choices(&ctx.paths())).1 => continue,
                        "view" | "sort" => {
                            let src = if spec.id == "view" { ctx.view.clone() } else { ctx.sort.clone() };
                            if src.is_empty() {
                                continue;
                            }
                            let kids = self.host_items(&src);
                            it = it.sub(Sub::Items(kids));
                        }
                        "open_with" => it = it.sub(Sub::Lazy(LZ_OPENWITH)),
                        "send_to" => it = it.sub(Sub::Lazy(LZ_SENDTO)),
                        "new" => it = it.sub(Sub::Lazy(LZ_NEW)),
                        "paste" => {
                            it.id = self.act(Act::Builtin(spec.id));
                            it = it.enabled(fileops::can_paste());
                        }
                        _ => it.id = self.act(Act::Builtin(spec.id)),
                    }
                    out.push(it);
                }
            }
        }
        out
    }
    fn later(&mut self, l: Later) -> Sub {
        self.later.push(l);
        Sub::Lazy(LZ_LATER + self.later.len() as u32 - 1)
    }
    /// The submenu of a program.
    fn later_items(&mut self, l: Later) -> Vec<PItem> {
        use crate::progmenu::{does, Does, How};
        let none = || vec![PItem::new(0, tr!("Nothing for this item"), Icon::None).enabled(false)];
        let ctx = self.ctx;
        let l = match l {
            Later::Program(e) => match does(&e, ctx) {
                Does::Keys(v) => Later::Keys(v),
                Does::Class(c) => {
                    self.commands.push(c);
                    let i = self.commands.len() - 1;
                    if self.commands[i].flags() & 1 == 0 {
                        return self.command_items(vec![i]);
                    }
                    Later::Command(i)
                }
                Does::Handler(c) => unsafe {
                    let Some(n) = Native::handler(self.owner, &c, ctx) else { return none() };
                    // one submenu with everything in it is opened at once
                    let real: Vec<(usize, MItem)> = read_menu(n.menu).into_iter().enumerate().filter(|(_, i)| !i.sep).collect();
                    let h = match &real[..] {
                        [(pos, i)] if i.sub != 0 => {
                            n.init_sub(i.sub, *pos as u32);
                            i.sub
                        }
                        _ => n.menu,
                    };
                    self.natives.push(n);
                    let mut v = self.native_items(self.natives.len() - 1, h);
                    popmenu::tidy(&mut v);
                    return if v.is_empty() { none() } else { v };
                },
                Does::Windows(_) | Does::Nothing => return none(),
            },
            l => l,
        };
        match l {
            Later::Keys(v) => v
                .into_iter()
                .map(|k| {
                    let icon = path_icon(&k.icon(), self.px);
                    match k.how() {
                        How::Sub(v) => PItem::new(0, &k.label(), icon).sub(self.later(Later::Keys(v))),
                        How::Run(_) => PItem::new(self.act(Act::Key(k.clone())), &k.label(), icon),
                        _ => PItem::new(0, &k.label(), icon).enabled(false),
                    }
                })
                .collect(),
            Later::Command(i) => {
                let from = self.commands.len();
                let kids = self.commands[i].kids();
                self.commands.extend(kids);
                let v = self.command_items((from..self.commands.len()).collect());
                if v.is_empty() { none() } else { v }
            }
            Later::Program(_) => none(),
        }
    }
    fn command_items(&mut self, which: Vec<usize>) -> Vec<PItem> {
        let mut out = vec![];
        for i in which {
            let c = &self.commands[i];
            let (flags, state) = (c.flags(), c.state());
            if flags & 8 != 0 {
                out.push(PItem::sep());
                continue;
            }
            let title = c.title();
            if state & 2 != 0 || title.is_empty() {
                continue;
            }
            let icon = path_icon(&c.icon(), self.px);
            let it = if flags & 1 != 0 { PItem::new(0, &title, icon).sub(self.later(Later::Command(i))) } else { PItem::new(self.act(Act::Command(i)), &title, icon) };
            out.push(it.enabled(state & 1 == 0).checked(state & 8 != 0));
        }
        popmenu::tidy(&mut out);
        out
    }
    /// Runs one command of Windows' menu, or of the one of a program.
    fn find_and_run(&self, n: Option<Native>, verb: &str, text: &str, name: &str, pt: POINT) {
        unsafe {
            match n {
                Some(n) => match n.find(n.menu, verb, text, 0) {
                    Some(cmd) => n.invoke(self.owner, cmd, &self.ctx.dir, pt),
                    None => crate::dialogs::info(self.owner, &tf!("\"{0}\" is not available for this selection.", name)),
                },
                None => {
                    MessageBeep(0);
                }
            }
        }
    }
    fn promoted_patterns(&self) -> Vec<(String, String)> {
        fn walk(v: &[Entry], out: &mut Vec<(String, String)>) {
            for e in v {
                if e.kind == Kind::Native && e.show {
                    out.push((e.verb.clone(), e.text.clone()));
                }
                walk(&e.children, out);
            }
        }
        let mut out = vec![];
        walk(&self.def.entries, &mut out);
        out
    }
    /// The items of a menu of `natives[which]`.
    unsafe fn native_items(&mut self, which: usize, h: HMENU) -> Vec<PItem> {
        // (what is hidden or already at the top is about Windows' menu)
        let windows = self.more == Some(which);
        let promoted = if windows { self.promoted_patterns() } else { vec![] };
        let mut out = vec![];
        for (pos, it) in read_menu(h).into_iter().enumerate() {
            if it.sep {
                out.push(PItem::sep());
                continue;
            }
            if it.text.trim().is_empty() {
                continue;
            }
            let (label, hint) = match it.text.split_once('\t') {
                Some((a, b)) => (a.to_string(), b.to_string()),
                None => (it.text.clone(), String::new()),
            };
            let verb = if it.sub == 0 { self.natives[which].verb(it.id) } else { String::new() };
            if !makes_sense(&verb.to_ascii_lowercase(), self.ctx) || windows && self.def.hidden.iter().any(|p| matches_pattern(p, &verb, &label)) {
                continue;
            }
            if it.sub == 0 && promoted.iter().any(|(v, t)| (!v.is_empty() && v.eq_ignore_ascii_case(&verb)) || (!t.trim().is_empty() && clean_text(t).eq_ignore_ascii_case(&clean_text(&label)))) {
                continue;
            }
            let icon = if it.bmp != 0 { Icon::Bitmap(it.bmp) } else { Icon::None };
            let mut p = PItem::new(0, &label, icon).hint(&hint).enabled(!it.disabled).checked(it.checked);
            if it.sub != 0 {
                self.subs.push((which, it.sub, pos as u32));
                p = p.sub(Sub::Lazy(LZ_NATIVE + self.subs.len() as u32 - 1));
            } else {
                p.id = self.act(Act::Native(which, it.id));
            }
            out.push(p);
        }
        out
    }
    fn load(&mut self, key: u32) -> Vec<PItem> {
        unsafe {
            match key {
                LZ_MORE => {
                    if self.more.is_none() {
                        if let Some(n) = Native::create(self.owner, self.ctx) {
                            self.natives.push(n);
                            self.more = Some(self.natives.len() - 1);
                        }
                    }
                    let Some(i) = self.more else { return vec![PItem::new(0, tr!("Not available"), Icon::None).enabled(false)] };
                    self.native_items(i, self.natives[i].menu)
                }
                k if k >= LZ_LATER => match self.later.get((k - LZ_LATER) as usize).cloned() {
                    Some(l) => self.later_items(l),
                    None => vec![],
                },
                k if k >= LZ_NATIVE => {
                    let Some(&(which, sub, pos)) = self.subs.get((k - LZ_NATIVE) as usize) else { return vec![] };
                    self.natives[which].init_sub(sub, pos);
                    self.native_items(which, sub)
                }
                LZ_OPENWITH => self.open_with_items(),
                LZ_SENDTO => self.send_to_items(),
                LZ_NEW => {
                    let mut v = vec![PItem::new(self.act(Act::NewFolder), tr!("Folder"), Icon::Sys(crate::icons::ext_info("", true).0)), PItem::sep()];
                    self.news = new_types();
                    if !self.news.iter().any(|t| t.ext == ".txt") {
                        self.news.push(NewType { ext: ".txt".into(), label: tr!("Text Document").into(), icon: crate::icons::ext_info("txt", false).0, src: NewSrc::Empty });
                    }
                    for (i, t) in self.news.clone().iter().enumerate() {
                        v.push(PItem::new(self.act(Act::New(i)), &t.label, Icon::Sys(t.icon)));
                    }
                    v
                }
                _ => vec![],
            }
        }
    }
    unsafe fn open_with_items(&mut self) -> Vec<PItem> {
        let mut v = vec![];
        let first = self.ctx.items.first().map(|i| i.0.clone()).unwrap_or_default();
        let ext = ext_of(file_name(&first));
        if !ext.is_empty() {
            let mut en = std::ptr::null_mut();
            if SHAssocEnumHandlers(wz(&format!(".{ext}")).as_ptr(), 1 /* ASSOC_FILTER_RECOMMENDED */, &mut en) == 0 && !en.is_null() {
                let en = Com(en);
                let next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT = en.f(3);
                loop {
                    let mut h = std::ptr::null_mut();
                    let mut got = 0u32;
                    if next(en.0, 1, &mut h, &mut got) != 0 || got == 0 || h.is_null() {
                        break;
                    }
                    let h = Com(h);
                    let ui_name: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = h.f(4);
                    let icon_loc: unsafe extern "system" fn(*mut c_void, *mut *mut u16, *mut i32) -> HRESULT = h.f(5);
                    let mut p = std::ptr::null_mut();
                    if ui_name(h.0, &mut p) != 0 {
                        continue;
                    }
                    let name = take_cotask_str(p);
                    let mut ip = std::ptr::null_mut();
                    let mut idx = 0;
                    let icon = if icon_loc(h.0, &mut ip, &mut idx) == 0 {
                        let path = take_cotask_str(ip);
                        if path.is_empty() || path.starts_with('@') {
                            Icon::None
                        } else {
                            path_icon(&format!("{path},{idx}"), self.px)
                        }
                    } else {
                        Icon::None
                    };
                    let id = self.act(Act::OpenWith(self.handlers.len()));
                    self.handlers.push(h);
                    v.push(PItem::new(id, &name, icon));
                    if v.len() >= 16 {
                        break;
                    }
                }
            }
        }
        v.push(PItem::sep());
        v.push(PItem::new(self.act(Act::ChooseApp), tr!("Choose another app"), Icon::Glyph('\u{E7AC}')));
        v
    }
    fn send_to_items(&mut self) -> Vec<PItem> {
        let mut found: Vec<(String, String, i32)> = vec![];
        if let Some(dir) = send_to_dir() {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.flatten() {
                    let p = e.path().to_string_lossy().to_string();
                    let fname = file_name(&p).to_ascii_lowercase();
                    if fname == "desktop.ini" {
                        continue;
                    }
                    unsafe {
                        if GetFileAttributesW(wz(&p).as_ptr()) & FILE_ATTRIBUTE_HIDDEN != 0 {
                            continue;
                        }
                        let mut sfi: SHFILEINFOW = zeroed();
                        SHGetFileInfoW(wz(&p).as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME | SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
                        let name = from_wz(&sfi.szDisplayName);
                        found.push((if name.is_empty() { split_ext(file_name(&p)).0.to_string() } else { name }, p, sfi.iIcon));
                    }
                }
            }
        }
        found.sort_by_key(|a| a.0.to_lowercase());
        found.into_iter().map(|(name, p, icon)| PItem::new(self.act(Act::SendTo(p)), &name, Icon::Sys(icon))).collect()
    }

    /// Run the chosen item.
    fn exec(&mut self, id: u32, pt: POINT) -> Picked {
        let Some(a) = self.acts.get(id as usize - 1).cloned() else { return Picked::None };
        let ctx = self.ctx;
        let owner = self.owner;
        let paths = ctx.paths();
        match a {
            Act::Builtin(b) => run_builtin(owner, b, ctx),
            Act::Custom(e) => {
                if let Err(err) = run_custom(owner, &e, ctx) {
                    crate::dialogs::error(owner, &err);
                }
                Picked::Done
            }
            Act::Promoted(e) => {
                self.find_and_run(unsafe { Native::create(owner, ctx) }, &e.verb, &e.text, &e.display_label(), pt);
                Picked::Done
            }
            Act::Program(e) => {
                use crate::progmenu::{does, Does};
                match does(&e, ctx) {
                    Does::Keys(v) => {
                        if let Err(err) = crate::progmenu::run(owner, &v, ctx) {
                            crate::dialogs::error(owner, &err);
                        }
                    }
                    Does::Class(c) => c.invoke(),
                    Does::Handler(c) => self.find_and_run(unsafe { Native::handler(owner, &c, ctx) }, &e.cmd, &e.text, &e.display_label(), pt),
                    Does::Windows(v) => self.find_and_run(unsafe { Native::create(owner, ctx) }, &v, "", &e.display_label(), pt),
                    Does::Nothing => crate::dialogs::info(owner, &tf!("\"{0}\" is not available for this selection.", e.display_label())),
                }
                Picked::Done
            }
            Act::Key(k) => {
                if let Err(err) = crate::progmenu::run(owner, &[k], ctx) {
                    crate::dialogs::error(owner, &err);
                }
                Picked::Done
            }
            Act::Command(i) => {
                if let Some(c) = self.commands.get(i) {
                    c.invoke();
                }
                Picked::Done
            }
            Act::Native(which, cmd) => {
                let Some(n) = self.natives.get(which) else { return Picked::None };
                let verb = unsafe { n.verb(cmd) };
                let dirs = ctx.all_dirs() && ctx.target == Target::Items;
                match verb.as_str() {
                    "rename" if ctx.target == Target::Items => return Picked::Host("rename"),
                    "delete" if ctx.target == Target::Items => return Picked::Host("delete"),
                    "cut" | "copy" | "paste" => return run_builtin(owner, if verb == "cut" { "cut" } else if verb == "copy" { "copy" } else { "paste" }, ctx),
                    "open" | "explore" if dirs => return Picked::Host("open"),
                    "opennewwindow" | "opennewprocess" if dirs => return Picked::Host("open_new_window"),
                    "opennewtab" if dirs => return Picked::Host("open_new_tab"),
                    _ => {}
                }
                unsafe { n.invoke(owner, cmd, &ctx.dir, pt) };
                Picked::Done
            }
            Act::Host(h) => Picked::HostItem(h),
            Act::OpenWith(i) => {
                if let (Some(h), Some(data)) = (self.handlers.get(i), data_object(owner, &paths)) {
                    unsafe {
                        let invoke: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = h.f(8);
                        invoke(h.0, data.0);
                    }
                }
                Picked::Done
            }
            Act::ChooseApp => {
                if let Some(p) = paths.first() {
                    crate::openwith::open(p);
                }
                Picked::Done
            }
            Act::SendTo(t) => {
                if !drop_on(owner, &t, &paths) {
                    unsafe { MessageBeep(0) };
                }
                Picked::Done
            }
            Act::NewFolder => Picked::Host("new_folder"),
            Act::New(i) => match self.news.get(i).map(|t| create_new(&ctx.dir, t)) {
                Some(Ok(p)) => Picked::Created(p, true),
                Some(Err(e)) => {
                    crate::dialogs::error(owner, &e);
                    Picked::Done
                }
                None => Picked::None,
            },
        }
    }
}

/// Built-ins we run here; the rest go back to the host.
fn run_builtin(owner: HWND, id: &'static str, ctx: &Ctx) -> Picked {
    let paths = ctx.paths();
    let eps = || paths.iter().map(|p| Ep::Local(p.clone())).collect::<Vec<Ep>>();
    match id {
        "cut" | "copy" => {
            fileops::copy_to_clipboard(owner, &eps(), id == "cut");
        }
        "paste" => {
            let dest = if ctx.target == Target::Items && ctx.items.len() == 1 && ctx.items[0].1 { ctx.items[0].0.clone() } else { ctx.dir.clone() };
            if let Some((srcs, cut)) = fileops::clipboard_sources(owner) {
                transfer::start(if cut { Op::Move } else { Op::Copy }, srcs, Some(Ep::Local(dest)), Policy::Ask);
                if cut {
                    fileops::clear_cut(owner);
                }
            }
        }
        "copy_path" => {
            let s: Vec<String> = if ctx.target == Target::Items { paths.iter().map(|p| format!("\"{p}\"")).collect() } else { vec![ctx.dir.clone()] };
            fileops::set_clipboard_text(owner, &s.join("\r\n"));
        }
        "shortcut" => {
            let mut last = None;
            for p in &paths {
                match create_shortcut(p) {
                    Ok(l) => last = Some(l),
                    Err(e) => crate::dialogs::error(owner, &e),
                }
            }
            if let Some(l) = last {
                return Picked::Created(l, false);
            }
        }
        "compress" => {
            if !compress(owner, &paths) {
                crate::dialogs::error(owner, tr!("Windows' zip folder support is not available."));
            }
        }
        "extract" => {
            for p in &paths {
                extract_zip(owner, p);
            }
        }
        "terminal" => {
            for p in paths.iter().take(8) {
                fileops::terminal_here(owner, p);
            }
        }
        "pin_taskbar" => {
            crate::config::update(|c| {
                for p in &paths {
                    if !c.pinned.iter().any(|x| x.eq_ignore_ascii_case(p)) {
                        c.pinned.push(p.clone());
                    }
                }
            });
        }
        "pin_sidebar" => {
            let locs: Vec<Loc> = paths.iter().map(|p| Loc::Local(p.clone())).collect();
            crate::fm::pin_to_sidebar(&locs, None);
        }
        "set_background" => {
            if let Some(p) = paths.first() {
                crate::cpanel::set_background(p.clone());
            }
        }
        "cloud_keep" | "cloud_free" => crate::cloudfiles::set_keep(paths, id == "cloud_keep"),
        "properties" => {
            if paths.len() > 1 {
                if let Some(d) = data_object(owner, &paths) {
                    unsafe { SHMultiFileProperties(d.0, 0) };
                }
            } else if let Some(p) = paths.first() {
                fileops::properties(owner, p);
            }
        }
        "desktop_folder" => crate::fm::open_window(Loc::Local(ctx.dir.clone()), None),
        "display_settings" => {
            crate::taskbar::launch("ms-settings:display");
        }
        "personalize" => {
            crate::taskbar::launch("ms-settings:personalization");
        }
        "bs_settings" => crate::cpanel::open_own(""),
        "customize" => crate::ctxedit::open_editor(owner),
        other => return Picked::Host(other),
    }
    Picked::Done
}

static SAMPLE: Mutex<Option<Ctx>> = Mutex::new(None);
/// The last context a menu was shown for (the editor uses it to list native items).
pub fn sample() -> Ctx {
    if let Some(c) = SAMPLE.lock().unwrap().clone() {
        return c;
    }
    let d = known_folder(&folders::DOCUMENTS).unwrap_or_else(|| expand_env("%USERPROFILE%"));
    let parent = parent_path(&d).unwrap_or_default();
    Ctx::items(vec![(d, true)], &parent)
}

/// Use the classic native menu instead of ours (setting, or Shift held).
pub fn classic() -> bool {
    key_down(VK_SHIFT) || load().classic
}

/// Build the root level for a context without showing it (editor preview).
pub fn preview_items(def: &MenuDef, ctx: &Ctx, px: i32) -> Vec<PItem> {
    let mut b = Builder::new(ctx, def, 0, px);
    let mut v = b.build(&def.entries);
    popmenu::tidy(&mut v);
    v
}

/// Show our context menu at screen point (x, y) and run the choice.
pub fn show(owner: HWND, x: i32, y: i32, ctx: &Ctx) -> Picked {
    let t0 = std::time::Instant::now();
    let def = load();
    *SAMPLE.lock().unwrap() = Some(ctx.clone());
    let dpi = unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(m, 0, &mut dx, &mut dy) == 0 {
            dx
        } else {
            96
        }
    };
    let mut b = Builder::new(ctx, &def, owner, crate::gfx::sc(16, dpi));
    let items = b.build(&def.entries);
    if std::env::var_os("BS_CTXMENU_TEST").is_some() {
        debug!("ctxmenu: definition loaded and {} items built in {:.2} ms", items.len(), t0.elapsed().as_secs_f64() * 1000.0);
    }
    let keyboard = key_down(VK_APPS as i32) || key_down(0x79);
    let chosen = popmenu::track(owner, x, y, items, &mut |k| b.load(k), keyboard);
    match chosen {
        Some(id) if id > 0 => b.exec(id, POINT { x, y }),
        _ => Picked::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_default_and_custom() {
        let mut d = default_def();
        d.classic = true;
        d.hidden = vec!["pintohome".into(), "Scan with Microsoft Defender...".into()];
        let mut c = Entry::new(Kind::Custom);
        c.label = "Open in VS Code".into();
        c.cmd = "\"C:\\Program Files\\Code\\code.exe\" %paths%".into();
        c.dir = "%dir%".into();
        c.icon = "C:\\Program Files\\Code\\code.exe,0".into();
        c.on = ON_FILE | ON_FOLDER | ON_BACKGROUND;
        c.exts = "txt, md".into();
        c.admin = true;
        let mut n = Entry::new(Kind::Native);
        n.verb = "git_gui".into();
        n.text = "Open Git GUI here".into();
        n.label = "Git GUI".into();
        let mut f = Entry::new(Kind::Folder);
        f.label = "Dev tools".into();
        f.icon = "E756".into();
        let mut inner = Entry::new(Kind::Folder);
        inner.label = "Nested".into();
        inner.children = vec![Entry::builtin("terminal")];
        f.children = vec![c.clone(), Entry::new(Kind::Sep), n.clone(), inner];
        d.entries.insert(3, f);
        let mut hidden = Entry::builtin("rename");
        hidden.show = false;
        hidden.label = "Rename it".into();
        d.entries.push(hidden);
        let text = serialize(&d);
        let back = parse(&text);
        assert_eq!(back, d);
        // And stable.
        assert_eq!(serialize(&back), text);
    }

    #[test]
    fn parse_tolerates_junk() {
        let d = parse("[options]\nclassic=1\n[item]\ntype=builtin\nid=nope\n[item]\ntype=command\nlabel=X\ncmd=notepad %path%\nlevel=3\n");
        assert!(d.classic);
        assert_eq!(d.entries.len(), 1);
        assert_eq!(d.entries[0].kind, Kind::Custom);
        assert_eq!(d.entries[0].on, ON_FILE | ON_FOLDER | ON_MULTI);
        // Empty file: defaults.
        assert_eq!(parse("").entries, default_def().entries);
    }

    #[test]
    fn placeholders() {
        let paths = vec!["C:\\My Files\\a b.txt".to_string(), "C:\\x.txt".to_string()];
        let dir = "C:\\My Files";
        assert_eq!(expand("notepad %path%", &paths, dir), "notepad \"C:\\My Files\\a b.txt\"");
        assert_eq!(expand("notepad \"%path%\"", &paths, dir), "notepad \"C:\\My Files\\a b.txt\"");
        assert_eq!(expand("tool %paths%", &paths, dir), "tool \"C:\\My Files\\a b.txt\" \"C:\\x.txt\"");
        assert_eq!(expand("cmd /k cd /d %dir%", &paths, dir), "cmd /k cd /d \"C:\\My Files\"");
        assert_eq!(expand("echo %name% %ext%", &paths, dir), "echo \"a b.txt\" txt");
        assert_eq!(expand("x %path%", &["C:\\y.txt".to_string()], "C:\\"), "x C:\\y.txt");
        // Trailing backslash inside added quotes is doubled so it does not escape the quote.
        assert_eq!(expand("x %dir%", &[], "C:\\A B\\"), "x \"C:\\A B\\\\\"");
        assert_eq!(expand("100%% %unknown_var_zz% done", &paths, dir), "100% %unknown_var_zz% done");
        assert!(per_item("notepad %path%"));
        assert!(!per_item("tool %paths%"));
        assert!(!per_item("wt -d %dir%"));
    }

    #[test]
    fn applies_filter() {
        let file = Ctx::items(vec![("C:\\a\\x.TXT".into(), false)], "C:\\a");
        let two = Ctx::items(vec![("C:\\a\\x.txt".into(), false), ("C:\\a\\y.png".into(), false)], "C:\\a");
        let folder = Ctx::items(vec![("C:\\a\\d".into(), true)], "C:\\a");
        let mixed = Ctx::items(vec![("C:\\a\\x.txt".into(), false), ("C:\\a\\d".into(), true)], "C:\\a");
        let bg = Ctx::background("C:\\a", false);
        let desk = Ctx::background("C:\\Users\\u\\Desktop", true);
        assert!(applies(ON_FILE, "", &file));
        assert!(applies(ON_FILE, "txt,md", &file));
        assert!(applies(ON_FILE, ".md; *.txt", &file));
        assert!(!applies(ON_FILE, "md", &file));
        assert!(!applies(ON_FOLDER, "", &file));
        assert!(applies(ON_FOLDER, "md", &folder));
        assert!(!applies(ON_FILE | ON_FOLDER, "", &two));
        assert!(applies(ON_FILE | ON_MULTI, "", &two));
        assert!(!applies(ON_FILE | ON_MULTI, "txt", &two));
        assert!(!applies(ON_FILE | ON_MULTI, "", &mixed));
        assert!(applies(ON_FILE | ON_FOLDER | ON_MULTI, "", &mixed));
        assert!(applies(ON_BACKGROUND, "", &bg));
        assert!(!applies(ON_BACKGROUND, "", &desk));
        assert!(applies(ON_DESKTOP, "", &desk));
        assert!(!applies(ON_ALL & !ON_DESKTOP, "", &desk));
        assert_eq!(on_from_str(&on_to_str(ON_FILE | ON_DESKTOP)), ON_FILE | ON_DESKTOP);
        assert_eq!(on_from_str("all"), ON_ALL);
    }

    #[test]
    fn misc_helpers() {
        assert_eq!(parse_glyph("E8A5"), Some('\u{E8A5}'));
        assert_eq!(parse_glyph("glyph:e756"), Some('\u{E756}'));
        assert_eq!(parse_glyph("C:\\x.ico"), None);
        assert_eq!(clean_text("&Open with Code...\tCtrl+O"), "Open with Code");
        assert!(matches_pattern("pintohome", "pintohome", "Pin to Quick access"));
        assert!(matches_pattern("Pin to quick access", "", "Pin to &Quick access"));
        assert!(!matches_pattern("", "", ""));
        assert_eq!(split_command_noprobe("C:\\Program Files\\Code\\code.exe %paths%").0, "C:\\Program Files\\Code\\code.exe");
        assert_eq!(split_command_noprobe("\"C:\\a b\\x.exe\" -n").0, "C:\\a b\\x.exe");
        // Builtin visibility for each kind of target.
        let d = default_def();
        let labels = |ctx: &Ctx| -> Vec<String> { preview_items(&d, ctx, 16).iter().filter(|i| !i.sep).map(|i| i.label.clone()).collect() };
        let root = labels(&Ctx::items(vec![("C:\\".into(), true)], ""));
        for no in ["Cut", "Delete", "Compress to ZIP file", "Send to"] {
            assert!(!root.contains(&no.to_string()), "{no} on a drive");
        }
        for yes in ["Open", "Rename", "Paste", "Create shortcut", "Properties"] {
            assert!(root.contains(&yes.to_string()), "{yes} on a drive");
        }
        let win = labels(&Ctx::items(vec![(expand_env("%SystemRoot%"), true)], "C:\\"));
        assert!(!win.contains(&"Delete".to_string()) && !win.contains(&"Rename".to_string()) && win.contains(&"Copy".to_string()));
        assert!(is_root_path(r"D:\") && is_root_path(r"D:") && is_root_path(r"\\pc\share\") && !is_root_path(r"D:\a") && !is_root_path(r"\\pc\share\a"));
        assert!(is_protected(&expand_env(r"%USERPROFILE%\")) && !is_protected(&expand_env(r"%USERPROFILE%\Music\x")) && !is_protected(r"C:\Windows.old"));
        let f = labels(&Ctx::items(vec![("C:\\a\\x.zip".into(), false)], "C:\\a"));
        assert!(f.contains(&"Extract all".to_string()) && f.contains(&"Rename".to_string()) && !f.contains(&"Refresh".to_string()));
        let m = labels(&Ctx::items(vec![("C:\\a\\x.txt".into(), false), ("C:\\a\\y.txt".into(), false)], "C:\\a"));
        assert!(!m.contains(&"Rename".to_string()) && m.contains(&"Delete".to_string()) && !m.contains(&"Extract all".to_string()));
        let bgl = labels(&Ctx::background("C:\\a", false));
        assert!(bgl.contains(&"New".to_string()) && !bgl.contains(&"Delete".to_string()) && !bgl.contains(&"Display settings".to_string()));
        let dk = labels(&Ctx::background("C:\\a", true));
        assert!(dk.contains(&"Display settings".to_string()) && dk.last() == Some(&"Customize this menu...".to_string()));
    }
}
