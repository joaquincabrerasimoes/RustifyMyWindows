//! Updates from GitHub releases.
//!
//! The release workflow (.github/workflows/build.yml) publishes every app on its own: a release
//! tagged `<id>-v<version>` (`rusty-explorer-v0.1.0-alpha`) with `<exe>` and its `.pdb`, and the
//! installer as `rustify-my-windows-v<version>`. Pre-release versions (alpha, beta) count: they
//! are compared by semver rules.
//!
//! An update downloads the new executables to `%LOCALAPPDATA%\RustifyMyWindows\updates` and
//! installs them through the usual elevated step (`--apply ... payload=<folder>`), restore point
//! included. When the installer itself has a newer release, the new installer runs that step,
//! so it also replaces the copy in Program Files.
//!
//! Before the repository is public the API needs a token: `RMW_GITHUB_TOKEN` (or `GITHUB_TOKEN`).

use crate::catalog::{self, APPS};
use crate::json::{self, Json};
use crate::state::State;
use std::cmp::Ordering;

pub const REPO: &str = "joaquincabrerasimoes/RustifyMyWindows";
/// Release tag prefix of the installer itself.
pub const INSTALLER_ID: &str = "rustify-my-windows";

// ---- versions --------------------------------------------------------------------------------

/// Semver precedence: 0.1.0-alpha < 0.1.0-alpha.2 < 0.1.0-beta < 0.1.0. Build metadata (+...)
/// is ignored; unparsable parts count as 0.
pub fn compare(a: &str, b: &str) -> Ordering {
    let split = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        let v = v.split('+').next().unwrap_or("");
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (v, None),
        };
        let nums: Vec<u64> = core.split('.').map(|n| n.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(3).collect();
        (nums, pre.map(|p| p.split('.').map(str::to_string).collect::<Vec<_>>()))
    };
    let (an, ap) = split(a);
    let (bn, bp) = split(b);
    an.cmp(&bn).then_with(|| match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => {
            for (p, q) in x.iter().zip(y.iter()) {
                let o = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => p.cmp(q),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            x.len().cmp(&y.len())
        }
    })
}

/// "alpha", "beta", "rc" (for a label next to a version), or "".
pub fn stage(version: &str) -> &str {
    version.split_once('-').map(|(_, p)| p.split('.').next().unwrap_or(p)).unwrap_or("")
}

// ---- releases --------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub api_url: String,
    /// "sha256:<hex>" as GitHub computed it; empty for old uploads.
    pub digest: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub assets: Vec<Asset>,
}

impl Release {
    fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug)]
pub struct Update {
    /// App id, or INSTALLER_ID.
    pub id: String,
    pub name: String,
    /// Installed version.
    pub from: String,
    pub to: String,
    pub exe: String,
    pub release: Release,
}

fn token() -> Option<String> {
    ["RMW_GITHUB_TOKEN", "GITHUB_TOKEN"].iter().find_map(|v| std::env::var(v).ok()).filter(|t| !t.trim().is_empty())
}

fn api_headers() -> Vec<String> {
    let mut h = vec!["Accept: application/vnd.github+json".to_string(), "X-GitHub-Api-Version: 2022-11-28".to_string()];
    if let Some(t) = token() {
        h.push(format!("Authorization: Bearer {}", t.trim()));
    }
    h
}

/// The newest release per tag prefix (`<id>-v`), drafts left out.
pub fn parse_releases(j: &Json) -> Vec<(String, Release)> {
    let mut best: Vec<(String, Release)> = Vec::new();
    for r in j.arr() {
        if r.bool("draft") {
            continue;
        }
        let Some(tag) = r.str("tag_name") else { continue };
        let Some(i) = tag.rfind("-v") else { continue };
        let (id, version) = (tag[..i].to_string(), tag[i + 2..].to_string());
        let assets = r
            .get("assets")
            .map(|a| a.arr())
            .unwrap_or(&[])
            .iter()
            .filter_map(|a| Some(Asset { name: a.str("name")?.to_string(), url: a.str("browser_download_url")?.to_string(), api_url: a.str("url").unwrap_or("").to_string(), digest: a.str("digest").unwrap_or("").to_string() }))
            .collect();
        let rel = Release { version, assets };
        match best.iter_mut().find(|(i, _)| *i == id) {
            Some(b) if compare(&rel.version, &b.1.version) == Ordering::Greater => b.1 = rel,
            Some(_) => {}
            None => best.push((id, rel)),
        }
    }
    best
}

