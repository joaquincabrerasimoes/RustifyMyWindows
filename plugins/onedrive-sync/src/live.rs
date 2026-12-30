//! What the sync is doing right now, what it did last, and which files the user wants on this PC:
//! what the window of the tray icon (`panel.rs`) shows.
use crate::cloud::{self, Pin};
use crate::db::Filter;
use crate::disk::{self, abs, join, key, name_of, parent_of, within, Tree};
use crate::json::{self, Json};
use crate::{lk, time, Shared};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// How many of the last changes are kept.
const RECENT: usize = 200;

#[derive(Clone, Copy, PartialEq)]
pub enum Did {
    Up,
    Down,
    /// New in OneDrive, online-only here.
    New,
    Moved,
    /// Deleted in OneDrive, so also on this PC.
    GoneHere,
    /// Deleted on this PC, so also in OneDrive.
    GoneThere,
}
impl Did {
    const ALL: [Did; 6] = [Did::Up, Did::Down, Did::New, Did::Moved, Did::GoneHere, Did::GoneThere];
    /// Before the name of the folder.
    pub fn text(self) -> &'static str {
        match self {
            Did::Up => tr!("Uploaded to"),
            Did::Down => tr!("Downloaded to"),
            Did::New => tr!("New in"),
            Did::Moved => tr!("Moved to"),
            Did::GoneHere => tr!("Deleted from this PC, in"),
            Did::GoneThere => tr!("Deleted from OneDrive, in"),
        }
    }
}

#[derive(Clone)]
pub struct Recent {
    pub path: String,
    pub did: Did,
    /// Unix time.
    pub when: i64,
}
/// A file on its way.
#[derive(Clone)]
pub struct Active {
    id: u64,
    pub path: String,
    pub up: bool,
    pub done: u64,
    pub size: u64,
}
#[derive(Clone, Default)]
pub struct Work {
    /// What the numbers count: "Syncing", "Adding your files"...
    pub what: &'static str,
    pub done: usize,
    pub total: usize,
    pub active: Vec<Active>,
    pub recent: VecDeque<Recent>,
}

/// What a folder has on this PC.
#[derive(Clone, Copy, Default)]
pub struct Have {
    pub files: u32,
    /// "Always keep on this device".
    pub kept: u32,
    /// With their content here.
    pub local: u32,
    pub pinned: bool,
}
/// What the user chose for a file or folder, until the listing of the disk shows it.
struct Wish {
    key: String,
    keep: bool,
    done: Option<Instant>,
}

#[derive(Default)]
pub struct Live {
    work: Mutex<Work>,
    next: AtomicU64,
    /// Bytes sent and received since the start.
    pub moved: AtomicU64,
    unsaved: AtomicBool,
    have: Mutex<Arc<HashMap<String, Have>>>,
    wishes: Mutex<Vec<Wish>>,
}

/// A file being sent or received, while it lives.
pub struct Moving<'a>(&'a Live, u64);
impl Moving<'_> {
    pub fn add(&self, n: u64) {
        self.0.moved.fetch_add(n, SeqCst);
        if let Some(a) = lk(&self.0.work).active.iter_mut().find(|a| a.id == self.1) {
            a.done = (a.done + n).min(a.size);
        }
    }
}
impl Drop for Moving<'_> {
    fn drop(&mut self) {
        lk(&self.0.work).active.retain(|a| a.id != self.1);
    }
}
/// Many things being done, while it lives.
pub struct Count<'a>(&'a Live);
impl Count<'_> {
    pub fn add(&self, n: usize) -> usize {
        let mut w = lk(&self.0.work);
        w.done += n;
        w.done
    }
}
impl Drop for Count<'_> {
    fn drop(&mut self) {
        let mut w = lk(&self.0.work);
        (w.what, w.done, w.total) = ("", 0, 0);
    }
}

