//! The index of a release (`packages.json`): every app and plugin with its version and files, so
//! that each can be updated on its own. `write` makes the files of a release from what this
//! installer carries; the last index read from GitHub is kept for the Control Panel and for the
//! next start.

use crate::catalog;
use crate::json::{self, Json};
use std::sync::{Arc, Mutex};

/// Id of the installed copy of this program: the installer without the apps inside.
pub const MANAGER: &str = "rustify-my-windows";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Manager,
    App,
    Plugin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// Its name in the release.
    pub asset: String,
    /// Its name once installed.
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub id: String,
    pub kind: Kind,
    /// The app a plugin belongs to.
    pub app: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub files: Vec<File>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    /// Version of the release, which is the installer's.
    pub version: String,
    /// "2026-12-29"
    pub date: String,
    pub packages: Vec<Package>,
}

/// A name that stays inside its folder.
fn safe(name: &str) -> bool {
    !name.is_empty() && !name.contains("..") && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

impl Index {
    pub fn parse(text: &str) -> Result<Index, String> {
        Self::from_json(&json::parse(text)?)
    }

    fn from_json(j: &Json) -> Result<Index, String> {
        let bad = || tr!("the list of packages is damaged").to_string();
        let text = |j: &Json, k: &str| j.str(k).unwrap_or("").to_string();
        let mut packages = vec![];
        for p in j.at("packages").arr() {
            let kind = match p.str("kind") {
                Some("manager") => Kind::Manager,
                Some("app") => Kind::App,
                Some("plugin") => Kind::Plugin,
                // of a later version
                _ => continue,
            };
            let files = p
                .at("files")
                .arr()
                .iter()
                .map(|f| File { asset: text(f, "asset"), path: text(f, "path"), sha256: text(f, "sha256").to_lowercase(), size: f.num("size").unwrap_or(0.0) as u64 })
                .collect::<Vec<_>>();
            let p = Package { id: text(p, "id"), kind, app: text(p, "app"), name: text(p, "name"), version: text(p, "version"), summary: text(p, "summary"), files };
            if !safe(&p.id) || !safe(&p.version) || !p.files.iter().all(|f| safe(&f.asset) && safe(&f.path) && f.sha256.len() == 64) {
                return Err(bad());
            }
            packages.push(p);
        }
        let version = text(j, "version");
        if !safe(&version) || packages.is_empty() {
            return Err(bad());
        }
        Ok(Index { version, date: text(j, "date"), packages })
    }

    pub fn to_json(&self) -> Json {
        let s = |v: &str| Json::Str(v.to_string());
        let packages = self.packages.iter().map(|p| {
            let files = p.files.iter().map(|f| Json::obj(vec![("asset", s(&f.asset)), ("path", s(&f.path)), ("sha256", s(&f.sha256)), ("size", Json::Num(f.size as f64))])).collect();
            let kind = match p.kind {
                Kind::Manager => "manager",
                Kind::App => "app",
                Kind::Plugin => "plugin",
            };
            Json::obj(vec![("id", s(&p.id)), ("kind", s(kind)), ("app", s(&p.app)), ("name", s(&p.name)), ("version", s(&p.version)), ("summary", s(&p.summary)), ("files", Json::Arr(files))])
        });
        Json::obj(vec![("format", Json::Num(1.0)), ("version", s(&self.version)), ("date", s(&self.date)), ("packages", Json::Arr(packages.collect()))])
    }

    pub fn find(&self, id: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.id.eq_ignore_ascii_case(id))
    }
}

pub fn sha256(d: &[u8]) -> String {
    let mut h = [0u8; 32];
    // BCRYPT_SHA256_ALG_HANDLE (Windows 10)
    let r = unsafe { crate::ffi::BCryptHash(0x41, std::ptr::null(), 0, d.as_ptr(), d.len() as u32, h.as_mut_ptr(), 32) };
    if r != 0 {
        return String::new(); // equal to no checksum
    }
    h.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- the last one read from GitHub -----------------------------------------------------------

/// %LOCALAPPDATA%\RustifyMyWindows
pub fn data_dir() -> String {
    if crate::service::is_system() {
        return crate::service::system_data();
    }
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| std::env::temp_dir().display().to_string());
    format!(r"{}\RustifyMyWindows", base.trim_end_matches('\\'))
}

