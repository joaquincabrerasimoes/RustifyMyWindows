//! OneDrive for Rusty Explorer (a DLL plugin: the Status column is asked for often).
//!
//! * Sidebar: every signed-in OneDrive account (HKCU\Software\Microsoft\OneDrive\Accounts).
//! * Status column: the Cloud Files placeholder state of each item (the same files API OneDrive
//!   itself uses), and whether OneDrive.exe is running.

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[macro_use]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/win.rs"]
mod win;

use json::Json;
use rpc::{Host, Plugin};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[link(name = "cldapi", kind = "raw-dylib")]
extern "system" {
    fn CfGetPlaceholderStateFromFindData(fd: *const FindData) -> u32;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    /// Placeholders are hidden from programs by default (they look like plain files and folders,
    /// with no reparse tag): this thread asks to see them. Returns the previous mode.
    fn RtlSetThreadPlaceholderCompatibilityMode(mode: i8) -> i8;
}
const PHCM_EXPOSE_PLACEHOLDERS: i8 = 2;

/// Sees placeholders on this thread until dropped (only this thread: the DLL shares Rusty
/// Explorer's process, whose own listings stay as they were).
struct ExposePlaceholders(i8);
impl ExposePlaceholders {
    fn new() -> Self {
        ExposePlaceholders(unsafe { RtlSetThreadPlaceholderCompatibilityMode(PHCM_EXPOSE_PLACEHOLDERS) })
    }
}
impl Drop for ExposePlaceholders {
    fn drop(&mut self) {
        if self.0 >= 0 && self.0 != PHCM_EXPOSE_PLACEHOLDERS {
            unsafe { RtlSetThreadPlaceholderCompatibilityMode(self.0) };
        }
    }
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn FindFirstFileExW(name: *const u16, level: u32, data: *mut FindData, op: u32, filter: *const u8, flags: u32) -> isize;
    fn FindNextFileW(h: isize, data: *mut FindData) -> i32;
    fn FindClose(h: isize) -> i32;
}

#[repr(C)]
struct FindData {
    attrs: u32,
    created: [u32; 2],
    accessed: [u32; 2],
    written: [u32; 2],
    size_high: u32,
    size_low: u32,
    reserved0: u32,
    reserved1: u32,
    name: [u16; 260],
    alt: [u16; 14],
}

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
const FILE_ATTRIBUTE_PINNED: u32 = 0x80000;
const FILE_ATTRIBUTE_UNPINNED: u32 = 0x100000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x40000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x400000;

const CF_PLACEHOLDER: u32 = 0x1;
const CF_SYNC_ROOT: u32 = 0x2;
const CF_IN_SYNC: u32 = 0x8;
const CF_PARTIAL: u32 = 0x10;
const CF_INVALID: u32 = 0xFFFF_FFFF;

#[derive(Clone, PartialEq, Debug)]
struct Account {
    label: String,
    folder: String,
}

/// Signed-in accounts: Personal, Business1, Business2...
fn accounts() -> Vec<Account> {
    let base = r"Software\Microsoft\OneDrive\Accounts";
    let mut v = vec![];
    for k in win::reg_subkeys(win::HKCU, base) {
        let key = format!(r"{base}\{k}");
        let Some(folder) = win::reg_str(win::HKCU, &key, "UserFolder").filter(|f| !f.is_empty()) else { continue };
        if !std::path::Path::new(&folder).is_dir() {
            continue;
        }
        let label = if k.eq_ignore_ascii_case("Personal") {
            "OneDrive - Personal".to_string()
        } else {
            match win::reg_str(win::HKCU, &key, "DisplayName").filter(|d| !d.is_empty()) {
                Some(org) => tf!("OneDrive - {0}", org),
                None => std::path::Path::new(&folder).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "OneDrive".into()),
            }
        };
        v.push(Account { label, folder });
    }
    v.sort_by(|a, b| a.label.cmp(&b.label));
    v
}

/// The file with OneDrive's icon: Microsoft's app on this PC, or else this DLL (in the plugin's folder).
fn icon() -> String {
    let app = win::reg_str(win::HKCU, r"Software\Microsoft\OneDrive", "OneDriveTrigger");
    let usual = [("LOCALAPPDATA", r"Microsoft\OneDrive\OneDrive.exe"), ("ProgramFiles", r"Microsoft OneDrive\OneDrive.exe"), ("ProgramFiles(x86)", r"Microsoft OneDrive\OneDrive.exe")];
    let usual = usual.iter().filter_map(|(var, rest)| Some(format!(r"{}\{rest}", std::env::var(var).ok()?)));
    app.into_iter().chain(usual).find(|p| std::path::Path::new(p).is_file()).unwrap_or_else(|| "onedrive.dll".into())
}

