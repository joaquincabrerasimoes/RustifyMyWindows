//! The plugins in this user's folder (`%LOCALAPPDATA%\RustyExplorer\plugins\<folder>`): removing them. The official
//! ones come with the installer, which also updates them (Control Panel > Rustify My Windows > Updates). A DLL in
//! use by a running Rusty Explorer can't be deleted until it exits.
use super::manifest;

/// Marker in a plugin folder: delete it at the next start.
const REMOVE_MARK: &str = ".remove";

/// Folders of `id` in the user plugin folder: deleted, or marked for deletion.
fn remove_folders(id: &str) {
    let Ok(rd) = std::fs::read_dir(super::user_dir()) else { return };
    for e in rd.flatten() {
        let path = e.path().display().to_string();
        if !e.path().is_dir() {
            continue;
        }
        let ini = std::fs::read_to_string(format!(r"{path}\plugin.ini")).ok().and_then(|t| manifest::parse(&t).ok());
        if ini.is_some_and(|m| m.id == id) && std::fs::remove_dir_all(&path).is_err() {
            let _ = std::fs::write(format!(r"{path}\{REMOVE_MARK}"), "");
        }
    }
}

/// Remove a user-installed plugin (its settings and secrets too).
pub fn remove(id: &str) {
    super::set_enabled(id, false);
    let accounts: Vec<String> = super::plugins().into_iter().filter(|p| p.base() == id && p.m.id != id).map(|p| p.m.id).collect();
    accounts.iter().for_each(|a| super::accounts::remove(a));
    remove_folders(id);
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
