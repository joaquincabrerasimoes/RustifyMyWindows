//! The sync itself. One round:
//!
//! 1. ask OneDrive what changed since the last listing (`delta`), list the local folder;
//! 2. carry renames and moves over, first the local ones, then OneDrive's;
//! 3. compare each file with what it was at the last sync (`db.rs`) and copy, upload or delete.
//!
//! What it never does: overwrite a file changed on both sides (the local one is kept as
//! "name-PC.ext"), delete a file that changed on the other side, take an unreadable or missing
//! folder for a deleted one, or delete a large part of the files without asking.
//!
//! The first listing of a large OneDrive takes minutes. Meanwhile `first_listing` already creates
//! folders and placeholders for what it has read, and looks into folders on its own from the top
//! down (the one open in Rusty Explorer first). It only ever adds: nothing is compared, uploaded or
//! deleted before the listing is complete. Closed halfway, it goes on where it was.
//!
//! With online-only files (`cloud.rs`) a new file of OneDrive only gets a placeholder. Sizes and
//! times of placeholders are the real ones, so the comparison is the same; and one whose content
//! isn't here, and that Windows says is in sync, can't have changes of its own.
use crate::cloud::{self, Cloud, Pin};
use crate::db::{Base, Db, Filter, Place, Rem};
use crate::disk::{self, abs, join, key, name_of, parent_of, Loc, Tree};
use crate::graph::{self, answer, item, Client, Fail, Res, GRAPH};
use crate::hash::{self, QuickXor};
use crate::json::{self, Json};
use crate::live::Did;
use crate::net::{self, Reply};
use crate::{http, lk, oauth, time, Shared};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const SELECT: &str = "id,name,size,eTag,cTag,parentReference,file,folder,package,remoteItem,root,deleted,malware,fileSystemInfo";
/// Upload pieces: a multiple of 320 KiB, as OneDrive wants.
const PIECE: u64 = 32 * 320 * 1024;
/// Threads that create folders and placeholders on the disk.
const MAKERS: usize = 6;
/// Threads that look into folders ahead of the first listing, and how many folders they look into.
const LOOKERS: usize = 4;
const LOOK_AHEAD: usize = 3000;
/// OneDrive is asked for changes this often; local changes are seen at once.
const REMOTE_EVERY: Duration = Duration::from_secs(60);
const FULL_SCAN_EVERY: Duration = Duration::from_secs(30 * 60);
/// Downloads leave this much of the disk free.
const KEEP_FREE: u64 = 1 << 30;

enum Job {
    /// Download; `old` is the local file it replaces.
    Down { id: String, path: String, old: Option<Loc> },
    /// Upload; without an id it's a new file.
    Up { id: Option<String>, loc: Loc },
    /// Both sides have it and nobody knows whether they are equal.
    Merge { id: String, loc: Loc },
    /// An online-only file changed in OneDrive: only its placeholder does.
    Refresh { id: String, loc: Loc },
    /// Get the content of an online-only file (always kept on this device).
    Hydrate { loc: Loc },
    /// Make it online-only (free up space).
    Free { loc: Loc },
    /// Tell Windows it's in sync.
    Mark { id: String, loc: Loc },
}
impl Job {
    fn path(&self) -> &str {
        match self {
            Job::Down { path, .. } => path,
            Job::Up { loc, .. } | Job::Merge { loc, .. } | Job::Refresh { loc, .. } | Job::Hydrate { loc } | Job::Free { loc } | Job::Mark { loc, .. } => &loc.path,
        }
    }
}

/// Files sorted by folder, in groups of one folder.
fn by_folder(files: &[(String, String)]) -> Vec<&[(String, String)]> {
    files.chunk_by(|a, b| parent_of(&a.0) == parent_of(&b.0)).flat_map(|g| g.chunks(1000)).collect()
}

/// Deletes a partial download unless it was moved into place.
struct Temp(String);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What the threads of the first listing share.
struct Flow<'a> {
    /// The local folder as it was before.
    tree: &'a Tree,
    /// Items read, to be created here.
    news: Mutex<VecDeque<Vec<String>>>,
    more: Condvar,
    /// Items somebody already creates.
    claimed: Mutex<HashSet<String>>,
    /// Folders to look into, and those that were.
    ahead: Mutex<(VecDeque<String>, HashSet<String>)>,
    over: AtomicBool,
}
impl Flow<'_> {
    fn push(&self, ids: Vec<String>) {
        lk(&self.news).push_back(ids);
        self.more.notify_one();
    }
}
/// Ends the other threads, however the listing ends.
struct Over<'a>(&'a Flow<'a>);
impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.over.store(true, SeqCst);
        self.0.more.notify_all();
    }
}

pub struct Engine {
    sh: Arc<Shared>,
    filter: Filter,
    root: String,
    ready: bool,
    watch: Option<disk::Watch>,
    dirty: bool,
    force: bool,
    first: bool,
    waiting: bool,
    last_remote: Option<Instant>,
    last_scan: Option<Instant>,
    scan_took: Duration,
    next_try: Instant,
    failures: u32,
    stale: AtomicBool,
    soon: AtomicBool,
    copies: AtomicUsize,
    /// Paths with work or a problem in this round; other problems are over.
    seen: HashSet<String>,
    client: Arc<Client>,
    /// The connection to Windows' cloud files, and its folder.
    cloud: Option<(String, Cloud)>,
    /// New files are online-only.
    on_demand: bool,
    /// Files at the same time.
    threads: usize,
    /// Why there are no online-only files, when they were asked for.
    note: String,
    /// Files that could not be marked as synced for Windows (in use): not again for a while.
    unmarked: Mutex<HashMap<String, Instant>>,
}

/// Runs until the plugin stops (on its own thread).
pub fn run(sh: Arc<Shared>) {
    disk::com_init();
    let db = Db::load(&sh.file("state.jsonl"));
    *lk(&sh.db) = db;
    let client = Arc::new(Client::new(sh.clone()));
    let mut e = Engine {
        sh,
        filter: Filter::default(),
        root: String::new(),
        ready: false,
        watch: None,
        dirty: true,
        force: true,
        first: true,
        waiting: false,
        last_remote: None,
        last_scan: None,
        scan_took: Duration::ZERO,
        next_try: Instant::now(),
        failures: 0,
        stale: AtomicBool::new(false),
        soon: AtomicBool::new(false),
        copies: AtomicUsize::new(0),
        seen: HashSet::new(),
        client,
        cloud: None,
        on_demand: false,
        threads: 8,
        note: String::new(),
        unmarked: Mutex::new(HashMap::new()),
    };
    // at once: online-only files can be opened while the sync is paused or OneDrive isn't reached
    let last = lk(&e.sh.db).root.clone();
    if !last.is_empty() && std::path::Path::new(&last).is_dir() {
        e.attach(&last);
    }
    let mut signed_in = false;
    let mut asked: Option<Instant> = None;
    while !e.sh.host.stopping() {
        match &e.watch {
            Some(w) => e.dirty |= w.wait(1000),
            None => std::thread::sleep(Duration::from_secs(1)),
        }
        if e.sh.interrupt.swap(false, SeqCst) {
            // other settings or another account
            oauth::expire();
            e.ready = false;
            e.force = true;
            asked = None;
        }
        e.force |= e.sh.force.swap(false, SeqCst);
        e.dirty |= e.sh.dirty.swap(false, SeqCst);
        if e.force {
            e.next_try = Instant::now();
            lk(&e.sh.problems).clear();
        }
        if e.sh.paused.load(SeqCst) {
            e.sh.set_status(tr!("Paused"), false);
            continue;
        }
        if !signed_in || asked.map_or(true, |t| t.elapsed() > Duration::from_secs(60)) {
            if asked.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
                continue;
            }
            asked = Some(Instant::now());
            signed_in = oauth::signed_in(&e.sh.host);
        }
        if !signed_in {
            e.ready = false;
            e.sh.set_status_need(tr!("Not signed in. Use Sign in to OneDrive in this plugin's settings."), false, crate::SIGN_IN);
            continue;
        }
        if Instant::now() < e.next_try {
            continue;
        }
        let ask = e.force || e.last_remote.map_or(true, |t| t.elapsed() > REMOTE_EVERY);
        let calm = e.last_scan.map_or(true, |t| t.elapsed() > (e.scan_took * 5).max(Duration::from_secs(5)));
        if !(ask || (e.dirty && calm)) {
            continue;
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.round(ask))).unwrap_or_else(|_| {
            e.ready = false;
            Err(Fail::Abort(tr!("the sync failed unexpectedly").into()))
        });
        e.after(r);
    }
}

