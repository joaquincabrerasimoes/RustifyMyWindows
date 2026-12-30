//! "Customize context menu": edit the entries of Rusty Explorer's own right-click
//! menu (order, separators, submenus, show/hide, built-ins, user commands,
//! promoted and hidden native items) with a live preview. Every change is
//! saved immediately to contextmenu.ini. Runs on its own UI thread.
//! The menu of the taskbar (tbmenu.rs) is changed here too, in a window of its own.
use crate::ctxmenu::{self, Ctx, Entry, HostItem, Kind, MenuDef, ON_ALL, ON_BACKGROUND, ON_DESKTOP, ON_FILE, ON_FOLDER, ON_MULTI};
use crate::dialogs::{self, Field, Value};
use crate::gfx::{self, g, sc, BackBuf, Fonts};
use crate::popmenu::{self, Icon, PItem, Sub};
use crate::sys::*;
use crate::tbmenu;
use crate::util::*;
use std::sync::atomic::{AtomicIsize, Ordering};

/// The windows: for the menu of files, and for the one of the taskbar.
static EDITORS: [AtomicIsize; 2] = [AtomicIsize::new(0), AtomicIsize::new(0)];

const ID_ADD_CMD: usize = 201;
const ID_ADD_BUILTIN: usize = 202;
const ID_PROMOTE: usize = 203;
const ID_ADD_SUB: usize = 204;
const ID_ADD_SEP: usize = 205;
const ID_EDIT: usize = 206;
const ID_TOGGLE: usize = 207;
const ID_UP: usize = 208;
const ID_DOWN: usize = 209;
const ID_IN: usize = 210;
const ID_OUT: usize = 211;
const ID_REMOVE: usize = 212;
const ID_HIDE_NATIVE: usize = 213;
const ID_RESET: usize = 214;
const ID_CLASSIC: usize = 215;
const ID_CLOSE: usize = 216;
const ID_PROGRAM: usize = 217;
/// Test hook (wparam): 1 built-in picker, 2 native item picker, 3 preview tab (lparam),
/// 4 select row (lparam), 5 edit the selected row.
pub const WM_EDITOR_TEST: u32 = WM_APP + 960;

const BUTTONS: &[(usize, &str, bool)] = &[
    (ID_ADD_CMD, "Add command...", false),
    (ID_ADD_BUILTIN, "Add built-in  \u{25BE}", false),
    (ID_PROGRAM, "Add from a program  \u{25BE}", false),
    (ID_PROMOTE, "Add native item  \u{25BE}", false),
    (ID_ADD_SUB, "Add submenu...", false),
    (ID_ADD_SEP, "Add separator", true),
    (ID_EDIT, "Edit...", false),
    (ID_TOGGLE, "Show / hide", false),
    (ID_UP, "Move up", false),
    (ID_DOWN, "Move down", false),
    (ID_IN, "Move into submenu", false),
    (ID_OUT, "Move out of submenu", false),
    (ID_REMOVE, "Remove", true),
    (ID_HIDE_NATIVE, "Hide native items  \u{25BE}", false),
    (ID_RESET, "Reset to defaults", false),
];
const PREVIEWS: [&str; 5] = ["File", "Folder", "Multiple", "Background", "Desktop"];

/// Open the editor (or bring it to the front). Safe to call from any UI thread.
pub fn open_editor(owner: HWND) {
    open(owner, false);
}
pub fn open_taskbar_editor(owner: HWND) {
    open(owner, true);
}
fn open(owner: HWND, taskbar: bool) {
    let h = EDITORS[taskbar as usize].load(Ordering::SeqCst);
    if h != 0 && unsafe { IsWindow(h) } != 0 {
        unsafe { ShowWindow(h, SW_RESTORE) };
        force_foreground(h);
        return;
    }
    let anchor = if owner != 0 { window_rect(owner) } else { monitor_info_at(cursor_pos()).rcWork };
    std::thread::spawn(move || {
        com_init();
        run(anchor, taskbar);
    });
}

/// Run the editor on this thread until it is closed (`--customize-menu`).
pub fn run_standalone() {
    run(monitor_info_at(cursor_pos()).rcWork, false);
}

// ------------------------------------------------------------------ tree helpers
fn get<'a>(v: &'a [Entry], path: &[usize]) -> Option<&'a Entry> {
    let (&first, rest) = path.split_first()?;
    let e = v.get(first)?;
    if rest.is_empty() {
        Some(e)
    } else {
        get(&e.children, rest)
    }
}
fn get_mut<'a>(v: &'a mut [Entry], path: &[usize]) -> Option<&'a mut Entry> {
    let (&first, rest) = path.split_first()?;
    let e = v.get_mut(first)?;
    if rest.is_empty() {
        Some(e)
    } else {
        get_mut(&mut e.children, rest)
    }
}
/// The list that contains the item at `path`.
fn container<'a>(v: &'a mut Vec<Entry>, path: &[usize]) -> Option<&'a mut Vec<Entry>> {
    if path.len() <= 1 {
        return Some(v);
    }
    Some(&mut get_mut(v, &path[..path.len() - 1])?.children)
}
fn flatten(v: &[Entry], prefix: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    for (i, e) in v.iter().enumerate() {
        prefix.push(i);
        out.push(prefix.clone());
        if e.kind == Kind::Folder {
            flatten(&e.children, prefix, out);
        }
        prefix.pop();
    }
}

fn where_text(on: u8) -> String {
    let mut v = vec![];
    for (f, n) in [(ON_FILE, "files"), (ON_FOLDER, "folders"), (ON_BACKGROUND, tr!("folder bg")), (ON_DESKTOP, "desktop")] {
        if on & f != 0 {
            v.push(n);
        }
    }
    if v.is_empty() {
        return "nowhere".into();
    }
    v.join(", ")
}
fn effective_on(e: &Entry) -> u8 {
    match &e.kind {
        Kind::Builtin(id) => e.on & ctxmenu::builtin(id).map(|b| b.on).unwrap_or(ON_ALL),
        _ => e.on,
    }
}

