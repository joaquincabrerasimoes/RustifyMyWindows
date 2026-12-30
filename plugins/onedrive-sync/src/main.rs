//! OneDrive for PCs without Microsoft's OneDrive app (an exe plugin): signs in to Microsoft
//! Graph and keeps a local folder and OneDrive equal, both ways.
//!
//! * `engine.rs`: the sync; `cloud.rs`: online-only files; `graph.rs`: Microsoft Graph;
//!   `db.rs`: what it remembers; `disk.rs`: the local files;
//!   `net.rs`: transfers; `hash.rs`: OneDrive's file hash.
//! * `live.rs`: what it is doing and what the user keeps on the PC; `tray.rs`: the icon in the
//!   notification area; `panel.rs`: its window.
//! * Sidebar: the folder. Status column: synced, waiting, or what went wrong.
//!
//! Each Rusty Explorer process starts a copy of the plugin. They share the data folder: one of
//! them syncs (`disk::Leader`), the others read `status.json` and `state.jsonl`, and leave
//! `cmd-*` files for what the user asks.
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
mod cloud;
mod db;
mod disk;
mod engine;
mod graph;
#[path = "../../../shared/gui.rs"]
mod gui;
mod hash;
#[path = "../../../shared/http.rs"]
mod http;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
mod live;
mod net;
#[path = "../../sdk/oauth.rs"]
mod oauth;
mod panel;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/time.rs"]
mod time;
mod tray;
#[path = "../../sdk/win.rs"]
mod win;

use db::{Db, Filter};
use disk::{join, key};
use json::Json;
use oauth::Provider;
use rpc::{Host, Plugin};
use live::Live;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// The official app registration of Rustify My Windows (empty until it's registered: then users
/// must set their own in the settings).
const CLIENT_ID: &str = match option_env!("RMW_MICROSOFT_SECRET_ID") {
    Some(id) => id,
    None => "",
};
/// Files at the same time, unless the settings say otherwise.
const THREADS: usize = 12;

/// Lock, also after a panic on another thread.
pub fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Default, PartialEq)]
pub struct Settings {
    /// Empty until the user chose one.
    pub folder: String,
    /// Who is signed in, for the icon near the clock.
    pub account: String,
    pub only: String,
    pub skip: String,
    pub client_id: String,
    pub on_demand: bool,
    /// Files at the same time.
    pub threads: usize,
}

pub struct Problem {
    pub path: String,
    pub text: String,
    /// 0: retrying doesn't help.
    pub fails: u32,
    pub next: Instant,
}

/// It can't go on without signing in.
pub const SIGN_IN: &str = "sign-in";
/// It asks before deleting many files.
pub const ANSWER: &str = "answer";

#[derive(Clone, Default, PartialEq)]
struct Status {
    text: String,
    /// What it needs from the user: "" for nothing, SIGN_IN or ANSWER. (The text is in the user's language.)
    need: String,
    ok: bool,
    /// The synced folder, once known.
    root: String,
    problems: Vec<String>,
    /// The first listing goes on: what is in a folder may not be known yet.
    listing: bool,
    /// "Ada - Personal", as Windows' own Explorer shows it.
    name: String,
    /// Its address on the web, and "12 GB of 1 TB used".
    web: String,
    space: String,
}

/// The state in one word, for the tray icon.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Synced,
    Busy,
    Paused,
    SignedOut,
    /// Asks before deleting many files.
    Asking,
    Trouble,
}
/// What the window of the tray icon shows besides `live`.
#[derive(Clone)]
pub struct Now {
    pub mood: Mood,
    pub text: String,
    pub name: String,
    pub space: String,
    pub problems: usize,
}