impl Engine {
    fn after(&mut self, r: Res<bool>) {
        self.force = false;
        let stale = self.stale.swap(false, SeqCst);
        let soon = self.soon.swap(false, SeqCst);
        match r {
            Ok(worked) => {
                self.failures = 0;
                self.first = false;
                if stale {
                    self.last_remote = None;
                }
                if stale || soon {
                    self.dirty = true;
                    self.next_try = Instant::now() + Duration::from_secs(10);
                }
                let copies = self.copies.swap(0, SeqCst);
                if copies > 0 {
                    self.sh.host.toast(
                        tr!("OneDrive: changed on both sides"),
                        &tf!("{0} file(s) were changed here and in OneDrive. Both versions were kept: this PC's has its name added.", copies),
                        &self.root,
                    );
                }
                let n = lk(&self.sh.problems).len();
                if !self.waiting {
                    if soon || stale {
                        self.sh.set_status(tr!("Waiting for files that are being changed"), true);
                    } else if n > 0 {
                        self.sh.set_status(&tf!("Up to date, except {0} item(s): see Show problems", n), true);
                    } else {
                        self.sh.set_status(&tf!("Up to date{0}", self.note), true);
                    }
                }
                if worked {
                    // one more look, in case one thing had to wait for another
                    self.dirty = true;
                    self.sh.host.refresh(&["columns"]);
                }
            }
            Err(f) => {
                self.dirty = true;
                if self.sh.stop() {
                    return; // paused, or asked to start again: the loop goes on from there
                }
                let msg = match f {
                    Fail::Abort(m) | Fail::Item(m) => m,
                    Fail::Stale => tr!("OneDrive changed meanwhile").into(),
                    Fail::Soon => tr!("files are being changed").into(),
                };
                self.failures += 1;
                self.last_remote = None;
                self.next_try = Instant::now() + Duration::from_secs((15u64 << self.failures.min(5)).min(300));
                self.sh.host.log("warn", &tf!("sync stopped: {0}", msg));
                let refused = crate::oauth::was_signed_out();
                self.sh.set_status_need(&tf!("Not syncing: {0}", msg), false, if refused { crate::SIGN_IN } else { "" });
                if refused {
                    self.sh.toast_once("signin", tr!("OneDrive: sign in again"), tr!("OneDrive Sync can't sign in any more. Sign in again in Control Panel > Rustify My Windows > Plugins."));
                }
            }
        }
    }

    // -------------------------------------------------------------- Microsoft Graph

    fn stop(&self) -> bool {
        self.sh.stop()
    }

    fn rest(&self, secs: u64) -> Res<()> {
        graph::rest(secs, &|| self.stop())
    }
    fn authed(&self, method: &str, url: &str, headers: &[String], body: Option<&[u8]>) -> Res<Reply> {
        self.client.authed(method, url, headers, body, &|| self.stop())
    }

    /// A Graph call that must succeed, with its JSON answer.
    fn graph(&self, method: &str, url: &str, headers: &[String], body: Option<&Json>) -> Res<Json> {
        let text = body.map(|b| b.to_string());
        let mut h = headers.to_vec();
        if text.is_some() {
            h.push("Content-Type: application/json; charset=utf-8".into());
        }
        let r = self.authed(method, url, &h, text.as_deref().map(str::as_bytes))?;
        answer(&r)
    }

    /// What changed in OneDrive since the last time. Answers whether anything did.
    fn delta(&self) -> Res<bool> {
        let start = format!("{GRAPH}/me/drive/root/delta?$select={SELECT}&$top=1000");
        let (link, first) = {
            let db = lk(&self.sh.db);
            (db.link.clone(), db.partial || (db.link.is_empty() && db.remote.is_empty()))
        };
        if first {
            return self.first_listing(if link.is_empty() { start } else { link });
        }
        let mut full = link.is_empty();
        let mut url = if full { start.clone() } else { link };
        let mut root_id: Option<String> = None;
        // the last mention of an item counts
        let mut news: HashMap<String, Option<Rem>> = HashMap::new();
        let last = loop {
            if self.stop() {
                return Err(Fail::Abort("stopped".into()));
            }
            let r = self.authed("GET", &url, &[], None)?;
            if r.status == 410 && !full {
                // the link is too old: list everything
                full = true;
                news.clear();
                url = start.clone();
                continue;
            }
            let j = answer(&r).map_err(|f| match f {
                Fail::Stale => Fail::Abort(tr!("OneDrive didn't answer the listing").into()),
                f => f,
            })?;
            for it in j.at("value").arr() {
                let Some(id) = it.str("id") else { continue };
                if it.get("root").is_some() {
                    root_id = Some(id.to_string());
                } else if it.get("deleted").is_some() {
                    news.insert(id.to_string(), None);
                } else if let Some(r) = item(it, "") {
                    news.insert(id.to_string(), Some(r));
                }
            }
            if news.len() > 2000 {
                self.sh.progress(&tf!("Reading the list of files: {0}", news.len()));
            }
            if let Some(n) = j.str("@odata.nextLink") {
                url = n.to_string();
            } else if let Some(d) = j.str("@odata.deltaLink") {
                break d.to_string();
            } else {
                return Err(Fail::Abort(tr!("OneDrive's listing was cut short").into()));
            }
        };
        let mut db = lk(&self.sh.db);
        let mut changed = false;
        if let Some(r) = root_id {
            db.root_id = r;
        }
        if db.root_id.is_empty() {
            return Err(Fail::Abort(tr!("OneDrive's listing has no root folder").into()));
        }
        if full {
            let old: Vec<String> = db.remote.keys().filter(|id| !news.contains_key(*id)).cloned().collect();
            changed |= !old.is_empty();
            for id in old {
                db.del_remote(&id);
            }
        }
        let mut dead: Vec<String> = vec![];
        for (id, r) in news {
            match r {
                Some(r) => {
                    if db.remote.get(&id) != Some(&r) {
                        changed = true;
                        db.put_remote(&id, r);
                    }
                }
                None if db.remote.contains_key(&id) => {
                    if db.remote[&id].dir {
                        dead.push(id);
                    } else {
                        changed = true;
                        db.del_remote(&id);
                    }
                }
                None => {}
            }
        }
        // what is still in a deleted folder went with it (what was moved out has another parent now)
        if !dead.is_empty() {
            changed = true;
            while let Some(id) = dead.pop() {
                dead.extend(db.kids.get(&id).into_iter().flatten().cloned());
                db.del_remote(&id);
            }
        }
        if full && !db.remote.is_empty() && !db.remote.values().any(|r| r.parent == db.root_id) {
            return Err(Fail::Abort(tr!("OneDrive's listing doesn't lead to its root folder").into()));
        }
        db.link = last;
        db.save_head();
        Ok(changed)
    }

    // -------------------------------------------------------------- the first listing

    fn first_listing(&self, url: String) -> Res<bool> {
        let _count = self.sh.live.count(tr!("Reading the list of files"), 0);
        self.sh.set_listing(true);
        let r = self.first_listing_(url);
        self.sh.set_listing(false);
        r
    }
    fn first_listing_(&self, url: String) -> Res<bool> {
        let tree = disk::scan(&self.root, &|k, d| self.filter.wants(k, d), true, &|| self.stop()).map_err(Fail::Abort)?;
        let (root, read) = {
            let mut db = lk(&self.sh.db);
            db.partial = true;
            // going on after a restart: what was read before that may not be here yet
            (db.root_id.clone(), db.remote.keys().cloned().collect::<Vec<String>>())
        };
        let flow = Flow {
            tree: &tree,
            news: Mutex::new(read.chunks(1000).map(|c| c.to_vec()).collect()),
            more: Condvar::new(),
            claimed: Mutex::new(HashSet::new()),
            ahead: Mutex::new((VecDeque::from([root]), HashSet::new())),
            over: AtomicBool::new(false),
        };
        std::thread::scope(|s| {
            let _over = Over(&flow);
            for _ in 0..MAKERS {
                s.spawn(|| self.make_all(&flow));
            }
            for _ in 0..LOOKERS {
                s.spawn(|| self.look_ahead(&flow));
            }
            self.list_all(url, &flow)
        })
    }

    /// OneDrive's own listing, page by page. Each is kept as it comes, with where the next one is.
    fn list_all(&self, mut url: String, flow: &Flow) -> Res<bool> {
        let mut told = Instant::now();
        loop {
            if told.elapsed() > Duration::from_secs(10) {
                told = Instant::now();
                self.sh.host.refresh(&["sidebar"]); // its tree shows folders that came meanwhile
            }
            if self.stop() {
                return Err(Fail::Abort("stopped".into()));
            }
            let r = self.authed("GET", &url, &[], None)?;
            if r.status == 410 {
                // too old to go on: the next round lists everything, and then compares
                let mut db = lk(&self.sh.db);
                db.drop_guesses();
                db.link.clear();
                db.partial = false;
                db.save_head();
                return Err(Fail::Abort(tr!("OneDrive wants the listing to start again").into()));
            }
            let j = answer(&r).map_err(|f| match f {
                Fail::Stale => Fail::Abort(tr!("OneDrive didn't answer the listing").into()),
                f => f,
            })?;
            let (next, last) = (j.str("@odata.nextLink"), j.str("@odata.deltaLink"));
            let mut ids = vec![];
            let read = {
                let mut db = lk(&self.sh.db);
                for it in j.at("value").arr() {
                    let Some(id) = it.str("id") else { continue };
                    if it.get("root").is_some() {
                        db.root_id = id.to_string();
                    } else if it.get("deleted").is_some() {
                        for x in db.subtree(id) {
                            db.del_remote(&x);
                        }
                    } else if let Some(r) = item(it, "") {
                        db.put_remote(id, r);
                        ids.push(id.to_string());
                    }
                }
                match (next, last) {
                    (Some(n), _) => db.link = n.to_string(),
                    (_, Some(d)) => {
                        db.drop_guesses();
                        if db.root_id.is_empty() || (!db.remote.is_empty() && !db.kids.contains_key(&db.root_id)) {
                            return Err(Fail::Abort(tr!("OneDrive's listing doesn't lead to its root folder").into()));
                        }
                        db.link = d.to_string();
                        db.partial = false;
                    }
                    _ => return Err(Fail::Abort(tr!("OneDrive's listing was cut short").into())),
                }
                db.save_head();
                db.remote.len()
            };
            self.sh.live.set_done(read);
            self.sh.progress(&tf!("Reading the list of files: {0}. You can already open them", read));
            if next.is_none() {
                return Ok(true);
            }
            flow.push(ids);
            url = next.unwrap_or_default().to_string();
        }
    }

