//! Google Drive for Rusty Explorer (an exe plugin: Drive's shell extensions load into this
//! process, not into Rusty Explorer).
//!
//! * Sidebar: the Google Drive volume (streaming: My Drive, Shared drives) and mirrored folders.
//! * Status column: asks Google Drive's own icon overlay handlers (the badges Windows Explorer
//!   shows) about each file, and whether GoogleDriveFS.exe is running.
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/win.rs"]
mod win;

use json::Json;
use rpc::{Host, Plugin};
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid([u8; 16]);

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(r: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
    fn CLSIDFromString(s: *const u16, out: *mut Guid) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetFileAttributesW(p: *const u16) -> u32;
}

#[repr(C)]
struct OverlayVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    is_member_of: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
    get_overlay_info: usize,
    get_priority: usize,
}

fn guid(s: &str) -> Option<Guid> {
    let mut g = Guid([0; 16]);
    (unsafe { CLSIDFromString(win::wz(s).as_ptr(), &mut g) } >= 0).then_some(g)
}

/// What an overlay handler means, from its registered name.
fn meaning(name: &str) -> Option<(&'static str, &'static str, &'static str, u8)> {
    let n = name.trim().to_ascii_lowercase();
    if !n.contains("google") && !n.contains("drive") {
        return None;
    }
    Some(if n.contains("error") || n.contains("blacklist") || n.contains("problem") || n.contains("conflict") {
        ("Can't sync", "E783", "error", 0)
    } else if n.contains("synced") || n.contains("insync") || n.contains("uptodate") || n.ends_with("ok") {
        (tr!("Synced"), "E930", "ok", 3)
    } else if n.contains("sync") || n.contains("progress") || n.contains("pending") || n.contains("upload") {
        (tr!("Syncing"), "E895", "accent", 1)
    } else if n.contains("offline") || n.contains("pinned") || n.contains("available") || n.contains("local") {
        (tr!("Available offline"), "EC61", "ok", 2)
    } else if n.contains("shared") {
        (tr!("Shared"), "E716", "dim", 4)
    } else {
        return None;
    })
}

/// Google Drive's overlay handlers: (name, CLSID).
fn overlays() -> Vec<(String, Guid)> {
    let key = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\ShellIconOverlayIdentifiers";
    win::reg_subkeys(win::HKLM, key)
        .into_iter()
        .filter(|n| meaning(n).is_some())
        .filter_map(|n| {
            let clsid = win::reg_str(win::HKLM, &format!(r"{key}\{n}"), "")?;
            Some((n, guid(&clsid)?))
        })
        .collect()
}

