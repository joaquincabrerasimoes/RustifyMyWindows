//! Plugins published on GitHub: listing, installing, updating and removing them for this user.
//!
//! Each plugin has its own GitHub release, tagged `plugin-<id>-v<version>`, whose assets are the
//! plugin's files (its `plugin.ini`, entry exe/dll and anything else it needs). Installing
//! downloads every asset into `%LOCALAPPDATA%\RustyExplorer\plugins\<id>-<version>\`; the newest
//! folder of an id wins, older ones are deleted when nothing has them loaded (a DLL in use by a
//! running Rusty Explorer can't be deleted until it exits).
use super::manifest::{self, Manifest};
use crate::json::{self, Json};

pub const REPO: &str = "joaquincabrerasimoes/RustifyMyWindows";
const TAG_PREFIX: &str = "plugin-";
/// Marker in a plugin folder: delete it at the next start.
const REMOVE_MARK: &str = ".remove";

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub api_url: String,
}

#[derive(Clone, Debug)]
pub struct Available {
    pub id: String,
    pub version: String,
    pub manifest: Option<Manifest>,
    pub assets: Vec<Asset>,
}

fn token() -> Option<String> {
    std::env::var("RMW_GITHUB_TOKEN").ok().or_else(|| std::env::var("GITHUB_TOKEN").ok()).filter(|t| !t.trim().is_empty())
}

fn api_headers() -> Vec<String> {
    let mut h = vec!["Accept: application/vnd.github+json".to_string(), "X-GitHub-Api-Version: 2022-11-28".to_string()];
    if let Some(t) = token() {
        h.push(format!("Authorization: Bearer {}", t.trim()));
    }
    h
}

fn download(a: &Asset) -> Result<Vec<u8>, String> {
    match token() {
        Some(t) if !a.api_url.is_empty() => crate::http::get(&a.api_url, &[format!("Authorization: Bearer {}", t.trim()), "Accept: application/octet-stream".into()]),
        _ => crate::http::get(&a.url, &[]),
    }
}

/// `plugin-google-calendar-v0.1.0` -> (google-calendar, 0.1.0)
pub(crate) fn parse_tag(tag: &str) -> Option<(String, String)> {
    let rest = tag.strip_prefix(TAG_PREFIX)?;
    let i = rest.rfind("-v")?;
    let (id, v) = (&rest[..i], &rest[i + 2..]);
    (manifest::valid_id(id) && !v.is_empty()).then(|| (id.to_string(), v.to_string()))
}

/// The newest release of every plugin (drafts skipped).
pub(crate) fn newest(releases: &Json) -> Vec<Available> {
    let mut best: Vec<Available> = vec![];
    for r in releases.arr() {
        if r.bool("draft") {
            continue;
        }
        let Some((id, version)) = r.str("tag_name").and_then(parse_tag) else { continue };
        let assets = r
            .at("assets")
            .arr()
            .iter()
            .filter_map(|a| Some(Asset { name: a.str("name")?.to_string(), url: a.str("browser_download_url")?.to_string(), api_url: a.str("url").unwrap_or("").to_string() }))
            .collect();
        let a = Available { id: id.clone(), version, manifest: None, assets };
        match best.iter_mut().find(|b| b.id == id) {
            Some(b) if manifest::version_cmp(&a.version, &b.version) == std::cmp::Ordering::Greater => *b = a,
            Some(_) => {}
            None => best.push(a),
        }
    }
    best
}

/// What can be installed (with each plugin's manifest read from its release). Blocking.
pub fn list() -> Result<Vec<Available>, String> {
    let body = crate::http::get(&format!("https://api.github.com/repos/{REPO}/releases?per_page=100"), &api_headers()).map_err(|e| {
        if e.contains("HTTP 404") && token().is_none() {
            "the plugin releases are not public yet (set RMW_GITHUB_TOKEN to read a private repository)".to_string()
        } else {
            e
        }
    })?;
    let mut v = newest(&json::parse(&String::from_utf8_lossy(&body))?);
    for a in &mut v {
        if let Some(ini) = a.assets.iter().find(|x| x.name.eq_ignore_ascii_case("plugin.ini")) {
            a.manifest = download(ini).ok().and_then(|b| manifest::parse(&String::from_utf8_lossy(&b)).ok());
        }
    }
    v.retain(|a| a.manifest.as_ref().is_some_and(|m| m.id == a.id));
    Ok(v)
}

/// Download and install (or update) a plugin for this user. Blocking.
pub fn install(a: &Available) -> Result<(), String> {
    let base = super::user_dir();
    let dir = format!(r"{base}\{}-{}", a.id, a.version);
    let tmp = format!("{dir}.download");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{tmp}: {e}"))?;
    for asset in &a.assets {
        if asset.name.contains(['/', '\\', ':']) || asset.name.starts_with('.') {
            continue;
        }
        let data = download(asset)?;
        std::fs::write(format!(r"{tmp}\{}", asset.name), data).map_err(|e| format!("{}: {e}", asset.name))?;
    }
    let m = manifest::parse(&std::fs::read_to_string(format!(r"{tmp}\plugin.ini")).map_err(|_| "the release has no plugin.ini".to_string())?)?;
    if m.id != a.id {
        return Err(format!("the release's plugin.ini is for '{}'", m.id));
    }
    if !std::path::Path::new(&format!(r"{tmp}\{}", m.entry)).is_file() {
        return Err(format!("the release has no {}", m.entry));
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).map_err(|e| format!("{dir}: {e}"))?;
    info!("plugin {} {} installed in {dir}", a.id, a.version);
    // older versions go now if they can, else at the next start
    remove_folders(&a.id, Some(&dir));
    super::rescan();
    Ok(())
}

/// Folders of `id` in the user plugin folder, except `keep`: deleted, or marked for deletion.
fn remove_folders(id: &str, keep: Option<&str>) {
    let Ok(rd) = std::fs::read_dir(super::user_dir()) else { return };
    for e in rd.flatten() {
        let path = e.path().display().to_string();
        if Some(path.as_str()) == keep || !e.path().is_dir() {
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
    remove_folders(id, None);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_tags() {
        assert_eq!(parse_tag("plugin-google-calendar-v0.1.0"), Some(("google-calendar".into(), "0.1.0".into())));
        assert_eq!(parse_tag("plugin-onedrive-v1.2.0-beta"), Some(("onedrive".into(), "1.2.0-beta".into())));
        assert_eq!(parse_tag("rusty-explorer-v0.2.0-alpha"), None);
        let j = json::parse(
            r#"[{"tag_name":"plugin-a-v0.1.0","assets":[]},{"tag_name":"plugin-a-v0.2.0","assets":[{"name":"plugin.ini","browser_download_url":"u","url":"x"}]},
               {"tag_name":"plugin-b-v1.0.0","draft":true,"assets":[]},{"tag_name":"rusty-explorer-v1.0.0","assets":[]}]"#,
        )
        .unwrap();
        let v = newest(&j);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].version, "0.2.0");
        assert_eq!(v[0].assets[0].name, "plugin.ini");
    }
}
