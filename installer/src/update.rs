//! Updates from GitHub.
//!
//! A release (`rustify-my-windows-v<version>`, made by .github/workflows/build.yml) has the whole
//! installer, every app and plugin as a file of its own, and their index (`index.rs`). What is
//! installed is compared with the newest index, and only what changed is downloaded, to
//! `%LOCALAPPDATA%\RustifyMyWindows\updates`. It is installed through the usual elevated step
//! (`--apply .. payload=<folder> digest=<checksum of the index>`), which checks every file again:
//! that folder can be written without administrator rights.
//!
//! When the release has a newer installer, that one is downloaded first and does the rest, as it
//! knows the apps that are new and how to set them up.

use crate::catalog::{self, APPS};
use crate::index::{self, sha256, Index, Kind, MANAGER};
use crate::json;
use crate::state::State;
use std::cmp::Ordering;
use std::sync::Arc;

pub const REPO: &str = "joaquincabrerasimoes/RustifyMyWindows";
const TAG: &str = "rustify-my-windows-v";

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

// ---- what there is ---------------------------------------------------------------------------

/// A file of a release: address and "sha256:<hex>" as GitHub computed it.
struct Asset {
    url: String,
    digest: String,
}

/// The newest release with an index: its version, the index, and the changelog.
fn newest(releases: &json::Json) -> Option<(String, Asset, Option<Asset>)> {
    let mut best: Option<(String, Asset, Option<Asset>)> = None;
    for r in releases.arr().iter().filter(|r| !r.bool("draft")) {
        let Some(version) = r.str("tag_name").and_then(|t| t.strip_prefix(TAG)) else { continue };
        let asset = |name: &str| r.at("assets").arr().iter().find(|a| a.str("name") == Some(name)).and_then(|a| Some(Asset { url: a.str("browser_download_url")?.into(), digest: a.str("digest").unwrap_or("").into() }));
        // (releases from before the index are only the installer)
        let Some(i) = asset("packages.json") else { continue };
        if best.as_ref().is_none_or(|b| compare(version, &b.0).is_gt()) {
            best = Some((version.to_string(), i, asset("CHANGELOG.md")));
        }
    }
    best
}

fn fetch(a: &Asset) -> Result<Vec<u8>, String> {
    let d = crate::http::get(&a.url, &[])?;
    match a.digest.strip_prefix("sha256:") {
        Some(want) if !sha256(&d).eq_ignore_ascii_case(want) => Err(tr!("a download was damaged; try again").into()),
        _ => Ok(d),
    }
}

/// Read the newest index from GitHub, and keep it.
pub fn check() -> Result<Arc<Index>, String> {
    let headers = ["Accept: application/vnd.github+json".to_string(), "X-GitHub-Api-Version: 2022-11-28".to_string()];
    let body = crate::http::get(&format!("https://api.github.com/repos/{REPO}/releases?per_page=30"), &headers)?;
    let (version, file, log) = newest(&json::parse(&String::from_utf8_lossy(&body))?).ok_or(tr!("no release has a list of packages yet"))?;
    let i = Index::parse(&String::from_utf8_lossy(&fetch(&file)?))?;
    if i.version != version {
        return Err(tr!("the list of packages is of another release").into());
    }
    // for the Changelog page, which also shows what is new in a version not installed yet
    if let Some(d) = log.and_then(|l| fetch(&l).ok()) {
        let _ = std::fs::create_dir_all(index::data_dir());
        let _ = std::fs::write(format!(r"{}\CHANGELOG.md", index::data_dir()), d);
    }
    Ok(index::keep(i))
}

#[derive(Clone, Debug)]
pub struct Update {
    /// Of the package.
    pub id: String,
    pub name: String,
    /// Installed version.
    pub from: String,
    pub to: String,
}

/// The installed version of a package.
pub fn installed(id: &str, st: &State) -> Option<String> {
    if id == MANAGER {
        return crate::state::installed_installer();
    }
    if let Some((app, p)) = catalog::plugin_owner(id) {
        st.version_of(app.id)?;
        let ini = std::fs::read(format!(r"{}\plugins\{}\plugin.ini", crate::state::app_dir(app), p)).ok()?;
        return Some(catalog::ini_field(&String::from_utf8_lossy(&ini), "version"));
    }
    st.version_of(id).map(str::to_string)
}

/// What is installed in an older version than the one in the index.
pub fn updates(i: &Index, have: &dyn Fn(&str) -> Option<String>) -> Vec<Update> {
    i.packages
        .iter()
        .filter_map(|p| {
            let from = have(&p.id)?;
            compare(&p.version, &from).is_gt().then(|| Update { id: p.id.clone(), name: p.name.clone(), from, to: p.version.clone() })
        })
        .collect()
}

