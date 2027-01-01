//! The plugin engine: features not everyone wants (cloud drives, calendar sync...) live in
//! plugins instead of Rusty Explorer itself. docs/plugins.md is the developer guide.
//!
//! * A plugin is a folder with `plugin.ini` (manifest.rs) and its entry file: an **exe** (its own
//!   process: any language, can't crash Rusty Explorer) or a **dll** (in-process: faster, but its
//!   crashes are Rusty Explorer's; users are warned, and safe.rs turns DLLs off after crashes).
//! * Folders searched: `<rusty-explorer.exe folder>\plugins` (official plugins put there by the
//!   installer), `%LOCALAPPDATA%\RustyExplorer\plugins` (from the plugin store, or by hand), and
//!   `RE_PLUGINS_DIR` (development). The newest version of an id wins.
//! * Plugins start in each process that needs them, when first needed (the shell for calendars,
//!   file manager windows for the sidebar and columns), and stop when turned off.
//! * Messages: host.rs. What plugins can provide: sidebar items, a column for folders under their
//!   roots (both ui.rs), calendars (calendar.rs), panels (panels.rs). What they can ask: logging, notifications,
//!   secrets, opening a URL, refreshing what they provide.
pub mod accounts;
pub mod catalog;
pub mod host;
pub mod manifest;
pub mod panels;
pub mod repos;
pub mod safe;
pub mod store;

use crate::json::Json;
use host::Instance;
use manifest::{Kind, Manifest};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A plugin found on disk.
#[derive(Clone, Debug)]
pub struct Plugin {
    pub m: Manifest,
    pub dir: String,
    /// Installed with Rusty Explorer (next to the exe): on unless turned off, can't be removed.
    pub bundled: bool,
    /// Its name in plugin.ini: `m.name` of an added account has a number after it (accounts.rs).
    pub service: String,
    /// Who is signed in, if it says so (its setting `account`).
    pub account: String,
}
impl Plugin {
    /// The id of the plugin, also for an account that was added.
    pub fn base(&self) -> &str {
        accounts::split(&self.m.id).0
    }
    /// "OneDrive Sync \u{b7} ada@example.com"
    pub fn title(&self) -> String {
        if self.account.is_empty() { self.m.name.clone() } else { format!("{} \u{b7} {}", self.service, self.account) }
    }
}

/// Plugins tell windows that what they provide changed (wparam: what, see `What`).
pub const WM_APP_PLUGINS: u32 = crate::sys::WM_APP + 920;
pub mod what {
    pub const SIDEBAR: usize = 1;
    pub const COLUMNS: usize = 2;
    pub const CALENDAR: usize = 4;
    pub const LIST: usize = 8;
    pub const PANELS: usize = 16;
}

pub fn user_dir() -> String {
    format!(r"{}\RustyExplorer\plugins", std::env::var("LOCALAPPDATA").unwrap_or_default())
}
pub fn bundled_dir() -> String {
    let exe = crate::util::exe_path();
    format!(r"{}\plugins", crate::util::parent_path(&exe).unwrap_or_default())
}

/// Every plugin on disk (valid manifests only; problems are logged).
pub fn discover() -> Vec<Plugin> {
    let mut found: Vec<Plugin> = vec![];
    let mut dirs = vec![(bundled_dir(), true), (user_dir(), false)];
    if let Ok(d) = std::env::var("RE_PLUGINS_DIR") {
        dirs.push((d, false));
    }
    for (base, bundled) in dirs {
        let Ok(rd) = std::fs::read_dir(&base) else { continue };
        for e in rd.flatten() {
            let dir = e.path().display().to_string();
            if catalog::marked_removed(&dir) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(format!(r"{dir}\plugin.ini")) else { continue };
            match manifest::parse(&text) {
                Ok(m) => {
                    if !std::path::Path::new(&format!(r"{dir}\{}", m.entry)).is_file() {
                        warn!("plugin {} in {dir}: {} is missing", m.id, m.entry);
                        continue;
                    }
                    let p = Plugin { service: m.name.clone(), m, dir, bundled, account: String::new() };
                    match found.iter_mut().find(|x| x.m.id == p.m.id) {
                        Some(x) => {
                            if manifest::version_cmp(&p.m.version, &x.m.version) != std::cmp::Ordering::Less {
                                // a user-installed update of a bundled plugin is still "official"
                                let bundled = x.bundled || p.bundled;
                                *x = p;
                                x.bundled = bundled;
                            }
                        }
                        None => found.push(p),
                    }
                }
                Err(e) => warn!("plugin in {dir}: bad plugin.ini: {e}"),
            }
        }
    }
    found.sort_by(|a, b| a.m.name.to_lowercase().cmp(&b.m.name.to_lowercase()));
    accounts::expand(found)
}