struct OneDrive {
    accounts: Mutex<Vec<Account>>,
    /// Whether OneDrive.exe runs (checked at most every 5 s).
    running: Mutex<(bool, Option<Instant>)>,
}

impl OneDrive {
    fn new() -> OneDrive {
        OneDrive { accounts: Mutex::new(vec![]), running: Mutex::new((false, None)) }
    }

    fn running(&self) -> bool {
        let mut r = self.running.lock().unwrap();
        if r.1.map_or(true, |t| t.elapsed() > Duration::from_secs(5)) {
            *r = (win::process_running("OneDrive.exe"), Some(Instant::now()));
        }
        r.0
    }

    fn capabilities(&self, host: &Host) -> Json {
        let accs = self.accounts.lock().unwrap().clone();
        let mut caps = vec![("sidebar", Json::Bool(true))];
        if host.setting("column") != "0" && host.setting("column") != "false" && !accs.is_empty() {
            let roots: Vec<Json> = accs.iter().map(|a| a.folder.clone().into()).collect();
            caps.push(("columns", Json::Arr(vec![Json::obj(vec![("id", "status".into()), ("title", tr!("Status").into()), ("roots", Json::Arr(roots))])])));
        }
        Json::obj(caps)
    }

    fn values(&self, folder: &str, names: &[String]) -> Json {
        let running = self.running();
        let mut found: HashMap<String, (u32, u32)> = HashMap::new();
        // one listing of the folder: attributes and placeholder state of every entry
        let _expose = ExposePlaceholders::new();
        unsafe {
            let pat = win::wz(&format!(r"{}\*", folder.trim_end_matches('\\')));
            let mut fd: FindData = std::mem::zeroed();
            // FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH
            let h = FindFirstFileExW(pat.as_ptr(), 1, &mut fd, 0, std::ptr::null(), 2);
            if h != -1 {
                loop {
                    let name = win::from_wide(&fd.name);
                    if name != "." && name != ".." {
                        let st = CfGetPlaceholderStateFromFindData(&fd);
                        found.insert(name.to_lowercase(), (fd.attrs, st));
                    }
                    if FindNextFileW(h, &mut fd) == 0 {
                        break;
                    }
                }
                FindClose(h);
            }
        }
        let mut out = Json::Obj(vec![]);
        for n in names {
            let Some(&(a, st)) = found.get(&n.to_lowercase()) else { continue };
            if a & FILE_ATTRIBUTE_HIDDEN != 0 && a & FILE_ATTRIBUTE_SYSTEM != 0 {
                continue; // desktop.ini and the like: never synced
            }
            let (text, glyph, tone) = status(a, st, running);
            out.set(n, Json::obj(vec![("text", text.into()), ("glyph", glyph.into()), ("tone", tone.into())]));
        }
        out
    }

    /// Watch for accounts signed in or out (and OneDrive starting or stopping): refresh the sidebar.
    fn watch(host: Arc<Host>, me: Arc<Mutex<Vec<Account>>>) {
        std::thread::spawn(move || {
            let mut was_running = win::process_running("OneDrive.exe");
            loop {
                for _ in 0..30 {
                    std::thread::sleep(Duration::from_secs(1));
                    if host.stopping() {
                        return;
                    }
                }
                let now = accounts();
                let run = win::process_running("OneDrive.exe");
                let changed = *me.lock().unwrap() != now;
                if host.stopping() {
                    return;
                }
                if changed {
                    *me.lock().unwrap() = now;
                    host.refresh(&["sidebar", "columns"]);
                } else if run != was_running {
                    host.refresh(&["sidebar", "columns"]);
                }
                if run != was_running {
                    host.status(if run { "" } else { tr!("OneDrive is not running: nothing is syncing.") });
                }
                was_running = run;
            }
        });
    }
}

/// (text, glyph, tone) of one item.
fn status(a: u32, st: u32, running: bool) -> (&'static str, &'static str, &'static str) {
    let placeholder = st != CF_INVALID && st & (CF_PLACEHOLDER | CF_SYNC_ROOT) != 0;
    let in_sync = st != CF_INVALID && st & CF_IN_SYNC != 0;
    let pending = !placeholder || !in_sync;
    if pending {
        if !running {
            return (tr!("Not syncing (OneDrive is closed)"), "E7BA", "warn");
        }
        return (if placeholder { tr!("Syncing") } else { tr!("Sync pending") }, "E895", "accent");
    }
    if a & FILE_ATTRIBUTE_PINNED != 0 {
        return (tr!("Always on this device"), "EC61", "ok");
    }
    if a & (FILE_ATTRIBUTE_UNPINNED | FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN) != 0 || st & CF_PARTIAL != 0 {
        return (tr!("Online-only"), "E753", "accent");
    }
    (tr!("Available on this device"), "E930", "ok")
}