/// Sample contexts for the preview (nothing on disk is touched).
fn preview_ctx(i: usize) -> Ctx {
    let docs = known_folder(&folders::DOCUMENTS).unwrap_or_else(|| "C:\\Users\\You\\Documents".into());
    let desk = known_folder(&folders::DESKTOP).unwrap_or_else(|| "C:\\Users\\You\\Desktop".into());
    let mut c = match i {
        0 => Ctx::items(vec![(join_path(&docs, "Notes.txt"), false)], &docs),
        1 => Ctx::items(vec![(join_path(&docs, "Projects"), true)], &docs),
        2 => Ctx::items(vec![(join_path(&docs, "Notes.txt"), false), (join_path(&docs, "Photo.jpg"), false)], &docs),
        3 => Ctx::background(&docs, false),
        _ => Ctx::background(&desk, true),
    };
    if i >= 3 {
        c.view = vec![HostItem::new(1, tr!("Details"), true), HostItem::new(2, tr!("Large icons"), false)];
        if i == 3 {
            c.sort = vec![HostItem::new(3, tr!("Name"), true)];
        }
    }
    c
}

// ------------------------------------------------------------------ forms
struct FormBuilder {
    fields: Vec<Field>,
}
impl FormBuilder {
    fn add(&mut self, f: Field) -> usize {
        self.fields.push(f);
        self.fields.len() - 1
    }
}

fn on_checks(fb: &mut FormBuilder, on: u8, allowed: u8) -> Vec<(usize, u8)> {
    let mut v = vec![];
    for (f, n) in [(ON_FILE, tr!("Show for files")), (ON_FOLDER, tr!("Show for folders")), (ON_BACKGROUND, tr!("Show on folder backgrounds")), (ON_DESKTOP, tr!("Show on the desktop background")), (ON_MULTI, tr!("Show when several items are selected"))] {
        if allowed & f != 0 {
            v.push((fb.add(Field::check(n, on & f != 0)), f));
        }
    }
    v
}
fn read_on(v: &[Value], checks: &[(usize, u8)], old: u8) -> u8 {
    let mut on = old;
    for &(i, f) in checks {
        if v[i].bool() {
            on |= f;
        } else {
            on &= !f;
        }
    }
    on
}

/// Edit a user command. Returns false when cancelled.
fn command_form(owner: HWND, e: &mut Entry, title: &str, taskbar: bool) -> bool {
    loop {
        let mut fb = FormBuilder { fields: vec![] };
        let i_label = fb.add(Field::text(tr!("Label"), &e.label));
        let i_cmd = fb.add(Field::path(tr!("Command line"), &e.cmd));
        let i_dir = fb.add(Field::path(if taskbar { tr!("Working directory (empty: your user folder)") } else { tr!("Working directory (empty: the item's folder)") }, &e.dir));
        let i_icon = fb.add(Field::path(tr!("Icon (.exe/.ico[,index] or glyph like E756; empty: the program's)"), &e.icon));
        let i_ext = (!taskbar).then(|| fb.add(Field::text(tr!("Only for these file extensions (e.g. txt, md; empty: all)"), &e.exts)));
        let checks = on_checks(&mut fb, e.on, if taskbar { 0 } else { ON_ALL });
        let i_admin = fb.add(Field::check(tr!("Run as administrator"), e.admin));
        let intro = if taskbar { tr!("A program with its parameters, a file, a folder or an address.") } else { tr!("Placeholders: %path% the item, %paths% all selected items, %dir% its folder, %name% the file name, %ext% the extension. Paths with spaces are quoted. Commands with %path% or %name% run once per item.") };
        let Some(v) = dialogs::form(owner, title, intro, fb.fields, tr!("Save")) else { return false };
        e.label = v[i_label].text().trim().to_string();
        e.cmd = v[i_cmd].text().trim().to_string();
        e.dir = v[i_dir].text().trim().to_string();
        e.icon = v[i_icon].text().trim().to_string();
        if let Some(i) = i_ext {
            e.exts = v[i].text().trim().to_string();
        }
        e.on = read_on(&v, &checks, e.on);
        e.admin = v[i_admin].bool();
        if e.label.is_empty() || e.cmd.is_empty() {
            dialogs::error(owner, tr!("A command needs a label and a command line."));
            continue;
        }
        return true;
    }
}
/// Edit any other entry. Returns false when cancelled.
fn entry_form(owner: HWND, e: &mut Entry, taskbar: bool) -> bool {
    let mut fb = FormBuilder { fields: vec![] };
    let (title, intro, allowed) = match &e.kind {
        Kind::Builtin(id) => {
            let b = ctxmenu::builtin(id);
            (
                format!("Edit \"{}\"", b.map(|b| crate::i18n::tr(b.label)).unwrap_or("")),
                tr!("Leave the label or icon empty to use the defaults. Built-in actions only appear where they can work.").to_string(),
                b.map(|b| b.on).unwrap_or(ON_ALL),
            )
        }
        Kind::Native => (tr!("Edit native item").into(), tr!("Rusty Explorer builds the native menu when you click this item and runs the entry whose verb or text matches.").into(), ON_ALL),
        Kind::Program => (tr!("Edit the entry of a program").into(), tr!("What a program of this PC adds to Windows' menu. It appears only where the program offers it, and goes away when the program is uninstalled.").into(), ON_ALL),
        Kind::Folder => (tr!("Edit submenu").into(), String::new(), ON_ALL),
        Kind::More => (tr!("Edit \"More options\"").into(), tr!("Shows the full native Windows menu (shell extensions) as a submenu, built only when it is opened.").into(), ON_ALL),
        _ => return false,
    };
    let allowed = if taskbar { 0 } else { allowed };
    let i_label = fb.add(Field::text(tr!("Label"), &e.label));
    let i_icon = if e.kind != Kind::More { Some(fb.add(Field::path(tr!("Icon (.exe/.ico[,index] or glyph code like E756)"), &e.icon))) } else { None };
    let (i_verb, i_text) = if e.kind == Kind::Native { (Some(fb.add(Field::text(tr!("Canonical verb"), &e.verb))), Some(fb.add(Field::text(tr!("Or menu text"), &e.text)))) } else { (None, None) };
    let i_ext = if matches!(e.kind, Kind::Builtin(_) | Kind::Native | Kind::Program) && allowed & ON_FILE != 0 { Some(fb.add(Field::text(tr!("Only for these file extensions (empty: all)"), &e.exts))) } else { None };
    let checks = on_checks(&mut fb, e.on, allowed);
    let Some(v) = dialogs::form(owner, &title, &intro, fb.fields, tr!("Save")) else { return false };
    e.label = v[i_label].text().trim().to_string();
    if let Some(i) = i_icon {
        e.icon = v[i].text().trim().to_string();
    }
    if let Some(i) = i_verb {
        e.verb = v[i].text().trim().to_string();
    }
    if let Some(i) = i_text {
        e.text = v[i].text().trim().to_string();
    }
    if let Some(i) = i_ext {
        e.exts = v[i].text().trim().to_string();
    }
    e.on = read_on(&v, &checks, e.on);
    if e.kind == Kind::Folder && e.label.is_empty() {
        e.label = tr!("Submenu").into();
    }
    true
}