impl Live {
    pub fn work(&self) -> Work {
        lk(&self.work).clone()
    }
    pub fn moving(&self, path: &str, up: bool, size: u64) -> Moving<'_> {
        let id = self.next.fetch_add(1, SeqCst);
        lk(&self.work).active.push(Active { id, path: path.to_string(), up, done: 0, size });
        Moving(self, id)
    }
    /// `total` 0: nobody knows yet.
    pub fn count(&self, what: &'static str, total: usize) -> Count<'_> {
        let mut w = lk(&self.work);
        (w.what, w.done, w.total) = (what, 0, total);
        Count(self)
    }
    pub fn set_done(&self, n: usize) {
        lk(&self.work).done = n;
    }
    pub fn record(&self, did: Did, path: &str) {
        let mut w = lk(&self.work);
        w.recent.push_front(Recent { path: path.to_string(), did, when: time::now() });
        w.recent.truncate(RECENT);
        self.unsaved.store(true, SeqCst);
    }

    pub fn load(&self, file: &str) {
        let Some(j) = std::fs::read_to_string(file).ok().and_then(|t| json::parse(&t).ok()) else { return };
        let v = j.arr().iter().filter_map(|x| {
            let did = *Did::ALL.get(x.num("did")? as usize)?;
            Some(Recent { path: x.str("path")?.to_string(), did, when: x.num("when")? as i64 })
        });
        lk(&self.work).recent = v.take(RECENT).collect();
    }
    pub fn save(&self, file: &str) {
        if !self.unsaved.swap(false, SeqCst) {
            return;
        }
        let v = lk(&self.work)
            .recent
            .iter()
            .map(|r| Json::obj(vec![("path", (&r.path).into()), ("did", (Did::ALL.iter().position(|d| *d == r.did).unwrap_or(0) as i64).into()), ("when", r.when.into())]))
            .collect();
        let _ = std::fs::write(file, Json::Arr(v).to_string());
    }

    /// The folder was listed (from `started` on).
    pub fn seen(&self, tree: &Tree, started: Instant) {
        let mut m: HashMap<String, Have> = HashMap::new();
        for (k, l) in &tree.items {
            if l.dir {
                m.entry(k.clone()).or_default().pinned = l.pinned();
                continue;
            }
            let mut p = parent_of(k);
            loop {
                if !m.contains_key(p) {
                    m.insert(p.to_string(), Have::default());
                }
                if let Some(h) = m.get_mut(p) {
                    h.files += 1;
                    h.kept += l.pinned() as u32;
                    h.local += !l.online() as u32;
                }
                if p.is_empty() {
                    break;
                }
                p = parent_of(p);
            }
        }
        *lk(&self.have) = Arc::new(m);
        lk(&self.wishes).retain(|w| w.done.map_or(true, |t| t > started));
    }
}

// ------------------------------------------------------------------ choosing files

/// The box in front of a file or folder.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Check {
    /// Only in the cloud (or in the cache, after opening it).
    Off,
    /// A folder with some of its files kept.
    Part,
    /// Always kept on this PC.
    On,
    /// Left out: not even its name is on this PC.
    Out,
}
#[derive(Clone)]
pub struct Row {
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub check: Check,
    /// Its content is on this PC.
    pub here: bool,
}
impl Row {
    pub fn name(&self) -> &str {
        name_of(&self.path)
    }
}

impl Shared {
    fn filter(&self) -> Filter {
        let s = self.settings();
        Filter { only: Filter::parse(&s.only), skip: Filter::parse(&s.skip) }
    }

    /// What is in a folder of OneDrive ("" = all of it). None: not listed yet.
    pub fn rows(&self, dir: &str) -> Option<Vec<Row>> {
        let mut v: Vec<Row> = {
            let db = lk(&self.db);
            let id = db.find(dir)?;
            let kids = db.kids.get(&id).into_iter().flatten().filter_map(|k| db.remote.get(k));
            kids.filter(|r| !r.held && !disk::junk(&r.name)).map(|r| Row { path: join(dir, &r.name), dir: r.dir, size: r.size, check: Check::Off, here: false }).collect()
        };
        v.sort_by_cached_key(|r| (!r.dir, key(&r.path)));
        self.recheck(&mut v);
        Some(v)
    }

