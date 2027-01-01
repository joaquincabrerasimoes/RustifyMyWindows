//! Installing and removing apps.
//!
//! A change runs in three phases so that each step has the rights it needs and per-user
//! settings land in the signed-in user's registry, not an administrator's:
//!   1. as the user: per-user uninstall steps of the apps being removed (while their exe exists)
//!   2. elevated (one UAC prompt): restore point, files, machine-wide steps, shortcuts,
//!      the Apps & features entry, state file
//!   3. as the user: per-user install steps of the apps just installed

use crate::catalog::{self, AppDef, APPS};
use crate::ffi::*;
use crate::state::{self, RestorePoint, State};
use std::os::windows::process::CommandExt;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Install or update.
    pub install: Vec<&'static str>,
    pub remove: Vec<&'static str>,
    /// The apps of `install` to put back from scratch, also in the version they already have:
    /// their folder is emptied first. The user's settings (AppData) stay.
    pub reinstall: Vec<&'static str>,
    /// Plugins to install or update, and to remove (ids from `AppDef.plugins`). An app being
    /// installed keeps the plugins it has, plus these, minus those.
    pub plugins_add: Vec<&'static str>,
    pub plugins_remove: Vec<&'static str>,
    pub restore_point: bool,
    /// Put this installer in the place of the one in Program Files (`register` does it with any
    /// change; this makes it a change of its own).
    pub installer: bool,
    /// Repair Windows' cloud files driver (see `cldflt.rs`).
    pub cldflt: bool,
    /// After the change, roll Windows back to this restore point (Windows restarts).
    pub rollback: Option<i64>,
    /// Install downloaded updates from this folder (see `catalog::set_payload_dir`).
    pub payload: Option<String>,
    /// Checksum of the index in that folder: without it nothing there is used.
    pub digest: Option<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.install.is_empty() && self.remove.is_empty() && self.plugins_add.is_empty() && self.plugins_remove.is_empty() && !self.cldflt && !self.installer
    }

    fn apps<'a>(ids: &'a [&'static str]) -> impl Iterator<Item = &'static AppDef> + 'a {
        ids.iter().filter_map(|id| catalog::find(id))
    }

    /// Arguments for the elevated phase: `--apply install=a,b remove=c rp=1`.
    pub fn to_args(&self) -> Vec<String> {
        let mut v: Vec<String> = vec!["--apply".into(), format!("install={}", self.install.join(",")), format!("remove={}", self.remove.join(",")), format!("rp={}", self.restore_point as u8), format!("rollback={}", self.rollback.map(|s| s.to_string()).unwrap_or_default()), format!("plugins+={}", self.plugins_add.join(",")), format!("plugins-={}", self.plugins_remove.join(","))];
        if !self.reinstall.is_empty() {
            v.push(format!("reinstall={}", self.reinstall.join(",")));
        }
        if self.cldflt {
            v.push("cldflt=1".into());
        }
        if let Some(p) = &self.payload {
            v.push(format!("payload={}", p));
            v.push(format!("digest={}", self.digest.as_deref().unwrap_or_default()));
        }
        v
    }

    pub fn from_args(args: &[String]) -> Result<Plan, String> {
        let mut p = Plan::default();
        for a in args {
            if let Some(v) = a.strip_prefix("install=") {
                p.install = parse_ids(v)?;
            } else if let Some(v) = a.strip_prefix("reinstall=") {
                p.reinstall = parse_ids(v)?;
            } else if let Some(v) = a.strip_prefix("remove=") {
                p.remove = parse_ids(v)?;
            } else if let Some(v) = a.strip_prefix("plugins+=") {
                p.plugins_add = parse_plugin_ids(v)?;
            } else if let Some(v) = a.strip_prefix("plugins-=") {
                p.plugins_remove = parse_plugin_ids(v)?;
            } else if let Some(v) = a.strip_prefix("rp=") {
                p.restore_point = v == "1";
            } else if let Some(v) = a.strip_prefix("cldflt=") {
                p.cldflt = v == "1";
            } else if let Some(v) = a.strip_prefix("rollback=") {
                p.rollback = v.parse().ok();
            } else if let Some(v) = a.strip_prefix("payload=") {
                p.payload = Some(v.to_string()).filter(|v| !v.is_empty());
            } else if let Some(v) = a.strip_prefix("digest=") {
                p.digest = Some(v.to_string()).filter(|v| !v.is_empty());
            }
        }
        Ok(p)
    }

    /// Text for the restore point and the log.
    pub fn describe(&self) -> String {
        let names = |ids: &[&str]| ids.iter().filter_map(|i| catalog::find(i)).map(|a| a.name.to_string()).collect::<Vec<_>>();
        let plugin_names = |ids: &[&str]| ids.iter().map(|i| tf!("{0} plugin", plugin_name(i))).collect::<Vec<_>>();
        let fresh: Vec<&str> = self.install.iter().copied().filter(|i| !self.reinstall.contains(i)).collect();
        let mut add = names(&fresh);
        add.extend(plugin_names(&self.plugins_add));
        let mut del = names(&self.remove);
        del.extend(plugin_names(&self.plugins_remove));
        let parts: Vec<String> = [("install", add), ("reinstall", names(&self.reinstall)), ("remove", del)].iter().filter(|(_, l)| !l.is_empty()).map(|(v, l)| format!("{} {}", v, l.join(", "))).collect();
        let what = if !parts.is_empty() {
            parts.join("; ")
        } else if self.cldflt {
            tr!("repair the Windows cloud files driver").into()
        } else if self.installer {
            tr!("update the installer").into()
        } else {
            tr!("no changes").into()
        };
        tf!("Rustify My Windows: {0}", what)
    }
}