// ------------------------------------------------------------------ window
struct Ed {
    hwnd: HWND,
    /// It is the menu of the taskbar.
    taskbar: bool,
    def: MenuDef,
    rows: Vec<Vec<usize>>,
    sel: Option<usize>,
    fonts: Fonts,
    dpi: u32,
    bb: BackBuf,
    scroll: i32,
    preview: usize,
    classic: HWND,
    brush: HBRUSH,
}

impl Ed {
    fn title(&self) -> &'static str {
        if self.taskbar { tr!("Customize the taskbar's menu") } else { tr!("Customize context menu") }
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn list_rect(&self) -> RECT {
        let c = client_rect(self.hwnd);
        gfx::rc(self.s(16), self.s(76), self.s(436), c.bottom - self.s(60))
    }
    fn preview_rect(&self) -> RECT {
        let c = client_rect(self.hwnd);
        gfx::rc(self.s(628), self.s(76), c.right - self.s(16), c.bottom - self.s(60))
    }
    fn seg_rect(&self, i: usize) -> RECT {
        let p = self.preview_rect();
        let w = (gfx::width(&p)) / PREVIEWS.len() as i32;
        gfx::rc(p.left + w * i as i32, p.top, p.left + w * (i as i32 + 1), p.top + self.s(28))
    }
    fn row_h(&self) -> i32 {
        self.s(30)
    }
    fn sel_path(&self) -> Option<Vec<usize>> {
        self.sel.and_then(|i| self.rows.get(i).cloned())
    }
    fn rebuild(&mut self) {
        let mut rows = vec![];
        flatten(&self.def.entries, &mut vec![], &mut rows);
        self.rows = rows;
        if let Some(s) = self.sel {
            if s >= self.rows.len() {
                self.sel = if self.rows.is_empty() { None } else { Some(self.rows.len() - 1) };
            }
        }
        self.update_buttons();
        invalidate(self.hwnd);
    }
    fn select_path(&mut self, p: &[usize]) {
        self.sel = self.rows.iter().position(|r| r == p);
        self.ensure_visible();
        self.update_buttons();
        invalidate(self.hwnd);
    }
    fn ensure_visible(&mut self) {
        let Some(i) = self.sel else { return };
        let lr = self.list_rect();
        let h = gfx::height(&lr) - self.s(8);
        let top = i as i32 * self.row_h();
        if top < self.scroll {
            self.scroll = top;
        } else if top + self.row_h() > self.scroll + h {
            self.scroll = top + self.row_h() - h;
        }
    }
    fn commit(&mut self) {
        let (saved, path) = if self.taskbar { (tbmenu::save(&self.def), tbmenu::path()) } else { (ctxmenu::save(&self.def), ctxmenu::menu_path()) };
        if !saved {
            dialogs::error(self.hwnd, &tf!("Could not save {0}", path));
        }
        self.rebuild();
    }
    fn update_buttons(&self) {
        let p = self.sel_path();
        let e = p.as_ref().and_then(|p| get(&self.def.entries, p));
        let has = e.is_some();
        let idx = p.as_ref().and_then(|p| p.last().copied()).unwrap_or(0);
        let depth = p.as_ref().map(|p| p.len()).unwrap_or(0);
        let siblings = p.as_ref().map(|p| if p.len() <= 1 { self.def.entries.len() } else { get(&self.def.entries, &p[..p.len() - 1]).map(|f| f.children.len()).unwrap_or(0) }).unwrap_or(0);
        let prev_is_folder = p.as_ref().is_some_and(|p| {
            idx > 0 && {
                let mut q = p.clone();
                *q.last_mut().unwrap() = idx - 1;
                get(&self.def.entries, &q).is_some_and(|x| x.kind == Kind::Folder)
            }
        });
        let en = |id: usize, on: bool| unsafe {
            EnableWindow(GetDlgItem(self.hwnd, id as i32), on as BOOL);
        };
        en(ID_EDIT, e.is_some_and(|e| e.kind != Kind::Sep));
        en(ID_TOGGLE, has);
        en(ID_UP, has && idx > 0);
        en(ID_DOWN, has && idx + 1 < siblings);
        en(ID_IN, prev_is_folder);
        en(ID_OUT, depth > 1);
        en(ID_REMOVE, has);
    }
    /// Insert after the selection (same level), or at the end.
    fn insert(&mut self, e: Entry) {
        let path = match self.sel_path() {
            Some(p) => {
                let idx = *p.last().unwrap();
                let Some(c) = container(&mut self.def.entries, &p) else { return };
                c.insert(idx + 1, e);
                let mut q = p.clone();
                *q.last_mut().unwrap() = idx + 1;
                q
            }
            None => {
                self.def.entries.push(e);
                vec![self.def.entries.len() - 1]
            }
        };
        self.commit();
        self.select_path(&path);
    }
    fn edit_selected(&mut self) {
        let Some(p) = self.sel_path() else { return };
        let Some(mut e) = get(&self.def.entries, &p).cloned() else { return };
        let ok = if e.kind == Kind::Custom { command_form(self.hwnd, &mut e, tr!("Edit command"), self.taskbar) } else { entry_form(self.hwnd, &mut e, self.taskbar) };
        if ok {
            if let Some(slot) = get_mut(&mut self.def.entries, &p) {
                *slot = e;
            }
            self.commit();
        }
    }
    fn command(&mut self, id: usize) {
        let hwnd = self.hwnd;
        match id {
            ID_ADD_CMD => {
                let mut e = Entry::new(Kind::Custom);
                e.cmd = if self.taskbar { "notepad.exe" } else { "notepad.exe %path%" }.into();
                e.on = ON_FILE | ON_MULTI;
                if command_form(hwnd, &mut e, tr!("Add command"), self.taskbar) {
                    self.insert(e);
                }
            }
            ID_ADD_BUILTIN => self.pick_builtin(),
            ID_PROMOTE => self.pick_native(false),
            ID_PROGRAM => self.pick_program(),
            ID_HIDE_NATIVE => self.pick_native(true),
            ID_ADD_SUB => {
                let mut e = Entry::new(Kind::Folder);
                e.label = tr!("New submenu").into();
                if entry_form(hwnd, &mut e, self.taskbar) {
                    self.insert(e);
                }
            }
            ID_ADD_SEP => self.insert(Entry::new(Kind::Sep)),
            ID_EDIT => self.edit_selected(),
            ID_TOGGLE => {
                if let Some(p) = self.sel_path() {
                    if let Some(e) = get_mut(&mut self.def.entries, &p) {
                        e.show = !e.show;
                    }
                    self.commit();
                }
            }
            ID_UP | ID_DOWN => {
                let Some(p) = self.sel_path() else { return };
                let idx = *p.last().unwrap();
                let Some(c) = container(&mut self.def.entries, &p) else { return };
                let to = if id == ID_UP { idx.checked_sub(1) } else { Some(idx + 1).filter(|&t| t < c.len()) };
                if let Some(t) = to {
                    c.swap(idx, t);
                    let mut q = p.clone();
                    *q.last_mut().unwrap() = t;
                    self.commit();
                    self.select_path(&q);
                }
            }
            ID_IN => {
                let Some(p) = self.sel_path() else { return };
                let idx = *p.last().unwrap();
                if idx == 0 {
                    return;
                }
                let Some(c) = container(&mut self.def.entries, &p) else { return };
                if c[idx - 1].kind != Kind::Folder {
                    return;
                }
                let e = c.remove(idx);
                c[idx - 1].children.push(e);
                let n = c[idx - 1].children.len();
                let mut q = p[..p.len() - 1].to_vec();
                q.push(idx - 1);
                q.push(n - 1);
                self.commit();
                self.select_path(&q);
            }
            ID_OUT => {
                let Some(p) = self.sel_path() else { return };
                if p.len() < 2 {
                    return;
                }
                let idx = *p.last().unwrap();
                let folder_path = p[..p.len() - 1].to_vec();
                let fidx = *folder_path.last().unwrap();
                let Some(f) = get_mut(&mut self.def.entries, &folder_path) else { return };
                let e = f.children.remove(idx);
                let Some(c) = container(&mut self.def.entries, &folder_path) else { return };
                c.insert(fidx + 1, e);
                let mut q = folder_path.clone();
                *q.last_mut().unwrap() = fidx + 1;
                self.commit();
                self.select_path(&q);
            }
            ID_REMOVE => {
                let Some(p) = self.sel_path() else { return };
                let Some(e) = get(&self.def.entries, &p) else { return };
                if e.kind == Kind::Folder && !e.children.is_empty() && !dialogs::confirm(hwnd, tr!("Remove submenu"), &tf!("Remove \"{0}\" and everything in it?", e.display_label())) {
                    return;
                }
                let idx = *p.last().unwrap();
                if let Some(c) = container(&mut self.def.entries, &p) {
                    c.remove(idx);
                }
                self.commit();
            }
            ID_RESET => {
                if dialogs::confirm(hwnd, tr!("Reset context menu"), tr!("Replace the whole menu with the default one? Your commands and hidden items are removed.")) {
                    let classic = self.def.classic;
                    self.def = if self.taskbar { tbmenu::default_def() } else { ctxmenu::default_def() };
                    self.def.classic = classic;
                    self.sel = None;
                    self.commit();
                }
            }
            ID_CLASSIC => {
                self.def.classic = unsafe { SendMessageW(self.classic, BM_GETCHECK, 0, 0) } == 1;
                self.commit();
            }
            ID_CLOSE => unsafe {
                DestroyWindow(hwnd);
            },
            _ => {}
        }
    }
    fn button_anchor(&self, id: usize) -> POINT {
        let r = window_rect(unsafe { GetDlgItem(self.hwnd, id as i32) });
        POINT { x: r.left, y: r.bottom }
    }
    fn pick_builtin(&mut self) {
        let mut present = vec![];
        fn walk(v: &[Entry], out: &mut Vec<String>) {
            for e in v {
                if let Kind::Builtin(id) = &e.kind {
                    out.push(id.clone());
                }
                walk(&e.children, out);
            }
        }
        walk(&self.def.entries, &mut present);
        let has_more = {
            fn any_more(v: &[Entry]) -> bool {
                v.iter().any(|e| e.kind == Kind::More || any_more(&e.children))
            }
            any_more(&self.def.entries)
        };
        let all = if self.taskbar { tbmenu::BUILTINS } else { ctxmenu::BUILTINS };
        let glyph = |c: char| if c == '\0' { Icon::None } else { Icon::Glyph(c) };
        let mut items: Vec<PItem> = all.iter().enumerate().map(|(i, b)| PItem::new(i as u32 + 1, b.label, glyph(b.glyph)).checked(present.iter().any(|p| p == b.id))).collect();
        if !self.taskbar {
            items.push(PItem::sep());
            items.push(PItem::new(1000, tr!("More options (native menu)"), Icon::Glyph('\u{E712}')).checked(has_more));
        }
        let a = self.button_anchor(ID_ADD_BUILTIN);
        let Some(id) = popmenu::track(self.hwnd, a.x, a.y, items, &mut |_| vec![], false) else { return };
        if id == 1000 {
            self.insert(Entry::new(Kind::More));
        } else if let Some(b) = all.get(id as usize - 1) {
            self.insert(Entry::builtin(b.id));
        }
    }
    /// Pick what a program adds to Windows' menu.
    fn pick_program(&mut self) {
        use crate::progmenu::{self, Does};
        let owner = self.hwnd;
        let sample = ctxmenu::sample();
        unsafe { SetCursor(LoadCursorW(0, IDC_WAIT)) };
        let found = progmenu::find_all(&sample);
        unsafe { SetCursor(LoadCursorW(0, IDC_ARROW)) };
        fn there(v: &[Entry], id: &str) -> bool {
            v.iter().any(|e| e.kind == Kind::Program && e.verb.eq_ignore_ascii_case(id) || there(&e.children, id))
        }
        let px = self.s(16);
        const LAZY: u32 = 1;
        let item = |i: usize| {
            let f = &found[i];
            let icon = if f.icon.is_empty() { Icon::None } else { ctxmenu::path_icon(&f.icon, px) };
            let p = PItem::new(i as u32 + 1, &f.name, icon).hint(&where_text(f.entry.on)).checked(there(&self.def.entries, &f.entry.verb));
            // an extension has several commands: all of them, or one
            if f.entry.verb.starts_with("handler:") { PItem { id: 0, ..p }.sub(Sub::Lazy(LAZY + i as u32)) } else { p }
        };
        let (own, others): (Vec<usize>, Vec<usize>) = (0..found.len()).partition(|&i| found[i].windows);
        let mut items: Vec<PItem> = others.into_iter().map(item).collect();
        if items.is_empty() {
            items.push(PItem::new(0, tr!("No program adds anything"), Icon::None).enabled(false));
        }
        items.push(PItem::sep());
        items.push(PItem::new(0, "Windows' own", Icon::Glyph('\u{E782}')).sub(Sub::Items(own.into_iter().map(item).collect())));
        // the item it is asked for: the last one a menu was opened on, or one where the entry can be
        let ctx_for = |e: &Entry| {
            if ctxmenu::applies(e.on, &e.exts, &sample) {
                return sample.clone();
            }
            let docs = known_folder(&folders::DOCUMENTS).unwrap_or_else(|| expand_env("%USERPROFILE%"));
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            if e.on & ON_FILE != 0 {
                let dir = parent_path(&exe).unwrap_or_default();
                Ctx::items(vec![(exe, false)], &dir)
            } else if e.on & ON_FOLDER != 0 {
                let dir = parent_path(&docs).unwrap_or_default();
                Ctx::items(vec![(docs, true)], &dir)
            } else {
                Ctx::background(&docs, e.on & ON_BACKGROUND == 0)
            }
        };
        // the commands of the extensions that were opened: (which, text, verb)
        let mut one: Vec<(usize, String, String)> = vec![];
        const ALL: u32 = 10_000;
        const ONE: u32 = 20_000;
        let a = self.button_anchor(ID_PROGRAM);
        let picked = popmenu::track(
            owner,
            a.x,
            a.y,
            items,
            &mut |k| {
                let i = (k - LAZY) as usize;
                let Some(f) = found.get(i) else { return vec![] };
                let mut v = vec![PItem::new(ALL + i as u32, tr!("All of it, as a submenu"), Icon::None), PItem::sep()];
                let clsid = f.entry.verb.trim_start_matches("handler:");
                fn walk(i: usize, l: Vec<ctxmenu::NativeInfo>, one: &mut Vec<(usize, String, String)>, v: &mut Vec<PItem>) {
                    for n in l {
                        if n.children.is_empty() {
                            one.push((i, n.label.clone(), n.verb));
                            v.push(PItem::new(ONE + one.len() as u32 - 1, &n.label, Icon::None));
                        } else {
                            walk(i, n.children, one, v);
                        }
                    }
                }
                walk(i, ctxmenu::enumerate_handler(owner, clsid, &ctx_for(&f.entry)), &mut one, &mut v);
                if v.len() == 2 {
                    v.push(PItem::new(0, tr!("To choose one command, open the menu of a file it works with, and customize it from there"), Icon::None).enabled(false));
                }
                v
            },
            false,
        );
        let Some(id) = picked else { return };
        let (i, only) = match id {
            ONE.. => match one.get((id - ONE) as usize) {
                Some((i, t, v)) => (*i, Some((t.clone(), v.clone()))),
                None => return,
            },
            ALL.. => ((id - ALL) as usize, None),
            _ => (id as usize - 1, None),
        };
        let Some(f) = found.get(i) else { return };
        let mut e = f.entry.clone();
        match only {
            Some((text, verb)) => {
                e.text = text;
                e.cmd = verb;
            }
            None if e.verb.starts_with("handler:") => e.label = f.name.clone(),
            // an object says its name, and whether it has more inside
            None => {
                if let Does::Class(c) = progmenu::does(&e, &ctx_for(&e)) {
                    let title = Some(c.title()).filter(|t| !t.is_empty()).unwrap_or_else(|| f.name.clone());
                    if c.flags() & 1 != 0 {
                        e.label = title;
                    } else {
                        e.text = title;
                    }
                } else if e.verb.starts_with("command:") {
                    e.text = f.name.clone();
                }
            }
        }
        self.insert(e);
    }
    /// Pick an item of the native menu (for the last context a menu was opened on).
    fn pick_native(&mut self, hide: bool) {
        let ctx = ctxmenu::sample();
        unsafe { SetCursor(LoadCursorW(0, IDC_WAIT)) };
        let tree = ctxmenu::enumerate_native(self.hwnd, &ctx);
        unsafe { SetCursor(LoadCursorW(0, IDC_ARROW)) };
        let mut flat: Vec<(String, String)> = vec![];
        let hidden = self.def.hidden.clone();
        fn build(v: &[ctxmenu::NativeInfo], flat: &mut Vec<(String, String)>, hidden: &[String]) -> Vec<PItem> {
            v.iter()
                .map(|n| {
                    if n.children.is_empty() {
                        flat.push((n.label.clone(), n.verb.clone()));
                        let is_hidden = hidden.iter().any(|h| (!n.verb.is_empty() && h.eq_ignore_ascii_case(&n.verb)) || ctxmenu::clean_text(h).eq_ignore_ascii_case(&n.label));
                        PItem::new(flat.len() as u32, &n.label, Icon::None).hint(&n.verb).checked(is_hidden)
                    } else {
                        let kids = build(&n.children, flat, hidden);
                        PItem::new(0, &n.label, Icon::None).sub(Sub::Items(kids))
                    }
                })
                .collect()
        }
        let what = match ctx.target {
            ctxmenu::Target::Items => ctx.items.first().map(|i| file_name(&i.0).to_string()).unwrap_or_default(),
            ctxmenu::Target::Background => tf!("{0} (background)", file_name(&ctx.dir)),
            ctxmenu::Target::Desktop => tr!("Desktop").into(),
        };
        let mut items = vec![PItem::new(0, &tf!("Native menu of: {0}", what), Icon::Glyph(g::INFO)).enabled(false)];
        if hide {
            items.push(PItem::new(100_000, tr!("Edit the hidden list..."), Icon::Glyph(g::EDIT)));
        }
        items.push(PItem::sep());
        let mut body = build(&tree, &mut flat, &hidden);
        if body.is_empty() {
            body.push(PItem::new(0, tr!("(no native items)"), Icon::None).enabled(false));
        }
        items.extend(body);
        let a = self.button_anchor(if hide { ID_HIDE_NATIVE } else { ID_PROMOTE });
        let Some(id) = popmenu::track(self.hwnd, a.x, a.y, items, &mut |_| vec![], false) else { return };
        if id == 100_000 {
            let cur = self.def.hidden.join("; ");
            let f = vec![Field::text(tr!("Hidden native items (verbs or menu texts, separated by ;)"), &cur)];
            if let Some(v) = dialogs::form(self.hwnd, tr!("Hidden native items"), tr!("These items never appear under \"More options\"."), f, tr!("Save")) {
                self.def.hidden = v[0].text().split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                self.commit();
            }
            return;
        }
        let Some((label, verb)) = flat.get(id as usize - 1).cloned() else { return };
        if hide {
            let key = if verb.is_empty() { label.clone() } else { verb.clone() };
            let before = self.def.hidden.len();
            self.def.hidden.retain(|h| !(h.eq_ignore_ascii_case(&key) || ctxmenu::clean_text(h).eq_ignore_ascii_case(&label)));
            if self.def.hidden.len() == before {
                self.def.hidden.push(key);
            }
            self.commit();
        } else {
            let mut e = Entry::new(Kind::Native);
            e.label = label.clone();
            e.text = label;
            e.verb = verb;
            e.on = match ctx.target {
                ctxmenu::Target::Items => {
                    let mut on = ON_MULTI;
                    for (_, d) in &ctx.items {
                        on |= if *d { ON_FOLDER } else { ON_FILE };
                    }
                    on
                }
                _ => ON_BACKGROUND | ON_DESKTOP,
            };
            self.insert(e);
        }
    }