/// What the engine, the control thread and Rusty Explorer's requests share.
pub struct Shared {
    pub host: Arc<Host>,
    dir: String,
    pub db: Mutex<Db>,
    settings: Mutex<Settings>,
    /// key(path) -> problem
    pub problems: Mutex<BTreeMap<String, Problem>>,
    status: Mutex<Status>,
    told: Mutex<Option<Instant>>,
    toasts: Mutex<HashSet<String>>,
    /// This copy is the one that syncs.
    leader: AtomicBool,
    pub paused: AtomicBool,
    pub interrupt: AtomicBool,
    pub force: AtomicBool,
    pub confirm: AtomicBool,
    pub reset: AtomicBool,
    /// Look at the disk again soon.
    pub dirty: AtomicBool,
    /// Files are online-only by default (the setting is on, and Windows can).
    pub cloudy: AtomicBool,
    /// The folder the user looks at while the first listing goes on (its key).
    pub look: Mutex<Option<String>>,
    pub live: Live,
    /// When a follower last read state.jsonl, and which one.
    db_read: Mutex<Option<(Instant, SystemTime, u64)>>,
}

impl Shared {
    pub fn file(&self, name: &str) -> String {
        join(&self.dir, name)
    }
    /// Which account this is, when it isn't the first one: "~2". From the name of the data folder, which
    /// has the plugin's id.
    pub fn slot(&self) -> String {
        let id = disk::name_of(self.dir.trim_end_matches('\\'));
        id.find('~').map(|i| id[i..].to_string()).unwrap_or_default()
    }
    pub fn stop(&self) -> bool {
        self.host.stopping() || self.paused.load(SeqCst) || self.interrupt.load(SeqCst)
    }
    pub fn settings(&self) -> Settings {
        lk(&self.settings).clone()
    }
    pub fn provider(&self) -> Provider {
        let id = lk(&self.settings).client_id.trim().to_string();
        Provider {
            name: "Microsoft",
            auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scopes: "offline_access User.Read Files.ReadWrite",
            redirect_host: "localhost",
            extra: "prompt=select_account",
            client_id: if id.is_empty() { CLIENT_ID.to_string() } else { id },
            client_secret: String::new(),
        }
    }

    // ---- status