/// On or off for the user (bundled plugins are on unless turned off; others off unless on).
pub fn is_enabled(p: &Plugin) -> bool {
    let c = crate::config::get();
    if c.plugins_off.iter().any(|x| x == &p.m.id) {
        return false;
    }
    p.bundled || c.plugins_on.iter().any(|x| x == &p.m.id)
}

/// Will it run in this process now (on, and not a DLL in safe mode)?
pub fn will_run(p: &Plugin) -> bool {
    is_enabled(p) && !(p.m.kind == Kind::Dll && crate::config::get().plugins_safe_mode)
}

pub fn set_enabled(id: &str, on: bool) {
    let id = id.to_string();
    crate::config::update(|c| {
        c.plugins_on.retain(|x| x != &id);
        c.plugins_off.retain(|x| x != &id);
        if on {
            c.plugins_on.push(id.clone());
        } else {
            c.plugins_off.push(id.clone());
        }
    });
    sync();
}

// ------------------------------------------------------------------ running plugins

static RUNNING: Mutex<Vec<Arc<Instance>>> = Mutex::new(Vec::new());
/// Plugins being started (so two threads don't start the same one).
static STARTING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Start failures, not retried for a while: id -> when.
static FAILED: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());
static CACHE: Mutex<Option<(std::time::Instant, Vec<Plugin>)>> = Mutex::new(None);

/// A plugin that runs has settings the user can change. (Reads no file: for painting.)
pub fn has_settings(id: &str) -> bool {
    RUNNING.lock().unwrap().iter().any(|i| i.id == id && i.manifest.settings.iter().any(|s| s.ty != manifest::SettingType::Button))
}

/// The plugins on disk, re-read at most every few seconds.
pub fn plugins() -> Vec<Plugin> {
    let mut g = CACHE.lock().unwrap();
    if let Some((t, v)) = g.as_ref() {
        if t.elapsed() < Duration::from_secs(5) {
            return v.clone();
        }
    }
    let v = discover();
    *g = Some((std::time::Instant::now(), v.clone()));
    v
}
pub fn rescan() {
    *CACHE.lock().unwrap() = None;
}

pub fn running(id: &str) -> Option<Arc<Instance>> {
    RUNNING.lock().unwrap().iter().find(|i| i.id == id && i.alive()).cloned()
}

/// The running instance of a plugin, started if needed (blocks: worker threads only).
pub fn instance(p: &Plugin) -> Option<Arc<Instance>> {
    if let Some(i) = running(&p.m.id) {
        return Some(i);
    }
    if !will_run(p) {
        return None;
    }
    if FAILED.lock().unwrap().iter().any(|(id, t)| *id == p.m.id && t.elapsed() < Duration::from_secs(60)) {
        return None;
    }
    {
        let mut s = STARTING.lock().unwrap();
        if s.contains(&p.m.id) {
            return None;
        }
        s.push(p.m.id.clone());
    }
    let r = start(p);
    STARTING.lock().unwrap().retain(|x| x != &p.m.id);
    match r {
        Ok(i) => Some(i),
        Err(e) => {
            warn!("plugin {}: {e}", p.m.id);
            FAILED.lock().unwrap().retain(|(id, _)| id != &p.m.id);
            FAILED.lock().unwrap().push((p.m.id.clone(), std::time::Instant::now()));
            store::set_status(&p.m.id, &tf!("Could not start: {0}", e));
            None
        }
    }
}