fn plugin_name(id: &str) -> String {
    catalog::plugin_owner(id).and_then(|(app, _)| catalog::plugins(app).into_iter().find(|p| p.id == id)).map(|p| p.name).unwrap_or_else(|| id.to_string())
}

/// Comma-separated plugin ids; "all" means every plugin of every app, "none" none.
pub fn parse_plugin_ids(v: &str) -> Result<Vec<&'static str>, String> {
    let mut out = Vec::new();
    for id in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if id.eq_ignore_ascii_case("all") {
            return Ok(APPS.iter().flat_map(|a| a.plugins.iter().copied()).collect());
        }
        if id.eq_ignore_ascii_case("none") {
            continue;
        }
        match catalog::plugin_owner(id) {
            Some((_, p)) => out.push(p),
            None => return Err(tf!("Unknown plugin '{0}'. Known: {1}", id, APPS.iter().flat_map(|a| a.plugins.iter().copied()).collect::<Vec<_>>().join(", "))),
        }
    }
    Ok(out)
}

/// Comma-separated ids; "all" means every app, but an experimental one only if it is installed.
pub fn parse_ids(v: &str) -> Result<Vec<&'static str>, String> {
    let mut out = Vec::new();
    for id in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if id.eq_ignore_ascii_case("all") {
            return Ok(APPS.iter().filter(|a| !a.experimental || status(a) != Status::NotInstalled).map(|a| a.id).collect());
        }
        match catalog::find(id) {
            Some(a) => out.push(a.id),
            None => return Err(tf!("Unknown app '{0}'. Known: {1}", id, APPS.iter().map(|a| a.id).collect::<Vec<_>>().join(", "))),
        }
    }
    Ok(out)
}

// ---- status ----------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    NotInstalled,
    Installed,
    /// Installed, and this installer carries a newer version (or another build of the same one).
    UpdateAvailable,
    /// Installed, in a newer version than this installer carries: left alone.
    Newer,
}

/// The installed version when it is newer than the one this installer would install.
fn newer_installed(app: &AppDef) -> Option<String> {
    let st = State::load();
    let have = st.version_of(app.id)?;
    crate::update::compare(have, &catalog::version(app)).is_gt().then(|| have.to_string())
}

pub fn status(app: &AppDef) -> Status {
    let exe = state::app_exe(app);
    let Ok(meta) = std::fs::metadata(&exe) else { return Status::NotInstalled };
    match catalog::payload(app) {
        Some(_) if newer_installed(app).is_some() => Status::Newer,
        Some(p) if p.len() as u64 != meta.len() || std::fs::read(&exe).map(|d| d != *p).unwrap_or(true) => Status::UpdateAvailable,
        // not carried by this program: compared with GitHub
        None if State::load().version_of(app.id).is_some_and(|have| crate::update::compare(&catalog::version(app), have).is_gt()) => Status::UpdateAvailable,
        _ => Status::Installed,
    }
}

/// The installed plugin is a newer version than this installer's.
fn plugin_newer(app: &AppDef, id: &str) -> bool {
    let have = std::fs::read(format!(r"{}\plugins\{}\plugin.ini", state::app_dir(app), id)).ok().map(|d| catalog::ini_field(&String::from_utf8_lossy(&d), "version"));
    let ours = catalog::plugins(app).into_iter().find(|p| p.id == id).map(|p| p.version);
    matches!((have, ours), (Some(h), Some(o)) if crate::update::compare(&h, &o).is_gt())
}

/// A plugin's state: installed when its plugin.ini is in the app's folder, with an update when
/// the version in its plugin.ini differs from this installer's or a file is missing. Rebuilt
/// files of the same version don't count: they are rewritten whenever the app is updated.
pub fn plugin_status(app: &AppDef, id: &str) -> Status {
    let dir = state::app_dir(app);
    if !std::path::Path::new(&format!(r"{}\plugins\{}\plugin.ini", dir, id)).is_file() {
        return Status::NotInstalled;
    }
    if plugin_newer(app, id) {
        return Status::Newer;
    }
    let files = catalog::plugin_files(app, id);
    if files.is_empty() {
        let have = std::fs::read(format!(r"{}\plugins\{}\plugin.ini", dir, id)).map(|d| catalog::ini_field(&String::from_utf8_lossy(&d), "version")).unwrap_or_default();
        let newer = catalog::plugins(app).iter().any(|p| p.id == id && crate::update::compare(&p.version, &have).is_gt());
        return if newer { Status::UpdateAvailable } else { Status::Installed };
    }
    let same = files.iter().all(|(rel, data)| {
        let path = format!(r"{}\{}", dir, rel);
        if rel.to_ascii_lowercase().ends_with(r"\plugin.ini") {
            let have = std::fs::read(&path).map(|d| String::from_utf8_lossy(&d).into_owned()).unwrap_or_default();
            catalog::ini_field(&have, "version") == catalog::ini_field(&String::from_utf8_lossy(data), "version")
        } else {
            std::path::Path::new(&path).is_file()
        }
    });
    if same {
        Status::Installed
    } else {
        Status::UpdateAvailable
    }
}

