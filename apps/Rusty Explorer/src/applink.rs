//! Shortcuts of our own to programs that Windows' Apps folder doesn't have.
//!
//! A program's windows carry an id (AppUserModelID), and `shell:AppsFolder\<id>` starts it, but
//! only while a shortcut with that id is in the Start menu. The web apps of browsers often have
//! one on the desktop only, or none: what their window says about how to start it again (or that
//! other shortcut) becomes a shortcut in the config folder, which is what gets pinned.
use crate::fileops::{CLSID_SHELLLINK, IID_IPERSISTFILE, IID_ISHELLLINKW};
use crate::sys::*;
use crate::util::*;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

const APPS: &str = "shell:appsfolder\\";
const IID_IPROPERTYSTORE: GUID = guid(0x886D8EEB, 0x8CF2, 0x4446, [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99]);
#[repr(C)]
struct Key(GUID, u32);
const fn model(pid: u32) -> Key {
    Key(guid(0x9F4C2855, 0x9F79, 0x4B39, [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3]), pid)
}
const RELAUNCH_COMMAND: Key = model(2);
const RELAUNCH_ICON: Key = model(3);
const RELAUNCH_NAME: Key = model(4);
const ID: Key = model(5);

unsafe fn text(store: &Com, key: &Key) -> String {
    let mut pv = [0u64; 3];
    let get: unsafe extern "system" fn(*mut c_void, *const Key, *mut c_void) -> HRESULT = store.f(5);
    if get(store.0, key, pv.as_mut_ptr() as *mut c_void) != 0 {
        return String::new();
    }
    let s = if pv[0] as u16 == 31 /*VT_LPWSTR*/ && pv[1] != 0 { from_ptr(pv[1] as *const u16) } else { String::new() };
    PropVariantClear(pv.as_mut_ptr() as *mut c_void);
    s
}

/// The id in a shortcut; empty when it has none.
pub fn id_of(lnk: &str) -> String {
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_SHELLLINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELLLINKW, &mut p) != 0 || p.is_null() {
            return String::new();
        }
        let link = Com(p);
        let Some(file) = link.query(&IID_IPERSISTFILE) else { return String::new() };
        let load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT = file.f(5);
        if load(file.0, wz(lnk).as_ptr(), 0) != 0 {
            return String::new();
        }
        link.query(&IID_IPROPERTYSTORE).map(|s| text(&s, &ID)).unwrap_or_default()
    }
}
/// A web app of a browser. Its windows belong to the browser's exe, but it is another program.
pub fn is_web_app(id: &str) -> bool {
    id.to_ascii_lowercase().contains("_crx_")
}

/// The parts of Rusty Explorer that are programs of their own on the taskbar: the file manager's exe
/// is theirs too, so their windows carry an id.
pub const CONTROL_PANEL: &str = "RustyExplorer.ControlPanel";
pub const SNIPPING_TOOL: &str = "RustyExplorer.SnippingTool";
pub const CALENDAR: &str = "RustyExplorer.Calendar";
/// Windows of this id are never the program of their exe.
pub fn is_apart(id: &str) -> bool {
    is_web_app(id) || [CONTROL_PANEL, SNIPPING_TOOL, CALENDAR].iter().any(|x| x.eq_ignore_ascii_case(id))
}
/// Makes a window of ours a program of its own on the taskbar (ours and Windows'): its id, and what a
/// pin of it starts (`args` of this exe), is called and looks like. Before the window is shown.
pub fn set_apart(h: HWND, id: &str, args: &str, name: &str, icon: u16) {
    let exe = exe_path();
    unsafe {
        let mut p = std::ptr::null_mut();
        if SHGetPropertyStoreForWindow(h, &IID_IPROPERTYSTORE, &mut p) != 0 || p.is_null() {
            return warn!("{name}: no place for its id");
        }
        let store = Com(p);
        let set: unsafe extern "system" fn(*mut c_void, *const Key, *const c_void) -> HRESULT = store.f(6);
        // the id goes last: Windows looks at the others when it changes
        for (key, value) in [(&RELAUNCH_COMMAND, format!("\"{exe}\" {args}")), (&RELAUNCH_NAME, name.to_string()), (&RELAUNCH_ICON, crate::appicons::location(icon)), (&ID, id.to_string())] {
            let text = wz(&value);
            let pv = [31u64 /*VT_LPWSTR*/, text.as_ptr() as u64, 0];
            set(store.0, key, pv.as_ptr() as *const c_void);
        }
        let commit: unsafe extern "system" fn(*mut c_void) -> HRESULT = store.f(7);
        commit(store.0);
    }
}