fn start(p: &Plugin) -> Result<Arc<Instance>, String> {
    info!("starting plugin {} {} ({:?}, {})", p.m.id, p.m.version, p.m.kind, p.dir);
    if p.m.kind == Kind::Dll {
        safe::dll_loaded(&p.m.id, &p.m.entry);
    }
    let inst = host::start(&p.m, &p.dir)?;
    told(p);
    let params = Json::obj(vec![
        ("api", manifest::API_VERSION.into()),
        ("host", "Rusty Explorer".into()),
        ("host_version", env!("CARGO_PKG_VERSION").into()),
        ("language", crate::i18n::code().into()),
        ("role", (if crate::app::is_shell() { "shell" } else { "files" }).into()),
        ("plugin_dir", p.dir.clone().into()),
        ("data_dir", store::data_dir(&p.m.id).into()),
        ("settings", store::settings(&p.m)),
    ]);
    match inst.request("initialize", params, Duration::from_secs(20)) {
        Ok(r) => {
            *inst.caps.lock().unwrap() = r.at("capabilities").clone();
            RUNNING.lock().unwrap().push(inst.clone());
            info!("plugin {} ready: {}", p.m.id, inst.caps.lock().unwrap().to_string());
            // Tell the windows, whichever thread started it: another thread looking for, say,
            // column plugins skips one that is still starting, and would never hear of it.
            let caps = inst.caps.lock().unwrap().clone();
            let has = |k: &str| !caps.at(k).is_null() && *caps.at(k) != Json::Bool(false);
            let w = [("sidebar", what::SIDEBAR), ("columns", what::COLUMNS), ("calendar", what::CALENDAR), ("panels", what::PANELS)].iter().filter(|(k, _)| has(k)).fold(0, |a, (_, b)| a | b);
            if w != 0 {
                crate::app::broadcast(WM_APP_PLUGINS, w, 0);
            }
            Ok(inst)
        }
        Err(e) => {
            inst.stop();
            Err(tf!("initialize failed: {0}", e))
        }
    }
}

/// Stop plugins that were turned off, tell running ones about changed settings. Called after
/// changes on the Plugins page and when another process changed config.ini.
pub fn sync() {
    rescan();
    let all = plugins();
    let running: Vec<Arc<Instance>> = RUNNING.lock().unwrap().clone();
    for inst in running {
        let p = all.iter().find(|p| p.m.id == inst.id);
        match p {
            Some(p) if will_run(p) && p.m.version == inst.manifest.version => {
                // its settings were changed in another process: the icon on the taskbar is this one's
                if has_panels(p) && told(p) {
                    inst.notify("settings.changed", Json::obj(vec![("settings", store::settings(&p.m))]));
                }
            }
            _ => {
                info!("stopping plugin {}", inst.id);
                std::thread::spawn(move || inst.stop());
            }
        }
    }
    // (nor one of an older version: the new one starts without waiting for it)
    RUNNING.lock().unwrap().retain(|i| i.alive() && all.iter().any(|p| p.m.id == i.id && will_run(p) && p.m.version == i.manifest.version));
    crate::app::broadcast(WM_APP_PLUGINS, what::SIDEBAR | what::COLUMNS | what::CALENDAR | what::PANELS | what::LIST, 0);
    if crate::app::is_shell() && BACKGROUND.load(std::sync::atomic::Ordering::SeqCst) {
        // one that was turned on just now
        std::thread::spawn(|| {
            crate::util::com_init();
            start_kept();
        });
    }
}

fn has_panels(p: &Plugin) -> bool {
    p.m.provides.iter().any(|c| c == "panels")
}
/// Remember the settings a plugin has now. True when they are others than the last time.
fn told(p: &Plugin) -> bool {
    use std::hash::{Hash, Hasher};
    static TOLD: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    store::settings(&p.m).to_string().hash(&mut h);
    let now = h.finish();
    let mut told = TOLD.lock().unwrap();
    let before = told.iter().position(|(id, _)| *id == p.m.id).map(|i| told.swap_remove(i).1);
    told.push((p.m.id.clone(), now));
    before != Some(now)
}

