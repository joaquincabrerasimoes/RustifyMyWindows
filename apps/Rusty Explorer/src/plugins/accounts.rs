//! Several accounts of one plugin (`multiple=yes` in plugin.ini): each account is a copy of the plugin
//! with an id of its own (`onedrive-sync`, `onedrive-sync~2`...), and so with its own process, settings,
//! secrets, data folder, calendars and switch. The first one is the plugin itself; the others are in the
//! config (`plugin_accounts`). `~` can't be in the id of a plugin, so nothing else is called like that.
//!
//! Folder settings (`type=folder`) of two accounts can't be the same nor one inside the other.
use super::manifest::{self, Kind, SettingDef, SettingType};
use super::{plugins, rescan, store, Plugin};
use crate::util::*;
use std::time::Duration;

/// "onedrive-sync~2" -> ("onedrive-sync", 2). The plugin itself is number 1.
pub fn split(id: &str) -> (&str, u32) {
    match id.split_once('~') {
        Some((base, n)) => (base, n.parse().unwrap_or(0)),
        None => (id, 1),
    }
}
/// Is it the id of an account that was added? (The config is a file anybody can edit.)
pub fn valid(id: &str) -> bool {
    let (base, n) = split(id);
    n >= 2 && manifest::valid_id(base) && id == format!("{base}~{n}")
}

/// Every plugin followed by its other accounts.
pub(super) fn expand(found: Vec<Plugin>) -> Vec<Plugin> {
    let mut added = crate::config::snapshot().plugin_accounts;
    added.sort_by_key(|id| split(id).1);
    let mut v = vec![];
    for mut p in found {
        p.account = store::value(&p.m.id, "account");
        let several = p.m.multiple && p.m.kind == Kind::Exe;
        let first = p.clone();
        v.push(p);
        for id in added.iter().filter(|id| several && split(id).0 == first.m.id) {
            let mut x = first.clone();
            x.m.id = id.clone();
            x.m.name = format!("{} {}", first.service, split(id).1);
            x.account = store::value(id, "account");
            v.push(x);
        }
    }
    v
}

/// Add an account to a plugin: its id. It is on, not signed in.
pub fn add(base: &str) -> Option<String> {
    let p = plugins().into_iter().find(|p| p.m.id == base && p.m.multiple && p.m.kind == Kind::Exe)?;
    let have = crate::config::snapshot().plugin_accounts;
    // never the number of one that left something behind
    let id = (2..100).map(|n| format!("{}~{n}", p.m.id)).find(|id| !have.contains(id) && !store::exists(id))?;
    let new = id.clone();
    crate::config::update(|c| c.plugin_accounts.push(new));
    // the user's own client ID is of the service, not of the account
    let m = manifest::Manifest { id: id.clone(), ..p.m.clone() };
    for d in m.settings.iter().filter(|d| d.key == "client_id" || d.key == "client_secret") {
        let v = store::setting(&p.m, &d.key);
        if !v.is_empty() {
            store::set_setting(&m, &d.key, &v);
        }
    }
    super::set_enabled(&id, true);
    Some(id)
}

/// Remove an added account with its settings, sign-in and calendars. What it synced stays on the disk.
/// Blocks until its processes let go of its files.
pub fn remove(id: &str) {
    if valid(id) {
        wipe(id);
    }
}
/// Everything that is kept for a plugin or an account, which has to be off or gone by now. Blocks. False: some of it is
/// still in use.
pub(super) fn wipe(id: &str) -> bool {
    let gone = id.to_string();
    crate::config::update(|c| {
        for l in [&mut c.plugin_accounts, &mut c.plugins_on, &mut c.plugins_off] {
            l.retain(|x| *x != gone);
        }
        c.cal_hidden.retain(|k| !k.starts_with(&format!("{gone}/")));
        if c.cal_default.starts_with(&format!("{gone}/")) {
            c.cal_default.clear();
        }
    });
    // stops it here; the other processes do the same when they read the config again
    super::sync();
    let dir = store::data_path(id);
    let mut whole = !path_exists(&dir);
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(500));
        // (first: it says which folder is taken)
        let _ = std::fs::remove_file(format!(r"{dir}\settings.json"));
        if std::fs::remove_dir_all(&dir).is_ok() || !path_exists(&dir) {
            whole = true;
            break;
        }
    }
    store::forget(id);
    crate::calendar::forget(id);
    rescan();
    whole
}