/// What a window says about starting its program again.
struct Relaunch {
    command: String,
    name: String,
    icon: String,
}
fn relaunch_of(id: &str) -> Option<Relaunch> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let (id, found) = &mut *(out as *mut (&str, Option<Relaunch>));
        if IsWindowVisible(h) == 0 {
            return 1;
        }
        let mut p = std::ptr::null_mut();
        if SHGetPropertyStoreForWindow(h, &IID_IPROPERTYSTORE, &mut p) != 0 || p.is_null() {
            return 1;
        }
        let store = Com(p);
        if !text(&store, &ID).eq_ignore_ascii_case(id) {
            return 1;
        }
        let command = text(&store, &RELAUNCH_COMMAND);
        if command.is_empty() {
            return 1;
        }
        let name = Some(text(&store, &RELAUNCH_NAME)).filter(|n| !n.is_empty() && !n.starts_with('@')).unwrap_or_else(|| window_text(h));
        *found = Some(Relaunch { command, name, icon: text(&store, &RELAUNCH_ICON) });
        0
    }
    let mut state: (&str, Option<Relaunch>) = (id, None);
    unsafe { EnumWindows(each, &mut state as *mut _ as isize) };
    state.1
}
/// A shortcut with this id on the desktop, in the Start menu or among Windows' own pins.
fn find(id: &str) -> Option<String> {
    fn look(dir: &str, id: &str, depth: u32) -> Option<String> {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let path = e.path().display().to_string();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if let Some(p) = (depth > 0).then(|| look(&path, id, depth - 1)).flatten() {
                    return Some(p);
                }
            } else if ext_of(&path) == "lnk" && id_of(&path).eq_ignore_ascii_case(id) {
                return Some(path);
            }
        }
        None
    }
    [(known_folder(&folders::DESKTOP), 0), (known_folder(&folders::PUBLIC_DESKTOP), 0), (Some(expand_env(r"%APPDATA%\Microsoft\Windows\Start Menu")), 4), (Some(expand_env(r"%ProgramData%\Microsoft\Windows\Start Menu")), 4), (Some(expand_env(r"%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")), 0)]
        .into_iter()
        .find_map(|(d, depth)| look(&d?, id, depth))
}

fn split(cmd: &str) -> (String, String) {
    let c = cmd.trim();
    if let Some((exe, args)) = c.strip_prefix('"').and_then(|r| r.split_once('"')) {
        return (exe.into(), args.trim().into());
    }
    // without quotes, the name of the program may have spaces
    match c.to_ascii_lowercase().find(".exe") {
        Some(i) if c.is_char_boundary(i + 4) => (c[..i + 4].into(), c[i + 4..].trim().into()),
        _ => c.split_once(' ').map_or((c.into(), String::new()), |(a, b)| (a.into(), b.trim().into())),
    }
}
unsafe fn write(file: &str, id: &str, r: &Relaunch) -> Option<()> {
    let mut p = std::ptr::null_mut();
    if CoCreateInstance(&CLSID_SHELLLINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELLLINKW, &mut p) != 0 || p.is_null() {
        return None;
    }
    let link = Com(p);
    let (exe, args) = split(&expand_env(&r.command));
    type Set = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;
    if link.f::<Set>(20)(link.0, wz(&exe).as_ptr()) < 0 {
        return None;
    }
    link.f::<Set>(11)(link.0, wz(&args).as_ptr());
    if let Some(d) = parent_path(&exe) {
        link.f::<Set>(9)(link.0, wz(&d).as_ptr());
    }
    if !r.icon.is_empty() {
        // file,number
        let (f, n) = match r.icon.rsplit_once(',') {
            Some((f, n)) if n.trim().parse::<i32>().is_ok() => (f, n.trim().parse().unwrap_or(0)),
            _ => (r.icon.as_str(), 0),
        };
        let set: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT = link.f(17);
        set(link.0, wz(&expand_env(f.trim().trim_matches('"'))).as_ptr(), n);
    }
    // its windows are recognized by it
    let store = link.query(&IID_IPROPERTYSTORE)?;
    let text = wz(id);
    let pv = [31u64, text.as_ptr() as u64, 0];
    let set: unsafe extern "system" fn(*mut c_void, *const Key, *const c_void) -> HRESULT = store.f(6);
    set(store.0, &ID, pv.as_ptr() as *const c_void);
    let commit: unsafe extern "system" fn(*mut c_void) -> HRESULT = store.f(7);
    commit(store.0);
    let pf = link.query(&IID_IPERSISTFILE)?;
    let save: unsafe extern "system" fn(*mut c_void, *const u16, BOOL) -> HRESULT = pf.f(6);
    (save(pf.0, wz(file).as_ptr(), 1) >= 0).then_some(())
}