#[derive(Clone, PartialEq, Debug, Default)]
struct Places {
    /// (label, path, glyph)
    items: Vec<(String, String, &'static str)>,
    /// Folders the Status column covers.
    roots: Vec<String>,
    /// Streaming volumes ("G:\"): items there not reported by an overlay are online.
    volumes: Vec<String>,
}

/// The file with Google Drive's icon: its app on this PC (each version has a folder), or else this plugin.
fn icon() -> String {
    let app = std::env::var("ProgramFiles").ok().and_then(|p| {
        let versions = std::fs::read_dir(format!(r"{p}\Google\Drive File Stream")).ok()?;
        let exes = versions.flatten().map(|v| v.path().join("GoogleDriveFS.exe")).filter(|e| e.is_file());
        exes.max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
    });
    app.map_or_else(|| "google-drive.exe".into(), |e| e.display().to_string())
}

fn find(extra: &str) -> Places {
    let mut p = Places::default();
    for (root, label) in win::drives() {
        if !label.eq_ignore_ascii_case("Google Drive") {
            continue;
        }
        let letter = root.trim_end_matches('\\').to_string();
        p.volumes.push(root.clone());
        p.roots.push(root.clone());
        let my = tf!("{0}My Drive", root);
        if Path::new(&my).is_dir() {
            p.items.push((tf!("Google Drive ({0})", letter), my, "E753"));
        } else {
            p.items.push((tf!("Google Drive ({0})", letter), root.clone(), "E753"));
        }
        let shared = tf!("{0}Shared drives", root);
        if Path::new(&shared).is_dir() {
            p.items.push((tr!("Shared drives").into(), shared, "E716"));
        }
    }
    // mirrored My Drive folders: the per-account preferences, then the default place
    let mut mirrors: Vec<String> = vec![];
    if let Some(prefs) = win::reg_str(win::HKCU, r"Software\Google\DriveFS", "PerAccountPreferences") {
        if let Ok(j) = json::parse(&prefs) {
            collect_paths(&j, "", &mut mirrors);
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        mirrors.push(format!(r"{home}\My Drive"));
    }
    mirrors.extend(extra.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
    for m in mirrors {
        let m = m.trim_end_matches('\\').to_string();
        if m.len() < 4 || !Path::new(&m).is_dir() || p.roots.iter().any(|r| r.eq_ignore_ascii_case(&m) || m.to_lowercase().starts_with(&r.to_lowercase())) {
            continue;
        }
        let name = Path::new(&m).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        p.items.push((tf!("{0} (Google Drive)", name), m.clone(), "E753"));
        p.roots.push(m);
    }
    p
}

/// String values under keys about mirror paths.
fn collect_paths(j: &Json, key: &str, out: &mut Vec<String>) {
    match j {
        Json::Str(s) if key.contains("mirror") && key.contains("path") && s.contains(":\\") => out.push(s.clone()),
        Json::Arr(a) => a.iter().for_each(|x| collect_paths(x, key, out)),
        Json::Obj(o) => o.iter().for_each(|(k, v)| collect_paths(v, &k.to_ascii_lowercase(), out)),
        _ => {}
    }
}

struct Drive {
    places: Mutex<Places>,
    running: Mutex<(bool, Option<Instant>)>,
}

impl Drive {
    fn running(&self) -> bool {
        let mut r = self.running.lock().unwrap();
        if r.1.map_or(true, |t| t.elapsed() > Duration::from_secs(5)) {
            *r = (win::process_running("GoogleDriveFS.exe"), Some(Instant::now()));
        }
        r.0
    }

    fn capabilities(&self, host: &Host) -> Json {
        let p = self.places.lock().unwrap().clone();
        let mut caps = vec![("sidebar", Json::Bool(true))];
        if host.setting("column") != "0" && host.setting("column") != "false" && !p.roots.is_empty() {
            let roots: Vec<Json> = p.roots.iter().map(|r| r.clone().into()).collect();
            caps.push(("columns", Json::Arr(vec![Json::obj(vec![("id", "status".into()), ("title", tr!("Status").into()), ("roots", Json::Arr(roots))])])));
        }
        Json::obj(caps)
    }

    fn values(&self, folder: &str, names: &[String]) -> Json {
        let mut out = Json::Obj(vec![]);
        let cell = |t: &str, g: &str, tone: &str| Json::obj(vec![("text", t.into()), ("glyph", g.into()), ("tone", tone.into())]);
        if !self.running() {
            for n in names {
                out.set(n, cell(tr!("Google Drive is closed"), "E7BA", "warn"));
            }
            return out;
        }
        let streaming = self.places.lock().unwrap().volumes.iter().any(|v| folder.to_lowercase().starts_with(&v.to_lowercase()));
        unsafe {
            CoInitializeEx(std::ptr::null_mut(), 2); // apartment: shell extensions expect it
            // IShellIconOverlayIdentifier
            let iid = guid("{0C6C4200-C589-11D0-999A-00C04FD655E1}").unwrap();
            let mut handlers: Vec<(*mut c_void, (&str, &str, &str, u8))> = vec![];
            for (name, clsid) in overlays() {
                let mut obj: *mut c_void = std::ptr::null_mut();
                if CoCreateInstance(&clsid, std::ptr::null_mut(), 1, &iid, &mut obj) >= 0 && !obj.is_null() {
                    handlers.push((obj, meaning(&name).unwrap()));
                }
            }
            handlers.sort_by_key(|h| h.1 .3);
            for n in names {
                let path = format!(r"{}\{}", folder.trim_end_matches('\\'), n);
                let w = win::wz(&path);
                let attrs = GetFileAttributesW(w.as_ptr());
                if attrs == u32::MAX {
                    continue;
                }
                let mut hit = None;
                for (obj, m) in &handlers {
                    let vt = &**(*obj as *const *const OverlayVtbl);
                    if (vt.is_member_of)(*obj, w.as_ptr(), attrs) == 0 {
                        hit = Some(*m);
                        break;
                    }
                }
                match hit {
                    Some((t, g, tone, _)) => out.set(n, cell(t, g, tone)),
                    None if streaming => out.set(n, cell(tr!("In Google Drive"), "E753", "dim")),
                    None => {}
                }
            }
            for (obj, _) in handlers {
                let vt = &**(obj as *const *const OverlayVtbl);
                (vt.release)(obj);
            }
            CoUninitialize();
        }
        out
    }

    fn rescan(&self, host: &Host) -> bool {
        let now = find(&host.setting("folders"));
        let mut p = self.places.lock().unwrap();
        if *p == now {
            return false;
        }
        *p = now;
        true
    }
}

static DRIVE: Mutex<Option<Arc<Drive>>> = Mutex::new(None);

struct Plug;

fn drive() -> Arc<Drive> {
    DRIVE.lock().unwrap().get_or_insert_with(|| Arc::new(Drive { places: Mutex::new(Places::default()), running: Mutex::new((false, None)) })).clone()
}

impl Plugin for Plug {
    fn initialize(&self, host: &Arc<Host>, _p: &Json) -> Result<Json, String> {
        let d = drive();
        d.rescan(host);
        if !d.running() {
            host.status(tr!("Google Drive for desktop is not running."));
        } else if d.places.lock().unwrap().items.is_empty() {
            host.status(tr!("Google Drive is running, but no Drive folder was found."));
        }
        // the volume comes and goes with Drive: look again every 30 s
        let h = host.clone();
        std::thread::spawn(move || loop {
            for _ in 0..30 {
                std::thread::sleep(Duration::from_secs(1));
                if h.stopping() {
                    return;
                }
            }
            let d = drive();
            let was = d.running();
            *d.running.lock().unwrap() = (false, None);
            let run = d.running();
            if d.rescan(&h) || was != run {
                h.capabilities(d.capabilities(&h));
                h.refresh(&["sidebar", "columns"]);
                h.status(if run { "" } else { tr!("Google Drive for desktop is not running.") });
            }
        });
        Ok(Json::obj(vec![("capabilities", d.capabilities(host))]))
    }

    fn request(&self, _host: &Arc<Host>, method: &str, p: &Json) -> Result<Json, String> {
        let d = drive();
        match method {
            "sidebar.items" => {
                let dim = !d.running();
                let icon = icon();
                let items: Vec<Json> = d
                    .places
                    .lock()
                    .unwrap()
                    .items
                    .iter()
                    .map(|(l, path, g)| Json::obj(vec![("label", l.clone().into()), ("path", path.clone().into()), ("icon", icon.clone().into()), ("glyph", (*g).into()), ("expandable", true.into()), ("dim", dim.into())]))
                    .collect();
                Ok(Json::obj(vec![("items", Json::Arr(items))]))
            }
            "columns.values" => {
                let folder = p.str("folder").unwrap_or("");
                let names: Vec<String> = p.at("names").arr().iter().filter_map(|n| n.as_str().map(str::to_string)).collect();
                Ok(Json::obj(vec![("values", d.values(folder, &names))]))
            }
            _ => Err(tf!("Google Drive doesn't know {0}", method)),
        }
    }

    fn notification(&self, host: &Arc<Host>, method: &str, _p: &Json) {
        if method == "settings.changed" {
            let d = drive();
            d.rescan(host);
            host.capabilities(d.capabilities(host));
            host.refresh(&["sidebar", "columns"]);
        }
    }
}

fn main() {
    i18n::init("google-drive", lang_files!("lang"));
    rpc::run_exe(Plug);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_names() {
        assert_eq!(meaning(" GoogleDriveSynced").unwrap().0, "Synced");
        assert_eq!(meaning("GoogleDriveSyncing").unwrap().0, "Syncing");
        assert_eq!(meaning("GoogleDriveBlacklisted").unwrap().0, "Can't sync");
        assert!(meaning(" OneDrive1").is_some_and(|m| m.0 != "Synced") || meaning(" OneDrive1").is_none());
        assert!(meaning("DropboxExt01").is_none());
    }
}