pub fn installed_plugins(app: &AppDef) -> Vec<&'static str> {
    app.plugins.iter().copied().filter(|p| plugin_status(app, p) != Status::NotInstalled).collect()
}

/// Plugins that took over something the app did by itself until a version: updating from an older one
/// brings them where it was in use, or it would be gone without a word.
pub fn moved_out(app: &AppDef) -> Vec<&'static str> {
    let older = |v: &str| State::load().version_of(app.id).is_some_and(|have| crate::update::compare(have, v).is_lt());
    let mut v = vec![];
    if app.id == "rusty-explorer" && older("0.6.2-beta") && voicemeeter() && plugin_status(app, "voicemeeter") == Status::NotInstalled {
        v.push("voicemeeter");
    }
    v
}
fn voicemeeter() -> bool {
    [r"SOFTWARE\WOW6432Node", "SOFTWARE"].iter().any(|k| reg_open(HKEY_LOCAL_MACHINE, &format!(r"{k}\Microsoft\Windows\CurrentVersion\Uninstall\VB:Voicemeeter {{17359A74-1236-5467}}"), KEY_READ).is_some())
}

pub fn installed_ids() -> Vec<&'static str> {
    APPS.iter().filter(|a| status(a) != Status::NotInstalled).map(|a| a.id).collect()
}

// ---- running the apps' own steps --------------------------------------------------------------

fn run_app(app: &AppDef, args: &[&str], log: &mut dyn FnMut(&str)) -> bool {
    if args.is_empty() {
        return true;
    }
    let exe = state::app_exe(app);
    let r = std::process::Command::new(&exe).args(args).creation_flags(0x08000000).status();
    match r {
        Ok(s) if s.success() => true,
        Ok(s) => {
            log(&tf!("  {0} {1} exited with code {2}", app.exe, args.join(" "), s.code().unwrap_or(-1)));
            false
        }
        Err(e) => {
            log(&tf!("  could not run {0}: {1}", exe, e));
            false
        }
    }
}

/// Phase 1 (as the user).
pub fn user_before(plan: &Plan, log: &mut dyn FnMut(&str)) {
    for app in Plan::apps(&plan.remove) {
        if !app.user_uninstall.is_empty() && std::path::Path::new(&state::app_exe(app)).exists() {
            log(&tf!("Undoing {0}'s settings for your account", app.name));
            run_app(app, app.user_uninstall, log);
        }
    }
}

/// Phase 3 (as the user). Returns false when a step failed.
pub fn user_after(plan: &Plan, log: &mut dyn FnMut(&str)) -> bool {
    if crate::service::is_system() {
        // an automatic update has no user: watch.rs does it
        return true;
    }
    let mut ok = true;
    for app in Plan::apps(&plan.install) {
        if !app.user_install.is_empty() && std::path::Path::new(&state::app_exe(app)).exists() {
            log(&tf!("Setting up {0} for your account", app.name));
            ok &= run_app(app, app.user_install, log);
        }
    }
    ok
}

// ---- elevated phase ---------------------------------------------------------------------------

/// Put `data` at `path`, whole or not at all. The new file is written next to it first, then takes
/// its place. A running exe cannot be replaced but can be renamed, so an exe in use moves aside to
/// `.old` (deleted at the next restart), and comes back if the new one can't take its place.
fn write_exe(path: &str, data: &[u8]) -> Result<(), String> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() == data.len() as u64) && std::fs::read(path).is_ok_and(|d| d == data) {
        return Ok(());
    }
    swap_in(path, data)
}

/// `write_exe`, also when the file already has these contents.
fn swap_in(path: &str, data: &[u8]) -> Result<(), String> {
    let new = format!("{}.new", path);
    let written = std::fs::File::create(&new).and_then(|mut f| {
        use std::io::Write;
        f.write_all(data)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&new);
        return Err(tf!("Could not write {0}: {1}", path, e));
    }
    if std::fs::rename(&new, path).is_ok() {
        return Ok(());
    }
    let mut old = format!("{}.old", path);
    let mut i = 1;
    // an older .old can still be in use too: pick a free name
    while std::path::Path::new(&old).exists() && std::fs::remove_file(&old).is_err() {
        old = format!("{}.old{}", path, i);
        i += 1;
    }
    let r = std::fs::rename(path, &old).and_then(|_| {
        std::fs::rename(&new, path).inspect_err(|_| {
            let _ = std::fs::rename(&old, path);
        })
    });
    if let Err(e) = r {
        let _ = std::fs::remove_file(&new);
        return Err(tf!("{0} is in use and could not be replaced: {1}", path, e));
    }
    delete_file_or_later(&old);
    Ok(())
}