    /// The names of what is in the folders, from the top down, before the listing gets there.
    fn look_ahead(&self, flow: &Flow) {
        let done = || flow.over.load(SeqCst) || self.stop();
        while !done() {
            // the folder the user looks at goes first
            let asked = lk(&self.sh.look).take().and_then(|p| {
                let db = lk(&self.sh.db);
                db.find(&p).or_else(|| db.by_path.get(&key(&p)).cloned())
            });
            let id = {
                let mut a = lk(&flow.ahead);
                let (queue, seen) = &mut *a;
                let next = match asked.filter(|id| !seen.contains(id)) {
                    Some(id) => Some(id),
                    None if seen.len() < LOOK_AHEAD => queue.pop_front(),
                    None => None,
                };
                next.filter(|id| !id.is_empty() && seen.insert(id.clone()))
            };
            let Some(id) = id else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let mut url = format!("{GRAPH}/me/drive/items/{}/children?$select={SELECT}&$top=1000", http::form_encode(&id));
            while !done() {
                // the listing itself tells what is wrong, if something is
                let Ok(j) = self.client.authed("GET", &url, &[], None, &done).and_then(|r| answer(&r)) else { break };
                let (mut ids, mut dirs) = (vec![], vec![]);
                {
                    let mut db = lk(&self.sh.db);
                    for it in j.at("value").arr() {
                        let (Some(id), Some(r)) = (it.str("id"), item(it, &id)) else { continue };
                        // it may have come to its end just now: only its own word counts then
                        if flow.over.load(SeqCst) || !db.partial {
                            return;
                        }
                        if r.dir && !r.held {
                            dirs.push(id.to_string());
                        }
                        ids.push(id.to_string());
                        db.guess_remote(id, r);
                    }
                }
                flow.push(ids);
                lk(&flow.ahead).0.extend(dirs);
                match j.str("@odata.nextLink") {
                    Some(n) => url = n.to_string(),
                    None => break,
                }
            }
        }
    }