    unsafe fn build(&mut self, hwnd: HWND) {
        let t = gfx::theme();
        let mk = |class: &str, text: &str, style: u32, x: i32, y: i32, w: i32, h: i32, id: usize| -> HWND {
            let hc = CreateWindowExW(0, wz(class).as_ptr(), wz(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, x, y, w, h, hwnd, id as isize, hinst(), std::ptr::null_mut());
            SendMessageW(hc, WM_SETFONT, self.fonts.ui as usize, 1);
            if t.dark {
                SetWindowTheme(hc, wz("DarkMode_Explorer").as_ptr(), std::ptr::null());
            }
            hc
        };
        let (bx, bw, bh) = (self.s(452), self.s(160), self.s(30));
        let mut y = self.s(76);
        // (what programs and Windows add is for files)
        for &(id, label, gap) in BUTTONS.iter().filter(|b| !self.taskbar || ![ID_PROGRAM, ID_PROMOTE, ID_HIDE_NATIVE].contains(&b.0)) {
            mk("BUTTON", label, WS_TABSTOP | BS_PUSHBUTTON, bx, y, bw, bh, id);
            y += bh + self.s(6) + if gap { self.s(12) } else { 0 };
        }
        let c = client_rect(hwnd);
        let by = c.bottom - self.s(44);
        if !self.taskbar {
            self.classic = mk("BUTTON", "", WS_TABSTOP | BS_AUTOCHECKBOX, self.s(16), by + self.s(5), self.s(20), self.s(20), ID_CLASSIC);
            SendMessageW(self.classic, BM_SETCHECK, self.def.classic as usize, 0);
            mk("STATIC", tr!("Use the classic Windows menu instead (Shift+right-click always opens it)"), SS_LEFT | SS_CENTERIMAGE, self.s(42), by + self.s(3), self.s(560), self.s(24), 0);
        }
        mk("BUTTON", tr!("Close"), WS_TABSTOP | BS_PUSHBUTTON, c.right - self.s(16) - self.s(100), by, self.s(100), self.s(30), ID_CLOSE);
        self.rebuild();
    }

    fn draw(&mut self, dc: HDC, rc: RECT) {
        let t = gfx::theme();
        let f = &self.fonts;
        let dpi = self.dpi;
        let s = |v: i32| sc(v, dpi);
        gfx::fill(dc, &rc, t.surface);
        gfx::label(dc, self.title(), &gfx::rc(s(16), s(10), rc.right - s(16), s(40)), t.text, f.title);
        gfx::label(dc, tr!("Changes are saved immediately and apply to the next menu you open. Double-click an entry to edit it."), &gfx::rc(s(16), s(40), rc.right - s(16), s(62)), t.dim, f.ui);
        // List
        let lr = self.list_rect();
        gfx::round_fill(dc, &lr, s(6), t.bg);
        gfx::round_frame(dc, &lr, s(6), t.border);
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, lr.left + 1, lr.top + 1, lr.right - 1, lr.bottom - 1);
            let rh = self.row_h();
            let mut y = lr.top + s(4) - self.scroll;
            for (i, p) in self.rows.iter().enumerate() {
                let row = gfx::rc(lr.left + s(4), y, lr.right - s(4), y + rh);
                y += rh;
                if row.bottom < lr.top || row.top > lr.bottom {
                    continue;
                }
                let Some(e) = get(&self.def.entries, p) else { continue };
                if self.sel == Some(i) {
                    gfx::round_fill(dc, &row, s(4), t.sel);
                }
                let indent = s(20) * (p.len() as i32 - 1);
                let x = row.left + s(8) + indent;
                let fg = if e.show { t.text } else { t.dim };
                if e.kind == Kind::Sep {
                    let mid = (row.top + row.bottom) / 2;
                    gfx::hline(dc, x, row.right - s(110), mid, t.border);
                    gfx::label(dc, if e.show { "separator" } else { tr!("separator (hidden)") }, &gfx::rc(row.right - s(104), row.top, row.right - s(8), row.bottom), t.dim, f.small);
                    continue;
                }
                let ir = gfx::rcw(x, row.top, s(20), rh);
                if e.kind == Kind::Folder {
                    gfx::glyph(dc, f.icon_sm, g::CHEVRON_DOWN, &gfx::rcw(x - s(16), row.top, s(14), rh), t.dim);
                }
                popmenu::draw_icon(dc, ctxmenu::entry_icon(e, s(16)), &ir, fg, f);
                let kind = match &e.kind {
                    Kind::Builtin(_) => "built-in",
                    Kind::Custom => "command",
                    Kind::Native => "native",
                    Kind::Program => "program",
                    Kind::More => tr!("native menu"),
                    Kind::Folder => "submenu",
                    Kind::Sep => "",
                };
                let tag = if e.show && self.taskbar { crate::i18n::drawn(kind).to_string() } else if e.show { format!("{kind} \u{00B7} {}", where_text(effective_on(e))) } else { format!("{kind} \u{00B7} hidden") };
                let tw = gfx::measure(dc, f.small, &tag).min(s(220));
                gfx::label(dc, &tag, &gfx::rc(row.right - s(8) - tw, row.top, row.right - s(8), row.bottom), t.dim, f.small);
                let lab = popmenu::strip_amp(&e.display_label());
                gfx::label(dc, &lab, &gfx::rc(ir.right + s(8), row.top, row.right - s(16) - tw, row.bottom), fg, f.ui);
                if !e.show {
                    gfx::hline(dc, ir.right + s(8), (ir.right + s(8) + gfx::measure(dc, f.ui, &lab)).min(row.right - s(16) - tw), (row.top + row.bottom) / 2, t.dim);
                }
            }
            RestoreDC(dc, saved);
        }
        // Preview
        let pr = self.preview_rect();
        for (i, name) in PREVIEWS.iter().enumerate().filter(|_| !self.taskbar) {
            let r = self.seg_rect(i);
            let r = gfx::inflate(&r, -s(1), 0);
            gfx::round_fill(dc, &r, s(4), if self.preview == i { t.sel } else { t.input });
            gfx::text(dc, name, &r, if self.preview == i { t.text } else { t.dim }, f.small, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        }
        let items = if self.taskbar { tbmenu::preview_items(&self.def, s(16)) } else { ctxmenu::preview_items(&self.def, &preview_ctx(self.preview), s(16)) };
        let top = pr.top + if self.taskbar { 0 } else { s(40) };
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, pr.left, top, pr.right, pr.bottom);
            popmenu::draw_preview(dc, pr.left + s(2), top, pr.bottom - top, &items, f, &t);
            RestoreDC(dc, saved);
        }
    }
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        let lr = self.list_rect();
        if !gfx::hit(&lr, x, y) {
            return None;
        }
        let i = (y - lr.top - self.s(4) + self.scroll) / self.row_h();
        if i >= 0 && (i as usize) < self.rows.len() {
            Some(i as usize)
        } else {
            None
        }
    }
    fn max_scroll(&self) -> i32 {
        let lr = self.list_rect();
        (self.rows.len() as i32 * self.row_h() + self.s(8) - gfx::height(&lr)).max(0)
    }
}