    /// The boxes again: files and settings may have changed.
    pub fn recheck(&self, rows: &mut [Row]) {
        let (filter, root) = (self.filter(), self.root());
        let have = lk(&self.live.have).clone();
        let cloudy = self.cloudy.load(SeqCst);
        let wishes = lk(&self.live.wishes);
        for r in rows {
            let k = key(&r.path);
            if !filter.wants(&k, r.dir) {
                (r.check, r.here) = (Check::Out, false);
                continue;
            }
            if r.dir {
                let h = have.get(&k).copied().unwrap_or_default();
                r.here = h.files > 0 && h.local == h.files;
                r.check = match h {
                    _ if !cloudy => if filter.skip.iter().any(|s| within(s, &k)) { Check::Part } else { Check::On },
                    h if h.files == 0 => if h.pinned { Check::On } else { Check::Off },
                    h if h.kept == h.files => Check::On,
                    h if h.kept > 0 => Check::Part,
                    _ => Check::Off,
                };
            } else {
                let a = if root.is_empty() { 0 } else { disk::attributes(&abs(&root, &r.path)) };
                r.here = a != 0 && a & disk::ATTR_RECALL == 0;
                r.check = if !cloudy || a & disk::ATTR_PINNED != 0 { Check::On } else { Check::Off };
            }
            // the newest choice counts
            for w in wishes.iter().rev() {
                if within(&k, &w.key) {
                    r.check = if w.keep { Check::On } else { Check::Off };
                    break;
                }
                let all = if w.keep { Check::On } else { Check::Off };
                if within(&w.key, &k) && r.check != all {
                    r.check = Check::Part;
                    break;
                }
            }
        }
    }

    /// Always keep something on this PC, or only in the cloud.
    pub fn keep(self: &Arc<Self>, path: &str, on: bool) {
        if !self.cloudy.load(SeqCst) {
            // without online-only files the choice is to sync it or not
            return self.leave_out(path, !on);
        }
        let k = key(path);
        {
            let mut w = lk(&self.live.wishes);
            w.retain(|x| !within(&x.key, &k));
            w.push(Wish { key: k.clone(), keep: on, done: None });
        }
        let (sh, path) = (self.clone(), path.to_string());
        std::thread::spawn(move || {
            let root = sh.root();
            if !root.is_empty() {
                let full = abs(&root, &path);
                if on && disk::stat(&full).is_none() {
                    // the first listing hasn't come to it: its files follow what the folder says
                    let db = lk(&sh.db);
                    if db.find(&path).and_then(|id| db.remote.get(&id)).is_some_and(|r| r.dir) {
                        let _ = std::fs::create_dir_all(&full);
                    }
                }
                mark(&full, on);
            }
            for w in lk(&sh.live.wishes).iter_mut().filter(|w| w.key == k) {
                w.done = Some(Instant::now());
            }
            // the sync does the rest: the attributes woke it already
            sh.dirty.store(true, SeqCst);
        });
    }

    /// Not even show something on this PC, or show it again.
    pub fn leave_out(&self, path: &str, out: bool) {
        let k = key(path);
        let mut s = self.settings();
        let list = |s: &str| s.split(';').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<String>>();
        let mut skip = list(&s.skip);
        skip.retain(|x| {
            let x = key(&x.replace('/', "\\"));
            !within(&x, &k) && (out || !within(&k, &x))
        });
        if out {
            skip.push(path.to_string());
        }
        s.skip = skip.join(";");
        let only = Filter::parse(&s.only);
        if !out && !only.is_empty() && !only.iter().any(|o| within(&k, o)) {
            s.only = format!("{};{path}", s.only);
        }
        self.host.set_setting("skip", &s.skip);
        self.host.set_setting("only", &s.only);
        self.write_settings(&s);
    }
}

/// `attrib +p`, or undo it and free the space.
fn mark(path: &str, keep: bool) {
    let a = disk::attributes(path);
    if a == 0 {
        return;
    }
    let dir = disk::stat(path).is_some_and(|(d, ..)| d);
    let pin = if keep {
        Pin::Keep
    } else if dir || a & disk::ATTR_RECALL != 0 {
        Pin::Neither
    } else {
        Pin::Free
    };
    cloud::set_pin(path, pin);
    if dir {
        for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| !t.is_symlink()) {
                mark(&e.path().display().to_string(), keep);
            }
        }
    }
}
