//! What the last sync left: OneDrive's files as last listed (`remote`), and for each synced one
//! what it was on both sides when they were last equal (`base`). Comparing the three tells who
//! changed what.
//!
//! `state.jsonl` in the data folder: one JSON change per line, appended as things happen, so a
//! crash loses at most the line being written. Rewritten whole at the start and when it grows.
use crate::disk::{self, join, junk, key, within};
use crate::json::{self, Json};
use std::collections::{HashMap, HashSet};
use std::io::Write;

/// An item in OneDrive.
#[derive(Clone, Debug, PartialEq)]
pub struct Rem {
    pub parent: String,
    pub name: String,
    pub dir: bool,
    /// Can't be synced (a OneNote notebook, a shared folder's link, a name Windows can't have):
    /// left alone on both sides.
    pub held: bool,
    pub size: u64,
    pub etag: String,
    /// Changes with the content only.
    pub ctag: String,
    /// quickXorHash.
    pub hash: String,
    /// Unix time.
    pub mtime: i64,
}

/// A synced item, as it was when both sides were equal.
#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    pub path: String,
    pub dir: bool,
    pub size: u64,
    pub mtime: u64,
    pub fid: u64,
    pub ctag: String,
    pub hash: String,
}
impl Base {
    /// Is OneDrive's content still the one we had?
    pub fn same_remote(&self, r: &Rem) -> bool {
        (!r.ctag.is_empty() && r.ctag == self.ctag) || (!r.hash.is_empty() && r.hash == self.hash)
    }
}

/// Which folders are synced (keys).
#[derive(Clone, Default, PartialEq)]
pub struct Filter {
    pub only: Vec<String>,
    pub skip: Vec<String>,
}
impl Filter {
    pub fn parse(s: &str) -> Vec<String> {
        s.split(';').map(|x| key(x.trim().replace('/', "\\").trim_matches('\\'))).filter(|x| !x.is_empty()).collect()
    }
    pub fn wants(&self, k: &str, dir: bool) -> bool {
        if self.skip.iter().any(|s| within(k, s)) {
            return false;
        }
        // the folders on the way to a wanted one are needed too
        self.only.is_empty() || self.only.iter().any(|o| within(k, o) || (dir && within(o, k)))
    }
}

/// Where an item of OneDrive belongs on this PC.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Path(String),
    /// Deleted in OneDrive.
    Gone,
    /// Can't be synced: hands off.
    Held,
    /// Left out by the settings.
    Excluded,
}

#[derive(Default)]
pub struct Db {
    file: String,
    out: Option<std::fs::File>,
    lines: usize,
    pub root: String,
    pub drive: String,
    pub root_id: String,
    /// Where the next listing of changes starts.
    pub link: String,
    pub remote: HashMap<String, Rem>,
    pub base: HashMap<String, Base>,
    /// key(base.path) -> id
    pub by_path: HashMap<String, String>,
}

impl Db {
    pub fn load(file: &str) -> Db {
        let mut db = Db { file: file.to_string(), ..Default::default() };
        let text = std::fs::read(file).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        for l in text.lines() {
            // the last line may be cut short
            if let Ok(j) = json::parse(l) {
                db.apply(&j);
            }
        }
        db
    }

    fn apply(&mut self, j: &Json) {
        let s = |k: &str| j.str(k).unwrap_or("").to_string();
        let n = |k: &str| j.num(k).unwrap_or(0.0);
        let big = |k: &str| j.str(k).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
        let id = s("id");
        match j.str("t").unwrap_or("") {
            "head" => {
                self.root = s("root");
                self.drive = s("drive");
                self.root_id = s("root_id");
                self.link = s("link");
            }
            "r" => {
                self.remote.insert(id, Rem { parent: s("parent"), name: s("name"), dir: j.bool("dir"), held: j.bool("held"), size: n("size") as u64, etag: s("etag"), ctag: s("ctag"), hash: s("hash"), mtime: n("mtime") as i64 });
            }
            "r-" => {
                self.remote.remove(&id);
            }
            "b" => self.insert_base(&id, Base { path: s("path"), dir: j.bool("dir"), size: n("size") as u64, mtime: big("mtime"), fid: big("fid"), ctag: s("ctag"), hash: s("hash") }),
            "b-" => self.remove_base(&id),
            _ => {}
        }
    }

    fn insert_base(&mut self, id: &str, b: Base) {
        let k = key(&b.path);
        self.remove_base(id);
        if let Some(other) = self.by_path.get(&k).cloned() {
            self.remove_base(&other);
        }
        self.by_path.insert(k, id.to_string());
        self.base.insert(id.to_string(), b);
    }
    fn remove_base(&mut self, id: &str) {
        if let Some(b) = self.base.remove(id) {
            let k = key(&b.path);
            if self.by_path.get(&k).is_some_and(|x| x == id) {
                self.by_path.remove(&k);
            }
        }
    }

    // ---- writing

    fn head(&self) -> Json {
        Json::obj(vec![("t", "head".into()), ("root", (&self.root).into()), ("drive", (&self.drive).into()), ("root_id", (&self.root_id).into()), ("link", (&self.link).into())])
    }
    fn rem_line(id: &str, r: &Rem) -> Json {
        Json::obj(vec![
            ("t", "r".into()),
            ("id", id.into()),
            ("parent", (&r.parent).into()),
            ("name", (&r.name).into()),
            ("dir", r.dir.into()),
            ("held", r.held.into()),
            ("size", (r.size as f64).into()),
            ("etag", (&r.etag).into()),
            ("ctag", (&r.ctag).into()),
            ("hash", (&r.hash).into()),
            ("mtime", r.mtime.into()),
        ])
    }
    fn base_line(id: &str, b: &Base) -> Json {
        Json::obj(vec![
            ("t", "b".into()),
            ("id", id.into()),
            ("path", (&b.path).into()),
            ("dir", b.dir.into()),
            ("size", (b.size as f64).into()),
            // more digits than a JSON number holds
            ("mtime", b.mtime.to_string().into()),
            ("fid", b.fid.to_string().into()),
            ("ctag", (&b.ctag).into()),
            ("hash", (&b.hash).into()),
        ])
    }