impl Wnd for Ed {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_CREATE => {
                    self.hwnd = hwnd;
                    self.build(hwnd);
                    Some(0)
                }
                WM_ERASEBKGND => Some(1),
                WM_PAINT => {
                    let mut bb = std::mem::take(&mut self.bb);
                    gfx::paint(hwnd, &mut bb, |dc, rc| self.draw(dc, rc));
                    self.bb = bb;
                    Some(0)
                }
                WM_COMMAND => {
                    let id = loword(wp) as usize;
                    if hiword(wp) == BN_CLICKED || lp == 0 {
                        if id == IDCANCEL {
                            DestroyWindow(hwnd);
                        } else {
                            self.command(id);
                        }
                    }
                    Some(0)
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let (x, y) = (x_of(lp), y_of(lp));
                    SetFocus(hwnd);
                    for i in 0..PREVIEWS.len() {
                        if !self.taskbar && gfx::hit(&self.seg_rect(i), x, y) {
                            self.preview = i;
                            invalidate(hwnd);
                            return Some(0);
                        }
                    }
                    if let Some(i) = self.row_at(x, y) {
                        self.sel = Some(i);
                        self.update_buttons();
                        invalidate(hwnd);
                        if msg == WM_LBUTTONDBLCLK {
                            self.edit_selected();
                        }
                    }
                    Some(0)
                }
                WM_MOUSEWHEEL => {
                    let d = (wp >> 16) as u16 as i16 as i32;
                    self.scroll = (self.scroll - d * self.row_h() * 3 / 120).clamp(0, self.max_scroll());
                    invalidate(hwnd);
                    Some(0)
                }
                WM_KEYDOWN => {
                    let ctrl = key_down(VK_CONTROL);
                    match wp as u32 {
                        VK_UP if ctrl => self.command(ID_UP),
                        VK_DOWN if ctrl => self.command(ID_DOWN),
                        VK_UP => {
                            if !self.rows.is_empty() {
                                self.sel = Some(self.sel.map(|s| s.saturating_sub(1)).unwrap_or(0));
                                self.ensure_visible();
                                self.update_buttons();
                                invalidate(hwnd);
                            }
                        }
                        VK_DOWN => {
                            if !self.rows.is_empty() {
                                self.sel = Some(self.sel.map(|s| (s + 1).min(self.rows.len() - 1)).unwrap_or(0));
                                self.ensure_visible();
                                self.update_buttons();
                                invalidate(hwnd);
                            }
                        }
                        VK_DELETE => self.command(ID_REMOVE),
                        VK_RETURN | VK_F2 => self.edit_selected(),
                        VK_SPACE => self.command(ID_TOGGLE),
                        _ => {}
                    }
                    Some(0)
                }
                WM_EDITOR_TEST => {
                    match wp {
                        1 => self.pick_builtin(),
                        2 => self.pick_native(false),
                        3 => {
                            self.preview = (lp as usize).min(PREVIEWS.len() - 1);
                            invalidate(hwnd);
                        }
                        4 => {
                            self.sel = Some(lp as usize);
                            self.update_buttons();
                            invalidate(hwnd);
                        }
                        5 => self.edit_selected(),
                        _ => {}
                    }
                    Some(0)
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                    let t = gfx::theme();
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.surface);
                    Some(self.brush)
                }
                WM_CLOSE => {
                    DestroyWindow(hwnd);
                    Some(0)
                }
                WM_DESTROY => {
                    EDITORS[self.taskbar as usize].store(0, Ordering::SeqCst);
                    PostQuitMessage(0);
                    Some(0)
                }
                _ => None,
            }
        }
    }
}
impl Drop for Ed {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.brush) };
    }
}