/// The updates in the index that was read last.
pub fn pending() -> Vec<Update> {
    let st = State::load();
    index::online().map(|i| updates(&i, &|id| installed(id, &st))).unwrap_or_default()
}

// ---- downloading -----------------------------------------------------------------------------

/// Download these packages, each to a folder of its own. Returns the folder and the checksum of the
/// index in it, for `--apply payload=.. digest=..`.
pub fn download(ids: &[&str], i: &Index, log: &mut dyn FnMut(&str)) -> Result<(String, String), String> {
    let root = format!(r"{}\updates", index::data_dir());
    // the ones before, except the one this program runs from
    let me = std::env::current_exe().map(|p| p.display().to_string().to_lowercase()).unwrap_or_default();
    for d in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let path = d.path().display().to_string();
        if !me.starts_with(&format!(r"{}\", path.to_lowercase())) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
    let dir = format!(r"{root}\{}-{}", crate::state::unix_now(), std::process::id());
    for id in ids {
        let p = i.find(id).ok_or_else(|| tf!("{0} is not in the release on GitHub.", id))?;
        let folder = format!(r"{dir}\{}", p.id);
        std::fs::create_dir_all(&folder).map_err(|e| tf!("Could not create {0}: {1}", folder, e))?;
        let mb = p.files.iter().map(|f| f.size).sum::<u64>() as f64 / 1048576.0;
        log(&tf!("Downloading {0} {1} ({2} MB)", p.name, p.version, format!("{:.1}", mb)));
        for f in &p.files {
            let got = crate::http::get(&format!("https://github.com/{REPO}/releases/download/{TAG}{}/{}", i.version, f.asset), &[]).and_then(|d| if sha256(&d) == f.sha256 { Ok(d) } else { Err(tf!("The downloaded {0} is damaged (its checksum is wrong). Nothing was changed; try again.", f.asset)) });
            match got {
                Ok(d) => std::fs::write(format!(r"{folder}\{}", f.path), d).map_err(|e| tf!("Could not save {0}: {1}", f.path, e))?,
                // symbols are optional: crash logs only read better with them
                Err(e) if f.path.ends_with(".pdb") => log(&tf!("  symbols not downloaded: {0}", e)),
                Err(e) => return Err(e),
            }
        }
    }
    let text = i.to_json().to_string();
    std::fs::write(format!(r"{dir}\packages.json"), &text).map_err(|e| tf!("Could not save the list of packages: {0}", e))?;
    Ok((dir, sha256(text.as_bytes())))
}

/// The packages a plan needs that this program doesn't carry.
pub fn missing(plan: &crate::ops::Plan) -> Vec<&'static str> {
    if plan.payload.is_some() {
        return vec![];
    }
    let mut v: Vec<&'static str> = APPS.iter().filter(|a| plan.install.contains(&a.id) && catalog::payload(a).is_none()).map(|a| a.id).collect();
    let carried = |p: &str| catalog::plugin_owner(p).is_some_and(|(a, p)| !catalog::plugin_files(a, p).is_empty());
    v.extend(plan.plugins_add.iter().filter(|p| !carried(p)));
    v
}

/// Do what `args` say (see `ops::run_args`), with the installer of the newest release: this one, or
/// a newer one that is downloaded first.
pub fn run_newest(args: &[String], log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let i = check().map_err(|e| tf!("Could not read the releases on GitHub: {0}", e))?;
    if compare(&i.version, env!("CARGO_PKG_VERSION")).is_gt() {
        run_newer(&i, args, log)
    } else {
        crate::ops::run_args(args, log)
    }
}

/// The newer installer in the index runs `--do <args>`.
pub fn run_newer(i: &Index, args: &[String], log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let (dir, _) = download(&[MANAGER], i, log)?;
    let exe = format!(r"{dir}\{MANAGER}\{}", crate::state::INSTALLER_EXE);
    let file = crate::ops::log_file();
    let _ = std::fs::remove_file(&file);
    let mut child = std::process::Command::new(&exe).arg("--do").args(args).arg(format!("log={file}")).spawn().map_err(|e| tf!("Could not start the new installer: {0}", e))?;
    let mut tail = crate::ops::Tail::new(&file);
    let code = loop {
        tail.pump(log);
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
            Err(e) => return Err(e.to_string()),
        }
    };
    tail.finish(log, code)
}