    /// Append a line. After a failure (disk full) the file is not written until `check` rewrites it.
    fn append(&mut self, j: Json) {
        if let Some(f) = self.out.as_mut() {
            let line = format!("{}\n", j.to_string());
            if f.write_all(line.as_bytes()).is_err() {
                self.out = None;
            }
            self.lines += 1;
        }
    }

    /// Rewrite the file with only what counts now.
    pub fn compact(&mut self) -> Result<(), String> {
        self.out = None;
        let bad = |e: std::io::Error| format!("can't write the sync state: {e}");
        let tmp = format!("{}.new", self.file);
        {
            let mut w = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(bad)?);
            writeln!(w, "{}", self.head().to_string()).map_err(bad)?;
            for (id, r) in &self.remote {
                writeln!(w, "{}", Db::rem_line(id, r).to_string()).map_err(bad)?;
            }
            for (id, b) in &self.base {
                writeln!(w, "{}", Db::base_line(id, b).to_string()).map_err(bad)?;
            }
            let f = w.into_inner().map_err(|e| bad(e.into_error()))?;
            f.sync_all().map_err(bad)?;
        }
        std::fs::rename(&tmp, &self.file).map_err(bad)?;
        self.out = Some(std::fs::OpenOptions::new().append(true).open(&self.file).map_err(bad)?);
        self.lines = 0;
        Ok(())
    }
    /// Before each round: the file must be writable, and not much longer than needed.
    pub fn check(&mut self) -> Result<(), String> {
        if self.out.is_none() || self.lines > 2000 + self.remote.len() + self.base.len() {
            return self.compact();
        }
        Ok(())
    }

    pub fn save_head(&mut self) {
        let j = self.head();
        self.append(j);
    }
    pub fn put_remote(&mut self, id: &str, r: Rem) {
        if self.remote.get(id) == Some(&r) {
            return;
        }
        self.append(Db::rem_line(id, &r));
        self.remote.insert(id.to_string(), r);
    }
    pub fn del_remote(&mut self, id: &str) {
        if self.remote.remove(id).is_some() {
            self.append(Json::obj(vec![("t", "r-".into()), ("id", id.into())]));
        }
    }
    pub fn put_base(&mut self, id: &str, b: Base) {
        if self.base.get(id) == Some(&b) {
            return;
        }
        self.append(Db::base_line(id, &b));
        self.insert_base(id, b);
    }
    pub fn del_base(&mut self, id: &str) {
        if self.base.contains_key(id) {
            self.append(Json::obj(vec![("t", "b-".into()), ("id", id.into())]));
            self.remove_base(id);
        }
    }
    /// Forget what was synced, so that everything is compared again.
    pub fn clear_base(&mut self) {
        self.base.clear();
        self.by_path.clear();
    }

    /// A synced file or folder is now at another path, with everything in it.
    pub fn moved(&mut self, from: &str, to: &str) {
        let f = key(from);
        let ids: Vec<String> = self.by_path.iter().filter(|(k, _)| within(k, &f)).map(|(_, id)| id.clone()).collect();
        let all: Vec<(String, Base)> = ids.into_iter().filter_map(|id| self.base.get(&id).cloned().map(|b| (id, b))).collect();
        for (id, mut b) in all {
            b.path = disk::moved_path(&b.path, from, to);
            self.put_base(&id, b);
        }
    }

    // ---- reading

    /// Where an item belongs, from the names of the folders above it.
    pub fn place(&self, id: &str, filter: &Filter) -> Place {
        let mut names: Vec<&str> = vec![];
        let mut at = id;
        let Some(item) = self.remote.get(id) else {
            return if id == self.root_id { Place::Path(String::new()) } else { Place::Gone };
        };
        while at != self.root_id {
            // an unknown folder above, or a loop: don't guess
            let Some(r) = self.remote.get(at) else { return Place::Held };
            if r.held || names.len() > 256 {
                return Place::Held;
            }
            names.push(&r.name);
            at = &r.parent;
        }
        let mut path = String::new();
        for (i, n) in names.iter().rev().enumerate() {
            if junk(n) {
                return Place::Excluded;
            }
            path = join(&path, n);
            if !filter.wants(&key(&path), item.dir || i + 1 < names.len()) {
                return Place::Excluded;
            }
        }
        Place::Path(path)
    }

    /// Folder id -> the ids in it.
    pub fn children(&self) -> HashMap<String, Vec<String>> {
        let mut m: HashMap<String, Vec<String>> = HashMap::new();
        for (id, r) in &self.remote {
            m.entry(r.parent.clone()).or_default().push(id.clone());
        }
        m
    }
    /// The item and everything in it.
    pub fn subtree(&self, id: &str) -> Vec<String> {
        let kids = self.children();
        let mut seen: HashSet<String> = HashSet::new();
        let mut todo = vec![id.to_string()];
        while let Some(x) = todo.pop() {
            if seen.insert(x.clone()) {
                todo.extend(kids.get(&x).cloned().unwrap_or_default());
            }
        }
        seen.into_iter().collect()
    }
}
