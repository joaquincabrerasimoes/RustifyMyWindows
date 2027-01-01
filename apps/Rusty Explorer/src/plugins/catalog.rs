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

/// A plugin and the accounts that were added to it.
pub fn family(id: &str) -> Vec<String> {
    super::plugins().into_iter().filter(|p| p.base() == id).map(|p| p.m.id).collect()
}
/// Stop these everywhere, so that their files can go. What comes back says which were on: for `start`.
pub fn stop(ids: &[String]) -> Vec<String> {
    let on: Vec<String> = super::plugins().iter().filter(|p| ids.contains(&p.m.id) && super::is_enabled(p)).map(|p| p.m.id.clone()).collect();
    crate::config::update(|c| {
        c.plugins_on.retain(|x| !ids.contains(x));
        c.plugins_off.retain(|x| !ids.contains(x));
        c.plugins_off.extend(ids.iter().cloned());
    });
    super::sync();
    // they have some time to end by themselves
    std::thread::sleep(std::time::Duration::from_millis(2500));
    on
}
/// As if they had never been turned off: they are on the next time they are installed, if they were (`on`).
pub fn start(ids: &[String], on: &[String]) {
    crate::config::update(|c| {
        c.plugins_off.retain(|x| !ids.contains(x) || !on.contains(x));
        c.plugins_on.extend(on.iter().cloned());
    });
    super::sync();
}
/// Delete the settings, sign-ins and files of these, which are gone. False: some are still in use.
pub fn wipe(ids: &[String]) -> bool {
    ids.iter().fold(true, |ok, id| super::accounts::wipe(id) && ok)
}

/// Delete the files of a plugin of the user's folder; what is kept for it stays.
pub fn remove(id: &str) {
    for d in folders(id) {
        if std::fs::remove_dir_all(&d).is_err() {
            mark_removed(&d);
        }
    }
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