pub fn latest_releases() -> Result<Vec<(String, Release)>, String> {
    let body = crate::http::get(&format!("https://api.github.com/repos/{}/releases?per_page=100", REPO), &api_headers()).map_err(|e| {
        if e.contains("HTTP 404") && token().is_none() {
            "the releases are not public yet (set RMW_GITHUB_TOKEN to check a private repository)".to_string()
        } else {
            e
        }
    })?;
    let j = json::parse(&String::from_utf8_lossy(&body))?;
    Ok(parse_releases(&j))
}

/// What has a newer release than what is installed (and the installer, when it is newer than
/// this one).
pub fn check() -> Result<Vec<Update>, String> {
    let latest = latest_releases()?;
    Ok(find_updates(&latest, &State::load(), env!("CARGO_PKG_VERSION")))
}

pub fn find_updates(latest: &[(String, Release)], st: &State, installer_version: &str) -> Vec<Update> {
    let mut out = Vec::new();
    let newer = |id: &str, have: &str, exe: &str| latest.iter().find(|(i, r)| i == id && compare(&r.version, have) == Ordering::Greater && r.asset(exe).is_some()).map(|(_, r)| r.clone());
    for app in APPS {
        let Some(have) = st.version_of(app.id) else { continue };
        if let Some(r) = newer(app.id, have, app.exe) {
            out.push(Update { id: app.id.into(), name: app.name.into(), from: have.into(), to: r.version.clone(), exe: app.exe.into(), release: r });
        }
    }
    if let Some(r) = newer(INSTALLER_ID, installer_version, crate::state::INSTALLER_EXE) {
        out.push(Update { id: INSTALLER_ID.into(), name: crate::state::PRODUCT.into(), from: installer_version.into(), to: r.version.clone(), exe: crate::state::INSTALLER_EXE.into(), release: r });
    }
    out
}

fn sha256(d: &[u8]) -> Option<String> {
    let mut h = [0u8; 32];
    let r = unsafe { crate::ffi::BCryptHash(0x41, std::ptr::null(), 0, d.as_ptr(), d.len() as u32, h.as_mut_ptr(), 32) };
    (r == 0).then(|| h.iter().map(|b| format!("{:02x}", b)).collect())
}

/// Download a release file and check it against the SHA-256 GitHub lists for it.
fn download(a: &Asset) -> Result<Vec<u8>, String> {
    let data = fetch(a)?;
    if let Some(want) = a.digest.strip_prefix("sha256:") {
        if sha256(&data).is_some_and(|have| !have.eq_ignore_ascii_case(want)) {
            return Err(format!("The downloaded {} is damaged (its checksum is wrong). Nothing was changed; try again.", a.name));
        }
    }
    Ok(data)
}

fn fetch(a: &Asset) -> Result<Vec<u8>, String> {
    match token() {
        // private repository: the API asset URL with the token
        Some(t) if !a.api_url.is_empty() => crate::http::get(&a.api_url, &[format!("Authorization: Bearer {}", t.trim()), "Accept: application/octet-stream".into()]),
        _ => crate::http::get(&a.url, &[]),
    }
}

pub fn updates_dir() -> String {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| std::env::temp_dir().display().to_string());
    format!(r"{}\RustifyMyWindows\updates", base.trim_end_matches('\\'))
}

/// Download every update. Returns (payload folder for `--apply payload=`, path of a newer
/// installer when there is one).
pub fn download_all(updates: &[Update], log: &mut dyn FnMut(&str)) -> Result<(String, Option<String>), String> {
    let root = updates_dir();
    let _ = std::fs::remove_dir_all(&root);
    let dir = format!(r"{}\{}", root, crate::state::unix_now());
    let mut installer = None;
    for u in updates {
        log(&format!("Downloading {} {}", u.name, u.to));
        let a = u.release.asset(&u.exe).ok_or_else(|| format!("The {} release has no {}", u.to, u.exe))?;
        let data = download(a)?;
        if !data.starts_with(b"MZ") {
            return Err(format!("The downloaded {} is not a Windows program.", u.exe));
        }
        let folder = format!(r"{}\{}", dir, u.id);
        std::fs::create_dir_all(&folder).map_err(|e| format!("Could not create {}: {}", folder, e))?;
        let path = format!(r"{}\{}", folder, u.exe);
        std::fs::write(&path, &data).map_err(|e| format!("Could not save {}: {}", path, e))?;
        std::fs::write(format!(r"{}\version", folder), &u.to).map_err(|e| e.to_string())?;
        if u.id == INSTALLER_ID {
            installer = Some(path);
            continue;
        }
        // symbols are optional: crash logs only read better with them
        let pdb = catalog::pdb_name(&u.exe);
        if let Some(a) = u.release.asset(&pdb) {
            match download(a) {
                Ok(d) => {
                    let _ = std::fs::write(format!(r"{}\{}", folder, pdb), d);
                }
                Err(e) => log(&format!("  symbols not downloaded: {}", e)),
            }
        }
    }
    Ok((dir, installer))
}