// ---- the settings of the Updates page (Rusty Explorer writes them) ----------------------------

/// `%LOCALAPPDATA%\RustifyMyWindows\settings.ini`: `check` (look from sign-in on), `notify` and
/// `restore_point`, all on by default. Automatic installation is of the whole PC: `service::on`.
pub fn setting(key: &str) -> bool {
    let text = std::fs::read_to_string(format!(r"{}\settings.ini", index::data_dir())).unwrap_or_default();
    !text.lines().any(|l| l.split_once('=').is_some_and(|(k, v)| k.trim() == key && v.trim() == "0"))
}

pub fn set_setting(key: &str, on: bool) {
    let file = format!(r"{}\settings.ini", index::data_dir());
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let mut s: String = old.lines().filter(|l| l.split_once('=').is_none_or(|(k, _)| k.trim() != key)).map(|l| format!("{l}\n")).collect();
    s += &format!("{key}={}\n", on as u8);
    let _ = std::fs::create_dir_all(index::data_dir());
    let _ = std::fs::write(file, s);
}

/// `--status <file>`: every package with its installed and newest version, as JSON for the Updates
/// page of the Control Panel. `error`: why GitHub couldn't be read.
pub fn status(error: &str) -> json::Json {
    use json::Json;
    let s = |v: &str| Json::Str(v.to_string());
    let st = State::load();
    let online = index::online();
    let row = |id: &str, kind: Kind, app: &str, name: &str, summary: &str, latest: &str| {
        let have = installed(id, &st);
        let warning = catalog::find(id).map_or("", |a| a.warning);
        let kind = match kind {
            Kind::Manager => "manager",
            Kind::App => "app",
            Kind::Plugin => "plugin",
        };
        let update = have.as_ref().is_some_and(|h| compare(latest, h).is_gt());
        Json::obj(vec![("id", s(id)), ("kind", s(kind)), ("app", s(app)), ("name", s(name)), ("summary", s(summary)), ("installed", have.map_or(Json::Null, Json::Str)), ("latest", s(latest)), ("update", Json::Bool(update)), ("warning", s(warning))])
    };
    let mut rows = vec![];
    match &online {
        Some(i) => rows.extend(i.packages.iter().map(|p| row(&p.id, p.kind, &p.app, &p.name, &p.summary, &p.version))),
        // GitHub was never read: what is installed
        None => {
            for a in APPS.iter().filter(|a| st.version_of(a.id).is_some()) {
                rows.push(row(a.id, Kind::App, "", a.name, a.summary, ""));
            }
        }
    }
    Json::obj(vec![("version", s(env!("CARGO_PKG_VERSION"))), ("checked", Json::Num(index::checked() as f64)), ("error", s(error)), ("auto_error", s(&if crate::service::on() { crate::service::last_error() } else { String::new() })), ("packages", Json::Arr(rows))])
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
    fn picks_the_newest_release_with_an_index() {
        let j = json::parse(
            r#"[
            {"tag_name":"rustify-my-windows-v0.9.0","draft":false,"assets":[{"name":"packages.json","browser_download_url":"https://x/a"}]},
            {"tag_name":"rustify-my-windows-v0.10.0-beta","draft":false,"assets":[{"name":"packages.json","browser_download_url":"https://x/b"}]},
            {"tag_name":"rustify-my-windows-v0.11.0","draft":true,"assets":[{"name":"packages.json","browser_download_url":"https://x/c"}]},
            {"tag_name":"rustify-my-windows-v0.12.0","draft":false,"assets":[{"name":"rustify-my-windows.exe","browser_download_url":"https://x/d"}]},
            {"tag_name":"unrelated","draft":false,"assets":[]}
        ]"#,
        )
        .unwrap();
        let (v, a, _) = newest(&j).unwrap();
        assert_eq!((v.as_str(), a.url.as_str()), ("0.10.0-beta", "https://x/b"));
    }

    #[test]
    fn only_what_is_installed_and_older() {
        let p = |id: &str, v: &str| index::Package { id: id.into(), kind: Kind::App, app: String::new(), name: id.into(), version: v.into(), summary: String::new(), files: vec![] };
        let i = Index { version: "1.0.0".into(), date: String::new(), packages: vec![p("a", "1.1.0"), p("b", "1.0.0"), p("c", "2.0.0")] };
        let have = |id: &str| match id {
            "a" => Some("1.0.0".to_string()),
            "b" => Some("1.0.0".to_string()),
            _ => None,
        };
        assert_eq!(updates(&i, &have).iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), ["a"]);
    }
}