/// Settings of a plugin changed (Plugins page).
pub fn settings_changed(p: &Plugin) {
    if has_panels(p) {
        told(p);
        crate::config::tell_others();
    }
    if let Some(i) = running(&p.m.id) {
        i.notify("settings.changed", Json::obj(vec![("settings", store::settings(&p.m))]));
    } else if p.m.provides.iter().any(|c| c == "background") {
        // it works in another process: a copy started here tells that one (docs/plugins.md)
        let p = p.clone();
        std::thread::spawn(move || {
            crate::util::com_init();
            instance(&p);
        });
    }
}

/// Stop every plugin (process exit).
pub fn stop_all() {
    let all: Vec<Arc<Instance>> = std::mem::take(&mut *RUNNING.lock().unwrap());
    for i in all {
        i.stop();
    }
}

static BACKGROUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The plugins that the shell keeps running: `provides=background` (file sync) and `panels` (their
/// icon is on the taskbar, or their tab in the volume panel). Blocks.
fn start_kept() {
    for p in plugins() {
        if p.m.provides.iter().any(|c| c == "background" || c == "panels") {
            instance(&p);
        }
    }
}
/// Keep those running from the start, instead of from the first window that needs them. Also
/// starts them again when they end. The shell only.
pub fn start_background() {
    std::thread::Builder::new()
        .name("plugins-background".into())
        .spawn(|| {
            crate::util::com_init();
            // after the taskbar and the startup apps
            std::thread::sleep(Duration::from_secs(5));
            BACKGROUND.store(true, std::sync::atomic::Ordering::SeqCst);
            loop {
                start_kept();
                std::thread::sleep(Duration::from_secs(30));
            }
        })
        .ok();
}

/// Running plugins that declare a capability (`sidebar`, `columns`, `calendar`), started as
/// needed. Blocking: worker threads only.
pub fn with_capability(cap: &str) -> Vec<Arc<Instance>> {
    let mut v = vec![];
    for p in plugins() {
        if !will_run(&p) || !p.m.may_provide(cap) {
            continue;
        }
        if let Some(i) = instance(&p) {
            if !i.caps.lock().unwrap().at(cap).is_null() && *i.caps.lock().unwrap().at(cap) != Json::Bool(false) {
                v.push(i);
            }
        }
    }
    v
}

/// At process start (shell and file manager): act on crashes, then nothing else; plugins start
/// lazily.
pub fn init(role: &str) {
    safe::set_role(role);
    host::set_incoming(on_incoming);
    let all = plugins();
    let dll_on = all.iter().any(|p| p.m.kind == Kind::Dll && is_enabled(p));
    let v = safe::check(dll_on && !crate::config::get().plugins_safe_mode);
    // notifications wait for the taskbar (the shell is only starting)
    let tell = move |title: String, body: String| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(15));
            crate::notify::send_warning(&title, &body, "Rusty Explorer", crate::notify::Action::None);
        });
    };
    for id in &v.culprits {
        let name = all.iter().find(|p| &p.m.id == id).map(|p| p.m.name.clone()).unwrap_or(id.clone());
        warn!("plugin {id} crashed Rusty Explorer: turning it off");
        let id2 = id.clone();
        crate::config::update(|c| {
            c.plugins_on.retain(|x| x != &id2);
            if !c.plugins_off.contains(&id2) {
                c.plugins_off.push(id2.clone());
            }
        });
        store::set_status(id, tr!("Turned off: it crashed Rusty Explorer"));
        if role == "shell" {
            tell(tr!("Plugin turned off").into(), tf!("{0} crashed Rusty Explorer, so it was turned off. You can turn it back on in Control Panel > Rustify My Windows > Plugins.", name));
        }
    }
    if v.safe_mode {
        warn!("3 crashes in a row: safe mode, DLL plugins are off");
        crate::config::update(|c| c.plugins_safe_mode = true);
        tell(
            tr!("Rusty Explorer is in safe mode").into(),
            tr!("It crashed 3 times in a row, so plugins that run inside it (DLL plugins) are off. Turn them back on in Control Panel > Rustify My Windows > Plugins.").into(),
        );
    }
    safe::start_stable_timer();
}

