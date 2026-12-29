//! The plugins in this user's folder (`%LOCALAPPDATA%\RustyExplorer\plugins\<folder>`): removing them. The official
//! ones come with the installer, which also updates them; repos.rs installs and updates the others. A DLL in
//! use by a running Rusty Explorer can't be deleted until it exits.
use super::manifest;

/// Marker in a plugin folder: delete it at the next start.
const REMOVE_MARK: &str = ".remove";

/// The folders of `id` in the user plugin folder: one for each version there.
pub fn folders(id: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(super::user_dir()) else { return vec![] };
    rd.flatten()
        .map(|e| e.path().display().to_string())
        .filter(|d| std::fs::read_to_string(format!(r"{d}\plugin.ini")).ok().and_then(|t| manifest::parse(&t).ok()).is_some_and(|m| m.id.eq_ignore_ascii_case(id)))
        .collect()
}
/// Not a plugin any more; deleted at the next start.
pub fn mark_removed(dir: &str) {
    let _ = std::fs::write(format!(r"{dir}\{REMOVE_MARK}"), "");
}

/// Remove a user-installed plugin (its settings and secrets too).
pub fn remove(id: &str) {
    super::set_enabled(id, false);
    let accounts: Vec<String> = super::plugins().into_iter().filter(|p| p.base() == id && p.m.id != id).map(|p| p.m.id).collect();
    accounts.iter().for_each(|a| super::accounts::remove(a));
    for d in folders(id) {
        if std::fs::remove_dir_all(&d).is_err() {
            mark_removed(&d);
        }
    }
    super::store::forget(id);
    super::rescan();
}

/// At start: delete folders marked for removal.
pub fn cleanup() {
    let Ok(rd) = std::fs::read_dir(super::user_dir()) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.join(REMOVE_MARK).is_file() || p.extension().is_some_and(|x| x == "download") {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

/// A folder marked for removal is not a plugin anymore.
pub fn marked_removed(dir: &str) -> bool {
    std::path::Path::new(&format!(r"{dir}\{REMOVE_MARK}")).is_file()
}
