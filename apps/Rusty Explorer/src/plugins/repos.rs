//! The plugin store: GitHub repositories the user added, whose plugins can be installed and updated from the
//! Control Panel (the official ones are the installer's, see cpanel/updates.rs).
//!
//! * A repository needs nothing but releases: a plugin is a release with its `plugin.ini` (or `<id>.ini`, when a
//!   release has several) and the files it names (`entry`, `files`) attached. docs/plugins.md, "Publishing".
//! * What GitHub said last is kept in `%LOCALAPPDATA%\RustyExplorer\plugin-stores.json`.
//! * They are installed in the user's folder, without administrator rights: each version in a folder of its own, so
//!   that an update never has to replace a file in use. `.source` in it says which repository it came from: only
//!   that one can update it, and none can take the id of an official plugin.
//! * A private repository needs a key of GitHub the user made for it. It is kept encrypted for this Windows user, and
//!   only ever sent to api.github.com (`ask`), never to where a download is redirected. Nor is it, or the name of such
//!   a repository, written to a log.
use super::manifest::{self, Manifest};
use super::{catalog, Plugin};
use crate::json::{self, Json};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Where the official ones are.
pub const OFFICIAL: &str = "joaquincabrerasimoes/RustifyMyWindows";
/// Their ids (installer/src/apps.rs has the list), besides the ones next to our exe.
const OFFICIAL_IDS: [&str; 14] = ["onedrive", "onedrive-sync", "google-drive", "google-calendar", "microsoft-calendar", "voicemeeter", "phone-link", "battery-monitor", "widgets", "spotify", "logitech", "aula", "steelseries", "focusrite"];
/// In a plugin's folder: the repository it was installed from.
const SOURCE: &str = ".source";

/// Where GitHub's answers come from, and the only place a key is sent to.
const API: &str = "https://api.github.com/";
/// The keys are kept like the secrets of a plugin with this name, which none can have.
const KEYS: &str = "#repositories";

const MAX_INI: u64 = 64 << 10;
const MAX_FILE: u64 = 256 << 20;
/// Manifests read from one repository each time.
const MAX_READS: usize = 40;

/// A file of a release.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    url: String,
    /// As GitHub computed it; empty on old releases.
    sha256: String,
    size: u64,
}
/// A plugin that can be installed.
#[derive(Clone, Debug)]
pub struct Offer {
    pub repo: String,
    pub m: Manifest,
    ini: String,
    /// The one with `ini`: not downloaded again while it is the same.
    from: File,
    files: Vec<File>,
}
impl Offer {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}
#[derive(Clone, Debug, Default)]
pub struct Repo {
    /// "owner/name"
    pub name: String,
    pub offers: Vec<Offer>,
    /// Why it couldn't be read, or what is wrong with some of its plugins.
    pub error: String,
}

#[derive(Default)]
struct State {
    checked: u64,
    looking: bool,
    repos: Vec<Repo>,
}
static STATE: Mutex<State> = Mutex::new(State { checked: 0, looking: false, repos: Vec::new() });
fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
/// The Control Panel draws it again.
fn tell() {
    crate::app::broadcast(super::WM_APP_PLUGINS, super::what::LIST, 0);
}

// ------------------------------------------------------------------ names
/// "owner/name" from that or from any address of the repository.
pub fn parse_repo(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(t);
    let t = t.strip_prefix("www.").unwrap_or(t);
    let t = t.strip_prefix("github.com/").unwrap_or(t);
    let t = t.split(['?', '#']).next()?;
    let mut parts = t.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    let owner_ok = !owner.is_empty() && owner.len() <= 39 && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let name_ok = !name.is_empty() && name.len() <= 100 && name != "." && name != ".." && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (owner_ok && name_ok).then(|| format!("{owner}/{name}"))
}
/// A file or folder name that stays where it is put, and that Windows doesn't read as something else.
fn safe(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt"));
    !name.is_empty() && name.len() <= 100 && !device && !name.starts_with('.') && !name.ends_with('.') && !name.contains("..") && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}
fn official(id: &str) -> bool {
    OFFICIAL_IDS.iter().any(|x| x.eq_ignore_ascii_case(id)) || super::plugins().iter().any(|p| p.bundled && p.m.id.eq_ignore_ascii_case(id))
}