// ------------------------------------------------------------------ what plugins ask

fn on_incoming(inst: &Arc<Instance>, method: &str, p: &Json) -> Result<Json, String> {
    let id = inst.id.clone();
    match method {
        "log" => {
            let msg = p.str("message").unwrap_or("");
            match p.str("level").unwrap_or("info") {
                "error" => error!("plugin {id}: {msg}"),
                "warn" | "warning" => warn!("plugin {id}: {msg}"),
                "debug" => debug!("plugin {id}: {msg}"),
                "trace" => trace!("plugin {id}: {msg}"),
                _ => info!("plugin {id}: {msg}"),
            }
            Ok(Json::Null)
        }
        "status" => {
            store::set_status(&id, p.str("text").unwrap_or(""));
            crate::app::broadcast(WM_APP_PLUGINS, what::LIST, 0);
            Ok(Json::Null)
        }
        "notify" => {
            let title = p.str("title").unwrap_or(&inst.manifest.name).to_string();
            let body = p.str("message").unwrap_or("").to_string();
            let action = match p.str("open") {
                Some(path) if !path.is_empty() => crate::notify::Action::OpenPath(path.to_string()),
                _ => crate::notify::Action::None,
            };
            // which account it is about
            let from = plugins().into_iter().find(|p| p.m.id == id).map_or(inst.manifest.name.clone(), |p| p.title());
            crate::notify::send(&title, &body, &from, action);
            Ok(Json::Null)
        }
        "capabilities" => {
            *inst.caps.lock().unwrap() = p.at("capabilities").clone();
            panels::forget(&id);
            crate::app::broadcast(WM_APP_PLUGINS, what::SIDEBAR | what::COLUMNS | what::CALENDAR | what::PANELS, 0);
            Ok(Json::Null)
        }
        "panel.update" | "panel.levels" | "panel.icon" => panels::incoming(inst, method, p),
        "live.show" | "live.end" => {
            let from = plugins().into_iter().find(|p| p.m.id == id).map_or(inst.manifest.name.clone(), |p| p.title());
            crate::live::from_plugin(&id, &from, method, p)
        }
        "refresh" => {
            let mut w = 0;
            for x in p.at("what").arr() {
                w |= match x.as_str().unwrap_or("") {
                    "sidebar" => what::SIDEBAR,
                    "columns" => what::COLUMNS,
                    "calendar" => what::CALENDAR,
                    _ => 0,
                };
            }
            if w == 0 {
                w = what::SIDEBAR | what::COLUMNS | what::CALENDAR;
            }
            if w & what::CALENDAR != 0 {
                crate::calendar::sync_soon();
            }
            crate::app::broadcast(WM_APP_PLUGINS, w, 0);
            Ok(Json::Null)
        }
        "secret.get" => Ok(store::secret(&id, p.str("key").unwrap_or("")).map(Json::Str).unwrap_or(Json::Null)),
        "secret.set" => {
            let key = p.str("key").ok_or(tr!("key missing"))?;
            store::set_secret(&id, key, p.get("value").and_then(|v| v.as_str()));
            Ok(Json::Null)
        }
        "settings.set" => {
            // a plugin may update its own (non-secret) settings, e.g. the account it signed in to
            let key = p.str("key").ok_or(tr!("key missing"))?;
            if !inst.manifest.settings.iter().any(|s| s.key == key) {
                return Err(tf!("{0} is not a setting of this plugin", key));
            }
            let value = p.str("value").unwrap_or("");
            if key == "account" {
                if let Some(o) = accounts::signed_in_twice(&id, value) {
                    return Err(tf!("{0} is already signed in in {1} ({2}). Sign in with another account.", value, o.service, o.m.name));
                }
            }
            store::set_setting(&inst.manifest, key, value);
            rescan();
            crate::app::broadcast(WM_APP_PLUGINS, what::LIST, 0);
            Ok(Json::Null)
        }
        "open_url" => {
            let url = p.str("url").ok_or(tr!("url missing"))?;
            let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
            if !(url.starts_with("https://") || url.starts_with("http://") || url.len() > scheme.len() && inst.manifest.schemes.contains(&scheme)) {
                return Err(tr!("only http(s) URLs, and the schemes in plugin.ini").into());
            }
            crate::util::shell_exec(0, url, "", None, None);
            Ok(Json::Null)
        }
        "open_path" => {
            // shown in the file manager, never run
            let path = p.str("path").unwrap_or("").replace('/', "\\");
            let b = path.as_bytes();
            if b.len() < 3 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
                return Err(tr!("not a full path").into());
            }
            let (folder, select) = match std::fs::metadata(&path) {
                Ok(m) if m.is_dir() => (path, None),
                // (or it is gone: then the folder it was in)
                _ => (crate::util::parent_path(&path).ok_or(tr!("no such folder"))?, Some(crate::util::file_name(&path).to_string())),
            };
            if !std::path::Path::new(&folder).is_dir() {
                return Err(tf!("{0} is not there", folder));
            }
            crate::fm::open_window(crate::vfs::Loc::Local(folder), select);
            Ok(Json::Null)
        }
        "open_settings" => {
            crate::cpanel::open_own("Plugins");
            Ok(Json::Null)
        }
        _ => Err(format!("unknown method {method}")),
    }
}

