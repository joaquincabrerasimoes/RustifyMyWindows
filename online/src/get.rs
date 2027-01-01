//! The newest installer of GitHub, checked and ready to run.
//!
//! Of a release it needs: the tag `rustify-my-windows-v<version>`, the file `packages.json`, and in that the package of
//! the kind "manager" with its file and checksum. Copies of this program stay around for years: never change these.

use crate::json::{self, Json};
use crate::version::compare;
use std::path::{Path, PathBuf};

const REPO: &str = "joaquincabrerasimoes/RustifyMyWindows";
const TAG: &str = "rustify-my-windows-v";
const EXE: &str = "rustify-my-windows.exe";

#[link(name = "bcrypt", kind = "raw-dylib")]
extern "system" {
    fn BCryptHash(alg: usize, secret: *const u8, n: u32, data: *const u8, len: u32, out: *mut u8, size: u32) -> i32;
}
fn sha256(d: &[u8]) -> String {
    let mut h = [0u8; 32];
    // BCRYPT_SHA256_ALG_HANDLE (Windows 10)
    if unsafe { BCryptHash(0x41, std::ptr::null(), 0, d.as_ptr(), d.len() as u32, h.as_mut_ptr(), 32) } != 0 {
        return String::new(); // equal to no checksum
    }
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// A name that stays inside its folder.
fn safe(name: &str) -> bool {
    !name.is_empty() && !name.contains("..") && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Version of the newest release that has a list of packages, and the checksum GitHub has of that list.
fn latest(releases: &Json) -> Option<(String, String)> {
    let mut best: Option<(String, String)> = None;
    for r in releases.arr().iter().filter(|r| !r.bool("draft")) {
        let Some(version) = r.str("tag_name").and_then(|t| t.strip_prefix(TAG)).filter(|v| safe(v)) else { continue };
        let Some(list) = r.at("assets").arr().iter().find(|a| a.str("name") == Some("packages.json")) else { continue };
        if best.as_ref().is_none_or(|b| compare(version, &b.0).is_gt()) {
            best = Some((version.to_string(), list.str("digest").and_then(|d| d.strip_prefix("sha256:")).unwrap_or("").to_lowercase()));
        }
    }
    best
}
/// Name in the release and checksum of the installer.
fn installer(index: &Json) -> Option<(String, String)> {
    let p = index.at("packages").arr().iter().find(|p| p.str("kind") == Some("manager"))?;
    let f = p.at("files").arr().iter().find(|f| f.str("path") == Some(EXE))?;
    let (asset, sum) = (f.str("asset")?, f.str("sha256")?.to_lowercase());
    (safe(asset) && sum.len() == 64).then(|| (asset.to_string(), sum))
}

fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("RustifyMyWindows")
}
/// Whole or not at all.
fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let new = path.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, data).and_then(|_| std::fs::rename(&new, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// Downloads it, or finds it from the last time, and returns where it is.
pub fn newest() -> Result<PathBuf, String> {
    let damaged = || tr!("The download was damaged. Nothing was changed; try again.").to_string();
    let headers = ["Accept: application/vnd.github+json".to_string(), "X-GitHub-Api-Version: 2022-11-28".to_string()];
    let list = crate::http::get(&format!("https://api.github.com/repos/{REPO}/releases?per_page=30"), &headers)?;
    let (version, sum) = latest(&json::parse(&String::from_utf8_lossy(&list))?).ok_or(tr!("There is no release to install on GitHub."))?;
    let from = format!("https://github.com/{REPO}/releases/download/{TAG}{version}");
    let text = crate::http::get(&format!("{from}/packages.json"), &[])?;
    if !sum.is_empty() && sha256(&text) != sum {
        return Err(damaged());
    }
    let index = json::parse(&String::from_utf8_lossy(&text))?;
    let (asset, sum) = installer(&index).ok_or_else(damaged)?;

    // (where the installer keeps its own downloads, and deletes the old ones)
    let exe = data_dir().join("updates").join(format!("online-{version}")).join(EXE);
    if !std::fs::read(&exe).is_ok_and(|d| sha256(&d) == sum) {
        let data = crate::http::get(&format!("{from}/{asset}"), &[])?;
        if sha256(&data) != sum {
            return Err(damaged());
        }
        write(&exe, &data).map_err(|e| tf!("Could not save {0}: {1}", exe.display(), e))?;
    }
    // What the installer keeps of its last look at GitHub (installer/src/index.rs): with it, its window starts with every
    // app ticked, as the one with the apps inside. Without it, it looks by itself.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let kept = Json::obj(vec![("checked", Json::Num(now as f64)), ("index", index)]).to_string();
    let _ = write(&data_dir().join("packages.json"), kept.as_bytes());
    Ok(exe)
}

/// The one in Program Files, when there is one.
pub fn installed() -> Option<PathBuf> {
    let base = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles"))?;
    Some(PathBuf::from(base).join("Rustify My Windows").join(EXE)).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_with_a_list() {
        let j = json::parse(
            r#"[
            {"tag_name":"online-installer-v9.0.0","draft":false,"assets":[{"name":"packages.json"}]},
            {"tag_name":"v0.15.0","draft":false,"assets":[{"name":"rustify-my-windows.exe"}]},
            {"tag_name":"rustify-my-windows-v0.9.0","draft":false,"assets":[{"name":"packages.json","digest":"sha256:AA"}]},
            {"tag_name":"rustify-my-windows-v0.10.0-beta","draft":false,"assets":[{"name":"packages.json","digest":"sha256:BB"}]},
            {"tag_name":"rustify-my-windows-v0.11.0","draft":true,"assets":[{"name":"packages.json"}]}
        ]"#,
        )
        .unwrap();
        assert_eq!(latest(&j), Some(("0.10.0-beta".into(), "bb".into())));
    }
    #[test]
    fn only_a_file_that_stays_in_its_folder() {
        let list = |asset: &str| json::parse(&format!(r#"{{"packages":[{{"kind":"manager","files":[{{"asset":"{asset}","path":"{EXE}","sha256":"{}"}}]}}]}}"#, "0".repeat(64))).unwrap();
        assert_eq!(installer(&list("rusty-updater.exe")).unwrap().0, "rusty-updater.exe");
        assert!(installer(&list("../x.exe")).is_none());
    }
}