    fn make_all(&self, flow: &Flow) {
        loop {
            let ids = {
                let mut g = lk(&flow.news);
                loop {
                    // what is left is created after the listing, with everything else
                    if flow.over.load(SeqCst) || self.stop() {
                        return;
                    }
                    match g.pop_front() {
                        Some(v) => break v,
                        None => g = flow.more.wait_timeout(g, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0,
                    }
                }
            };
            self.make_early(ids, flow);
        }
    }

    /// Folders and placeholders for new items, where nothing is in the way. Anything else, and what
    /// goes wrong, is left to `compare`.
    fn make_early(&self, mut todo: Vec<String>, flow: &Flow) {
        let (mut dirs, mut files) = (vec![], vec![]);
        {
            let db = lk(&self.sh.db);
            let mut claimed = lk(&flow.claimed);
            while let Some(id) = todo.pop() {
                let Some(r) = db.remote.get(&id).filter(|_| !claimed.contains(&id)) else { continue };
                // when a folder above it isn't known yet, that one brings it along
                let Place::Path(p) = db.place(&id, &self.filter) else { continue };
                claimed.insert(id.clone());
                if r.dir {
                    todo.extend(db.kids.get(&id).into_iter().flatten().filter(|k| !claimed.contains(*k)).cloned());
                }
                if db.base.contains_key(&id) || db.by_path.contains_key(&key(&p)) || flow.tree.is_blocked(&p) {
                    continue;
                }
                if r.dir {
                    dirs.push((p, id));
                } else if self.on_demand && r.size > 0 {
                    files.push((p, id));
                }
            }
        }
        dirs.sort();
        for (p, id) in dirs {
            let there = match disk::stat(&abs(&self.root, &p)) {
                Some((dir, ..)) => dir,
                None => self.make_dir(&p).is_ok(),
            };
            if there {
                self.adopt_dir(&id, &p, 0);
            }
        }
        files.sort_by(|a, b| (parent_of(&a.0), &a.0).cmp(&(parent_of(&b.0), &b.0)));
        for g in by_folder(&files) {
            if flow.over.load(SeqCst) || self.stop() {
                return;
            }
            let _ = self.placeholders_of(g, false);
        }
    }

    /// A folder that is new in OneDrive, kept on this device if the one it's in is.
    fn make_dir(&self, path: &str) -> std::io::Result<()> {
        let full = abs(&self.root, path);
        std::fs::create_dir_all(&full)?;
        if disk::attributes(&abs(&self.root, parent_of(path))) & disk::ATTR_PINNED != 0 {
            cloud::set_pin(&full, Pin::Keep);
        }
        Ok(())
    }

    // -------------------------------------------------------------- a round

    /// Connect the folder to Windows' cloud files; without them everything is downloaded.
    fn attach(&mut self, root: &str) {
        if self.cloud.as_ref().is_some_and(|(r, _)| r == root) {
            return;
        }
        self.cloud = None;
        match cloud::connect(root, self.sh.clone(), self.client.clone()) {
            Ok(c) => self.cloud = Some((root.to_string(), c)),
            Err(e) => self.sh.host.log("warn", &tf!("no online-only files: {0}", e)),
        }
    }

    /// Checks before the first round, and after the settings or the account changed.
    fn prepare(&mut self) -> Res<()> {
        self.watch = None;
        let s = self.sh.settings();
        let root = crate::folder(&s.folder).map_err(Fail::Abort)?;
        self.filter = Filter { only: Filter::parse(&s.only), skip: Filter::parse(&s.skip) };
        if let Some(other) = crate::microsoft_syncs(&root) {
            return Err(Fail::Abort(tf!("Microsoft's OneDrive app already syncs {0}. Choose another folder, or unlink the PC in that app", other)));
        }
        // Rusty Explorer doesn't let the user choose such a folder; should it happen anyway, the account
        // that was added last gives way
        if let Some(why) = crate::taken(&self.sh.dir, &root, false) {
            return Err(Fail::Abort(why));
        }
        self.sh.set_status(tr!("Connecting to OneDrive"), true);
        let d = self.graph("GET", &format!("{GRAPH}/me/drive?$select=id,driveType,owner,quota,webUrl"), &[], None)?;
        let drive = d.str("id").unwrap_or("").to_string();
        if drive.is_empty() {
            return Err(Fail::Abort(tr!("this account has no OneDrive").into()));
        }
        self.sh.set_account(&d);
        // known from the start, so that folders have their place while the first listing goes on
        let top = self.graph("GET", &format!("{GRAPH}/me/drive/root?$select=id"), &[], None)?.str("id").unwrap_or("").to_string();
        let mut db = lk(&self.sh.db);
        let same_root = key(&db.root) == key(&root);
        if !db.drive.is_empty() && db.drive != drive {
            if same_root {
                return Err(Fail::Abort(tf!("{0} has the files of another account. Choose another folder for this one", root)));
            }
            db.clear_base();
            db.clear_remote();
        } else if !same_root {
            db.clear_base();
        }
        let is_dir = std::path::Path::new(&root).is_dir();
        if !is_dir && !db.base.is_empty() {
            return Err(Fail::Abort(tf!("the folder {0} is missing. Put it back, or press Start over to download everything again", root)));
        }
        if !is_dir {
            std::fs::create_dir_all(&root).map_err(|e| Fail::Abort(tf!("can't create {0}: {1}", root, e)))?;
        }
        db.root = root.clone();
        db.drive = drive;
        if db.root_id.is_empty() {
            db.root_id = top;
        }
        db.compact().map_err(Fail::Abort)?;
        drop(db);
        self.watch = disk::Watch::new(&abs(&root, ""));
        self.attach(&root);
        self.on_demand = s.on_demand && self.cloud.is_some();
        self.sh.cloudy.store(self.on_demand, SeqCst);
        self.threads = s.threads;
        self.note = if s.on_demand && self.cloud.is_none() { tr!(". Everything is downloaded: Windows' cloud files driver isn't available for this folder").into() } else { String::new() };
        self.root = root.clone();
        self.dirty = true;
        self.ready = true;
        self.sh.set_root(&root);
        Ok(())
    }

    /// Answers whether anything was done.
    fn round(&mut self, ask: bool) -> Res<bool> {
        if self.sh.reset.swap(false, SeqCst) {
            let mut db = lk(&self.sh.db);
            db.clear_base();
            db.compact().map_err(Fail::Abort)?;
            drop(db);
            self.ready = false;
        }
        if !self.ready {
            self.prepare()?;
        }
        lk(&self.sh.db).check().map_err(Fail::Abort)?;
        let mut news = false;
        // never compare with half a listing
        let ask = ask || {
            let db = lk(&self.sh.db);
            db.partial || db.link.is_empty()
        };
        if ask {
            news = self.delta()?;
            self.last_remote = Some(Instant::now());
        }
        let confirmed = self.sh.confirm.swap(false, SeqCst);
        let retry = lk(&self.sh.problems).values().any(|p| p.fails > 0 && p.next <= Instant::now());
        let old = self.last_scan.map_or(true, |t| t.elapsed() > FULL_SCAN_EVERY);
        if !(news || self.dirty || self.force || confirmed || retry || old) {
            return Ok(false);
        }

        // changes from here on belong to the next round
        self.dirty = false;
        if let Some(w) = &self.watch {
            w.wait(0);
        }
        let started = Instant::now();
        let filter = self.filter.clone();
        let mut tree = disk::scan(&self.root, &|k, d| filter.wants(k, d), self.first, &|| self.stop()).map_err(Fail::Abort)?;
        self.scan_took = started.elapsed();
        self.last_scan = Some(Instant::now());
        self.sh.live.seen(&tree, started);
        self.seen.clear();

        let mut worked = self.local_moves(&tree)?;
        worked |= self.remote_moves(&mut tree)?;
        worked |= self.compare(&mut tree, confirmed)?;
        let seen = std::mem::take(&mut self.seen);
        lk(&self.sh.problems).retain(|k, _| seen.contains(k));
        self.sh.save();
        // our own changes also woke the watcher; the next round finds nothing to do
        Ok(worked)
    }

    /// Note that there is work for `path`; answers whether it is time to do it (after a failure
    /// it waits longer each time).
    fn may(&mut self, path: &str) -> bool {
        let k = key(path);
        let ok = lk(&self.sh.problems).get(&k).map_or(true, |p| p.next <= Instant::now());
        self.seen.insert(k);
        ok
    }
    /// Something the user should know about, that no retry will fix.
    fn notice(&mut self, path: &str, msg: &str) {
        self.seen.insert(key(path));
        self.sh.problem(path, msg, false);
    }
    /// The outcome of the work on one item. Only what stops everything is passed on.
    fn done(&self, path: &str, r: Res<()>) -> Res<()> {
        match r {
            Ok(()) => {
                lk(&self.sh.problems).remove(&key(path));
            }
            Err(Fail::Item(m)) => {
                self.sh.host.log("info", &format!("{path}: {m}"));
                self.sh.problem(path, &m, true);
            }
            Err(Fail::Stale) => {
                self.stale.store(true, SeqCst);
                self.sh.problem(path, tr!("it changed in OneDrive meanwhile"), true);
            }
            Err(Fail::Soon) => self.soon.store(true, SeqCst),
            Err(f) => return Err(f),
        }
        Ok(())
    }

    /// Files and folders renamed or moved on this PC, found by their NTFS file ID.
    fn local_moves(&mut self, tree: &Tree) -> Res<bool> {
        let (mut ids, mut by_fid) = {
            let db = lk(&self.sh.db);
            let ids: Vec<(usize, String)> = db
                .base
                .iter()
                .filter(|(_, b)| tree.get(&b.path).map_or(true, |l| l.dir != b.dir || name_of(&l.path) != name_of(&b.path)))
                .map(|(id, b)| (b.path.len(), id.clone()))
                .collect();
            let by_fid: HashMap<(u64, bool), &Loc> = if ids.is_empty() {
                HashMap::new()
            } else {
                tree.items.iter().filter(|(k, l)| l.fid != 0 && !db.by_path.contains_key(*k)).map(|(_, l)| ((l.fid, l.dir), l)).collect()
            };
            (ids, by_fid)
        };
        ids.sort(); // folders before what is in them
        let mut worked = false;
        for (_, id) in ids {
            // read again: moving its folder may have settled this one
            let (b, place) = {
                let db = lk(&self.sh.db);
                let Some(b) = db.base.get(&id).cloned() else { continue };
                (b, db.place(&id, &self.filter))
            };
            if tree.is_blocked(&b.path) {
                continue;
            }
            let to = match tree.get(&b.path).filter(|l| l.dir == b.dir) {
                Some(l) if name_of(&l.path) == name_of(&b.path) => continue,
                Some(l) => l.clone(), // only the case of the name changed
                None => match by_fid.remove(&(b.fid, b.dir)) {
                    Some(l) if b.fid != 0 && !lk(&self.sh.db).by_path.contains_key(&key(&l.path)) => l.clone(),
                    _ => continue,
                },
            };
            match place {
                Place::Path(p) if p == b.path => {
                    if !self.may(&to.path) {
                        continue;
                    }
                    let r = self.move_remote(&id, &b, &to, tree);
                    worked |= r.is_ok();
                    self.done(&to.path, r)?;
                }
                // moved in OneDrive too: that one wins, remote_moves takes it there
                Place::Path(_) => lk(&self.sh.db).moved(&b.path, &to.path),
                _ => {}
            }
        }
        Ok(worked)
    }

    fn move_remote(&self, id: &str, b: &Base, to: &Loc, tree: &Tree) -> Res<()> {
        let parent = self.remote_dir(parent_of(&to.path), tree)?;
        let etag = lk(&self.sh.db).remote.get(id).map(|r| r.etag.clone()).unwrap_or_default();
        let h = if b.dir || etag.is_empty() { vec![] } else { vec![format!("If-Match: {etag}")] };
        let body = Json::obj(vec![("parentReference", Json::obj(vec![("id", (&parent).into())])), ("name", name_of(&to.path).into())]);
        let j = self.graph("PATCH", &format!("{GRAPH}/me/drive/items/{}", http::form_encode(id)), &h, Some(&body))?;
        let r = item(&j, &parent).ok_or(Fail::Stale)?;
        let mut db = lk(&self.sh.db);
        db.put_remote(id, r);
        db.moved(&b.path, &to.path);
        self.sh.live.record(Did::Moved, &to.path);
        Ok(())
    }

    /// Files and folders renamed or moved in OneDrive.
    fn remote_moves(&mut self, tree: &mut Tree) -> Res<bool> {
        let mut worked = false;
        for last in [false, false, false, true] {
            let mut todo: Vec<(usize, String)> = {
                let db = lk(&self.sh.db);
                db.base
                    .iter()
                    .filter_map(|(id, b)| match db.place(id, &self.filter) {
                        Place::Path(p) if p != b.path => Some((p.len(), id.clone())),
                        _ => None,
                    })
                    .collect()
            };
            if todo.is_empty() {
                break;
            }
            todo.sort();
            for (_, id) in todo {
                let (b, to) = {
                    let db = lk(&self.sh.db);
                    let Some(b) = db.base.get(&id).cloned() else { continue };
                    match db.place(&id, &self.filter) {
                        Place::Path(p) if p != b.path => (b, p),
                        _ => continue, // went along with its folder
                    }
                };
                if tree.is_blocked(&b.path) || tree.is_blocked(&to) {
                    continue;
                }
                if tree.get(&b.path).map_or(true, |l| l.dir != b.dir) {
                    // deleted here, moved there: it comes back at its new place
                    lk(&self.sh.db).del_base(&id);
                    continue;
                }
                if key(&b.path) != key(&to) && tree.get(&to).is_some() {
                    let tracked = lk(&self.sh.db).by_path.contains_key(&key(&to));
                    if tracked {
                        // its place may be free once that one has moved
                        if last {
                            self.notice(&to, tr!("another file is in its place"));
                        }
                        continue;
                    }
                    if let Err(m) = self.keep_copy(&to, tree) {
                        self.notice(&to, &m);
                        continue;
                    }
                }
                if !self.may(&to) {
                    continue;
                }
                let _ = std::fs::create_dir_all(abs(&self.root, parent_of(&to)));
                match disk::rename(&abs(&self.root, &b.path), &abs(&self.root, &to), false) {
                    Ok(()) => {
                        tree.moved(&b.path, &to);
                        lk(&self.sh.db).moved(&b.path, &to);
                        self.sh.live.record(Did::Moved, &to);
                        worked = true;
                        self.done(&to, Ok(()))?;
                    }
                    Err(m) => self.done(&to, Err(Fail::Item(m)))?,
                }
            }
        }
        Ok(worked)
    }

    /// Rename what is at `path` to "name-PC.ext", out of the way of OneDrive's version. It is
    /// uploaded under that name afterwards.
    fn keep_copy(&self, path: &str, tree: &mut Tree) -> Result<(), String> {
        let to = self.copy_name(path);
        disk::rename(&abs(&self.root, path), &abs(&self.root, &to), false)?;
        tree.moved(path, &to);
        self.copies.fetch_add(1, SeqCst);
        Ok(())
    }
    fn copy_name(&self, path: &str) -> String {
        let pc = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
        let name = name_of(path);
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => name.split_at(i),
            _ => (name, ""),
        };
        (1..)
            .map(|n| join(parent_of(path), &if n == 1 { format!("{stem}-{pc}{ext}") } else { format!("{stem}-{pc}-{n}{ext}") }))
            .find(|p| disk::stat(&abs(&self.root, p)).is_none())
            .unwrap_or_default()
    }