/// Ask one plugin something, if it is running (or can start). Worker threads only.
pub fn call(id: &str, method: &str, params: Json, timeout: Duration) -> Result<Json, String> {
    let p = plugins().into_iter().find(|p| p.m.id == id).ok_or_else(|| tf!("no plugin {0}", id))?;
    let i = instance(&p).ok_or_else(|| tf!("{0} is not running", p.m.name))?;
    i.request(method, params, timeout)
}

/// Every running plugin's state, for the Plugins page.
pub fn running_ids() -> Vec<String> {
    RUNNING.lock().unwrap().iter().filter(|i| i.alive()).map(|i| i.id.clone()).collect()
}

// ------------------------------------------------------------------ sidebar and columns

/// A sidebar item from a plugin.
#[derive(Clone, Debug, Default)]
pub struct SideItem {
    pub plugin: String,
    pub label: String,
    pub path: String,
    pub glyph: char,
    /// The file whose icon it has; empty: the one of its folder.
    pub icon: String,
    pub expandable: bool,
    /// Shown dim (account not syncing, app not running...).
    pub dim: bool,
}

/// Sidebar items of every plugin (blocking: from sidebar::fetch's worker thread).
pub fn sidebar_items() -> Vec<SideItem> {
    let mut v = vec![];
    for i in with_capability("sidebar") {
        match i.request("sidebar.items", Json::Obj(vec![]), Duration::from_secs(5)) {
            Ok(r) => {
                for it in r.at("items").arr() {
                    let Some(path) = it.str("path") else { continue };
                    let glyph = it.str("glyph").and_then(|g| u32::from_str_radix(g, 16).ok()).and_then(char::from_u32).unwrap_or(i.manifest.glyph);
                    v.push(SideItem {
                        plugin: i.id.clone(),
                        label: it.str("label").unwrap_or(path).to_string(),
                        path: path.to_string(),
                        glyph,
                        icon: it.str("icon").map_or(String::new(), |f| own_file(&i.dir, f)),
                        expandable: it.bool("expandable"),
                        dim: it.bool("dim"),
                    });
                }
            }
            Err(e) => debug!("plugin {}: sidebar.items: {e}", i.id),
        }
    }
    // two accounts of the same person have the same name
    let names: Vec<String> = v.iter().map(|i| i.label.clone()).collect();
    let all = plugins();
    for i in v.iter_mut().filter(|i| names.iter().filter(|n| **n == i.label).count() > 1) {
        if let Some(p) = all.iter().find(|p| p.m.id == i.plugin && !p.account.is_empty()) {
            i.label = format!("{} ({})", i.label, p.account);
        }
    }
    v
}

