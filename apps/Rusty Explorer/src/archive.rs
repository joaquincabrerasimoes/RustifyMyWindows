//! ZIP archives as places of the file manager (`Loc::Archive`, `Ep::Archive`): what is in them, and
//! taking files out. They are only read, never changed. The format itself is in `search.rs`.
//!
//! Whatever an archive says is untrusted: a name has to stay inside of the folder it is taken out
//! to (`clipfiles::safe_path`), and a file has to have the size and checksum it is said to have.
use crate::clipfiles::safe_path;
use crate::search::{zip_entries, Entry};
use crate::util::*;
use crate::vfs::{Item, Kind};
use std::collections::BTreeMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Longer names are left out, and those in more folders than this.
const MAX_NAME: usize = 4096;
const MAX_DEPTH: usize = 128;

pub struct Node {
    /// With its folders, separated by /.
    pub path: String,
    pub mtime: u64,
    /// None: a folder.
    entry: Option<Entry>,
}
impl Node {
    /// None for a folder.
    pub fn size(&self) -> Option<u64> {
        self.entry.as_ref().map(|e| e.size)
    }
}

pub struct Archive {
    file: String,
    stamp: (u64, Option<SystemTime>),
    /// By path in lower case, so a folder comes before what is in it, and no two files of the
    /// archive end up in the same one on the disk.
    nodes: BTreeMap<String, Node>,
    /// Left out: names that can't be used, or that are there twice.
    pub refused: usize,
    /// Where Windows says the archive came from (3 is the internet).
    zone: Option<u32>,
}
impl Archive {
    pub fn node(&self, inner: &str) -> Option<&Node> {
        self.nodes.get(&inner.to_lowercase())
    }
    /// Everything in a folder and in those inside of it; "" is the whole archive.
    pub fn below(&self, inner: &str) -> impl Iterator<Item = (&str, &Node)> + '_ {
        let prefix = if inner.is_empty() { String::new() } else { format!("{}/", inner.to_lowercase()) };
        let n = prefix.len();
        self.nodes.range(prefix.clone()..).take_while(move |(k, _)| k.starts_with(&prefix)).map(move |(k, v)| (&k[n..], v))
    }
    fn add(&mut self, path: String, dir: bool, e: &Entry) -> bool {
        let folder = |path: &str| Node { path: path.to_string(), mtime: 0, entry: None };
        // the folders on the way: many archives don't list them
        for (i, _) in path.match_indices('/') {
            let n = self.nodes.entry(path[..i].to_lowercase()).or_insert_with(|| folder(&path[..i]));
            if n.entry.is_some() {
                return false;
            }
        }
        let key = path.to_lowercase();
        if dir {
            let n = self.nodes.entry(key).or_insert_with(|| folder(&path));
            n.mtime = e.time;
            return n.entry.is_none();
        }
        if self.nodes.contains_key(&key) {
            return false;
        }
        self.nodes.insert(key, Node { path, mtime: e.time, entry: Some(e.clone()) });
        true
    }
}

/// A path for the functions of the standard library.
fn exact(path: &str) -> String {
    from_wz(&long_path(path))
}
fn stamp(file: &str) -> Result<(u64, Option<SystemTime>), String> {
    let m = std::fs::metadata(exact(file)).map_err(|e| e.to_string())?;
    Ok((m.len(), m.modified().ok()))
}