/// The id of a `shell:AppsFolder` address of a desktop program that Windows can't open.
fn dead(path: &str) -> Option<&str> {
    let id = path.get(..APPS.len()).filter(|p| p.eq_ignore_ascii_case(APPS)).map(|_| &path[APPS.len()..])?;
    if id.is_empty() || id.contains('!') || id.starts_with('{') {
        return None;
    }
    let mut pidl: *mut c_void = std::ptr::null_mut();
    let ok = unsafe { SHParseDisplayName(wz(path).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) } >= 0 && !pidl.is_null();
    if ok {
        unsafe { ILFree(pidl) };
        return None;
    }
    Some(id)
}
/// What to start or pin for `path`: a shortcut of ours when the Apps folder doesn't have the
/// program, otherwise the same.
pub fn real(path: &str) -> String {
    let Some(id) = dead(path) else { return path.to_string() };
    let dir = join_path(&crate::config::config_dir(), "pins");
    // made before
    if let Some(p) = std::fs::read_dir(&dir).ok().and_then(|d| d.flatten().map(|e| e.path().display().to_string()).find(|p| ext_of(p) == "lnk" && id_of(p).eq_ignore_ascii_case(id))) {
        return p;
    }
    let _ = std::fs::create_dir_all(&dir);
    let free = |name: &str| {
        let clean: String = name.chars().map(|c| if c < ' ' || "\\/:*?\"<>|".contains(c) { ' ' } else { c }).take(80).collect();
        let clean = Some(clean.trim().trim_end_matches('.').to_string()).filter(|c| !c.is_empty()).unwrap_or_else(|| tr!("App").into());
        (1..).map(|n| join_path(&dir, &if n == 1 { format!("{clean}.lnk") } else { format!("{clean} ({n}).lnk") })).find(|p| !path_exists(p)).unwrap_or_default()
    };
    if let Some(r) = relaunch_of(id) {
        let file = free(&r.name);
        if unsafe { write(&file, id, &r) }.is_some() {
            info!("made a shortcut for {id}: {}", r.command);
            return file;
        }
    }
    if let Some(l) = find(id) {
        let file = free(split_ext(file_name(&l)).0);
        if std::fs::copy(&l, &file).is_ok() {
            info!("copied the shortcut of {id} from {l}");
            return file;
        }
    }
    warn!("nothing says how to start {id}");
    path.to_string()
}

/// A pin leads nowhere until a window of its program shows up.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// Give the pins that lead nowhere a shortcut. On a thread.
pub fn repair_pins() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        com_init();
        let pinned = crate::config::snapshot().pinned;
        let fixed: Vec<(String, String)> = pinned.iter().map(|p| (p.clone(), real(p))).collect();
        BROKEN.store(fixed.iter().any(|(_, p)| dead(p).is_some()), SeqCst);
        if fixed.iter().any(|(a, b)| a != b) {
            crate::config::update(|c| {
                for p in c.pinned.iter_mut() {
                    if let Some((_, new)) = fixed.iter().find(|(old, _)| old == p) {
                        *p = new.clone();
                    }
                }
            });
        }
        BUSY.store(false, SeqCst);
    });
}
/// A program opened a window.
pub fn seen(id: &str) {
    if BROKEN.load(SeqCst) && !id.contains('!') {
        repair_pins();
    }
}