#[link(name = "user32")]
extern "system" {
    fn GetDlgItem(h: HWND, id: i32) -> HWND;
}

fn run(anchor: RECT, taskbar: bool) {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Ed>("BS_CtxEdit", CS_DBLCLKS, IDC_ARROW));
    let center = POINT { x: (anchor.left + anchor.right) / 2, y: (anchor.top + anchor.bottom) / 2 };
    let dpi = unsafe {
        let m = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(m, 0, &mut dx, &mut dy) == 0 {
            dx
        } else {
            96
        }
    };
    let t = gfx::theme();
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let ex = WS_EX_CONTROLPARENT;
    let mut r = RECT { left: 0, top: 0, right: sc(1000, dpi), bottom: sc(700, dpi) };
    unsafe {
        type AdjFn = unsafe extern "system" fn(*mut RECT, u32, BOOL, u32, u32) -> BOOL;
        if let Some(p) = dynproc("user32.dll", b"AdjustWindowRectExForDpi\0") {
            let adj: AdjFn = std::mem::transmute(p);
            adj(&mut r, style, 0, ex, dpi);
        }
    }
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let wa = monitor_info_at(center).rcWork;
    let x = (center.x - ww / 2).clamp(wa.left, (wa.right - ww).max(wa.left));
    let y = (center.y - wh / 2).clamp(wa.top, (wa.bottom - wh).max(wa.top));
    let ed = Ed {
        hwnd: 0,
        taskbar,
        def: if taskbar { tbmenu::load() } else { ctxmenu::load() },
        rows: vec![],
        sel: None,
        fonts: Fonts::new(dpi),
        dpi,
        bb: BackBuf::default(),
        scroll: 0,
        preview: 0,
        classic: 0,
        brush: unsafe { CreateSolidBrush(t.surface) },
    };
    let title = ed.title();
    let hwnd = create_window(ed, "BS_CtxEdit", title, style, ex, x, y, ww, wh, 0);
    if hwnd == 0 {
        return;
    }
    EDITORS[taskbar as usize].store(hwnd, Ordering::SeqCst);
    set_dark_titlebar(hwnd, t.dark);
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        force_foreground(hwnd);
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            if (msg.message == WM_KEYDOWN && GetFocus() == hwnd) || IsDialogMessageW(hwnd, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