/// The other accounts of the same plugin.
fn others(p: &Plugin) -> Vec<Plugin> {
    plugins().into_iter().filter(|o| o.base() == p.base() && o.m.id != p.m.id).collect()
}
/// The other account of this plugin (`id`) that is signed in as `who`.
pub fn signed_in_twice(id: &str, who: &str) -> Option<Plugin> {
    let p = plugins().into_iter().find(|p| p.m.id == id)?;
    // from the file: the list may be a few seconds old
    others(&p).into_iter().find(|o| !who.is_empty() && store::value(&o.m.id, "account").eq_ignore_ascii_case(who))
}

// ------------------------------------------------------------------ folders

/// The path without links, short names and mapped letters, in lower case, also of a folder that isn't there yet.
fn real(path: &str) -> String {
    let mut have = std::path::PathBuf::from(path);
    let mut rest = vec![];
    loop {
        if let Ok(mut p) = std::fs::canonicalize(&have) {
            p.extend(rest.iter().rev());
            return p.display().to_string().trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
        }
        let Some(name) = have.file_name().map(|n| n.to_os_string()) else { break };
        rest.push(name);
        have.pop();
    }
    path.to_lowercase()
}
/// Both in lower case: `path` is `dir` or in it.
fn within(path: &str, dir: &str) -> bool {
    path == dir || path.strip_prefix(dir).is_some_and(|r| r.starts_with('\\'))
}

/// A folder the user chose for a setting of an account: its full path, or why it can't be that one.
pub fn check_folder(p: &Plugin, key: &str, text: &str) -> Result<String, String> {
    let full = expand_env(&text.trim().trim_matches('"').replace('/', "\\")).trim_end_matches('\\').to_string();
    let b = full.as_bytes();
    if b.len() <= 3 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" || full[3..].split('\\').any(|n| n.trim_matches('.').is_empty() || n.contains(['<', '>', ':', '"', '|', '?', '*'])) {
        return Err("Choose a folder with its full path, like C:\\Users\\you\\OneDrive. It can't be a whole drive.".into());
    }
    if path_exists(&full) && !is_dir(&full) {
        return Err(tf!("{0} is a file, not a folder.", full));
    }
    let mine = real(&full);
    for v in ["USERPROFILE", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "LOCALAPPDATA", "APPDATA"] {
        let Ok(d) = std::env::var(v) else { continue };
        let d = real(&d);
        // the user's own folders are in the profile
        if within(&d, &mine) || (v != "USERPROFILE" && within(&mine, &d)) {
            return Err(tf!("{0} has files of Windows or of your whole account. Choose a folder of its own.", full));
        }
    }
    for o in others(p) {
        let theirs = store::value(&o.m.id, key);
        if theirs.trim().is_empty() {
            continue;
        }
        let theirs = expand_env(theirs.trim()).trim_end_matches('\\').to_string();
        let other = real(&theirs);
        let why = if mine == other {
            tf!("{0} is already the folder of {1}.", full, o.title())
        } else if within(&mine, &other) {
            tf!("{0} is inside {1}, the folder of {2}.", full, theirs, o.title())
        } else if within(&other, &mine) {
            tf!("{0}, the folder of {1}, is inside {2}.", theirs, o.title(), full)
        } else {
            continue;
        };
        return Err(tf!("{0}\n\nEach account needs a folder of its own, outside of the others.", why));
    }
    Ok(full)
}
pub fn has_files(dir: &str) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some())
}
/// A folder to propose: the one of plugin.ini, or the first of "Name 2", "Name 3"... that is free.
pub fn suggest(p: &Plugin, d: &SettingDef) -> String {
    let first = expand_env(&d.suggest);
    if first.is_empty() {
        return first;
    }
    let free = (1..100).map(|n| if n == 1 { first.clone() } else { format!("{first} {n}") }).find(|f| !has_files(f) && check_folder(p, &d.key, f).is_ok());
    free.unwrap_or(first)
}
/// The folders to ask for before the button `key` does its work, because there is none yet.
pub fn to_ask<'a>(p: &'a Plugin, key: &str) -> Vec<&'a SettingDef> {
    p.m.settings.iter().filter(|s| s.ty == SettingType::Folder && s.ask == key && store::value(&p.m.id, &s.key).trim().is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_folders() {
        assert_eq!(split("onedrive-sync"), ("onedrive-sync", 1));
        assert_eq!(split("onedrive-sync~3"), ("onedrive-sync", 3));
        assert!(valid("a~2") && !valid("a") && !valid("a~1") && !valid("a~02") && !valid("../a~2"));
        assert!(within(r"c:\a\b", r"c:\a") && within(r"c:\a", r"c:\a") && !within(r"c:\ab", r"c:\a"));
    }
}