fn lnk_path(name: &str) -> String {
    format!(r"{}\{}.lnk", state::start_menu_dir(), name)
}

fn install_app(app: &AppDef, plan: &Plan, st: &mut State, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    if let Some(have) = newer_installed(app).filter(|_| std::path::Path::new(&state::app_exe(app)).exists()) {
        log(&tf!("{0} {1} is installed, newer than this installer's {2}: kept as it is", app.name, have, catalog::version(app)));
        return Ok(());
    }
    let data = catalog::payload(app).ok_or_else(|| tf!("{0} is not included in this installer.", app.name))?;
    let dir = state::app_dir(app);
    let exe = state::app_exe(app);
    // the plugins it keeps (before its files change), with the plan's changes
    let mut plugins = installed_plugins(app);
    plugins.extend(plan.plugins_add.iter().copied().filter(|p| app.plugins.contains(p)));
    plugins.retain(|p| !plan.plugins_remove.contains(p));
    plugins.dedup();
    let again = plan.reinstall.contains(&app.id);
    log(&format!("{} {} {} to {}", if again { tr!("Reinstalling") } else { tr!("Installing") }, app.name, catalog::version(app), dir));
    std::fs::create_dir_all(&dir).map_err(|e| tf!("Could not create {0}: {1}", dir, e))?;
    let before = std::fs::read(&exe).ok();
    if again {
        // the exe is swapped rather than deleted first, so a failure never leaves the app missing;
        // plugins newer than this installer's, and any that aren't ours, stay
        swap_in(&exe, &data)?;
        let mut keep = vec![exe.clone()];
        for e in std::fs::read_dir(format!(r"{}\plugins", dir)).into_iter().flatten().flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            if !app.plugins.iter().any(|p| p.eq_ignore_ascii_case(&id)) || plugin_newer(app, &id) || catalog::plugin_files(app, &id).is_empty() {
                keep.push(e.path().display().to_string());
            }
        }
        clear_dir(&dir, &keep);
    } else {
        write_exe(&exe, &data)?;
    }
    if let Some((name, pdb)) = catalog::symbols(app) {
        // only for readable crash logs: a failure here does not stop the install
        if let Err(e) = write_exe(&format!(r"{}\{}", dir, name), &pdb) {
            log(&tf!("  symbols: {0}", e));
        }
    }
    // official plugins: this installer's copy of each one chosen
    for p in &plugins {
        install_plugin(app, p, log);
    }
    for p in plan.plugins_remove.iter().filter(|p| app.plugins.contains(p)) {
        remove_plugin(app, p, log);
    }
    if !run_app(app, app.admin_install, log) {
        // an update that can't set itself up gives way to the version that worked
        if let Some(old) = before {
            write_exe(&exe, &old)?;
            run_app(app, app.admin_install, log);
            return Err(tf!("{0} could not be updated: its setup step failed. The version you had was put back.", app.name));
        }
        st.set_app(app.id, &catalog::version(app));
        return Err(tf!("{0} was copied, but its setup step failed.", app.name));
    }
    st.set_app(app.id, &catalog::version(app));
    if !app.shortcuts.is_empty() {
        let _ = std::fs::create_dir_all(state::start_menu_dir());
        for (name, args) in app.shortcuts {
            if let Err(e) = crate::shortcut::create(&lnk_path(name), &exe, args, app.summary) {
                log(&tf!("  shortcut {0}: {1}", name, e));
            }
        }
    }
    Ok(())
}