/// The list of an archive. The last one is kept, until its file changes. (Reads the disk.)
pub fn get(file: &str) -> Result<Arc<Archive>, String> {
    static LAST: Mutex<Option<Arc<Archive>>> = Mutex::new(None);
    let now = stamp(file)?;
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = last.as_ref().filter(|a| a.file.eq_ignore_ascii_case(file) && a.stamp == now) {
        return Ok(a.clone());
    }
    let f = File::open(exact(file)).map_err(|e| e.to_string())?;
    let zone = std::fs::read_to_string(format!("{}:Zone.Identifier", exact(file))).ok();
    let zone = zone.and_then(|z| z.lines().find_map(|l| l.trim().strip_prefix("ZoneId=")?.trim().parse().ok()));
    let mut a = Archive { file: file.to_string(), stamp: now, nodes: BTreeMap::new(), refused: 0, zone };
    let read = zip_entries(&f, |e| {
        let name = e.name.trim_start_matches("./").trim_matches('/');
        // (the entry of the archive's own top)
        if name.is_empty() || name == "." {
            return true;
        }
        let short = name.len() <= MAX_NAME && name.matches('/').count() < MAX_DEPTH;
        let added = match safe_path(name).filter(|_| short) {
            Some(p) => a.add(p.replace('\\', "/"), e.name.ends_with('/'), e),
            None => false,
        };
        a.refused += !added as usize;
        true
    });
    if read.is_none() {
        return Err(tr!("This archive is damaged, or of a kind that can't be read.").into());
    }
    if a.refused > 0 {
        warn!("archive: {} entries left out", a.refused);
    }
    let a = Arc::new(a);
    *last = Some(a.clone());
    Ok(a)
}

/// What is right in a folder of an archive.
pub fn list(file: &str, inner: &str) -> Result<Vec<Item>, String> {
    let a = get(file)?;
    if !inner.is_empty() && a.node(inner).is_none_or(|n| n.entry.is_some()) {
        return Err(tf!("{0}: not found", inner));
    }
    let here = a.below(inner).filter(|(rest, _)| !rest.contains('/'));
    Ok(here
        .map(|(_, n)| {
            let name = n.path.rsplit('/').next().unwrap_or(&n.path);
            let mut it = Item::new(name, if n.entry.is_some() { Kind::File } else { Kind::Dir });
            it.size = n.size().unwrap_or(0);
            it.mtime = n.mtime;
            it
        })
        .collect())
}

/// `C:\folder\a.zip\inside\it`: the archive and the place in it, when there is such a file.
pub fn parse(path: &str) -> Option<(String, String)> {
    let lower = path.to_ascii_lowercase();
    lower.match_indices(".zip\\").find_map(|(i, _)| {
        let (file, inner) = (&path[..i + 4], &path[i + 5..]);
        let full = file.starts_with("\\\\") || file.as_bytes().get(1) == Some(&b':');
        (full && path_exists(file) && !is_dir(file)).then(|| (file.to_string(), inner.trim_matches('\\').replace('\\', "/")))
    })
}

// ------------------------------------------------------------------ taking files out
const CRC: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut k) = (i as u32, 0);
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};
fn crc(c: u32, b: &[u8]) -> u32 {
    b.iter().fold(c, |c, b| CRC[(c as u8 ^ b) as usize] ^ (c >> 8))
}