    /// Everything else: compare, then create, copy and delete.
    fn compare(&mut self, tree: &mut Tree, confirmed: bool) -> Res<bool> {
        let mut new_dirs: Vec<(String, String)> = vec![]; // (path, id) in OneDrive only
        let mut jobs: Vec<Job> = vec![];
        let mut del_remote: HashSet<String> = HashSet::new();
        let mut gone_files: Vec<(String, Loc)> = vec![];
        let mut gone_dirs: Vec<(String, String)> = vec![]; // (path, id)
        let mut forget: Vec<String> = vec![];
        let mut left_out: Vec<Base> = vec![];
        let mut update: Vec<(String, Base)> = vec![];
        let mut claimed: HashSet<String> = HashSet::new();
        let mut online: Vec<(String, String)> = vec![]; // (path, id): new, only a placeholder
        let mut bad_names: Vec<String> = vec![];
        let mut worked = false;
        {
            let db_ref = self.sh.clone();
            let db = lk(&db_ref.db);
            for (id, r) in &db.remote {
                let b = db.base.get(id);
                let p = match db.place(id, &self.filter) {
                    Place::Path(p) => p,
                    Place::Held => {
                        if !disk::valid_name(&r.name) {
                            bad_names.push(r.name.clone());
                        }
                        continue;
                    }
                    _ => continue,
                };
                if p.is_empty() || tree.is_blocked(&p) {
                    continue;
                }
                let Some(b) = b else {
                    if db.by_path.contains_key(&key(&p)) {
                        continue; // the item that was there has to go first
                    }
                    claimed.insert(key(&p));
                    if r.dir {
                        new_dirs.push((p, id.clone()));
                    } else if self.may(&p) {
                        if self.on_demand && r.size > 0 && tree.get(&p).is_none() {
                            online.push((p, id.clone()));
                            continue;
                        }
                        jobs.push(match tree.get(&p) {
                            Some(l) if !l.dir && l.untouched_online() => Job::Refresh { id: id.clone(), loc: l.clone() },
                            Some(l) if !l.dir => Job::Merge { id: id.clone(), loc: l.clone() },
                            _ => Job::Down { id: id.clone(), path: p, old: None },
                        });
                    }
                    continue;
                };
                if p != b.path {
                    continue; // couldn't be moved yet
                }
                let l = tree.get(&p).filter(|l| l.dir == b.dir);
                let same = b.same_remote(r);
                match l {
                    None if r.dir || same => {
                        if self.may(&p) {
                            del_remote.insert(id.clone());
                        }
                    }
                    // deleted here but changed there: the change wins
                    None => {
                        if self.may(&p) {
                            if self.on_demand && r.size > 0 {
                                online.push((p, id.clone()));
                            } else {
                                jobs.push(Job::Down { id: id.clone(), path: p, old: None });
                            }
                        }
                    }
                    Some(l) if r.dir || (same && l.same_file(b.size, b.mtime)) => {
                        if b.fid != l.fid || (!r.dir && b.ctag != r.ctag) {
                            update.push((id.clone(), Base { fid: l.fid, ctag: r.ctag.clone(), ..b.clone() }));
                        }
                        jobs.extend(self.cloud_job(id, l));
                    }
                    // only its date was changed: there is no content here to upload
                    Some(l) if same && l.untouched_online() => update.push((id.clone(), Base { mtime: l.mtime, fid: l.fid, ..b.clone() })),
                    Some(l) => {
                        if !self.may(&p) {
                            continue;
                        }
                        jobs.push(if l.untouched_online() {
                            Job::Refresh { id: id.clone(), loc: l.clone() }
                        } else if same {
                            Job::Up { id: Some(id.clone()), loc: l.clone() }
                        } else if l.same_file(b.size, b.mtime) {
                            Job::Down { id: id.clone(), path: p, old: Some(l.clone()) }
                        } else {
                            Job::Merge { id: id.clone(), loc: l.clone() }
                        });
                    }
                }
            }
            for (id, b) in &db.base {
                match db.place(id, &self.filter) {
                    Place::Gone => {}
                    // left out by the settings: the local files stay, but are no longer synced
                    Place::Excluded if !self.filter.wants(&key(&b.path), b.dir) => {
                        forget.push(id.clone());
                        left_out.push(b.clone());
                        continue;
                    }
                    Place::Excluded => {} // moved in OneDrive to a folder that isn't synced
                    _ => continue,
                }
                if tree.is_blocked(&b.path) {
                    continue;
                }
                match tree.get(&b.path).filter(|l| l.dir == b.dir) {
                    None => forget.push(id.clone()),
                    Some(_) if b.dir => gone_dirs.push((b.path.clone(), id.clone())),
                    // changed here, deleted there: the change wins, it is uploaded as a new file
                    Some(l) if !l.same_file(b.size, b.mtime) => {
                        forget.push(id.clone());
                        self.soon.store(true, SeqCst);
                    }
                    Some(l) => gone_files.push((id.clone(), l.clone())),
                }
            }
        }
        for n in bad_names {
            self.notice(&n, tr!("Windows can't have a file or folder with this name"));
        }
        {
            let mut db = lk(&self.sh.db);
            for id in forget {
                db.del_base(&id);
            }
            for (id, b) in update {
                db.put_base(&id, b);
            }
        }

        self.clear_left_out(left_out);

        // ---- deletions, unless there are suspiciously many
        let deletable = self.whole(&del_remote);
        let total = lk(&self.sh.db).base.len();
        let many = |n: usize| (n > 50 && n * 3 > total) || (n > 3 && tree.items.is_empty());
        let (up, down) = (deletable.len(), gone_files.len());
        self.waiting = !confirmed && (many(up) || many(down));
        if self.waiting {
            let text = if many(up) {
                tf!("{0} items are missing from this PC's folder. Delete them in OneDrive too?", up)
            } else {
                tf!("{0} files were deleted in OneDrive. Delete them on this PC too?", down)
            };
            self.sh.set_status_need(&tf!("Waiting for you: {0} Allow the waiting deletions, or Start over to get them back.", text), false, crate::ANSWER);
            self.sh.toast_once("deletes", tr!("OneDrive: many files deleted"), &tf!("{0} Click the OneDrive icon near the clock to answer.", text));
        } else {
            self.sh.toast_again("deletes");
            worked |= self.recycle(gone_files, gone_dirs)?;
            worked |= self.delete_remote(&deletable)?;
        }

        // ---- folders
        new_dirs.sort();
        for (p, id) in new_dirs {
            match tree.get(&p).cloned() {
                Some(l) if l.dir => self.adopt_dir(&id, &l.path, l.fid),
                other => {
                    if !self.may(&p) {
                        continue;
                    }
                    let r = match other {
                        Some(_) => self.keep_copy(&p, tree).map_err(Fail::Item),
                        None => Ok(()),
                    };
                    let r = r.and_then(|_| self.make_dir(&p).map_err(|e| Fail::Item(tf!("the folder can't be created: {0}", e))));
                    if r.is_ok() {
                        self.adopt_dir(&id, &p, 0);
                        worked = true;
                    }
                    self.done(&p, r)?;
                }
            }
        }
        worked |= self.placeholders(online)?;
        let fresh: Vec<Loc> = {
            let db = lk(&self.sh.db);
            let mut v: Vec<Loc> = tree.items.iter().filter(|(k, _)| !db.by_path.contains_key(*k) && !claimed.contains(*k)).map(|(_, l)| l.clone()).collect();
            v.sort_by(|a, b| a.path.cmp(&b.path));
            v
        };
        let mut dirs: Vec<Loc> = vec![];
        for l in fresh {
            if !self.may(&l.path) {
                continue;
            }
            if l.untouched_online() {
                self.notice(&l.path, tr!("it was online-only and is no longer in OneDrive. Look for it in OneDrive's recycle bin on the web, or delete it here"));
            } else if l.dir {
                dirs.push(l);
            } else {
                jobs.push(Job::Up { id: None, loc: l });
            }
        }
        if !dirs.is_empty() {
            // the ones in the same depth don't need each other
            let depth = |l: &Loc| l.path.matches('\\').count();
            dirs.sort_by_key(|l| depth(l));
            let made = AtomicBool::new(false);
            let count = self.sh.live.count(tr!("Creating folders in OneDrive"), dirs.len());
            for level in dirs.chunk_by(|a, b| depth(a) == depth(b)) {
                self.each(level, self.threads, |l| {
                    let r = self.remote_dir(&l.path, tree).map(|_| ());
                    if r.is_ok() {
                        made.store(true, SeqCst);
                    }
                    self.sh.progress(&tf!("Creating folders in OneDrive: {0} of {1}", count.add(1), dirs.len()));
                    self.done(&l.path, r)
                })?;
            }
            worked |= made.into_inner();
        }

        // ---- contents
        if !jobs.is_empty() {
            worked = true;
            self.transfer(jobs)?;
        }
        Ok(worked)
    }

    /// A folder that is on both sides. `fid` 0: look it up (a renamed one is recognized by it).
    fn adopt_dir(&self, id: &str, path: &str, fid: u64) {
        let fid = if fid != 0 { fid } else { disk::file_id(&abs(&self.root, path)) };
        lk(&self.sh.db).put_base(id, Base { path: path.to_string(), dir: true, size: 0, mtime: 0, fid, ctag: String::new(), hash: String::new() });
    }