// one instance per process; the watcher shares the account list
static ACCOUNTS: Mutex<Option<Arc<Mutex<Vec<Account>>>>> = Mutex::new(None);

impl Plugin for OneDrive {
    fn initialize(&self, host: &Arc<Host>, _p: &Json) -> Result<Json, String> {
        let accs = accounts();
        *self.accounts.lock().unwrap() = accs.clone();
        let shared = Arc::new(Mutex::new(accs.clone()));
        *ACCOUNTS.lock().unwrap() = Some(shared.clone());
        if accs.is_empty() {
            host.status(tr!("No OneDrive account is signed in on this PC."));
        } else if !self.running() {
            host.status(tr!("OneDrive is not running: nothing is syncing."));
        }
        OneDrive::watch(host.clone(), shared);
        Ok(Json::obj(vec![("capabilities", self.capabilities(host))]))
    }

    fn request(&self, host: &Arc<Host>, method: &str, p: &Json) -> Result<Json, String> {
        // the watcher may have seen accounts change
        if let Some(s) = ACCOUNTS.lock().unwrap().as_ref() {
            let now = s.lock().unwrap().clone();
            let mut mine = self.accounts.lock().unwrap();
            if *mine != now {
                *mine = now;
                drop(mine);
                host.capabilities(self.capabilities(host));
            }
        }
        match method {
            "sidebar.items" => {
                let dim = !self.running();
                let icon = icon();
                let items: Vec<Json> = self
                    .accounts
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|a| Json::obj(vec![("label", a.label.clone().into()), ("path", a.folder.clone().into()), ("icon", icon.clone().into()), ("glyph", "E753".into()), ("expandable", true.into()), ("dim", dim.into())]))
                    .collect();
                Ok(Json::obj(vec![("items", Json::Arr(items))]))
            }
            "columns.values" => {
                let folder = p.str("folder").unwrap_or("");
                let names: Vec<String> = p.at("names").arr().iter().filter_map(|n| n.as_str().map(str::to_string)).collect();
                Ok(Json::obj(vec![("values", self.values(folder, &names))]))
            }
            _ => Err(tf!("OneDrive doesn't know {0}", method)),
        }
    }

    fn notification(&self, host: &Arc<Host>, method: &str, _p: &Json) {
        if method == "settings.changed" {
            host.capabilities(self.capabilities(host));
        }
    }
}

export_plugin!({
    i18n::init("onedrive", lang_files!("lang"));
    OneDrive::new()
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states() {
        assert_eq!(status(0, CF_PLACEHOLDER | CF_IN_SYNC, true).0, "Available on this device");
        assert_eq!(status(FILE_ATTRIBUTE_PINNED, CF_PLACEHOLDER | CF_IN_SYNC, true).0, "Always on this device");
        assert_eq!(status(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, CF_PLACEHOLDER | CF_IN_SYNC | CF_PARTIAL, true).0, "Online-only");
        assert_eq!(status(0, CF_PLACEHOLDER, true).0, "Syncing");
        assert_eq!(status(0, 0, true).0, "Sync pending");
        assert_eq!(status(0, 0, false).2, "warn");
    }

    /// `OD_PROBE=<folder> cargo test --release -- --ignored --nocapture probe`: the raw
    /// attributes and placeholder state of every entry.
    #[test]
    #[ignore]
    fn probe() {
        let folder = std::env::var("OD_PROBE").unwrap();
        let _expose = ExposePlaceholders::new();
        unsafe {
            let pat = win::wz(&format!(r"{}\*", folder.trim_end_matches('\\')));
            let mut fd: FindData = std::mem::zeroed();
            let h = FindFirstFileExW(pat.as_ptr(), 1, &mut fd, 0, std::ptr::null(), 2);
            assert!(h != -1);
            loop {
                let st = CfGetPlaceholderStateFromFindData(&fd);
                println!("{:40} attrs={:08x} reparse={:08x} state={:08x}", win::from_wide(&fd.name), fd.attrs, fd.reserved0, st);
                if FindNextFileW(h, &mut fd) == 0 {
                    break;
                }
            }
            FindClose(h);
        }
    }
}
