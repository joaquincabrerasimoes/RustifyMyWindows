//! What the programs of this PC add to Windows' right-click menu, read from where they register it, so that the
//! user can put it in ours (`Kind::Program`, `ctxmenu.rs`). Five ways, told apart in `Entry::verb`:
//!
//! - `verb:<name>`: a key under `<class>\shell`: a command (WinDirStat, VS Code), a submenu of them, or a class
//!   that draws and runs it (`ExplorerCommandHandler`: Notepad++). What only Windows' own menu can run is
//!   looked for there.
//! - `handler:{clsid}`: an extension under `<class>\shellex\ContextMenuHandlers` (7-Zip, WinRAR). Only that one
//!   is loaded, and only when its submenu is opened or its command chosen.
//! - `command:{clsid}`: the ones of packaged apps, from their manifest (Windows Terminal, PowerToys). They run in a
//!   process of their own.
//!
//! Nothing is loaded to show the menu: the registry says if the program is still there and if it offers it here.
use crate::ctxmenu::{ext_match, indirect, Ctx, Entry, Kind, Target, ON_BACKGROUND, ON_DESKTOP, ON_FILE, ON_FOLDER, ON_MULTI};
use crate::fileops;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

const IID_IEXPLORERCOMMAND: GUID = guid(0xA08CE4D0, 0xFA25, 0x44AB, [0xB5, 0x7C, 0xC7, 0xB1, 0xC3, 0x23, 0xE0, 0xB9]);
const COMMAND_STORE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\CommandStore\shell";
const BLOCKED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Shell Extensions\Blocked";
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
/// Verbs that are ours already, or that aren't for a person.
const SKIP: &[&str] = &["open", "explore", "opennewwindow", "opennewprocess", "opennewtab", "rustyexplorer", "removeproperties", "none"];

#[link(name = "shell32")]
extern "system" {
    fn SHCreateShellItemArrayFromIDLists(n: u32, pidls: *const *const c_void, out: *mut *mut c_void) -> HRESULT;
}

// ------------------------------------------------------------------ registry
/// A key that describes a command.
#[derive(Clone, Debug)]
pub struct Key(HKEY, String);
impl Key {
    fn text(&self, value: &str) -> Option<String> {
        reg_get_string(self.0, &self.1, value)
    }
    fn has(&self, value: &str) -> bool {
        self.text(value).is_some()
    }
    fn sub(&self, name: &str) -> Key {
        Key(self.0, format!("{}\\{name}", self.1))
    }
    fn there(&self) -> bool {
        crate::ctxmenu::reg_key_exists(self.0, &self.1)
    }
    fn name(&self) -> &str {
        self.1.rsplit('\\').next().unwrap_or("")
    }
    fn kids(&self) -> Vec<String> {
        crate::cpanel::reg_keys(self.0, &self.1)
    }
    /// The text of the command, in Windows' language.
    pub fn label(&self) -> String {
        let t = ["MUIVerb", ""].iter().filter_map(|v| self.text(v)).map(|t| indirect(&t)).find(|t| !t.trim().is_empty());
        t.unwrap_or_else(|| self.name().to_string())
    }
    /// The icon it asks for, or its program.
    pub fn icon(&self) -> String {
        let own = self.text("Icon").filter(|i| !i.trim().is_empty());
        own.or_else(|| if let How::Run(c) = self.how() { Some(split_command(&expand_env(&c)).0) } else { None }).unwrap_or_default()
    }
    /// How it is run.
    pub fn how(&self) -> How {
        if let Some(c) = self.text("ExplorerCommandHandler") {
            return How::Class(c);
        }
        if let Some(k) = self.text("ExtendedSubCommandsKey") {
            return How::Sub(under(&Key(HKEY_CLASSES_ROOT, k).sub("shell")));
        }
        match self.text("SubCommands") {
            Some(l) if l.trim().is_empty() => return How::Sub(under(&self.sub("shell"))),
            Some(l) => {
                let store = Key(HKEY_LOCAL_MACHINE, COMMAND_STORE.into());
                return How::Sub(l.split(';').map(|n| store.sub(n.trim())).filter(|k| k.there()).collect());
            }
            None => {}
        }
        let command = self.sub("command");
        match command.text("").filter(|c| !c.trim().is_empty()) {
            Some(c) if !command.has("DelegateExecute") => How::Run(c),
            _ if command.has("DelegateExecute") || self.sub("DropTarget").there() => How::Windows,
            _ => How::Nothing,
        }
    }
}
#[derive(Clone, Debug)]
pub enum How {
    /// A command line.
    Run(String),
    /// The class of an IExplorerCommand.
    Class(String),
    Sub(Vec<Key>),
    /// Only Windows' own menu can.
    Windows,
    Nothing,
}
fn under(k: &Key) -> Vec<Key> {
    k.kids().iter().map(|n| k.sub(n)).filter(|k| !matches!(k.how(), How::Nothing)).collect()
}