fn install_plugin(app: &AppDef, id: &str, log: &mut dyn FnMut(&str)) {
    let dir = state::app_dir(app);
    let files = catalog::plugin_files(app, id);
    if files.is_empty() {
        // the one that is there stays
        if !std::path::Path::new(&format!(r"{}\plugins\{}\plugin.ini", dir, id)).is_file() {
            log(&tf!("  the {0} plugin is not included in this installer", plugin_name(id)));
        }
        return;
    }
    if plugin_newer(app, id) {
        log(&tf!("  the installed {0} plugin is newer: kept as it is", plugin_name(id)));
        return;
    }
    log(&tf!("  {0} plugin", plugin_name(id)));
    for (rel, bytes) in files {
        let path = format!(r"{}\{}", dir, rel);
        if let Some(parent) = std::path::Path::new(&path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // a plugin in use (a DLL loaded by the running app) is renamed aside like the exe
        if let Err(e) = write_exe(&path, &bytes) {
            log(&format!("    {}: {}", rel, e));
        }
    }
}

fn remove_plugin(app: &AppDef, id: &str, log: &mut dyn FnMut(&str)) {
    let dir = format!(r"{}\plugins\{}", state::app_dir(app), id);
    if !std::path::Path::new(&dir).exists() {
        return;
    }
    log(&tf!("Removing the {0} plugin", plugin_name(id)));
    if !clear_dir(&dir, &[]) {
        log("  it is in use; its files are deleted at the next restart");
    }
}

fn remove_app(app: &AppDef, st: &mut State, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let dir = state::app_dir(app);
    let exe = state::app_exe(app);
    log(&tf!("Removing {0}", app.name));
    if std::path::Path::new(&exe).exists() && !run_app(app, app.admin_uninstall, log) {
        log(&tf!("  {0}'s own uninstall step failed; removing its files anyway", app.name));
    }
    for (name, _) in app.shortcuts {
        let _ = std::fs::remove_file(lnk_path(name));
    }
    if !clear_dir(&dir, &[]) {
        log(&tf!("  {0} is running; its files are deleted at the next restart", app.name));
    }
    st.remove_app(app.id);
    Ok(())
}

/// Copy this installer next to the apps and list Rustify My Windows in Apps & features, or take
/// both away when no app is left.
fn register(st: &State, log: &mut dyn FnMut(&str)) {
    let root = state::install_root();
    let copy = state::installer_copy();
    if st.apps.is_empty() {
        let _ = reg_delete_tree(HKEY_LOCAL_MACHINE, state::UNINSTALL_KEY);
        if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, RUN_KEY, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY) {
            reg_delete_value(&k, RUN_VALUE);
        }
        if let Err(e) = crate::service::remove() {
            log(&format!("  {e}"));
        }
        let _ = std::fs::remove_file(format!(r"{}\{}.lnk", state::start_menu_dir(), state::PRODUCT));
        remove_dir_or_later(&state::start_menu_dir());
        // the state file keeps the restore points, so "Undo with System Restore" still works
        // from a downloaded installer; only the copy of the installer goes
        if !delete_file_or_later(&copy) {
            log("The installer copy in Program Files is deleted at the next restart.");
        }
        return;
    }
    let me = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    // never put an older installer in the place of a newer one
    let newer = state::newer_installer_installed();
    if !me.eq_ignore_ascii_case(&copy) && newer.is_none() {
        if let Some(data) = catalog::manager() {
            match write_exe(&copy, &data) {
                Ok(()) => log(&tf!("The installer in Program Files is now {0}", env!("CARGO_PKG_VERSION"))),
                Err(e) => log(&format!("  {}", e)),
            }
        }
    }
    let _ = std::fs::create_dir_all(state::start_menu_dir());
    let _ = crate::shortcut::create(&format!(r"{}\{}.lnk", state::start_menu_dir(), state::PRODUCT), &copy, "", tr!("Choose which Rustify My Windows apps are installed"));
    match reg_create(HKEY_LOCAL_MACHINE, state::UNINSTALL_KEY) {
        Ok(k) => {
            let size_kb: u64 = APPS
                .iter()
                .filter_map(|a| std::fs::metadata(state::app_exe(a)).ok())
                .map(|m| m.len())
                .sum::<u64>()
                .saturating_add(std::fs::metadata(&copy).map(|m| m.len()).unwrap_or(0))
                / 1024;
            reg_set_str(&k, "DisplayName", state::PRODUCT);
            reg_set_str(&k, "DisplayVersion", newer.as_deref().unwrap_or(env!("CARGO_PKG_VERSION")));
            reg_set_str(&k, "Publisher", state::PRODUCT);
            reg_set_str(&k, "DisplayIcon", &copy);
            reg_set_str(&k, "InstallLocation", &root);
            reg_set_str(&k, "UninstallString", &format!("\"{}\" --uninstall-ui", copy));
            reg_set_str(&k, "ModifyPath", &format!("\"{}\"", copy));
            reg_set_str(&k, "Comments", &st.apps.iter().filter_map(|(id, _)| catalog::find(id)).map(|a| a.name).collect::<Vec<_>>().join(", "));
            reg_set_dword(&k, "EstimatedSize", size_kb.min(u32::MAX as u64) as u32);
            reg_set_dword(&k, "NoRepair", 1);
            // this one answers `--status` and `--do`: the Updates page of the Control Panel asks first,
            // as an older one would open its window
            reg_set_dword(&k, "Updater", 1);
        }
        Err(e) => log(&tf!("  could not write the Apps & features entry (error {0})", e)),
    }
    // look for updates on GitHub from every sign-in on (it ends at once for who turned that off)
    if let Ok(k) = reg_create(HKEY_LOCAL_MACHINE, RUN_KEY) {
        reg_set_str(&k, RUN_VALUE, &format!("\"{}\" --watch", copy));
    }
}

const RUN_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "RustifyMyWindowsUpdates";