/// Download and install `updates`, with one administrator prompt.
pub fn install(updates: &[Update], restore_point: bool, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let (dir, installer) = download_all(updates, log)?;
    if let Some(new) = installer.as_deref().filter(|_| updates.len() == 1 && crate::state::installed_installer().is_none()) {
        // nothing is installed yet: just go on in the new installer
        return std::process::Command::new(new).spawn().map(|_| ()).map_err(|e| format!("Could not open the new installer: {}", e));
    }
    let plan = crate::ops::Plan {
        install: updates.iter().filter_map(|u| catalog::find(&u.id)).map(|a| a.id).collect(),
        remove: vec![],
        restore_point: restore_point && updates.iter().any(|u| u.id != INSTALLER_ID),
        rollback: None,
        payload: Some(dir),
        runner: installer,
        // an updated app keeps the plugins it has
        ..Default::default()
    };
    crate::ops::apply(&plan, log)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_order() {
        let v = ["0.1.0-alpha", "0.1.0-alpha.2", "0.1.0-alpha.10", "0.1.0-beta", "0.1.0-rc.1", "0.1.0", "0.1.1", "0.5.0-beta", "0.10.0"];
        for w in v.windows(2) {
            assert_eq!(compare(w[0], w[1]), Ordering::Less, "{} < {}", w[0], w[1]);
            assert_eq!(compare(w[1], w[0]), Ordering::Greater);
        }
        assert_eq!(compare("v1.2.3", "1.2.3+build5"), Ordering::Equal);
        assert_eq!(stage("0.5.0-beta"), "beta");
        assert_eq!(stage("0.1.0-alpha.3"), "alpha");
        assert_eq!(stage("1.0.0"), "");
    }

    #[test]
    fn checksum() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn picks_newest_release_per_app() {
        let j = json::parse(
            r#"[
            {"tag_name":"rusty-explorer-v0.1.0-alpha","draft":false,"assets":[{"name":"rusty-explorer.exe","browser_download_url":"https://x/a","url":"https://api/a"}]},
            {"tag_name":"rusty-explorer-v0.1.1-alpha","draft":false,"assets":[{"name":"rusty-explorer.exe","browser_download_url":"https://x/b","url":"https://api/b"}]},
            {"tag_name":"rusty-explorer-v0.2.0","draft":true,"assets":[]},
            {"tag_name":"rusty-taskmanager-v0.5.0-beta","draft":false,"assets":[{"name":"rusty-taskmanager.exe","browser_download_url":"https://x/c","url":""}]},
            {"tag_name":"rustify-my-windows-v0.6.0-beta","draft":false,"assets":[{"name":"rustify-my-windows.exe","browser_download_url":"https://x/d","url":""}]},
            {"tag_name":"unrelated","draft":false,"assets":[]}
        ]"#,
        )
        .unwrap();
        let latest = parse_releases(&j);
        let mut st = State::default();
        st.set_app("rusty-explorer", "0.1.0-alpha");
        st.set_app("rusty-taskmanager", "0.5.0-beta");
        let u = find_updates(&latest, &st, "0.5.0-beta");
        let ids: Vec<(&str, &str)> = u.iter().map(|u| (u.id.as_str(), u.to.as_str())).collect();
        assert_eq!(ids, vec![("rusty-explorer", "0.1.1-alpha"), (INSTALLER_ID, "0.6.0-beta")]);
        assert_eq!(u[0].release.asset("rusty-explorer.exe").unwrap().url, "https://x/b");
        // nothing installed: only the installer can update
        assert_eq!(find_updates(&latest, &State::default(), "0.6.0-beta").len(), 0);
    }
}