// ------------------------------------------------------------------ keys of private repositories
/// A key as the user pasted it, if it can be one. (What isn't plain text could add a header of its own.)
pub fn parse_key(text: &str) -> Option<String> {
    let t = text.trim();
    (t.len() >= 20 && t.len() <= 255 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then(|| t.to_string())
}
fn key(repo: &str) -> String {
    super::store::secret(KEYS, &repo.to_ascii_lowercase()).unwrap_or_default()
}
/// The user gave a key for it.
pub fn has_key(repo: &str) -> bool {
    super::store::has_secret(KEYS, &repo.to_ascii_lowercase())
}
/// "" takes it away.
fn set_key(repo: &str, k: &str) -> Result<(), String> {
    super::store::set_secret(KEYS, &repo.to_ascii_lowercase(), Some(k).filter(|k| !k.is_empty()));
    if key(repo) == k { Ok(()) } else { Err(tr!("Windows couldn't save the key encrypted").into()) }
}
/// For the log.
fn logged(repo: &str) -> &str {
    if has_key(repo) { "a private repository" } else { repo }
}

// ------------------------------------------------------------------ reading a repository
/// GET of GitHub's API. The key goes to GitHub alone: redirects (a download is somewhere else) are followed without it.
fn ask(url: &str, accept: &str, key: &str) -> Result<crate::http::Response, String> {
    let mut url = url.to_string();
    for _ in 0..5 {
        let mut headers = vec![];
        if url.starts_with(API) {
            headers.push(format!("Accept: {accept}"));
            headers.push("X-GitHub-Api-Version: 2022-11-28".to_string());
            if !key.is_empty() {
                headers.push(format!("Authorization: Bearer {key}"));
            }
        }
        let r = crate::http::once("GET", &url, &headers, None)?;
        if !matches!(r.status, 301 | 302 | 303 | 307 | 308) || !r.location.starts_with("https://") {
            return Ok(r);
        }
        url = r.location;
    }
    Err(tr!("GitHub sent us from one address to the next without end").into())
}
/// What an answer of GitHub other than "here it is" means for the user.
fn refused(repo: &str, r: &crate::http::Response, key: &str) -> String {
    match r.status {
        401 => tf!("GitHub doesn't accept the key of {0}: it has expired or was deleted. Make a new one and change it here", repo),
        404 if key.is_empty() => tf!("GitHub has no public repository {0}. If it is private, it needs a key", repo),
        404 => tf!("there is no repository {0}, or its key may not read it: the key needs this repository and the permission Contents", repo),
        403 | 429 if key.is_empty() || r.status == 429 || r.text().contains("rate limit") => tr!("GitHub doesn't answer more questions from this address for now; try again in an hour").into(),
        403 => tf!("GitHub doesn't let this key read {0}. If it is of an organization, somebody there may have to approve the key", repo),
        s => tf!("GitHub answered with error {0}", s),
    }
}
#[link(name = "bcrypt", kind = "raw-dylib")]
extern "system" {
    fn BCryptHash(alg: isize, secret: *const u8, secret_len: u32, input: *const u8, len: u32, out: *mut u8, out_len: u32) -> i32;
}
fn sha256(d: &[u8]) -> String {
    let mut h = [0u8; 32];
    // BCRYPT_SHA256_ALG_HANDLE
    if unsafe { BCryptHash(0x41, std::ptr::null(), 0, d.as_ptr(), d.len() as u32, h.as_mut_ptr(), 32) } != 0 {
        return String::new();
    }
    h.iter().map(|b| format!("{b:02x}")).collect()
}
fn download(repo: &str, f: &File, key: &str) -> Result<Vec<u8>, String> {
    let d = if f.url.starts_with(API) {
        let r = ask(&f.url, "application/octet-stream", key)?;
        if r.status != 200 {
            return Err(refused(repo, &r, key));
        }
        r.body
    } else {
        crate::http::get(&f.url, &[])?
    };
    let good = if f.sha256.is_empty() { d.len() as u64 == f.size } else { sha256(&d).eq_ignore_ascii_case(&f.sha256) };
    if good { Ok(d) } else { Err(tf!("the downloaded {0} is damaged (its checksum is wrong); try again", f.name)) }
}

fn file(j: &Json, url: &str, sha: &str) -> Option<File> {
    let f = File { name: j.str("name")?.to_string(), url: j.str(url)?.to_string(), sha256: j.str(sha).unwrap_or("").trim_start_matches("sha256:").to_string(), size: j.num("size")? as u64 };
    (f.url.starts_with("https://github.com/") || f.url.starts_with("https://api.github.com/repos/")).then_some(f)
}

/// The plugin of a manifest, if the release has all of its files and it may be installed.
fn offer(repo: &str, ini: &str, from: &File, assets: &[File]) -> Result<Offer, String> {
    let mut m = manifest::parse(ini)?;
    if !safe(&m.id) || !safe(&m.version) || m.version.len() > 40 {
        return Err(tr!("its id or version can't be used as the name of a folder").into());
    }
    let mut files: Vec<File> = vec![];
    for name in std::iter::once(&m.entry).chain(&m.files) {
        if !safe(name) || name.eq_ignore_ascii_case("plugin.ini") {
            return Err(tf!("{0} isn't a good file name", name));
        }
        if files.iter().any(|f| f.name.eq_ignore_ascii_case(name)) {
            continue;
        }
        let f = assets.iter().find(|a| a.name.eq_ignore_ascii_case(name)).ok_or_else(|| tf!("{0} isn't in the release", name))?;
        if f.size > MAX_FILE {
            return Err(tf!("{0} is too large", name));
        }
        files.push(File { name: name.clone(), ..f.clone() });
    }
    // it is drawn: no walls of text
    for (t, most) in [(&mut m.name, 60), (&mut m.author, 60), (&mut m.description, 400)] {
        if t.chars().count() > most {
            *t = t.chars().take(most).chain(['\u{2026}']).collect();
        }
    }
    Ok(Offer { repo: repo.to_string(), m, ini: ini.to_string(), from: from.clone(), files })
}

/// Ask GitHub what the releases of `repo` have. `old`: what is known of it.
fn read(repo: &str, old: &[Offer], key: &str) -> Result<Repo, String> {
    let r = ask(&format!("{API}repos/{repo}/releases?per_page=30"), "application/vnd.github+json", key)?;
    if r.status != 200 {
        return Err(refused(repo, &r, key));
    }
    // (the page of a file is of no use for a private one: that asks for the browser's sign-in)
    let url = if key.is_empty() { "browser_download_url" } else { "url" };
    let releases = json::parse(&r.text())?;
    let (mut offers, mut wrong, mut seen, mut reads): (Vec<Offer>, Vec<String>, Vec<String>, usize) = (vec![], vec![], vec![], 0);
    // (the newest first)
    for rel in releases.arr().iter().filter(|r| !r.bool("draft") && !r.bool("prerelease")) {
        let assets: Vec<File> = rel.at("assets").arr().iter().filter_map(|a| file(a, url, "digest")).collect();
        for a in assets.iter().filter(|a| a.name.to_ascii_lowercase().ends_with(".ini") && a.size <= MAX_INI) {
            // <id>.ini: the newest release with it. plugin.ini may be of another plugin in each.
            let name = a.name.to_ascii_lowercase();
            if name != "plugin.ini" {
                if seen.contains(&name) {
                    continue;
                }
                seen.push(name);
            }
            let ini = match old.iter().find(|o| o.from == *a && !a.sha256.is_empty()) {
                Some(o) => o.ini.clone(),
                None if reads >= MAX_READS => continue,
                None => {
                    reads += 1;
                    String::from_utf8_lossy(&download(repo, a, key)?).trim_start_matches('\u{feff}').to_string()
                }
            };
            if !ini.lines().any(|l| l.trim().eq_ignore_ascii_case("[plugin]")) {
                continue; // some other program's
            }
            match offer(repo, &ini, a, &assets) {
                Ok(o) if official(&o.m.id) => wrong.push(tf!("{0}: {1} is the id of an official plugin", a.name, o.m.id)),
                Ok(o) => match offers.iter_mut().find(|x| x.m.id.eq_ignore_ascii_case(&o.m.id)) {
                    Some(x) if manifest::version_cmp(&o.m.version, &x.m.version).is_gt() => *x = o,
                    Some(_) => {}
                    None => offers.push(o),
                },
                Err(e) => wrong.push(format!("{} of {}: {e}", a.name, rel.str("tag_name").unwrap_or("?"))),
            }
        }
    }
    offers.sort_by_key(|o| o.m.name.to_lowercase());
    // (only the first few are of any use)
    wrong.truncate(3);
    Ok(Repo { name: repo.to_string(), offers, error: wrong.join("\n") })
}

// ------------------------------------------------------------------ what is known
fn cache_path() -> String {
    format!(r"{}\RustyExplorer\plugin-stores.json", std::env::var("LOCALAPPDATA").unwrap_or_default())
}
fn save(s: &State) {
    let f = |f: &File| Json::obj(vec![("name", f.name.as_str().into()), ("url", f.url.as_str().into()), ("sha256", f.sha256.as_str().into()), ("size", Json::Num(f.size as f64))]);
    let offers = |r: &Repo| Json::Arr(r.offers.iter().map(|o| Json::obj(vec![("ini", o.ini.as_str().into()), ("from", f(&o.from)), ("files", Json::Arr(o.files.iter().map(f).collect()))])).collect());
    let repos = s.repos.iter().map(|r| Json::obj(vec![("name", r.name.as_str().into()), ("error", r.error.as_str().into()), ("offers", offers(r))])).collect();
    let text = Json::obj(vec![("checked", Json::Num(s.checked as f64)), ("repos", Json::Arr(repos))]).to_string();
    let new = format!("{}.{}", cache_path(), std::process::id());
    if std::fs::write(&new, text).and_then(|_| std::fs::rename(&new, cache_path())).is_err() {
        let _ = std::fs::remove_file(&new);
    }
}
/// What another process, or this one the last time, read later than what is here.
fn load(s: &mut State) {
    let Some(j) = std::fs::read_to_string(cache_path()).ok().and_then(|t| json::parse(&t).ok()) else { return };
    let checked = j.num("checked").unwrap_or(0.0) as u64;
    if checked <= s.checked {
        return;
    }
    s.checked = checked;
    s.repos = j
        .at("repos")
        .arr()
        .iter()
        .filter_map(|r| {
            let name = parse_repo(r.str("name")?)?;
            let offers = r.at("offers").arr().iter().filter_map(|o| {
                let files: Vec<File> = o.at("files").arr().iter().filter_map(|f| file(f, "url", "sha256")).collect();
                offer(&name, o.str("ini")?, &file(o.at("from"), "url", "sha256")?, &files).ok()
            });
            Some(Repo { offers: offers.collect(), error: r.str("error").unwrap_or("").to_string(), name })
        })
        .collect();
}

/// The repositories the user added, with what is known of each.
pub fn repos() -> Vec<Repo> {
    let names = crate::config::snapshot().plugin_repos;
    let s = state();
    names.into_iter().map(|n| s.repos.iter().find(|r| r.name.eq_ignore_ascii_case(&n)).cloned().unwrap_or(Repo { name: n, ..Default::default() })).collect()
}
pub fn looking() -> bool {
    state().looking
}
/// Ask GitHub, on a thread: always (`force`), or when it was asked more than an hour ago.
pub fn look(force: bool) {
    let names = crate::config::snapshot().plugin_repos;
    if names.is_empty() {
        return;
    }
    let old = {
        let mut s = state();
        if s.looking {
            return;
        }
        load(&mut s);
        let known = names.iter().all(|n| s.repos.iter().any(|r| r.name.eq_ignore_ascii_case(n)));
        if !force && known && now() < s.checked + 3600 {
            return;
        }
        s.looking = true;
        s.repos.clone()
    };
    tell();
    std::thread::spawn(move || {
        let read_one = |name: &String| {
            let known = old.iter().find(|r| r.name.eq_ignore_ascii_case(name));
            read(name, known.map_or(&[], |r| r.offers.as_slice()), &key(name)).unwrap_or_else(|error| {
                match has_key(name) {
                    true => warn!("plugin store: a private repository couldn't be read"),
                    false => warn!("plugin store {name}: {error}"),
                }
                Repo { name: name.clone(), offers: known.map(|r| r.offers.clone()).unwrap_or_default(), error }
            })
        };
        let read_one = &read_one;
        let new: Vec<Repo> = std::thread::scope(|t| {
            let all: Vec<_> = names.iter().map(|n| t.spawn(move || read_one(n))).collect();
            all.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let mut s = state();
        // (one that was added meanwhile stays)
        s.repos.retain(|r| !names.iter().any(|n| n.eq_ignore_ascii_case(&r.name)));
        s.repos.extend(new);
        s.checked = now();
        s.looking = false;
        save(&s);
        drop(s);
        tell();
    });
}

/// Add a repository, if it has plugins; or give another key to one that is there. `key`: "" for a public one. Blocks.
pub fn add(repo: &str, key: &str) -> Result<(), String> {
    let r = read(repo, &[], key)?;
    if r.offers.is_empty() {
        let why = if r.error.is_empty() { tr!("none of its releases has a plugin.ini attached").to_string() } else { r.error };
        return Err(tf!("there are no plugins to install: {0}", why));
    }
    set_key(repo, key)?;
    {
        let mut s = state();
        load(&mut s);
        s.repos.retain(|x| !x.name.eq_ignore_ascii_case(repo));
        s.repos.push(r);
        save(&s);
    }
    crate::config::update(|c| {
        if !c.plugin_repos.iter().any(|x| x.eq_ignore_ascii_case(repo)) {
            c.plugin_repos.push(repo.to_string());
        }
    });
    tell();
    Ok(())
}
/// Its plugins stay, without updates.
pub fn forget(repo: &str) {
    crate::config::update(|c| c.plugin_repos.retain(|x| !x.eq_ignore_ascii_case(repo)));
    let _ = set_key(repo, "");
    tell();
}

// ------------------------------------------------------------------ installing
/// The repository a plugin was installed from.
pub fn source(p: &Plugin) -> Option<String> {
    parse_repo(&std::fs::read_to_string(format!(r"{}\{SOURCE}", p.dir)).ok()?)
}
/// The installed plugin with this id (not an account of it).
pub fn installed(id: &str) -> Option<Plugin> {
    super::plugins().into_iter().find(|p| p.m.id.eq_ignore_ascii_case(id))
}
/// The newer version of an installed plugin, from the repository it came from.
pub fn update_of(p: &Plugin, repos: &[Repo]) -> Option<Offer> {
    let from = source(p)?;
    let r = repos.iter().find(|r| r.name.eq_ignore_ascii_case(&from))?;
    r.offers.iter().find(|o| o.m.id == p.m.id && manifest::version_cmp(&o.m.version, &p.m.version).is_gt()).cloned()
}
/// Every plugin with an update.
pub fn updates() -> Vec<(Plugin, Offer)> {
    let repos = repos();
    if repos.is_empty() {
        return vec![];
    }
    super::plugins().into_iter().filter_map(|p| update_of(&p, &repos).map(|o| (p, o))).collect()
}

/// Install or update a plugin. Blocks. A new one is turned on: the user asked for it.
pub fn install(repo: &str, id: &str) -> Result<(), String> {
    let o = repos().into_iter().find(|r| r.name.eq_ignore_ascii_case(repo)).and_then(|r| r.offers.into_iter().find(|o| o.m.id == id)).ok_or(tr!("it isn't in the store any more"))?;
    if official(id) {
        return Err(tf!("{0} is the id of an official plugin", id));
    }
    super::rescan();
    let have = installed(id);
    if let Some(p) = &have {
        match source(p) {
            Some(s) if s.eq_ignore_ascii_case(repo) => {}
            Some(s) => return Err(tf!("another plugin with the same id is installed, from {0}. Remove that one first", s)),
            None => return Err(tr!("another plugin with the same id was put in the plugins folder by hand. Remove that one first").into()),
        }
        if !manifest::version_cmp(&o.m.version, &p.m.version).is_gt() {
            return Ok(());
        }
    }
    let fail = |what: &str, e: std::io::Error| tf!("could not write {0}: {1}", what, e);
    // complete before it goes where plugins are looked for
    let base = format!(r"{}\RustyExplorer\plugin-downloads", std::env::var("LOCALAPPDATA").unwrap_or_default());
    for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        // left by a process that ended half way
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(86_400)) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let temp = format!(r"{base}\{id}-{}", std::process::id());
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(|e| fail(&temp, e))?;
    let key = key(repo);
    let get = || -> Result<(), String> {
        for f in &o.files {
            let d = download(repo, f, &key)?;
            std::fs::write(format!(r"{temp}\{}", f.name), d).map_err(|e| fail(&f.name, e))?;
        }
        std::fs::write(format!(r"{temp}\plugin.ini"), &o.ini).map_err(|e| fail("plugin.ini", e))?;
        std::fs::write(format!(r"{temp}\{SOURCE}"), &o.repo).map_err(|e| fail(SOURCE, e))
    };
    let put = || -> Result<String, String> {
        let user = super::user_dir();
        std::fs::create_dir_all(&user).map_err(|e| fail(&user, e))?;
        // (the plain name may be of one that was removed and is still in use)
        let name = format!(r"{user}\{id}-{}", o.m.version);
        let to = std::iter::once(name.clone()).chain((2..100).map(|n| format!("{name}-{n}"))).find(|d| !crate::util::path_exists(d)).ok_or(tr!("the plugins folder is full of old versions"))?;
        let mut tries = 0;
        while let Err(e) = std::fs::rename(&temp, &to) {
            // an antivirus still reads what was just written
            tries += 1;
            if tries > 15 {
                return Err(fail(&to, e));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(to)
    };
    let new = match get().and_then(|_| put()) {
        Ok(d) => d,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(e);
        }
    };
    info!("plugin {id} {} installed from {}", o.m.version, logged(repo));
    let old: Vec<String> = catalog::folders(id).into_iter().filter(|d| !d.eq_ignore_ascii_case(&new)).collect();
    old.iter().for_each(|d| catalog::mark_removed(d));
    if have.is_some() {
        // the old version stops here and in the other processes, and the new one starts
        super::sync();
        crate::config::tell_others();
    } else {
        super::set_enabled(id, true);
    }
    for d in &old {
        // (a DLL stays loaded until Rusty Explorer restarts: its folder goes then)
        let gone = (0..12).any(|_| {
            std::thread::sleep(Duration::from_millis(250));
            std::fs::remove_dir_all(d).is_ok()
        });
        if !gone && crate::util::path_exists(d) {
            catalog::mark_removed(d);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories() {
        for t in ["ada/tools", "https://github.com/ada/tools", "github.com/ada/tools.git", " https://www.github.com/ada/tools/releases?page=2 "] {
            assert_eq!(parse_repo(t).as_deref(), Some("ada/tools"), "{t}");
        }
        for t in ["", "ada", "ada/", "ada/..", "a b/c", "https://example.com/ada/tools/x"] {
            assert_ne!(parse_repo(t).as_deref(), Some("ada/tools"), "{t}");
        }
    }

    #[test]
    fn keys() {
        assert_eq!(parse_key("  github_pat_0123456789abcdefABCDEF \r\n").as_deref(), Some("github_pat_0123456789abcdefABCDEF"));
        for t in ["", "short", "ghp_0123456789abcdef 0123456789", "ghp_0123456789abcdef\r\nHost: x", "https://github.com/ada/tools"] {
            assert!(parse_key(t).is_none(), "{t}");
        }
    }

    #[test]
    fn offers_are_whole_and_stay_in_their_folder() {
        let f = |n: &str| File { name: n.into(), url: String::new(), sha256: String::new(), size: 1 };
        let ini = |more: &str| format!("[plugin]\nid=x\nversion=1.0.0\nkind=exe\nentry=x.exe\n{more}");
        let all = [f("x.exe"), f("data.bin")];
        assert_eq!(offer("a/b", &ini("files=data.bin"), &f("x.ini"), &all).unwrap().files.len(), 2);
        assert!(offer("a/b", &ini("files=other.bin"), &f("x.ini"), &all).is_err());
        for bad in ["..", ".source", "plugin.ini", "a/b", "nul.txt", "c:x"] {
            assert!(offer("a/b", &ini(&format!("files={bad}")), &f("x.ini"), &[f("x.exe"), f(bad)]).is_err(), "{bad}");
        }
    }
}