/// Phase 2. Needs administrator rights.
pub fn apply_elevated(plan: &Plan, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    if let Some(d) = &plan.payload {
        catalog::set_payload_dir(d, plan.digest.as_deref().unwrap_or_default())?;
    }
    // one change at a time, also with another installer or an update from the sign-in check
    let lock = unsafe { CreateMutexW(std::ptr::null(), 0, wz(r"Global\RustifyMyWindowsApply").as_ptr()) };
    if lock != 0 && unsafe { WaitForSingleObject(lock, 0) } == 0x102 {
        return Err(tr!("Another Rustify My Windows change is still running. Try again when it has finished.").into());
    }
    let mut st = State::load();
    let mut seq = None;
    if plan.restore_point {
        log("Creating a System Restore point (this can take a minute)");
        let desc = plan.describe();
        let s = crate::restore::begin(&desc, plan.install.is_empty(), log)?;
        st.restore_points.push(RestorePoint { seq: s, time: state::unix_now(), desc });
        // saved now, so a failure below still leaves a way back
        let _ = st.save();
        seq = Some(s);
    }
    if plan.cldflt {
        crate::cldflt::repair(log);
    }
    // what an earlier uninstall left for deletion at the next restart may be coming back
    let mut back: Vec<String> = Plan::apps(&plan.install).chain(plan.plugins_add.iter().filter_map(|p| catalog::plugin_owner(p)).map(|(a, _)| a)).map(state::app_dir).collect();
    if !back.is_empty() {
        back.push(state::install_root());
        // only the apps being installed, and the installer's own copy
        let others: Vec<String> = APPS.iter().map(state::app_dir).filter(|d| !back.contains(d)).collect();
        cancel_pending_deletes(&back, &others);
    }
    let mut errors = Vec::new();
    for app in Plan::apps(&plan.remove) {
        if let Err(e) = remove_app(app, &mut st, log) {
            errors.push(e);
        }
    }
    for app in Plan::apps(&plan.install) {
        if let Err(e) = install_app(app, plan, &mut st, log) {
            log(&format!("  {}", e));
            errors.push(e);
        }
    }
    // plugin changes of apps that are installed and not being reinstalled
    for &id in plan.plugins_add.iter().chain(&plan.plugins_remove) {
        let Some((app, _)) = catalog::plugin_owner(id) else { continue };
        if plan.install.contains(&app.id) || plan.remove.contains(&app.id) || !std::path::Path::new(&state::app_exe(app)).exists() {
            continue;
        }
        if plan.plugins_remove.contains(&id) {
            remove_plugin(app, id, log);
        } else {
            install_plugin(app, id, log);
        }
    }
    register(&st, log);
    let saved = if st.apps.is_empty() && st.restore_points.is_empty() {
        let _ = std::fs::remove_file(format!(r"{}\state.ini", state::install_root()));
        remove_dir_or_later(&state::install_root());
        Ok(())
    } else {
        st.save()
    };
    if let Err(e) = saved {
        errors.push(tf!("Could not save the install state: {0}", e));
    }
    if let Some(s) = seq {
        crate::restore::end(s, false);
    }
    if let Some(target) = plan.rollback {
        log(&tf!("Restoring Windows to restore point {0} (Windows restarts)", target));
        if let Err(e) = crate::restore::roll_back(target) {
            errors.push(e);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

// ---- elevation --------------------------------------------------------------------------------

/// Run this exe elevated with `args` and wait. `poll` is called about five times a second while
/// waiting (to show the elevated side's progress). Returns the exit code.
pub fn run_self_elevated(args: &[String], mut poll: impl FnMut()) -> Result<u32, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
    let params = args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    let (exe_w, verb, params_w) = (wz(&exe), wz("runas"), wz(&params));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lpVerb = verb.as_ptr();
    info.lpFile = exe_w.as_ptr();
    info.lpParameters = params_w.as_ptr();
    info.nShow = SW_HIDE;
    if unsafe { ShellExecuteExW(&mut info) } == 0 || info.hProcess == 0 {
        return Err(tr!("Administrator permission was not granted.").into());
    }
    let mut code = 1u32;
    unsafe {
        while WaitForSingleObject(info.hProcess, 200) != 0 {
            poll();
        }
        poll();
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    Ok(code)
}

/// In the browser.
pub fn open_url(url: &str) {
    let (verb, file) = (wz("open"), wz(url));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.nShow = 1; // SW_SHOWNORMAL
    unsafe { ShellExecuteExW(&mut info) };
}

pub fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    // CommandLineToArgvW rules: backslashes before a quote are doubled
    let mut o = String::from("\"");
    let mut bs = 0;
    for c in a.chars() {
        match c {
            '\\' => bs += 1,
            '"' => {
                o.push_str(&"\\".repeat(bs * 2 + 1));
                o.push('"');
                bs = 0;
            }
            _ => {
                o.push_str(&"\\".repeat(bs));
                o.push(c);
                bs = 0;
            }
        }
    }
    o.push_str(&"\\".repeat(bs * 2));
    o.push('"');
    o
}

/// A log file the elevated side appends to and the caller reads back.
pub fn log_file() -> String {
    if crate::service::is_system() {
        // Windows' own folder for temporary files can be written by anybody
        let _ = std::fs::create_dir_all(crate::service::system_data());
        return format!(r"{}\change-{}.log", crate::service::system_data(), std::process::id());
    }
    format!(r"{}\rustify-my-windows-{}.log", std::env::temp_dir().display().to_string().trim_end_matches('\\'), std::process::id())
}

/// Reads the progress another process of ours writes to its log file.
pub struct Tail {
    file: String,
    seen: usize,
}
impl Tail {
    pub fn new(file: &str) -> Tail {
        Tail { file: file.to_string(), seen: 0 }
    }
    pub fn pump(&mut self, log: &mut dyn FnMut(&str)) {
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        // (a line without its end is still being written)
        let lines: Vec<&str> = text.split_inclusive('\n').filter(|l| l.ends_with('\n')).collect();
        for l in lines.iter().skip(self.seen).map(|l| l.trim_end()).filter(|l| !l.starts_with("ERROR: ")) {
            log(l);
        }
        self.seen = self.seen.max(lines.len());
    }
    /// The process ended: the last lines, and what went wrong.
    pub fn finish(mut self, log: &mut dyn FnMut(&str), code: i32) -> Result<(), String> {
        self.pump(log);
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        let _ = std::fs::remove_file(&self.file);
        match code {
            0 => Ok(()),
            c => Err(text.lines().rev().find_map(|l| l.strip_prefix("ERROR: ")).map(|s| s.replace(" | ", "\n")).unwrap_or_else(|| tf!("The installer exited with code {0}.", c))),
        }
    }
}

/// The whole change, from an unelevated (or elevated) process. `log` gets progress lines.
pub fn apply(plan: &Plan, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut plan = plan.clone();
    let need = crate::update::missing(&plan);
    if !need.is_empty() {
        let i = crate::update::check().map_err(|e| tf!("Could not read the releases on GitHub: {0}", e))?;
        if crate::update::compare(&i.version, env!("CARGO_PKG_VERSION")).is_gt() {
            // the newer installer knows how to set up what it brings
            return crate::update::run_newer(&i, &plan.to_args()[1..], log);
        }
        let (dir, digest) = crate::update::download(&need, &i, log)?;
        (plan.payload, plan.digest) = (Some(dir), Some(digest));
    }
    let plan = &plan;
    // it runs from the file that may be replaced or deleted
    crate::watch::stop();
    let r = change(plan, log);
    crate::watch::start();
    r
}

fn change(plan: &Plan, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    user_before(plan, log);
    let elevated = if is_elevated() {
        apply_elevated(plan, log)
    } else {
        let file = log_file();
        let _ = std::fs::remove_file(&file);
        let mut args = plan.to_args();
        args.push(format!("log={}", file));
        let mut tail = Tail::new(&file);
        match run_self_elevated(&args, || tail.pump(log)) {
            Ok(code) => tail.finish(log, code as i32),
            Err(e) => Err(e),
        }
    };
    let user = user_after(plan, log);
    elevated?;
    if !user {
        return Err(tr!("Some per-user setup steps failed (see the log).").into());
    }
    Ok(())
}

/// `--do`: a change asked for by the Updates page or by an older installer. The arguments of a plan,
/// and `update=all` or `update=<ids>` for the packages that have a newer version on GitHub.
pub fn run_args(args: &[String], log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut p = Plan::from_args(args)?;
    (p.payload, p.digest) = (None, None);
    if let Some(which) = args.iter().find_map(|a| a.strip_prefix("update=")).filter(|w| !w.is_empty()) {
        if crate::index::online().is_none() {
            crate::update::check()?;
        }
        for u in crate::update::pending().iter().filter(|u| which == "all" || which.split(',').any(|w| w == u.id)) {
            if let Some(a) = catalog::find(&u.id) {
                p.install.push(a.id);
                p.plugins_add.extend(moved_out(a));
            } else if let Some((_, plugin)) = catalog::plugin_owner(&u.id) {
                p.plugins_add.push(plugin);
            }
        }
    }
    p.installer = state::replaces_installed_installer();
    let apps = !(p.install.is_empty() && p.remove.is_empty() && p.plugins_add.is_empty() && p.plugins_remove.is_empty());
    if !args.iter().any(|a| a.starts_with("rp=")) {
        p.restore_point = apps && crate::update::setting("restore_point");
    }
    if p.is_empty() && p.rollback.is_none() {
        log("Everything is up to date.");
        return Ok(());
    }
    // (the installer alone changes nothing of Windows)
    p.restore_point &= apps;
    apply(&p, log)
}

/// Start the installed app with its `relaunch` arguments, as the signed-in user. From an
/// elevated process this would start it elevated, so it is left for the next sign-in.
pub fn relaunch(app: &AppDef) -> Result<(), String> {
    if is_elevated() {
        return Err(tf!("{0} starts at your next sign-in (this installer runs as administrator, and {0} must not).", app.name));
    }
    std::process::Command::new(state::app_exe(app)).args(app.relaunch).spawn().map(|_| ()).map_err(|e| tf!("Could not start {0}: {1}", app.name, e))
}

/// The taskbar and desktop on screen are Rusty Explorer's (its IPC window).
fn running_shell() -> HWND {
    unsafe { FindWindowW(wz("RustyExplorer_Ipc").as_ptr(), wz("Rusty Explorer Shell").as_ptr()) }
}

pub fn rusty_shell_running() -> bool {
    running_shell() != 0
}

/// After Rusty Explorer was uninstalled: close the copy still running as the desktop, and start
/// Windows Explorer in its place. Its own uninstall step already made that the sign-in shell.
pub fn back_to_windows_explorer() -> Result<(), String> {
    if is_elevated() {
        return Err(tr!("Windows Explorer comes back at your next sign-in (this installer runs as administrator, and the desktop must not).").into());
    }
    let ipc = running_shell();
    if ipc != 0 {
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(ipc, &mut pid);
            let p = OpenProcess(0x0010_0000 | 0x0001 /*SYNCHRONIZE | PROCESS_TERMINATE*/, 0, pid);
            // "another version takes over" (notify.rs in Rusty Explorer): it closes down without asking
            let text = wz("");
            let cds = COPYDATASTRUCT { dwData: 0xB5E3, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *const _ };
            let mut r = 0usize;
            SendMessageTimeoutW(ipc, 0x4A /*WM_COPYDATA*/, 0, &cds as *const _ as isize, 2 /*SMTO_ABORTIFHUNG*/, 3000, &mut r);
            if p != 0 {
                if WaitForSingleObject(p, 8000) != 0 {
                    // code 0: ended on purpose, its guardian must not bring it back
                    TerminateProcess(p, 0);
                    WaitForSingleObject(p, 3000);
                }
                CloseHandle(p);
            }
        }
    }
    // the helper Windows' own apps needed with Rusty Explorer holds the shell window: Explorer
    // would only open a folder while it runs
    end_in_session("ShellAppRuntime.exe");
    let exe = format!(r"{}\explorer.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
    std::process::Command::new(&exe).spawn().map(|_| ()).map_err(|e| tf!("Could not start Windows Explorer: {0}\n\nPress Ctrl+Shift+Esc, choose Run new task and run {1}, or sign out and in.", e, exe))
}

/// End this session's processes of that name.
fn end_in_session(name: &str) {
    unsafe {
        let mut mine = 0u32;
        ProcessIdToSessionId(std::process::id(), &mut mine);
        let snap = CreateToolhelp32Snapshot(2 /*TH32CS_SNAPPROCESS*/, 0);
        if snap == -1 {
            return;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        while more {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let mut session = u32::MAX;
            if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(name) && ProcessIdToSessionId(e.th32ProcessID, &mut session) != 0 && session == mine {
                let p = OpenProcess(0x0010_0000 | 0x0001, 0, e.th32ProcessID);
                if p != 0 {
                    TerminateProcess(p, 0);
                    WaitForSingleObject(p, 3000);
                    CloseHandle(p);
                }
            }
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
}

/// Open the installer in Program Files (after it was updated, or because it is newer).
pub fn open_installed_installer() -> bool {
    std::process::Command::new(state::installer_copy()).spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_args_round_trip() {
        let p = Plan { install: vec!["rusty-explorer"], remove: vec!["rusty-taskmanager"], reinstall: vec!["rusty-explorer"], plugins_add: vec!["onedrive", "google-drive"], plugins_remove: vec!["microsoft-calendar"], restore_point: true, installer: false, cldflt: true, rollback: Some(42), payload: Some(r"C:\u d\x".into()), digest: Some("ab".into()) };
        let args = p.to_args();
        assert_eq!(args[0], "--apply");
        assert_eq!(Plan::from_args(&args[1..]).unwrap(), p);
        let empty = Plan::from_args(&Plan::default().to_args()).unwrap();
        assert!(empty.is_empty() && !empty.restore_point);
    }

    #[test]
    fn descriptions() {
        let p = Plan { install: vec!["rusty-explorer", "rusty-camera"], reinstall: vec!["rusty-camera"], remove: vec!["rusty-taskmanager"], ..Default::default() };
        assert_eq!(p.describe(), "Rustify My Windows: install Rusty Explorer; reinstall Rusty Camera; remove Rusty Task Manager");
        assert_eq!(Plan { installer: true, ..Default::default() }.describe(), "Rustify My Windows: update the installer");
    }

    #[test]
    fn ids() {
        assert!(parse_ids("all").unwrap().len() >= APPS.iter().filter(|a| !a.experimental).count());
        assert_eq!(parse_ids(" Rusty-Explorer ,").unwrap(), vec!["rusty-explorer"]);
        assert!(parse_ids("nope").is_err());
        assert_eq!(parse_plugin_ids("OneDrive, none").unwrap(), vec!["onedrive"]);
        assert_eq!(parse_plugin_ids("all").unwrap().len(), APPS.iter().map(|a| a.plugins.len()).sum::<usize>());
        assert!(parse_plugin_ids("nope").is_err());
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("rp=1"), "rp=1");
        assert_eq!(quote(r"log=C:\a b\x.log"), r#""log=C:\a b\x.log""#);
        assert_eq!(quote(r"C:\dir\"), r"C:\dir\");
        assert_eq!(quote(r"C:\my dir\"), r#""C:\my dir\\""#);
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    fn write_exe_replaces() {
        let dir = std::env::temp_dir().join(format!("rmw-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.exe").display().to_string();
        write_exe(&p, b"one").unwrap();
        write_exe(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        // in use the way a running exe is: it can be renamed, not written
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _open = std::fs::OpenOptions::new().read(true).share_mode(1 | 4).open(&p).unwrap();
            write_exe(&p, b"three").unwrap();
        }
        assert_eq!(std::fs::read(&p).unwrap(), b"three");
        assert!(!std::path::Path::new(&format!("{}.new", p)).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