    /// No longer synced, by the settings. Real files stay; what was only a name goes, since nothing
    /// would keep it up to date. (They were forgotten before, so it isn't a deletion to carry over.)
    fn clear_left_out(&self, mut list: Vec<Base>) {
        list.sort_by(|a, b| b.path.len().cmp(&a.path.len())); // the innermost first
        for b in list {
            let p = abs(&self.root, &b.path);
            if b.dir {
                let _ = std::fs::remove_dir(&p); // when it's empty
            } else if disk::attributes(&p) & disk::ATTR_RECALL != 0 && disk::stat(&p) == Some((false, b.size, b.mtime)) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }

    /// Of what was deleted here, what can be deleted in OneDrive: files, and the folders that
    /// have nothing else in them there.
    fn whole(&self, del: &HashSet<String>) -> HashSet<String> {
        if del.is_empty() {
            return HashSet::new();
        }
        let db = lk(&self.sh.db);
        let mut ids: Vec<(usize, &String)> = del.iter().filter_map(|id| db.base.get(id).map(|b| (b.path.len(), id))).collect();
        ids.sort_by(|a, b| b.0.cmp(&a.0)); // the innermost first
        let mut ok: HashSet<String> = HashSet::new();
        for (_, id) in ids {
            if db.kids.get(id).map_or(true, |k| k.iter().all(|c| ok.contains(c))) {
                ok.insert(id.clone());
            }
        }
        ok
    }

    fn delete_remote(&self, ids: &HashSet<String>) -> Res<bool> {
        let worked = AtomicBool::new(false);
        let list: Vec<(String, String, Rem)> = {
            let db = lk(&self.sh.db);
            ids.iter()
                .filter_map(|id| match (db.base.get(id), db.remote.get(id)) {
                    (Some(b), Some(r)) if !ids.contains(&r.parent) => Some((id.clone(), b.path.clone(), r.clone())),
                    _ => None, // goes with its folder
                })
                .collect()
        };
        self.each(&list, self.threads, |(id, path, r)| {
            // somebody may have put it back since the listing
            if disk::stat(&abs(&self.root, path)).is_some() {
                self.soon.store(true, SeqCst);
                return Ok(());
            }
            let h = if r.dir || r.etag.is_empty() { vec![] } else { vec![format!("If-Match: {}", r.etag)] };
            let res = self.authed("DELETE", &format!("{GRAPH}/me/drive/items/{}", http::form_encode(id)), &h, None).and_then(|a| if a.status == 404 { Ok(()) } else { answer(&a).map(|_| ()) });
            if res.is_ok() {
                worked.store(true, SeqCst);
                self.sh.live.record(Did::GoneThere, path);
                let mut db = lk(&self.sh.db);
                for x in db.subtree(id) {
                    db.del_base(&x);
                    db.del_remote(&x);
                }
            }
            self.done(path, res)
        })?;
        Ok(worked.into_inner())
    }

    /// Deleted in OneDrive: to the Recycle Bin here.
    fn recycle(&mut self, files: Vec<(String, Loc)>, mut dirs: Vec<(String, String)>) -> Res<bool> {
        let mut worked = false;
        for group in files.chunks(40) {
            if self.stop() {
                return Err(Fail::Abort("stopped".into()));
            }
            let mut sure: Vec<&(String, Loc)> = vec![];
            for f in group {
                if !self.may(&f.1.path) {
                    continue;
                }
                if disk::unchanged(&self.root, &f.1) {
                    sure.push(f);
                } else {
                    self.soon.store(true, SeqCst);
                }
            }
            // online-only: there is nothing here to keep
            for (_, l) in sure.iter().filter(|(_, l)| l.untouched_online()) {
                let _ = std::fs::remove_file(abs(&self.root, &l.path));
            }
            // the shell can't take long paths: those go to a folder of ours
            let (short, long): (Vec<_>, Vec<_>) = sure.iter().copied().filter(|(_, l)| !l.untouched_online()).partition(|(_, l)| self.root.len() + l.path.len() < 240);
            disk::recycle(&short.iter().map(|(_, l)| join(&self.root, &l.path)).collect::<Vec<_>>());
            for (_, l) in long {
                let dir = self.sh.file("deleted");
                let _ = std::fs::create_dir_all(&dir);
                let _ = disk::rename(&abs(&self.root, &l.path), &format!("{dir}\\{} {}", time::now(), name_of(&l.path)), false);
            }
            for (id, l) in sure {
                let r = if disk::stat(&abs(&self.root, &l.path)).is_none() {
                    lk(&self.sh.db).del_base(id);
                    self.sh.live.record(Did::GoneHere, &l.path);
                    worked = true;
                    Ok(())
                } else {
                    Err(Fail::Item(tr!("deleted in OneDrive, but it couldn't be moved to the Recycle Bin").into()))
                };
                self.done(&l.path, r)?;
            }
        }
        if dirs.is_empty() {
            return Ok(worked);
        }
        // folders, the innermost first, once nothing synced is left in them
        let mut inside: HashMap<String, usize> = HashMap::new();
        for b in lk(&self.sh.db).base.values() {
            *inside.entry(key(parent_of(&b.path))).or_default() += 1;
        }
        dirs.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        for (path, id) in dirs {
            if inside.get(&key(&path)).is_some_and(|n| *n > 0) {
                continue;
            }
            let full = abs(&self.root, &path);
            if std::fs::remove_dir(&full).is_err() {
                let left: Vec<String> = std::fs::read_dir(&full).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
                if left.is_empty() && disk::stat(&full).is_some() {
                    if self.may(&path) {
                        self.done(&path, Err(Fail::Item(tr!("deleted in OneDrive, but the folder is in use").into())))?;
                    }
                    continue;
                }
                if left.iter().all(|n| disk::junk(n)) {
                    disk::recycle(&[join(&self.root, &path)]);
                } else {
                    // new files in it: it is created again in OneDrive for them
                    self.soon.store(true, SeqCst);
                }
            }
            worked = true;
            if let Some(n) = inside.get_mut(&key(parent_of(&path))) {
                *n -= 1;
            }
            lk(&self.sh.db).del_base(&id);
        }
        Ok(worked)
    }

    /// The id of a folder in OneDrive, created (with those above it) when it's new.
    fn remote_dir(&self, path: &str, tree: &Tree) -> Res<String> {
        {
            let db = lk(&self.sh.db);
            if path.is_empty() {
                return Ok(db.root_id.clone());
            }
            if let Some(id) = db.by_path.get(&key(path)) {
                // deleted there while there is something new in it here: after that is settled
                return if db.remote.contains_key(id) { Ok(id.clone()) } else { Err(Fail::Stale) };
            }
        }
        let parent = self.remote_dir(parent_of(path), tree)?;
        let body = Json::obj(vec![("name", name_of(path).into()), ("folder", Json::Obj(vec![])), ("@microsoft.graph.conflictBehavior", "fail".into())]);
        let j = self.graph("POST", &format!("{GRAPH}/me/drive/items/{}/children", http::form_encode(&parent)), &[], Some(&body))?;
        let (id, r) = (j.str("id").ok_or(Fail::Stale)?.to_string(), item(&j, &parent).ok_or(Fail::Stale)?);
        lk(&self.sh.db).put_remote(&id, r);
        self.adopt_dir(&id, path, tree.get(path).map_or(0, |l| l.fid));
        Ok(id)
    }

    // -------------------------------------------------------------- contents

    /// Do something with each of them, on several threads. What stops everything stops it.
    fn each<T: Sync>(&self, items: &[T], threads: usize, f: impl Fn(&T) -> Res<()> + Sync) -> Res<()> {
        let next = AtomicUsize::new(0);
        let fatal: Mutex<Option<Fail>> = Mutex::new(None);
        std::thread::scope(|s| {
            for _ in 0..threads.min(items.len()) {
                s.spawn(|| loop {
                    if self.stop() || lk(&fatal).is_some() {
                        return;
                    }
                    let Some(x) = items.get(next.fetch_add(1, SeqCst)) else { return };
                    if let Err(e) = f(x) {
                        lk(&fatal).get_or_insert(e);
                    }
                });
            }
        });
        if self.stop() {
            return Err(Fail::Abort("stopped".into()));
        }
        fatal.into_inner().unwrap_or(None).map_or(Ok(()), Err)
    }

    fn transfer(&self, jobs: Vec<Job>) -> Res<()> {
        let count = self.sh.live.count(tr!("Syncing"), jobs.len());
        self.each(&jobs, self.threads, |job| {
            let r = match job {
                Job::Down { id, path, old } => self.download(id, path, old.as_ref()),
                Job::Up { id, loc } => self.upload(id.as_deref(), loc),
                Job::Merge { id, loc } => self.merge(id, loc),
                Job::Refresh { id, loc } => self.refresh(id, loc),
                Job::Hydrate { loc } => self.hydrate(loc),
                Job::Free { loc } => self.free(loc),
                Job::Mark { id, loc } => {
                    self.mark(id, loc);
                    Ok(())
                }
            };
            self.sh.progress(&tf!("Syncing: {0} of {1}, {2}", count.add(1), jobs.len(), name_of(job.path())));
            self.done(job.path(), r)
        })
    }

    fn download(&self, id: &str, path: &str, old: Option<&Loc>) -> Res<()> {
        let r = lk(&self.sh.db).remote.get(id).cloned().ok_or(Fail::Stale)?;
        let to = abs(&self.root, path);
        let dir = abs(&self.root, parent_of(path));
        std::fs::create_dir_all(&dir).map_err(|e| Fail::Item(tf!("its folder can't be created: {0}", e)))?;
        if disk::free_space(&dir).is_some_and(|f| f < r.size.saturating_add(KEEP_FREE)) {
            self.sh.toast_once("space", tr!("OneDrive: not enough disk space"), tr!("Some files were not downloaded. Free some space, or leave folders out in the plugin's settings."));
            return Err(Fail::Item(tr!("not enough free disk space").into()));
        }
        let name: String = oauth::random(8).iter().map(|b| format!("{b:02x}")).collect();
        let tmp = Temp(join(&dir, &format!("{}{name}.tmp", disk::TEMP_PREFIX)));
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp.0).map_err(|e| Fail::Item(tf!("can't write next to it: {0}", e)))?;
        let mut h = QuickXor::new();
        let moving = self.sh.live.moving(path, false, r.size);
        if r.size > 0 {
            // Graph answers with the address of the content, which needs no token
            let a = self.authed("GET", &format!("{GRAPH}/me/drive/items/{}/content", http::form_encode(id)), &[], None)?;
            let url = match (a.status, a.location) {
                (301 | 302 | 303 | 307 | 308, Some(l)) => l,
                (200, _) => return Err(Fail::Item(tr!("OneDrive didn't give the address of its content").into())),
                (_, l) => return Err(answer(&Reply { status: a.status, retry_after: None, location: l, body: a.body }).err().unwrap_or(Fail::Stale)),
            };
            let mut write = |b: &[u8]| {
                h.update(b);
                moving.add(b.len() as u64);
                f.write_all(b).map_err(|e| tf!("can't be written: {0}", e))
            };
            let a = net::send("GET", &url, &[], None, Some(&mut write), &|| self.stop()).map_err(|e| Fail::Item(tf!("the download was interrupted ({0})", e)))?;
            if a.status != 200 {
                return Err(Fail::Item(tf!("the download was refused (HTTP {0})", a.status)));
            }
        }
        let got = h.finish();
        if if r.hash.is_empty() { h.len() != r.size } else { got != r.hash } {
            self.stale.store(true, SeqCst); // most likely it changed since the listing
            return Err(Fail::Item(tr!("what was downloaded isn't the file OneDrive listed").into()));
        }
        if r.mtime > 0 {
            let _ = f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(r.mtime as u64));
        }
        f.sync_all().map_err(|e| Fail::Item(tf!("can't be written: {0}", e)))?;
        drop(f);
        // the local file must still be the one the listing saw
        match old {
            Some(l) if !disk::unchanged(&self.root, l) => return Err(Fail::Soon),
            None if disk::stat(&to).is_some() => return Err(Fail::Soon),
            _ => {}
        }
        disk::rename(&tmp.0, &to, old.is_some()).map_err(Fail::Item)?;
        if self.on_demand && old.is_some_and(|l| l.pinned()) {
            cloud::set_pin(&to, Pin::Keep);
        }
        let (_, size, mtime) = disk::stat(&to).ok_or(Fail::Soon)?;
        lk(&self.sh.db).put_base(id, Base { path: path.to_string(), dir: false, size, mtime, fid: disk::file_id(&to), ctag: r.ctag, hash: got });
        self.sh.live.record(Did::Down, path);
        Ok(())
    }

    // ---- online-only files

    /// What Windows' cloud files need for an item that is equal on both sides.
    fn cloud_job(&self, id: &str, l: &Loc) -> Option<Job> {
        self.cloud.as_ref()?;
        let known = l.placeholder() && l.in_sync();
        if !l.dir && l.online() {
            let late = lk(&self.sh.problems).get(&key(&l.path)).is_some_and(|p| p.next > Instant::now());
            return if (l.pinned() || !self.on_demand) && !late {
                Some(Job::Hydrate { loc: l.clone() })
            } else if l.unpinned() {
                Some(Job::Free { loc: l.clone() })
            } else {
                None
            };
        }
        if !self.on_demand {
            return None;
        }
        if !l.dir && l.unpinned() && known {
            return Some(Job::Free { loc: l.clone() });
        }
        let tried = lk(&self.unmarked).get(&key(&l.path)).is_some_and(|t| t.elapsed() < Duration::from_secs(600));
        if (!known || (l.dir && l.unpinned())) && !tried {
            return Some(Job::Mark { id: id.to_string(), loc: l.clone() });
        }
        None
    }

    /// New files of OneDrive, as placeholders.
    fn placeholders(&self, mut list: Vec<(String, String)>) -> Res<bool> {
        if list.is_empty() {
            return Ok(false);
        }
        list.sort_by(|a, b| (parent_of(&a.0), &a.0).cmp(&(parent_of(&b.0), &b.0)));
        let count = self.sh.live.count(tr!("Adding your files"), list.len());
        self.each(&by_folder(&list), MAKERS, |g| {
            self.placeholders_of(g, true)?;
            self.sh.progress(&tf!("Adding your files: {0} of {1}", count.add(g.len()), list.len()));
            Ok(())
        })?;
        // a few are news, thousands are the first sync
        if list.len() <= 20 {
            for (p, _) in &list {
                self.sh.live.record(Did::New, p);
            }
        }
        Ok(true)
    }

    /// The ones of one folder, all at once. `tell`: what goes wrong is a problem to show.
    fn placeholders_of(&self, group: &[(String, String)], tell: bool) -> Res<()> {
        let Some(dir) = group.first().map(|g| parent_of(&g.0)) else { return Ok(()) };
        let full = abs(&self.root, dir);
        let _ = std::fs::create_dir_all(&full);
        let keep = disk::attributes(&full) & disk::ATTR_PINNED != 0;
        let rems: Vec<_> = {
            let db = lk(&self.sh.db);
            group.iter().filter_map(|(p, id)| db.remote.get(id).map(|r| (p, id, r.clone()))).collect()
        };
        let new: Vec<cloud::New> = rems.iter().map(|(p, id, r)| cloud::New { name: name_of(p), id, size: r.size, mtime: r.mtime }).collect();
        let results = cloud::create(&full, &new);
        // as they are now, with their file IDs: without them a file renamed right away would look deleted
        let there = disk::files_of(&full);
        let mut made = vec![];
        for ((p, id, r), res) in rems.iter().zip(results) {
            let res = match (res, there.get(&key(name_of(p)))) {
                (Ok(()), Some(&(size, mtime, fid))) => {
                    made.push((id.as_str(), Base { path: p.to_string(), dir: false, size, mtime, fid, ctag: r.ctag.clone(), hash: r.hash.clone() }));
                    Ok(())
                }
                // it went, or something else has its name: the next round looks at it
                (Ok(()), None) | (Err(_), Some(_)) => Err(Fail::Soon),
                (Err(e), None) => Err(Fail::Item(tf!("its placeholder can't be created ({0})", e))),
            };
            if tell {
                self.done(p, res)?;
            }
        }
        {
            let mut db = lk(&self.sh.db);
            for (id, b) in &made {
                db.put_base(id, b.clone());
            }
        }
        if keep {
            for (_, b) in &made {
                cloud::set_pin(&abs(&self.root, &b.path), Pin::Keep); // the next round downloads it
            }
        }
        Ok(())
    }

    /// The new size and date of an online-only file.
    fn refresh(&self, id: &str, l: &Loc) -> Res<()> {
        let r = lk(&self.sh.db).remote.get(id).cloned().ok_or(Fail::Stale)?;
        if !disk::unchanged(&self.root, l) {
            return Err(Fail::Soon);
        }
        let to = abs(&self.root, &l.path);
        if r.size == 0 {
            return self.download(id, &l.path, Some(l));
        }
        match cloud::update(&to, id, r.size, r.mtime) {
            Ok(()) => {}
            Err(e) if e == cloud::IN_USE => return Err(Fail::Soon),
            Err(_) => return self.download(id, &l.path, Some(l)),
        }
        let (_, size, mtime) = disk::stat(&to).ok_or(Fail::Soon)?;
        lk(&self.sh.db).put_base(id, Base { path: l.path.clone(), dir: false, size, mtime, fid: l.fid, ctag: r.ctag, hash: r.hash });
        Ok(())
    }

    fn hydrate(&self, l: &Loc) -> Res<()> {
        let to = abs(&self.root, &l.path);
        if disk::free_space(&abs(&self.root, parent_of(&l.path))).is_some_and(|f| f < l.size.saturating_add(KEEP_FREE)) {
            return Err(Fail::Item(tr!("not enough free disk space to keep it on this device").into()));
        }
        cloud::hydrate(&to).map_err(|e| Fail::Item(tf!("couldn't be downloaded ({0})", e)))
    }

    /// Before reading a file: its content may be online only.
    fn have_content(&self, l: &Loc) -> Res<()> {
        if l.online() { self.hydrate(l) } else { Ok(()) }
    }

    fn free(&self, l: &Loc) -> Res<()> {
        let to = abs(&self.root, &l.path);
        if !l.online() {
            cloud::dehydrate(&to, l).map_err(|e| Fail::Item(tf!("its space couldn't be freed ({0})", e)))?;
        }
        // done: or opening it would download it only to free it again
        cloud::set_pin(&to, Pin::Neither);
        Ok(())
    }

    /// Failing is no problem of the user's: the file is synced all the same.
    fn mark(&self, id: &str, l: &Loc) {
        let to = abs(&self.root, &l.path);
        if l.dir && l.unpinned() {
            cloud::set_pin(&to, Pin::Neither);
        }
        if let Err(e) = cloud::mark(&to, id, l) {
            self.sh.host.log("debug", &tf!("{0}: not marked as synced: {1}", l.path, e));
            lk(&self.unmarked).insert(key(&l.path), Instant::now());
        }
    }

    fn open(&self, path: &str) -> Res<std::fs::File> {
        std::fs::File::open(abs(&self.root, path)).map_err(|e| match e.raw_os_error() {
            Some(32 | 33) => Fail::Item(tr!("another program has it open").into()),
            Some(2 | 3) => Fail::Soon,
            _ => Fail::Item(tf!("can't be read: {0}", e)),
        })
    }
    fn hash(&self, path: &str) -> Res<String> {
        hash::of_file(&mut self.open(path)?, &|| self.stop()).map_err(|e| Fail::Item(tf!("can't be read: {0}", e)))
    }

    /// On both sides, and not known to be equal.
    fn merge(&self, id: &str, l: &Loc) -> Res<()> {
        let r = lk(&self.sh.db).remote.get(id).cloned().ok_or(Fail::Stale)?;
        self.have_content(l)?;
        let mut equal = r.size == l.size;
        let mut mine = String::new();
        if equal {
            mine = self.hash(&l.path)?;
            // no hash there: the same size and time will have to do
            equal = if r.hash.is_empty() { (disk::filetime_to_unix(l.mtime) - r.mtime).abs() <= 2 } else { mine == r.hash };
        }
        if !disk::unchanged(&self.root, l) {
            return Err(Fail::Soon);
        }
        if equal {
            lk(&self.sh.db).put_base(id, Base { path: l.path.clone(), dir: false, size: l.size, mtime: l.mtime, fid: l.fid, ctag: r.ctag, hash: mine });
            return Ok(());
        }
        let copy = self.copy_name(&l.path);
        disk::rename(&abs(&self.root, &l.path), &abs(&self.root, &copy), false).map_err(Fail::Item)?;
        self.copies.fetch_add(1, SeqCst);
        self.soon.store(true, SeqCst); // the copy is uploaded in the next round
        self.download(id, &l.path, None)
    }

    fn upload(&self, id: Option<&str>, l: &Loc) -> Res<()> {
        // still being written?
        let age = time::now() - disk::filetime_to_unix(l.mtime);
        if (0..3).contains(&age) || !disk::unchanged(&self.root, l) {
            return Err(Fail::Soon);
        }
        self.have_content(l)?;
        let base = id.and_then(|id| lk(&self.sh.db).base.get(id).cloned());
        if let (Some(id), Some(b)) = (id, &base) {
            if b.size == l.size && !b.hash.is_empty() && self.hash(&l.path)? == b.hash {
                // only its time changed
                lk(&self.sh.db).put_base(id, Base { mtime: l.mtime, fid: l.fid, ..b.clone() });
                return Ok(());
            }
        }
        let (parent, etag) = {
            let db = lk(&self.sh.db);
            let dir = parent_of(&l.path);
            let parent = if dir.is_empty() { db.root_id.clone() } else { db.by_path.get(&key(dir)).filter(|p| db.remote.contains_key(*p)).cloned().ok_or(Fail::Stale)? };
            (parent, id.and_then(|id| db.remote.get(id)).map(|r| r.etag.clone()).unwrap_or_default())
        };
        let at = match id {
            Some(id) => format!("{GRAPH}/me/drive/items/{}", http::form_encode(id)),
            None => format!("{GRAPH}/me/drive/items/{}:/{}:", http::form_encode(&parent), http::form_encode(name_of(&l.path))),
        };
        let mut headers = vec![];
        if !etag.is_empty() {
            headers.push(format!("If-Match: {etag}"));
        }
        let mut f = self.open(&l.path)?;
        let (j, mine) = if l.size == 0 {
            // an upload session can't hold an empty file
            headers.push("Content-Type: application/octet-stream".into());
            let how = if id.is_some() { "" } else { "?@microsoft.graph.conflictBehavior=fail" };
            (answer(&self.authed("PUT", &format!("{at}/content{how}"), &headers, Some(&[]))?)?, QuickXor::new().finish())
        } else {
            let when = Json::obj(vec![("lastModifiedDateTime", time::fmt_utc(disk::filetime_to_unix(l.mtime)).into())]);
            let body = Json::obj(vec![(
                "item",
                Json::obj(vec![("@microsoft.graph.conflictBehavior", (if id.is_some() { "replace" } else { "fail" }).into()), ("fileSystemInfo", when)]),
            )]);
            let s = self.graph("POST", &format!("{at}/createUploadSession"), &headers, Some(&body))?;
            let url = s.str("uploadUrl").ok_or_else(|| Fail::Item(tr!("OneDrive didn't accept the upload").into()))?.to_string();
            match self.send_pieces(&url, &mut f, l) {
                Ok(x) => x,
                Err(e) => {
                    let _ = net::send("DELETE", &url, &[], None, None, &|| false);
                    return Err(e);
                }
            }
        };
        let new_id = j.str("id").ok_or(Fail::Stale)?.to_string();
        let r = item(&j, &parent).ok_or(Fail::Stale)?;
        let mut db = lk(&self.sh.db);
        // SharePoint adds properties to Office files: then what it has isn't what is here, and the
        // next round has to see a change there and download it
        let altered = if r.hash.is_empty() { r.size != l.size } else { r.hash != mine };
        let ctag = if altered { String::new() } else { r.ctag.clone() };
        db.put_remote(&new_id, r);
        db.put_base(&new_id, Base { path: l.path.clone(), dir: false, size: l.size, mtime: l.mtime, fid: l.fid, ctag, hash: mine });
        self.sh.live.record(Did::Up, &l.path);
        Ok(())
    }

    /// Send a file through an upload session. Answers the new item and the hash of what was sent.
    fn send_pieces(&self, url: &str, f: &mut std::fs::File, l: &Loc) -> Res<(Json, String)> {
        let moving = self.sh.live.moving(&l.path, true, l.size);
        let mut h = QuickXor::new();
        let mut buf = vec![];
        let mut pos = 0u64;
        let mut tries = 0;
        loop {
            if self.stop() {
                return Err(Fail::Abort("stopped".into()));
            }
            let n = PIECE.min(l.size - pos);
            buf.resize(n as usize, 0);
            f.seek(SeekFrom::Start(pos)).map_err(|e| Fail::Item(tf!("can't be read: {0}", e)))?;
            f.read_exact(&mut buf).map_err(|_| Fail::Soon)?;
            if h.len() == pos {
                h.update(&buf);
            }
            // the last piece makes the file appear: not if it changed on the way
            if pos + n == l.size && !disk::unchanged(&self.root, l) {
                return Err(Fail::Soon);
            }
            let range = format!("Content-Range: bytes {0}-{1}/{2}", pos, pos + n - 1, l.size);
            let r = net::send("PUT", url, &[range], Some(&buf), None, &|| self.stop());
            match r {
                Ok(r) if r.status == 200 || r.status == 201 => {
                    moving.add(n);
                    return Ok((json::parse(&r.text()).map_err(|_| Fail::Stale)?, h.finish()));
                }
                Ok(r) if r.status == 202 => {
                    moving.add(n);
                    pos += n;
                    tries = 0;
                    if pos >= l.size {
                        return Err(Fail::Stale);
                    }
                    continue;
                }
                Ok(r) if matches!(r.status, 404 | 409 | 412) => return Err(Fail::Stale),
                Ok(r) if matches!(r.status, 416 | 429) || r.status >= 500 => {
                    if r.status == 507 {
                        return Err(Fail::Item(tr!("your OneDrive is full").into()));
                    }
                    if tries >= 5 {
                        return Err(Fail::Item(tf!("the upload was refused (HTTP {0})", r.status)));
                    }
                    self.rest(r.retry_after.unwrap_or(2 << tries).min(600))?;
                }
                Ok(r) => return Err(answer(&r).err().unwrap_or(Fail::Stale)),
                Err(e) => {
                    if tries >= 5 || self.stop() {
                        return Err(Fail::Item(tf!("the upload was interrupted ({0})", e)));
                    }
                    self.rest(2 << tries)?;
                }
            }
            tries += 1;
            // ask how far it got
            if let Ok(r) = net::send("GET", url, &[], None, None, &|| self.stop()) {
                if r.status == 404 {
                    return Err(Fail::Stale);
                }
                let j = json::parse(&r.text()).unwrap_or(Json::Null);
                if let Some(p) = j.at("nextExpectedRanges").arr().first().and_then(|x| x.as_str()).and_then(|x| x.split('-').next()?.parse::<u64>().ok()) {
                    // never past what was hashed, nor past the end
                    if p < l.size && p <= h.len() {
                        pos = p;
                    }
                }
            }
        }
    }
}