    /// The line in Control Panel > Rustify My Windows > Plugins. `ok`: the folder is being kept in sync.
    pub fn set_status(&self, text: &str, ok: bool) {
        self.set_status_need(text, ok, "");
    }
    /// The same, when the user has something to do (SIGN_IN, ANSWER).
    pub fn set_status_need(&self, text: &str, ok: bool, need: &str) {
        let mut s = lk(&self.status);
        if s.text == text && s.ok == ok && s.need == need {
            return;
        }
        let sidebar = s.ok != ok;
        s.text = text.to_string();
        s.need = need.to_string();
        s.ok = ok;
        drop(s);
        self.host.status(text);
        self.save();
        if sidebar {
            self.host.refresh(&["sidebar"]);
        }
    }
    /// A status that changes all the time: told every few seconds at most.
    pub fn progress(&self, text: &str) {
        {
            let mut t = lk(&self.told);
            if t.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
                return;
            }
            *t = Some(Instant::now());
        }
        self.set_status(text, true);
    }
    pub fn root(&self) -> String {
        lk(&self.status).root.clone()
    }
    pub fn set_listing(&self, on: bool) {
        lk(&self.status).listing = on;
        self.save();
        self.host.refresh(&["sidebar", "columns"]);
    }
    /// From the answer about the user's drive.
    pub fn set_account(&self, drive: &Json) {
        let owner = drive.at("owner");
        let who = owner.at("user").str("displayName").or(owner.at("group").str("displayName")).unwrap_or("").trim();
        let personal = drive.str("driveType") == Some("personal");
        let name = match (who.split_whitespace().next(), personal) {
            (Some(first), true) => tf!("{0} - Personal", first),
            (None, true) => "OneDrive - Personal".into(),
            (Some(_), false) => tf!("OneDrive - {0}", who),
            (None, false) => "OneDrive".into(),
        };
        let q = drive.at("quota");
        let space = match (q.num("used"), q.num("total")) {
            (Some(u), Some(t)) if t > 0.0 => tf!("{0} of {1} used", panel::size(u as u64), panel::size(t as u64)),
            _ => String::new(),
        };
        let changed = {
            let mut s = lk(&self.status);
            let c = s.name != name;
            s.name = name;
            s.space = space;
            s.web = drive.str("webUrl").filter(|u| u.starts_with("https://")).unwrap_or("").to_string();
            c
        };
        self.save();
        if changed {
            self.host.refresh(&["sidebar"]);
        }
    }
    pub fn now(&self) -> Now {
        let s = lk(&self.status).clone();
        let w = self.live.work();
        let mood = if self.paused.load(SeqCst) {
            Mood::Paused
        } else if s.need == SIGN_IN {
            Mood::SignedOut
        } else if s.need == ANSWER {
            Mood::Asking
        } else if w.total > 0 || !w.active.is_empty() || s.listing {
            Mood::Busy
        } else if !s.ok {
            Mood::Trouble
        } else {
            Mood::Synced
        };
        let name = if s.name.is_empty() { tf!("OneDrive{0}", self.slot().replace('~', " ")) } else { s.name };
        Now { mood, text: s.text, name, space: s.space, problems: s.problems.len() }
    }
    pub fn problem_list(&self) -> Vec<String> {
        lk(&self.status).problems.clone()
    }
    pub fn web(&self) -> String {
        let w = lk(&self.status).web.clone();
        if w.is_empty() { "https://onedrive.live.com/".into() } else { w }
    }
    pub fn set_root(&self, root: &str) {
        let changed = std::mem::replace(&mut lk(&self.status).root, root.to_string()) != root;
        if changed {
            self.save();
            self.host.capabilities(self.capabilities());
        }
    }
    /// For the copies of the plugin in other processes.
    pub fn save(&self) {
        let list: Vec<String> = lk(&self.problems).values().map(|p| format!("{}: {}", p.path, p.text)).collect();
        let mut s = lk(&self.status);
        s.problems = list;
        let j = Json::obj(vec![("text", (&s.text).into()), ("need", (&s.need).into()), ("ok", s.ok.into()), ("root", (&s.root).into()), ("problems", s.problems.clone().into()), ("listing", s.listing.into()), ("name", (&s.name).into()), ("web", (&s.web).into()), ("space", (&s.space).into())]);
        let tmp = self.file("status.json.new");
        if std::fs::write(&tmp, j.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, self.file("status.json"));
        }
    }
    fn load_status(&self) {
        let Ok(t) = std::fs::read_to_string(self.file("status.json")) else { return };
        let Ok(j) = json::parse(&t) else { return };
        let new = Status {
            text: j.str("text").unwrap_or("").to_string(),
            need: j.str("need").unwrap_or("").to_string(),
            ok: j.bool("ok"),
            root: j.str("root").unwrap_or("").to_string(),
            problems: j.at("problems").arr().iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            listing: j.bool("listing"),
            name: j.str("name").unwrap_or("").to_string(),
            web: j.str("web").unwrap_or("").to_string(),
            space: j.str("space").unwrap_or("").to_string(),
        };
        *lk(&self.status) = new;
    }

    pub fn problem(&self, path: &str, text: &str, retry: bool) {
        let mut m = lk(&self.problems);
        let p = m.entry(key(path)).or_insert(Problem { path: path.to_string(), text: String::new(), fails: 0, next: Instant::now() });
        p.text = text.to_string();
        if retry {
            p.fails += 1;
            p.next = Instant::now() + Duration::from_secs((30u64 << p.fails.min(7)).min(3600));
        }
    }
    /// A notification, not repeated until `toast_again` (or the next start).
    pub fn toast_once(&self, id: &str, title: &str, text: &str) {
        if lk(&self.toasts).insert(id.to_string()) {
            self.host.toast(title, text, "");
        }
    }
    pub fn toast_again(&self, id: &str) {
        lk(&self.toasts).remove(id);
    }

    // ---- what Rusty Explorer asks

    fn capabilities(&self) -> Json {
        let root = lk(&self.status).root.clone();
        let mut caps = vec![("sidebar", Json::Bool(true)), ("background", Json::Bool(true))];
        if !root.is_empty() {
            caps.push(("columns", Json::Arr(vec![Json::obj(vec![("id", "status".into()), ("title", tr!("Status").into()), ("roots", vec![root].into())])])));
        }
        Json::obj(caps)
    }

    fn sidebar(&self) -> Json {
        let s = lk(&self.status).clone();
        let mut items = vec![];
        if !s.root.is_empty() && std::path::Path::new(&s.root).is_dir() {
            let label = if s.name.is_empty() { "OneDrive".to_string() } else { s.name };
            let icon = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            items.push(Json::obj(vec![("label", label.into()), ("icon", icon.into()), ("path", s.root.into()), ("glyph", "E753".into()), ("expandable", true.into()), ("dim", (!s.ok).into())]));
        }
        Json::obj(vec![("items", Json::Arr(items))])
    }

    /// Followers: read what the syncing copy wrote, every few seconds at most.
    fn fresh_db(&self) {
        if self.leader.load(SeqCst) {
            return;
        }
        let Ok(m) = std::fs::metadata(self.file("state.jsonl")) else { return };
        let now = (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len());
        let mut r = lk(&self.db_read);
        if r.as_ref().is_some_and(|(at, t, n)| (*t, *n) == now || at.elapsed() < Duration::from_secs(3)) {
            return;
        }
        // not over the engine's, should this copy have become the one that syncs meanwhile
        let mut mine = lk(&self.db);
        if !self.leader.load(SeqCst) {
            mine.follow(&self.file("state.jsonl"));
        }
        drop(mine);
        *r = Some((Instant::now(), now.0, now.1));
    }

    fn values(&self, folder: &str, names: &[String]) -> Json {
        let mut out = Json::Obj(vec![]);
        let Status { root, problems, ok, listing, .. } = lk(&self.status).clone();
        let (f, r) = (key(folder.trim_end_matches('\\')), key(&root));
        if root.is_empty() || !disk::within(&f, &r) {
            return out;
        }
        self.fresh_db();
        let dir = f[r.len()..].trim_start_matches('\\').to_string();
        if listing {
            // what is in the folder the user looks at comes first
            if self.leader.load(SeqCst) {
                *lk(&self.look) = Some(dir.clone());
            } else {
                let _ = std::fs::write(self.file("cmd-look"), &dir);
            }
        }
        let set = self.settings();
        let filter = Filter { only: Filter::parse(&set.only), skip: Filter::parse(&set.skip) };
        let bad: Vec<String> = problems.iter().map(|p| key(p)).collect();
        let base: Vec<Option<db::Base>> = {
            let db = lk(&self.db);
            names.iter().map(|n| db.by_path.get(&key(&join(&dir, n))).and_then(|id| db.base.get(id)).cloned()).collect()
        };
        for (n, b) in names.iter().zip(base) {
            let k = key(&join(&dir, n));
            let Some((is_dir, size, mtime)) = disk::stat(&disk::abs(folder.trim_end_matches('\\'), n)) else { continue };
            let (text, glyph, tone) = if disk::junk(n) || !filter.wants(&k, is_dir) {
                (tr!("Not synced"), "E738", "dim")
            } else if bad.iter().any(|p| p.starts_with(&format!("{k}: "))) {
                (tr!("Problem: see Plugins in the Control Panel"), "E7BA", "warn")
            } else if b.is_some_and(|b| b.dir == is_dir && (is_dir || (b.size == size && b.mtime == mtime))) {
                let a = disk::attributes(&disk::abs(folder.trim_end_matches('\\'), n));
                if a & disk::ATTR_PINNED != 0 && a & disk::ATTR_RECALL == 0 {
                    (tr!("Always on this device"), "EC61", "ok")
                } else if a & disk::ATTR_PINNED != 0 {
                    (tr!("Downloading"), "E895", "accent")
                } else if a & disk::ATTR_RECALL != 0 {
                    (tr!("Online-only"), "E753", "accent")
                } else {
                    (tr!("On this device"), "E930", "ok")
                }
            } else if ok {
                (tr!("Waiting to sync"), "E895", "accent")
            } else {
                (tr!("Not syncing"), "E7BA", "warn")
            };
            out.set(n, Json::obj(vec![("text", text.into()), ("glyph", glyph.into()), ("tone", tone.into())]));
        }
        out
    }

    /// Ask the copy that syncs (perhaps this one) for something.
    fn command(&self, what: &str) -> Result<(), String> {
        std::fs::write(self.file(&format!("cmd-{0}", what)), "").map_err(|e| tf!("Could not write to {0}: {1}", self.dir, e))
    }

    pub fn action(&self, k: &str) -> Result<String, String> {
        let not_signed_in = || Err(tr!("Sign in to OneDrive first.").to_string());
        match k {
            "sign_in" => {
                let p = self.provider();
                if p.client_id.is_empty() {
                    return Err(tr!("This build has no Microsoft application ID yet: set your own Application (client) ID in this plugin's Settings (docs/plugins.md explains how).").into());
                }
                // from the file: the one just chosen may not be in memory yet
                let root = folder(&self.read_settings().unwrap_or_default().folder)?;
                if let Some(why) = taken(&self.dir, &root, true) {
                    return Err(why);
                }
                if let Some(other) = microsoft_syncs(&root) {
                    return Err(tf!("Microsoft's OneDrive app already syncs {0}. Choose another folder in this plugin's Settings, or unlink the PC in that app.", other));
                }
                oauth::sign_in(&self.host, &p)?;
                let (_, me) = oauth::call(&self.host, &p, "GET", "https://graph.microsoft.com/v1.0/me?$select=mail,userPrincipalName", &[], None).unwrap_or((0, Json::Null));
                let who = me.str("mail").or(me.str("userPrincipalName")).unwrap_or("").to_string();
                if let Err(e) = oauth::signed_in_as(&self.host, &who) {
                    self.share_account("");
                    self.command("account")?;
                    return Err(e);
                }
                self.share_account(&who);
                self.command("account")?;
                Ok(tf!("Signed in{0}. {1} is now being synced with OneDrive.", if who.is_empty() { String::new() } else { format!(" as {who}") }, root))
            }
            "sign_out" => {
                oauth::sign_out(&self.host);
                self.host.set_setting("account", "");
                self.share_account("");
                self.command("account")?;
                Ok(tr!("Signed out. The files on this PC stay where they are.").into())
            }
            "pause" => {
                let f = self.file("paused");
                if std::path::Path::new(&f).exists() {
                    std::fs::remove_file(&f).map_err(|e| e.to_string())?;
                    Ok(tr!("Syncing again.").into())
                } else {
                    std::fs::write(&f, "").map_err(|e| e.to_string())?;
                    Ok(tr!("Paused. Press it again to resume.").into())
                }
            }
            _ if !oauth::signed_in(&self.host) => not_signed_in(),
            "sync_now" => {
                self.command("sync")?;
                Ok(tr!("Checking for changes.").into())
            }
            "problems" => {
                let s = lk(&self.status).clone();
                if s.problems.is_empty() {
                    return Ok(tf!("No problems. {0}", s.text));
                }
                let more = s.problems.len().saturating_sub(15);
                let mut t = s.problems.iter().take(15).cloned().collect::<Vec<_>>().join("\n");
                if more > 0 {
                    t.push_str(&tf!("\n...and {0} more", more));
                }
                Ok(t)
            }
            "confirm" => {
                if lk(&self.status).need != ANSWER {
                    return Ok(tr!("No deletions are waiting.").into());
                }
                self.command("confirm")?;
                Ok(tr!("The deletions go ahead. OneDrive and Windows keep them in their recycle bins.").into())
            }
            "reset" => {
                self.command("reset")?;
                Ok(tr!("Comparing everything again. Nothing is deleted.").into())
            }
            _ => Err(tf!("OneDrive Sync has no action {0}", k)),
        }
    }

    // ---- threads

    /// The settings as Rusty Explorer gave them to this copy, for all of them.
    fn share_settings(&self) {
        let j = self.host.info.lock().unwrap().at("settings").clone();
        let s = |k: &str| j.str(k).unwrap_or("").to_string();
        // a folder that was synced before there was a choice
        let known = || {
            let root = lk(&self.status).root.clone();
            if root.is_empty() { self.read_settings().map_or(String::new(), |s| s.folder) } else { root }
        };
        let new = Settings {
            folder: Some(s("folder").trim().to_string()).filter(|f| !f.is_empty()).unwrap_or_else(known),
            account: s("account"),
            only: s("only"),
            skip: s("skip"),
            client_id: s("client_id"),
            on_demand: j.bool("on_demand"),
            threads: s("threads").trim().parse().unwrap_or(THREADS).clamp(1, 32),
        };
        self.write_settings(&new);
    }
    /// Only who is signed in: this copy may not have heard of the last changes to the others.
    fn share_account(&self, who: &str) {
        if let Some(s) = self.read_settings() {
            self.write_settings(&Settings { account: who.into(), ..s });
        }
    }
    pub fn write_settings(&self, new: &Settings) {
        if self.read_settings().as_ref() == Some(new) {
            return;
        }
        let j = Json::obj(vec![("folder", (&new.folder).into()), ("account", (&new.account).into()), ("only", (&new.only).into()), ("skip", (&new.skip).into()), ("client_id", (&new.client_id).into()), ("on_demand", new.on_demand.into()), ("threads", new.threads.into())]);
        let tmp = self.file("settings.json.new");
        if std::fs::write(&tmp, j.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, self.file("settings.json"));
        }
    }
    fn read_settings(&self) -> Option<Settings> {
        let j = json::parse(&std::fs::read_to_string(self.file("settings.json")).ok()?).ok()?;
        let s = |k: &str| j.str(k).unwrap_or("").to_string();
        Some(Settings { folder: s("folder"), account: s("account"), only: s("only"), skip: s("skip"), client_id: s("client_id"), on_demand: j.bool("on_demand"), threads: j.num("threads").map_or(THREADS, |n| n as usize).clamp(1, 32) })
    }

    /// Every second: the settings, pause, what was asked, and what the syncing copy says.
    fn control(&self) {
        let modified = |f: &str| std::fs::metadata(self.file(f)).and_then(|m| m.modified()).ok();
        let mut seen = None;
        let take = |what: &str| std::fs::remove_file(self.file(&format!("cmd-{0}", what))).is_ok();
        while !self.host.stopping() {
            if let Some(s) = self.read_settings() {
                let changed = {
                    let mut mine = lk(&self.settings);
                    let c = *mine != s;
                    *mine = s;
                    c
                };
                if changed {
                    self.interrupt.store(true, SeqCst);
                }
            }
            self.paused.store(std::path::Path::new(&self.file("paused")).exists(), SeqCst);
            if self.leader.load(SeqCst) {
                if let Ok(dir) = std::fs::read_to_string(self.file("cmd-look")) {
                    if take("look") {
                        *lk(&self.look) = Some(dir);
                    }
                }
                self.live.save(&self.file("recent.json"));
                if take("account") {
                    self.interrupt.store(true, SeqCst);
                }
                if take("reset") {
                    self.reset.store(true, SeqCst);
                    self.force.store(true, SeqCst);
                }
                if take("confirm") {
                    self.confirm.store(true, SeqCst);
                    self.force.store(true, SeqCst);
                }
                if take("sync") {
                    self.force.store(true, SeqCst);
                }
            } else {
                self.interrupt.store(false, SeqCst);
                let now = modified("status.json");
                if now != seen {
                    seen = now;
                    let old = lk(&self.status).clone();
                    self.load_status();
                    let new = lk(&self.status).clone();
                    if new.root != old.root {
                        self.host.capabilities(self.capabilities());
                    }
                    self.host.refresh(if new.ok != old.ok || new.name != old.name || new.listing != old.listing { &["sidebar", "columns"] } else { &["columns"] });
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// The folder setting as a full path: "%USERPROFILE%\\OneDrive" -> "C:\\Users\\ada\\OneDrive".
pub fn folder(setting: &str) -> Result<String, String> {
    let s = setting.trim().trim_matches('"').replace('/', "\\");
    if s.is_empty() {
        return Err(tr!("choose the folder for this account first: in Control Panel > Rustify My Windows > Plugins, Settings of OneDrive Sync").into());
    }
    let mut out = String::new();
    let mut parts = s.split('%');
    out.push_str(parts.next().unwrap_or(""));
    while let Some(name) = parts.next() {
        match (std::env::var(name), parts.next()) {
            (Ok(v), Some(rest)) => {
                out.push_str(&v);
                out.push_str(rest);
            }
            _ => return Err(tf!("the folder {0} can't be understood", setting)),
        }
    }
    let out = out.trim_end_matches('\\').to_string();
    let b = out.as_bytes();
    let drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    if !drive || !out[3..].split('\\').all(disk::valid_name) {
        return Err(format!("the folder must be a full path like C:\\Users\\you\\OneDrive, not {setting}"));
    }
    // a whole profile, or Windows' own folders, would send far too much to OneDrive
    let k = key(&out);
    for v in ["USERPROFILE", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "LOCALAPPDATA", "APPDATA"] {
        let Ok(p) = std::env::var(v) else { continue };
        let p = key(&p);
        if disk::within(&p, &k) || (v != "USERPROFILE" && disk::within(&k, &p)) {
            return Err(tf!("{0} can't be synced: choose a folder of its own", out));
        }
    }
    Ok(out)
}

/// The path without links and short names, in lower case, also of a folder that isn't there yet.
fn real(path: &str) -> String {
    let mut have = std::path::PathBuf::from(path);
    let mut rest = vec![];
    loop {
        if let Ok(mut p) = std::fs::canonicalize(&have) {
            p.extend(rest.iter().rev());
            return key(p.display().to_string().trim_start_matches(r"\\?\").trim_end_matches('\\'));
        }
        let Some(name) = have.file_name().map(|n| n.to_os_string()) else { return key(path) };
        rest.push(name);
        have.pop();
    }
}
/// Why another account's folder keeps `root` from being this one's: it is the same, or one is inside
/// the other. The data folders of the accounts are next to each other. `all`: also ask those added
/// after this one.
pub fn taken(dir: &str, root: &str, all: bool) -> Option<String> {
    let split = |id: &str| -> (String, u32) {
        match id.split_once('~') {
            Some((b, n)) => (b.to_string(), n.parse().unwrap_or(0)),
            None => (id.to_string(), 1),
        }
    };
    let dir = dir.trim_end_matches('\\');
    let (base, number) = split(disk::name_of(dir));
    let mine = real(root);
    for e in std::fs::read_dir(disk::parent_of(dir)).ok()?.flatten() {
        let (b, n) = split(&e.file_name().to_string_lossy());
        if b != base || n == number || (n > number && !all) {
            continue;
        }
        let Some(j) = std::fs::read_to_string(e.path().join("settings.json")).ok().and_then(|t| json::parse(&t).ok()) else { continue };
        let Ok(theirs) = folder(j.str("folder").unwrap_or("")) else { continue };
        let other = real(&theirs);
        if disk::within(&mine, &other) || disk::within(&other, &mine) {
            let who = j.str("account").filter(|a| !a.is_empty()).unwrap_or(tr!("another account"));
            return Some(tf!("{0} is the folder of {1}, and each account needs a folder of its own, outside of the others. Choose another one in this plugin's Settings", theirs, who));
        }
    }
    None
}

/// The folder of Microsoft's OneDrive app that is this one, in it or around it.
pub fn microsoft_syncs(root: &str) -> Option<String> {
    microsoft_folders().into_iter().find(|f| disk::within(&key(root), &key(f)) || disk::within(&key(f), &key(root)))
}
/// Folders that Microsoft's OneDrive app syncs on this PC, if it's there.
pub fn microsoft_folders() -> Vec<String> {
    let base = r"Software\Microsoft\OneDrive\Accounts";
    win::reg_subkeys(win::HKCU, base)
        .iter()
        .filter_map(|k| win::reg_str(win::HKCU, &format!(r"{base}\{k}"), "UserFolder"))
        .map(|f| f.trim_end_matches('\\').to_string())
        .filter(|f| std::path::Path::new(f).is_dir())
        .collect()
}

struct Plug(OnceLock<Arc<Shared>>);

impl Plugin for Plug {
    fn initialize(&self, host: &Arc<Host>, _p: &Json) -> Result<Json, String> {
        let dir = host.data_dir();
        if dir.is_empty() {
            return Err(tr!("no data folder").into());
        }
        let _ = std::fs::create_dir_all(&dir);
        let sh = Arc::new(Shared {
            host: host.clone(),
            dir,
            db: Mutex::new(Db::default()),
            settings: Mutex::new(Settings::default()),
            problems: Mutex::new(BTreeMap::new()),
            status: Mutex::new(Status::default()),
            told: Mutex::new(None),
            toasts: Mutex::new(HashSet::new()),
            leader: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            interrupt: AtomicBool::new(false),
            force: AtomicBool::new(false),
            confirm: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            cloudy: AtomicBool::new(true),
            look: Mutex::new(None),
            live: Live::default(),
            db_read: Mutex::new(None),
        });
        sh.load_status();
        sh.share_settings();
        *lk(&sh.settings) = sh.read_settings().unwrap_or_default();
        let _ = self.0.set(sh.clone());
        let caps = sh.capabilities();
        let s = sh.clone();
        std::thread::spawn(move || {
            // so that it is in the Settings too
            let f = s.settings().folder;
            if s.host.setting("folder").trim().is_empty() && !f.is_empty() {
                s.host.set_setting("folder", &f);
            }
            s.control()
        });
        std::thread::spawn(move || {
            let lock = disk::Leader::new(&sh.slot());
            while !lock.take(2000) {
                if sh.host.stopping() {
                    return;
                }
            }
            sh.leader.store(true, SeqCst);
            sh.live.load(&sh.file("recent.json"));
            let s = sh.clone();
            std::thread::spawn(move || tray::run(s));
            engine::run(sh);
        });
        Ok(Json::obj(vec![("capabilities", caps)]))
    }

    fn request(&self, _host: &Arc<Host>, method: &str, p: &Json) -> Result<Json, String> {
        let sh = self.0.get().ok_or(tr!("not started"))?;
        match method {
            "sidebar.items" => Ok(sh.sidebar()),
            "columns.values" => {
                let names: Vec<String> = p.at("names").arr().iter().filter_map(|n| n.as_str().map(str::to_string)).collect();
                Ok(Json::obj(vec![("values", sh.values(p.str("folder").unwrap_or(""), &names))]))
            }
            "action" => Ok(Json::obj(vec![("message", sh.action(p.str("key").unwrap_or(""))?.into())])),
            _ => Err(tf!("OneDrive Sync doesn't know {0}", method)),
        }
    }

    fn notification(&self, _host: &Arc<Host>, method: &str, _p: &Json) {
        if let ("settings.changed", Some(sh)) = (method, self.0.get()) {
            sh.share_settings();
        }
    }
}

fn main() {
    i18n::init("onedrive-sync", lang_files!("lang"));
    cloud::see_placeholders();
    http::set_agent(&format!("RustyExplorer-OneDriveSync/{}", env!("CARGO_PKG_VERSION")));
    rpc::run_exe(Plug(OnceLock::new()));
    tray::remove();
}