/// A file named by a plugin: a full path, or one in its folder. Empty when it isn't there.
fn own_file(dir: &str, name: &str) -> String {
    let p = std::path::Path::new(dir).join(name);
    if !name.is_empty() && !name.starts_with("\\\\") && p.is_file() { p.display().to_string() } else { String::new() }
}

/// A column a plugin adds for folders under its roots.
#[derive(Clone, Debug)]
pub struct ColumnDef {
    pub plugin: String,
    pub id: String,
    pub title: String,
}

/// Running plugins' columns that apply to `folder` (no blocking: only already running plugins;
/// `start_column_plugins` starts the others in the background).
pub fn column_for(folder: &str) -> Option<ColumnDef> {
    let f = folder.to_ascii_lowercase();
    let running: Vec<Arc<Instance>> = RUNNING.lock().unwrap().clone();
    for i in running.iter().filter(|i| i.alive()) {
        let caps = i.caps.lock().unwrap().clone();
        for c in caps.at("columns").arr() {
            let under = c.at("roots").arr().iter().filter_map(|r| r.as_str()).any(|r| {
                let r = r.trim_end_matches('\\').to_ascii_lowercase();
                !r.is_empty() && (f == r || f.starts_with(&format!("{r}\\")))
            });
            if under {
                return Some(ColumnDef { plugin: i.id.clone(), id: c.str("id").unwrap_or("status").to_string(), title: c.str("title").unwrap_or(tr!("Status")).to_string() });
            }
        }
    }
    None
}

static COLUMNS_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Start the plugins that may add columns (once per process, in the background).
pub fn start_column_plugins() {
    if COLUMNS_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("plugins-start".into())
        .spawn(|| {
            crate::util::com_init();
            let n = with_capability("columns").len();
            if n > 0 {
                crate::app::broadcast(WM_APP_PLUGINS, what::COLUMNS, 0);
            }
        })
        .ok();
}

/// One cell of a plugin column.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    pub glyph: Option<char>,
    /// "ok", "warn", "error", "dim", "accent" or "" (normal text).
    pub tone: String,
}

/// Values of a plugin column for names in a folder (blocking: worker threads).
pub fn column_values(col: &ColumnDef, folder: &str, names: &[String]) -> HashMap<String, Cell> {
    let mut out = HashMap::new();
    let Some(i) = running(&col.plugin) else { return out };
    let params = Json::obj(vec![("column", col.id.clone().into()), ("folder", folder.into()), ("names", names.to_vec().into())]);
    match i.request("columns.values", params, Duration::from_secs(10)) {
        Ok(r) => {
            if let Json::Obj(vals) = r.at("values") {
                for (name, v) in vals {
                    out.insert(
                        name.clone(),
                        Cell {
                            text: v.str("text").unwrap_or("").to_string(),
                            glyph: v.str("glyph").and_then(|g| u32::from_str_radix(g, 16).ok()).and_then(char::from_u32),
                            tone: v.str("tone").unwrap_or("").to_string(),
                        },
                    );
                }
            }
        }
        Err(e) => debug!("plugin {}: columns.values: {e}", col.plugin),
    }
    out
}

/// Run a settings button of a plugin (Sign in...): blocking.
pub fn action(id: &str, key: &str) -> Result<String, String> {
    // it may be starting just now (an account that was added), with the settings it had before
    for _ in 0..200 {
        if !STARTING.lock().unwrap().iter().any(|x| x == id) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some(p) = plugins().into_iter().find(|p| p.m.id == id) {
        if let Some(i) = instance(&p) {
            i.notify("settings.changed", Json::obj(vec![("settings", store::settings(&p.m))]));
        }
    }
    let r = call(id, "action", Json::obj(vec![("key", key.into())]), Duration::from_secs(300))?;
    Ok(r.str("message").unwrap_or("").to_string())
}