/// When it was read, and what it says.
type Kept = Option<(u64, Arc<Index>)>;
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

fn kept() -> Kept {
    KEPT.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(|| {
            let j = json::parse(&std::fs::read_to_string(format!(r"{}\packages.json", data_dir())).ok()?).ok()?;
            Some((j.num("checked")? as u64, Arc::new(Index::from_json(j.at("index")).ok()?)))
        })
        .clone()
}
pub fn online() -> Option<Arc<Index>> {
    kept().map(|k| k.1)
}
/// Unix time of the last successful look at GitHub; 0: never.
pub fn checked() -> u64 {
    kept().map_or(0, |k| k.0)
}
pub fn keep(i: Index) -> Arc<Index> {
    let now = crate::state::unix_now();
    let text = Json::obj(vec![("checked", Json::Num(now as f64)), ("index", i.to_json())]).to_string();
    let path = format!(r"{}\packages.json", data_dir());
    let _ = std::fs::create_dir_all(data_dir());
    let new = format!("{path}.{}", std::process::id());
    if std::fs::write(&new, text).and_then(|_| std::fs::rename(&new, &path)).is_err() {
        let _ = std::fs::remove_file(&new);
    }
    let i = Arc::new(i);
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Some((now, i.clone())));
    i
}

// ---- making a release ------------------------------------------------------------------------

/// `--release-files <folder>` (build.ps1): everything this installer carries as single files, with
/// their index. The release on GitHub is made of these.
pub fn write(dir: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{dir}: {e}"))?;
    let put = |asset: String, path: &str, data: &[u8]| -> Result<File, String> {
        std::fs::write(format!(r"{dir}\{asset}"), data).map_err(|e| format!("{asset}: {e}"))?;
        Ok(File { asset, path: path.to_string(), sha256: sha256(data), size: data.len() as u64 })
    };
    let manager = catalog::manager().ok_or(tr!("the installer can't read itself"))?;
    let mut packages = vec![Package {
        id: MANAGER.into(),
        kind: Kind::Manager,
        app: String::new(),
        name: crate::state::PRODUCT.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        summary: tr!("Installs and removes the apps, and looks for their updates.").into(),
        files: vec![put("rusty-updater.exe".into(), crate::state::INSTALLER_EXE, &manager)?],
    }];
    for app in catalog::APPS {
        let exe = catalog::payload(app).ok_or_else(|| tf!("{0} is not in this installer", app.name))?;
        let mut files = vec![put(app.exe.into(), app.exe, &exe)?];
        if let Some((name, data)) = catalog::symbols(app) {
            files.push(put(name.clone(), &name, &data)?);
        }
        packages.push(Package { id: app.id.into(), kind: Kind::App, app: String::new(), name: app.name.into(), version: catalog::version(app), summary: app.summary.into(), files });
        for p in catalog::plugins(app) {
            let mut files = vec![];
            for (rel, data) in catalog::plugin_files(app, p.id) {
                let name = rel.rsplit('\\').next().unwrap_or(&rel).to_string();
                let asset = if name == "plugin.ini" { format!("{}.ini", p.id) } else { name.clone() };
                files.push(put(asset, &name, &data)?);
            }
            packages.push(Package { id: p.id.into(), kind: Kind::Plugin, app: app.id.into(), name: p.name, version: p.version, summary: p.description, files });
        }
    }
    let date = crate::state::format_time(crate::state::unix_now());
    let i = Index { version: env!("CARGO_PKG_VERSION").into(), date: date[..10].to_string(), packages };
    std::fs::write(format!(r"{dir}\packages.json"), i.to_json().to_string()).map_err(|e| format!("packages.json: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let f = File { asset: "a.exe".into(), path: "a.exe".into(), sha256: sha256(b"abc"), size: 3 };
        assert_eq!(f.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let p = Package { id: "a".into(), kind: Kind::App, app: String::new(), name: "A".into(), version: "1.0.0-beta".into(), summary: "x".into(), files: vec![f] };
        let mut i = Index { version: "0.9.0".into(), date: "2026-12-29".into(), packages: vec![p] };
        assert_eq!(Index::parse(&i.to_json().to_string()).unwrap(), i);
        i.packages[0].files[0].path = r"..\b.exe".into();
        assert!(Index::parse(&i.to_json().to_string()).is_err());
    }
}