/// The keys of HKCR that say what can be done with an item.
fn classes_of(path: &str, folder: bool) -> Vec<String> {
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    if is_root_path(path) {
        return s(&["Drive", "Folder"]);
    }
    if folder {
        return s(&["Directory", "Folder", "AllFilesystemObjects"]);
    }
    let ext = ext_of(file_name(path));
    let mut v = vec![];
    if !ext.is_empty() {
        v.extend(reg_get_string(HKEY_CURRENT_USER, &format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.{ext}\UserChoice"), "ProgId"));
        v.extend(reg_get_string(HKEY_CLASSES_ROOT, &format!(".{ext}"), "").filter(|p| !p.is_empty()));
        v.push(format!(r"SystemFileAssociations\.{ext}"));
        v.extend(reg_get_string(HKEY_CLASSES_ROOT, &format!(".{ext}"), "PerceivedType").map(|t| format!(r"SystemFileAssociations\{t}")));
    }
    v.extend(s(&["*", "AllFilesystemObjects"]));
    v
}
/// The same for every item of the menu.
fn classes(ctx: &Ctx) -> Vec<Vec<String>> {
    match ctx.target {
        Target::Items => ctx.items.iter().map(|(p, d)| classes_of(p, *d)).collect(),
        Target::Background => vec![vec!["Directory\\Background".into()]],
        Target::Desktop => vec![vec!["DesktopBackground".into(), "Directory\\Background".into()]],
    }
}
fn verb_key(name: &str, classes: &[String]) -> Option<Key> {
    classes.iter().map(|c| Key(HKEY_CLASSES_ROOT, format!("{c}\\shell\\{name}"))).find(|k| k.there() && !k.has("LegacyDisable") && !k.has("ProgrammaticAccessOnly"))
}
/// The extensions of a class: (name, clsid).
fn handlers(class: &str) -> Vec<(String, String)> {
    let k = Key(HKEY_CLASSES_ROOT, format!("{class}\\shellex\\ContextMenuHandlers"));
    k.kids()
        .into_iter()
        .filter_map(|n| {
            let of = k.sub(&n).text("").unwrap_or_default();
            // the class is the value or, without one, the name of the key
            if parse_clsid(&of).is_some() {
                Some((n, of.trim().to_string()))
            } else {
                parse_clsid(&n)?;
                Some((of, n.trim().to_string()))
            }
        })
        .collect()
}
fn same_class(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}
pub fn parse_clsid(s: &str) -> Option<GUID> {
    let t = s.trim().trim_start_matches('{').trim_end_matches('}');
    let h: String = t.chars().filter(|c| *c != '-').collect();
    if t.len() != 36 || h.len() != 32 {
        return None;
    }
    let n = u128::from_str_radix(&h, 16).ok()?;
    Some(guid((n >> 96) as u32, (n >> 80) as u16, (n >> 64) as u16, (n as u64).to_be_bytes()))
}
fn class_file(clsid: &str) -> Option<String> {
    let f = reg_get_string(HKEY_CLASSES_ROOT, &format!("CLSID\\{}\\InprocServer32", clsid.trim()), "")?;
    Some(expand_env(f.trim().trim_matches('"'))).filter(|f| !f.is_empty())
}
fn blocked(clsid: &str) -> bool {
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].iter().any(|r| reg_get_string(*r, BLOCKED, clsid.trim()).is_some())
}
/// A program that comes with Windows. (A name without a folder is one: cmd.exe, powershell.exe.)
fn of_windows(file: &str) -> bool {
    let f = expand_env(file.trim().trim_matches('"')).to_ascii_lowercase();
    !f.contains('\\') || f.starts_with(&expand_env("%SystemRoot%\\").to_ascii_lowercase())
}

// ------------------------------------------------------------------ the list for the editor
pub struct Found {
    pub entry: Entry,
    pub name: String,
    pub icon: String,
    /// It comes with Windows.
    pub windows: bool,
}
/// Where a class of the registry applies, and to which types of file.
fn place_of(class: &str) -> Option<(u8, String)> {
    let c = class.to_ascii_lowercase();
    Some(match c.as_str() {
        "*" => (ON_FILE | ON_MULTI, String::new()),
        "allfilesystemobjects" => (ON_FILE | ON_FOLDER | ON_MULTI, String::new()),
        "directory" | "folder" | "drive" => (ON_FOLDER | ON_MULTI, String::new()),
        "directory\\background" => (ON_BACKGROUND | ON_DESKTOP, String::new()),
        "desktopbackground" => (ON_DESKTOP, String::new()),
        "systemfileassociations\\image" => (ON_FILE | ON_MULTI, crate::cpanel::PICTURE_TYPES.replace(' ', ", ")),
        "systemfileassociations\\audio" => (ON_FILE | ON_MULTI, tr!("mp3, m4a, aac, flac, wav, wma, ogg, opus").into()),
        "systemfileassociations\\video" => (ON_FILE | ON_MULTI, tr!("mp4, mkv, avi, mov, wmv, webm, m4v, mpg, mpeg, ts").into()),
        _ => (ON_FILE | ON_MULTI, c.strip_prefix("systemfileassociations\\.")?.to_string()),
    })
}
/// `more` is added to the places of `e`.
fn join(e: &mut Entry, on: u8, exts: &str) {
    if on & ON_FILE != 0 {
        if e.on & ON_FILE == 0 {
            e.exts = exts.to_string();
        } else if exts.is_empty() {
            e.exts.clear();
        } else if !e.exts.is_empty() {
            for x in exts.split(", ") {
                if !ext_match(&e.exts, &format!("a.{x}")) {
                    e.exts.push_str(", ");
                    e.exts.push_str(x);
                }
            }
        }
    }
    e.on |= on;
}
fn put(list: &mut Vec<Found>, id: String, on: u8, exts: &str, make: impl FnOnce() -> Option<(String, String, bool)>) {
    if let Some(f) = list.iter_mut().find(|f| f.entry.verb.eq_ignore_ascii_case(&id)) {
        return join(&mut f.entry, on, exts);
    }
    let Some((name, icon, windows)) = make() else { return };
    let mut entry = Entry::new(Kind::Program);
    entry.verb = id;
    entry.on = 0;
    join(&mut entry, on, exts);
    list.push(Found { entry, name, icon, windows });
}

/// Everything that programs add to the menus of this PC, and to the one of `sample`. Takes a moment.
pub fn find_all(sample: &Ctx) -> Vec<Found> {
    let mut all: Vec<(String, u8, String)> = vec![];
    let mut add = |c: String| {
        if let Some((on, exts)) = place_of(&c) {
            all.push((c, on, exts));
        }
    };
    for c in ["*", "AllFilesystemObjects", "Directory", "Folder", "Drive", "Directory\\Background", "DesktopBackground"] {
        add(c.into());
    }
    for k in crate::cpanel::reg_keys(HKEY_CLASSES_ROOT, "SystemFileAssociations") {
        add(format!("SystemFileAssociations\\{k}"));
    }
    // the types of the file the menu was last opened on
    if let Some((p, false)) = sample.items.first() {
        let ext = ext_of(file_name(p));
        for c in classes_of(p, false).into_iter().filter(|c| c != "*" && c != "AllFilesystemObjects" && !c.starts_with("SystemFile")) {
            all.push((c, ON_FILE | ON_MULTI, ext.clone()));
        }
    }
    let mut out = vec![];
    for (class, on, exts) in &all {
        let shell = Key(HKEY_CLASSES_ROOT, format!("{class}\\shell"));
        for n in shell.kids() {
            if SKIP.iter().any(|s| n.eq_ignore_ascii_case(s)) {
                continue;
            }
            let k = shell.sub(&n);
            if k.has("ProgrammaticAccessOnly") || k.has("LegacyDisable") {
                continue;
            }
            put(&mut out, format!("verb:{0}", n), *on, exts, || {
                let windows = match k.how() {
                    How::Nothing => return None,
                    How::Run(c) => of_windows(&split_command(&expand_env(&c)).0),
                    How::Class(c) => class_file(&c).is_some_and(|f| of_windows(&f)),
                    How::Sub(v) if v.is_empty() => return None,
                    How::Sub(v) => v.iter().all(|k| if let How::Run(c) = k.how() { of_windows(&split_command(&expand_env(&c)).0) } else { true }),
                    How::Windows => true,
                };
                let icon = Some(k.icon()).filter(|i| !i.is_empty()).or_else(|| if let How::Class(c) = k.how() { class_file(&c) } else { None });
                Some((k.label(), icon.unwrap_or_default(), windows))
            });
        }
        for (name, clsid) in handlers(class) {
            put(&mut out, format!("handler:{0}", clsid), *on, exts, || {
                // without a file for programs of 64 bits Windows can't load it either
                let file = class_file(&clsid).filter(|f| path_exists(f) || !f.contains('\\'))?;
                if blocked(&clsid) {
                    return None;
                }
                let name = name.trim().to_string();
                let name = if name.is_empty() || parse_clsid(&name).is_some() || !name.chars().any(|c| c.is_lowercase()) {
                    let d = crate::audio::core::file_description(&file).filter(|d| !d.trim().is_empty());
                    d.or_else(|| reg_get_string(HKEY_CLASSES_ROOT, &format!("CLSID\\{clsid}"), "")).filter(|d| !d.is_empty()).unwrap_or(name)
                } else {
                    name
                };
                Some((name, String::new(), of_windows(&file)))
            });
        }
    }
    for p in packaged() {
        let Some((on, exts)) = place_of(&p.class).or_else(|| p.class.strip_prefix('.').map(|x| (ON_FILE | ON_MULTI, x.to_ascii_lowercase()))) else { continue };
        put(&mut out, format!("command:{0}", p.clsid), on, &exts, || {
            let title = unsafe { Command::open(&p.clsid, sample).map(|c| c.title()) }.filter(|t| !t.is_empty());
            Some((title.unwrap_or_else(|| p.name.clone()), String::new(), p.windows))
        });
    }
    out.retain(|f| !f.name.trim().is_empty());
    out.sort_by_key(|f| crate::popmenu::strip_amp(&f.name).to_lowercase());
    out
}

struct Packaged {
    class: String,
    clsid: String,
    name: String,
    windows: bool,
}
/// What packaged apps add: `<desktop4:FileExplorerContextMenus>` in their manifests.
fn packaged() -> Vec<Packaged> {
    let mut out: Vec<Packaged> = vec![];
    for full in crate::cpanel::reg_keys(HKEY_CLASSES_ROOT, r"PackagedCom\Package") {
        // the ones registered for this user
        let Some(root) = reg_get_string(HKEY_CURRENT_USER, &format!("{PACKAGES}\\{full}"), "PackageRootFolder") else { continue };
        let Ok(x) = std::fs::read(join_path(&root, "AppxManifest.xml")) else { continue };
        let x = String::from_utf8_lossy(&x);
        if !x.contains("FileExplorerContextMenus") {
            continue;
        }
        let mut class = String::new();
        for tag in x.split('<').skip(1) {
            let name = tag.split([' ', '>', '/', '\r', '\n', '\t']).next().unwrap_or("");
            match name.rsplit(':').next().unwrap_or("") {
                "ItemType" if !tag.starts_with('/') => class = attr(tag, "Type").unwrap_or_default(),
                "Verb" if !class.is_empty() => {
                    let Some(clsid) = attr(tag, "Clsid").filter(|c| parse_clsid(c).is_some()) else { continue };
                    let clsid = format!("{{{}}}", clsid.trim_matches(['{', '}']));
                    let name = attr(tag, "Id").unwrap_or_default();
                    out.push(Packaged { class: class.clone(), clsid, name, windows: full.starts_with("MicrosoftWindows.Client") });
                }
                _ => {}
            }
        }
    }
    out
}
fn attr(tag: &str, name: &str) -> Option<String> {
    let i = tag.find(&format!(" {name}=")).or_else(|| tag.find(&format!("\n{name}=")))? + name.len() + 2;
    let q = tag[i..].chars().next().filter(|c| matches!(c, '"' | '\''))?;
    Some(tag[i + 1..].split(q).next()?.to_string())
}

// ------------------------------------------------------------------ in the menu
/// How an entry looks in the menu of `ctx`.
pub struct Offer {
    pub label: String,
    pub icon: String,
    /// It opens a submenu.
    pub sub: bool,
}
pub fn offer(e: &Entry, ctx: &Ctx) -> Option<Offer> {
    let (kind, what) = e.verb.split_once(':')?;
    let of = classes(ctx);
    let plain = || Offer { label: e.display_label(), icon: String::new(), sub: e.text.is_empty() };
    match kind {
        "verb" => {
            let keys: Vec<Key> = of.iter().map(|c| verb_key(what, c)).collect::<Option<_>>()?;
            let k = keys.first()?;
            let model = k.text("MultiSelectModel").unwrap_or_default().to_ascii_lowercase();
            // as Windows does: some are for one item, the others for 15, or the 100 of a player
            if keys.len() > 1 && (model == "single" || keys.len() > if model == "player" { 100 } else { 15 }) {
                return None;
            }
            let sub = match k.how() {
                How::Nothing => return None,
                How::Class(_) => e.text.is_empty(),
                How::Sub(_) => true,
                _ => false,
            };
            Some(Offer { label: if e.label.is_empty() && !matches!(k.how(), How::Class(_)) { k.label() } else { e.display_label() }, icon: k.icon(), sub })
        }
        "handler" => of.iter().all(|c| c.iter().any(|c| handlers(c).iter().any(|h| same_class(&h.1, what)))).then(plain),
        "command" => crate::ctxmenu::reg_key_exists(HKEY_CLASSES_ROOT, &format!(r"PackagedCom\ClassIndex\{what}")).then(plain),
        _ => None,
    }
}

/// What an entry does.
pub enum Does {
    Keys(Vec<Key>),
    Class(Command),
    /// The class of an extension, to be loaded by itself.
    Handler(String),
    /// A verb that is looked for in Windows' own menu.
    Windows(String),
    Nothing,
}
pub fn does(e: &Entry, ctx: &Ctx) -> Does {
    let Some((kind, what)) = e.verb.split_once(':') else { return Does::Nothing };
    let class = |c: &str| unsafe { Command::open(c, ctx) }.map_or(Does::Nothing, Does::Class);
    match kind {
        "verb" => {
            // (each item may have its own command for the same verb)
            let keys: Vec<Key> = classes(ctx).iter().filter_map(|c| verb_key(what, c)).collect();
            let Some(k) = keys.first() else { return Does::Nothing };
            match k.how() {
                How::Class(c) => class(&c),
                How::Sub(v) => Does::Keys(v),
                How::Windows => Does::Windows(what.into()),
                _ => Does::Keys(keys),
            }
        }
        "handler" => Does::Handler(what.into()),
        "command" => class(what),
        _ => Does::Nothing,
    }
}

/// Runs the commands of `keys` on the items: one for all of them, or one for each.
pub fn run(owner: HWND, keys: &[Key], ctx: &Ctx) -> Result<(), String> {
    for (i, p) in ctx.paths().iter().enumerate() {
        let Some(k) = keys.get(i).or(keys.first()) else { break };
        let How::Run(cmd) = k.how() else { continue };
        let dir = if ctx.target == Target::Items { parent_path(p).unwrap_or_else(|| ctx.dir.clone()) } else { ctx.dir.clone() };
        let (file, args) = split_command(&fill(&expand_env(&cmd), p, &dir));
        let verb = k.name().eq_ignore_ascii_case("runas").then_some("runas");
        let dir = (!k.has("NoWorkingDirectory") && !dir.is_empty()).then_some(dir.as_str());
        if !shell_exec(owner, &file, &args, verb, dir) {
            let err = unsafe { GetLastError() };
            if err != ERROR_CANCELLED {
                return Err(tf!("Could not run \"{0}\":\n{1}", file, error_text(err)));
            }
            break;
        }
    }
    Ok(())
}
/// The `%1`, `%V`... of a command in the registry.
fn fill(cmd: &str, path: &str, dir: &str) -> String {
    let mut o = String::with_capacity(cmd.len() + path.len());
    let mut it = cmd.chars().peekable();
    while let Some(c) = it.next() {
        if c != '%' {
            o.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('0' | '1' | 'l' | 'L' | 'd' | 'D' | 'v' | 'V') => o.push_str(path),
            Some('w' | 'W') => o.push_str(dir),
            Some('s' | 'S') => o.push('1'),
            Some('h' | 'H') => o.push('0'),
            Some('*' | '2'..='9' | 'i' | 'I') => {}
            Some('%') => o.push('%'),
            _ => {
                o.push('%');
                continue;
            }
        }
        it.next();
    }
    o
}

// ------------------------------------------------------------------ IExplorerCommand
/// A command that is an object, and the items it is for.
pub struct Command {
    cmd: Com,
    items: Option<std::rc::Rc<Com>>,
}
impl Command {
    unsafe fn open(clsid: &str, ctx: &Ctx) -> Option<Command> {
        if blocked(clsid) {
            return None;
        }
        let c = parse_clsid(clsid)?;
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&c, std::ptr::null_mut(), CLSCTX_ALL, &IID_IEXPLORERCOMMAND, &mut p) != 0 || p.is_null() {
            return None;
        }
        let cmd = Com(p);
        let ids = fileops::parse_pidls(&ctx.paths());
        let raw: Vec<*const c_void> = ids.0.iter().map(|p| *p as *const c_void).collect();
        let mut a = std::ptr::null_mut();
        let ok = !raw.is_empty() && SHCreateShellItemArrayFromIDLists(raw.len() as u32, raw.as_ptr(), &mut a) == 0 && !a.is_null();
        Some(Command { cmd, items: ok.then(|| std::rc::Rc::new(Com(a))) })
    }
    fn array(&self) -> *mut c_void {
        self.items.as_ref().map_or(std::ptr::null_mut(), |a| a.0)
    }
    unsafe fn string(&self, slot: usize) -> String {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut u16) -> HRESULT = self.cmd.f(slot);
        let mut p = std::ptr::null_mut();
        if f(self.cmd.0, self.array(), &mut p) == 0 && !p.is_null() { take_cotask_str(p) } else { String::new() }
    }
    pub fn title(&self) -> String {
        unsafe { self.string(3) }
    }
    pub fn icon(&self) -> String {
        unsafe { self.string(4) }
    }
    /// ECS_*: 1 disabled, 2 hidden, 8 checked.
    pub fn state(&self) -> u32 {
        let mut s = 0;
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void, BOOL, *mut u32) -> HRESULT = self.cmd.f(7);
            if f(self.cmd.0, self.array(), 1, &mut s) == 0 { s } else { 0 }
        }
    }
    /// ECF_*: 1 has commands of its own, 8 separator.
    pub fn flags(&self) -> u32 {
        let mut s = 0;
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT = self.cmd.f(9);
            if f(self.cmd.0, &mut s) == 0 { s } else { 0 }
        }
    }
    pub fn kids(&self) -> Vec<Command> {
        let mut v = vec![];
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = self.cmd.f(10);
            let mut p = std::ptr::null_mut();
            if f(self.cmd.0, &mut p) != 0 || p.is_null() {
                return v;
            }
            let en = Com(p);
            let next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT = en.f(3);
            while v.len() < 200 {
                let (mut c, mut got) = (std::ptr::null_mut(), 0);
                if next(en.0, 1, &mut c, &mut got) != 0 || c.is_null() {
                    break;
                }
                v.push(Command { cmd: Com(c), items: self.items.clone() });
            }
        }
        v
    }
    pub fn invoke(&self) {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT = self.cmd.f(8);
            f(self.cmd.0, self.array(), std::ptr::null_mut());
        }
    }
}