fn unpack(a: &Archive, inner: &str, out: &mut dyn Write, step: &mut dyn FnMut(u64) -> bool) -> Result<(), String> {
    let e = a.node(inner).and_then(|n| n.entry.as_ref()).ok_or_else(|| tf!("{0}: not found", inner))?;
    if e.flags & 1 != 0 {
        return Err(tr!("This file is protected with a password. Use Extract all, which asks for it.").into());
    }
    if !matches!(e.method, 0 | 8) {
        return Err(tr!("This file is packed in a way that can't be read here. Try Extract all.").into());
    }
    let damaged = || tr!("This file is damaged in the archive.").to_string();
    let f = File::open(exact(&a.file)).map_err(|e| e.to_string())?;
    let mut r = e.open(&f).ok_or_else(damaged)?;
    let mut buf = vec![0u8; 256 << 10];
    let (mut total, mut sum) = (0u64, !0u32);
    loop {
        let n = r.read(&mut buf).map_err(|_| damaged())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        // (more than it says: it could fill the disk)
        if total > e.size {
            return Err(damaged());
        }
        sum = crc(sum, &buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        if !step(n as u64) {
            return Err(tr!("Cancelled").into());
        }
    }
    if total != e.size || !sum != e.crc {
        return Err(damaged());
    }
    Ok(())
}

/// One file of an archive to a path on the disk; nothing is left there when it fails.
pub fn save(file: &str, inner: &str, dst: &str, step: &mut dyn FnMut(u64) -> bool) -> Result<(), String> {
    let a = get(file)?;
    let to = exact(dst);
    let mut f = File::create(&to).map_err(|e| e.to_string())?;
    let r = unpack(&a, inner, &mut f, step);
    drop(f);
    if r.is_err() {
        let _ = std::fs::remove_file(&to);
        return r;
    }
    // what came from the internet stays marked, or Windows wouldn't warn before a program from there runs
    // (not every disk can keep it)
    if let Some(z) = a.zone.filter(|z| *z >= 3) {
        let _ = std::fs::write(format!("{to}:Zone.Identifier"), format!("[ZoneTransfer]\r\nZoneId={z}\r\n"));
    }
    crate::transfer::set_local_mtime(dst, a.node(inner).map_or(0, |n| n.mtime));
    Ok(())
}

/// A copy of a file to open it, in the temporary folder. Read-only: a change wouldn't get into the archive.
pub fn to_open(file: &str, inner: &str) -> Result<String, String> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (file.to_lowercase(), stamp(file)?).hash(&mut h);
    let path = join_path(&temp_dir(), &format!("RustyExplorer\\zip\\{:016x}\\{}", h.finish(), inner.replace('/', "\\")));
    // (it is of this very archive)
    if path_exists(&path) {
        return Ok(path);
    }
    if let Some(dir) = parent_path(&path) {
        std::fs::create_dir_all(exact(&dir)).map_err(|e| e.to_string())?;
    }
    // under another name until it is whole
    let part = format!("{path}.{}.part", now_filetime());
    save(file, inner, &part, &mut |_| true)?;
    if let Err(e) = std::fs::rename(exact(&part), exact(&path)) {
        let _ = std::fs::remove_file(exact(&part));
        if !path_exists(&path) {
            return Err(e.to_string());
        }
    }
    if let Ok(m) = std::fs::metadata(exact(&path)) {
        let mut p = m.permissions();
        p.set_readonly(true);
        let _ = std::fs::set_permissions(exact(&path), p);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ZIP with files that aren't compressed.
    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut list) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let at = out.len() as u32;
            let mut h = Vec::new();
            h.extend([20, 0, 0, 8, 0, 0, 0, 0, 0x21, 0x5A]);
            h.extend((!crc(!0, data)).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend([0, 0]);
            out.extend(b"PK\x03\x04");
            out.extend(&h);
            out.extend(name.as_bytes());
            out.extend(*data);
            list.extend(b"PK\x01\x02\x14\x00");
            list.extend(&h);
            list.extend([0; 10]);
            list.extend(at.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let (at, n) = (out.len() as u32, files.len() as u16);
        out.extend(&list);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend(n.to_le_bytes());
        out.extend(n.to_le_bytes());
        out.extend((list.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    #[test]
    fn reads_and_saves() {
        let dir = std::env::temp_dir().join(format!("re-archive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = |n: &str| dir.join(n).display().to_string();
        std::fs::write(s("a.zip"), zip(&[("one.txt", b"hello"), ("Dir/two.txt", b"123456789"), ("dir/deep/three.txt", b""), ("../out.txt", b"no"), ("ONE.TXT", b"twice")])).unwrap();
        let names = |inner: &str| list(&s("a.zip"), inner).unwrap().iter().map(|i| i.name_str()).collect::<Vec<_>>();
        assert_eq!(names(""), ["Dir", "one.txt"]);
        assert_eq!(names("dir"), ["deep", "two.txt"]);
        assert_eq!(get(&s("a.zip")).unwrap().refused, 2);
        assert!(list(&s("a.zip"), "one.txt").is_err() && list(&s("a.zip"), "none").is_err());
        assert_eq!(crc(!0, b"123456789") ^ !0, 0xCBF4_3926);
        save(&s("a.zip"), "Dir/two.txt", &s("two.txt"), &mut |_| true).unwrap();
        assert_eq!(std::fs::read(s("two.txt")).unwrap(), b"123456789");
        assert_eq!(parse(&format!("{}\\Dir\\deep", s("a.zip"))), Some((s("a.zip"), "Dir/deep".into())));
        assert_eq!(parse(&s("a.zip")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
