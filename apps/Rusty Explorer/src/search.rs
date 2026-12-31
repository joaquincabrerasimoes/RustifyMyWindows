//! Search in a folder and everything below it. Names are looked at by the thread that lists the
//! folders. What takes longer (the text of files, what is inside archives) waits in a queue for a
//! few threads of low priority, which start once the names are done.
//!
//! Text is looked for in UTF-8, UTF-16 and the ANSI code page, and in the XML of Office and
//! OpenDocument files. PDFs aren't read. Files that are only online are never opened.
//! Whatever an archive says about itself is untrusted: every size and place in it is checked.
use crate::cloudfiles::{attributes, online_only};
use crate::ftp;
use crate::sys::*;
use crate::util::*;
use crate::vfs::{find_item, for_each_entry, Item, Kind, Loc, Sink};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read};
use std::os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Larger files aren't read.
const MAX_FILE: u64 = 128 << 20;
/// Of one archive or document, no more than this is unpacked.
const MAX_UNPACKED: u64 = 512 << 20;
/// Size of an archive's list of files.
const MAX_DIR: u64 = 64 << 20;
/// Read at a time (even, for UTF-16).
const CHUNK: usize = 256 << 10;
/// Files waiting: from the first number on they are read before the names are done, at the
/// second the names wait for them.
const EARLY: usize = 20_000;
const FULL: usize = 100_000;

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThread() -> HANDLE;
    fn SetThreadPriority(thread: HANDLE, priority: i32) -> BOOL;
    fn GetACP() -> u32;
    fn WideCharToMultiByte(cp: u32, flags: u32, w: *const u16, wn: i32, out: *mut u8, n: i32, def: *const u8, lost: *mut BOOL) -> i32;
    fn MultiByteToWideChar(cp: u32, flags: u32, s: *const u8, n: i32, out: *mut u16, wn: i32) -> i32;
    fn DosDateTimeToFileTime(date: u16, time: u16, ft: *mut FILETIME) -> BOOL;
    fn LocalFileTimeToFileTime(local: *const FILETIME, ft: *mut FILETIME) -> BOOL;
}

fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Only names, in the folders of this PC: neither contents nor archives. For lists that show while typing.
pub fn names(root: &str, query: &str, cancel: &AtomicBool, sink: Sink) {
    let skip = if crate::config::snapshot().search_system { None } else { Some(system_dirs()).filter(|d| !in_system(root, d)) };
    local(root, &Names::new(query), None, skip.as_deref(), cancel, sink);
}

pub fn run(base: &Loc, query: &str, cancel: &AtomicBool, sink: Sink) -> Result<(), String> {
    let names = Names::new(query);
    match base {
        Loc::Local(root) => {
            let c = crate::config::snapshot();
            let skip = if c.search_system { None } else { Some(system_dirs()).filter(|d| !in_system(root, d)) };
            let text = if c.search_contents { Text::new(&names) } else { None };
            let deep = (text.is_some() || c.search_archives).then(|| Deep { names: &names, text, archives: c.search_archives, queue: Mutex::default(), more: Condvar::new() });
            local(root, &names, deep.as_ref(), skip.as_deref(), cancel, sink);
            Ok(())
        }
        Loc::Ftp(id, root) => {
            let mut stack = vec![root.clone()];
            let mut conn = ftp::connect(id).map_err(|e| e.to_string())?;
            while let Some(dir) = stack.pop() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(entries) = conn.list(&dir) else { continue };
                let mut batch = Vec::new();
                for e in entries {
                    let full = ftp::join(&dir, &e.name);
                    if e.is_dir {
                        stack.push(full.clone());
                    }
                    if names.has(&e.name) {
                        let mut it = Item::new(&e.name, if e.is_dir { Kind::Dir } else { Kind::File });
                        it.size = e.size;
                        it.mtime = e.mtime;
                        let x = it.extra_mut();
                        x.target = Some(Loc::Ftp(id.clone(), full));
                        x.info = dir.clone();
                        batch.push(it);
                    }
                }
                sink(batch);
            }
            ftp::give_back(id, conn);
            Ok(())
        }
        _ => Err(tr!("Search is not available here").into()),
    }
}

/// The item is a file inside an archive: its target is the archive, which must not be renamed or
/// deleted in its place.
pub fn in_archive(it: &Item) -> bool {
    it.extra.as_ref().is_some_and(|e| !e.orig.is_empty() && e.ipath.is_empty())
}

// ------------------------------------------------------------------ names
struct Names {
    q: String,
    pat: Vec<char>,
    glob: bool,
}
impl Names {
    fn new(query: &str) -> Names {
        let q = query.to_lowercase();
        Names { pat: q.chars().collect(), glob: q.contains('*') || q.contains('?'), q }
    }
    fn has(&self, name: &str) -> bool {
        let n = name.to_lowercase();
        if self.glob {
            wildcard(&self.pat, &n.chars().collect::<Vec<_>>())
        } else {
            n.contains(&self.q)
        }
    }
}

fn wildcard(pat: &[char], s: &[char]) -> bool {
    // Iterative glob match supporting * and ?
    let (mut p, mut i, mut star, mut mark) = (0usize, 0usize, None, 0usize);
    while i < s.len() {
        if p < pat.len() && (pat[p] == '?' || pat[p] == s[i]) {
            p += 1;
            i += 1;
        } else if p < pat.len() && pat[p] == '*' {
            star = Some(p);
            mark = i;
            p += 1;
        } else if let Some(sp) = star {
            p = sp + 1;
            mark += 1;
            i = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == '*' {
        p += 1;
    }
    p == pat.len()
}

/// Folders of Windows itself. Others are known by their system attribute.
fn system_dirs() -> Vec<String> {
    const PARTS: [&str; 10] = ["WindowsApps", "ModifiableWindowsApps", "Windows Defender", "Windows Defender Advanced Threat Protection", "Windows NT", "Windows Mail", "Windows Media Player", "Windows Photo Viewer", "Internet Explorer", "WindowsPowerShell"];
    let mut v = vec![expand_env("%SystemRoot%")];
    for p in ["%ProgramFiles%", "%ProgramFiles(x86)%"].map(expand_env) {
        v.extend(PARTS.iter().map(|n| join_path(&p, n)));
    }
    v.retain(|p| !p.contains('%'));
    v
}
/// The folder is one of them, or in one.
fn in_system(path: &str, dirs: &[String]) -> bool {
    let mut at = Some(path.to_string());
    while let Some(p) = at {
        // (the root folder of a drive has the attribute as well)
        if !is_root_path(&p) {
            let a = attributes(&p);
            if dirs.iter().any(|d| same_path(d, &p)) || (a != u32::MAX && a & FILE_ATTRIBUTE_SYSTEM != 0) {
                return true;
            }
        }
        at = parent_path(&p);
    }
    false
}

/// What was found, handed over now and then.
struct Out<'a> {
    sink: Sink<'a>,
    batch: Vec<Item>,
    last: Instant,
}
impl Out<'_> {
    fn flush(&mut self) {
        if !self.batch.is_empty() && (self.batch.len() > 500 || self.last.elapsed().as_millis() > 150) {
            (self.sink)(std::mem::take(&mut self.batch));
            self.last = Instant::now();
        }
    }
}

fn local(root: &str, names: &Names, deep: Option<&Deep>, skip: Option<&[String]>, cancel: &AtomicBool, sink: Sink) {
    let mut out = Out { sink, batch: Vec::new(), last: Instant::now() };
    let (tx, rx) = channel::<Item>();
    std::thread::scope(|s| {
        // dropped when all folders are listed, also by a panic: the threads must not wait forever
        let walking = deep.map(Walking);
        if let Some(d) = deep {
            for _ in 0..crate::config::threads(crate::config::Threads::Search) {
                let tx = tx.clone();
                s.spawn(move || d.work(&tx, cancel));
            }
        }
        drop(tx);
        let mut stack = vec![root.to_string()];
        let mut jobs: Vec<Job> = Vec::new();
        while let Some(dir) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let mut shared: Option<Arc<str>> = None;
            let _ = for_each_entry(&dir, |fd| {
                if let Some(mut it) = find_item(fd) {
                    let name = it.name_str();
                    let full = join_path(&dir, &name);
                    if it.kind == Kind::Dir && fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                        let left_out = skip.is_some_and(|v| it.attrs & FILE_ATTRIBUTE_SYSTEM != 0 || v.iter().any(|d| same_path(d, &full)));
                        if !left_out {
                            stack.push(full.clone());
                        }
                    }
                    let hit = names.has(&name);
                    if let Some(what) = deep.and_then(|d| d.what(&it, &name, hit)) {
                        let dir = shared.get_or_insert_with(|| Arc::from(dir.as_str())).clone();
                        jobs.push(Job { dir, item: it.clone(), what });
                    }
                    if hit {
                        let e = it.extra_mut();
                        e.target = Some(Loc::Local(full));
                        e.info = dir.clone();
                        out.batch.push(it);
                    }
                }
                !cancel.load(Ordering::Relaxed)
            });
            if let Some(d) = deep {
                d.push(&mut jobs);
                out.batch.extend(rx.try_iter());
                while d.full() && !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                    out.batch.extend(rx.try_iter());
                    out.flush();
                }
            }
            out.flush();
        }
        drop(walking);
        if deep.is_some() {
            // until the last thread has let go of its end
            while !cancel.load(Ordering::Relaxed) {
                match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(it) => out.batch.push(it),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                out.flush();
            }
        }
        (out.sink)(std::mem::take(&mut out.batch));
    });
}

// ------------------------------------------------------------------ inside the files
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Text,
    /// A ZIP with XML in it.
    Document,
    Zip,
    Cab,
}
struct Job {
    dir: Arc<str>,
    item: Item,
    what: What,
}
#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// Nothing more will come.
    walked: bool,
}
struct Deep<'a> {
    names: &'a Names,
    text: Option<Text>,
    archives: bool,
    queue: Mutex<Queue>,
    more: Condvar,
}
struct Walking<'a>(&'a Deep<'a>);
impl Drop for Walking<'_> {
    fn drop(&mut self) {
        lk(&self.0.queue).walked = true;
        self.0.more.notify_all();
    }
}

/// Files without text worth reading.
const BINARY: &[&str] = &[
    "exe", "dll", "sys", "ocx", "drv", "mui", "cpl", "scr", "efi", "com", "msi", "msp", "msix", "appx", "msu", "cat", "pdb", "lib", "obj", "o", "a", "exp", "ilk", "pch", "rlib", "rmeta", "class", "pyc", "pyd", "node", "wasm", "winmd",
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "ico", "cur", "tif", "tiff", "webp", "heic", "heif", "avif", "jxl", "psd", "ora", "raw", "cr2", "cr3", "nef", "arw", "dng", "raf", "orf", "rw2",
    "mp3", "wav", "flac", "ogg", "oga", "opus", "m4a", "aac", "wma", "mid", "aif", "aiff", "ape", "mp4", "m4v", "mkv", "avi", "mov", "wmv", "webm", "mpg", "mpeg", "flv", "vob", "3gp", "mts", "m2ts",
    "zip", "7z", "rar", "gz", "tgz", "bz2", "xz", "zst", "lz4", "br", "cab", "wim", "esd", "iso", "img", "vhd", "vhdx", "vmdk", "vdi", "qcow2", "bin", "dat", "pak", "jar", "apk", "nupkg", "whl", "epub",
    "ttf", "ttc", "otf", "woff", "woff2", "fon", "pdf", "doc", "xls", "ppt", "mdb", "accdb", "db", "sqlite", "sqlite3", "edb", "pst", "ost", "etl", "evtx", "dmp", "pf", "blend", "fbx", "glb", "unitypackage", "uasset",
];
fn document(ext: &str) -> bool {
    matches!(ext, "docx" | "docm" | "dotx" | "xlsx" | "xlsm" | "xltx" | "pptx" | "pptm" | "ppsx" | "potx" | "odt" | "ods" | "odp")
}
/// The parts of a document that have what the user wrote.
fn has_text(part: &str) -> bool {
    const PARTS: [&str; 9] = ["word/document", "word/header", "word/footer", "word/footnotes", "word/endnotes", "word/comments", "xl/worksheets/sheet", "ppt/slides/slide", "ppt/notesSlides/notesSlide"];
    matches!(part, "content.xml" | "xl/sharedStrings.xml") || (part.ends_with(".xml") && PARTS.iter().any(|p| part.starts_with(p)))
}

impl Deep<'_> {
    /// What there is to do for a file, whose name was found or not.
    fn what(&self, it: &Item, name: &str, hit: bool) -> Option<What> {
        if it.kind != Kind::File || it.size == 0 || online_only(it.attrs) {
            return None;
        }
        let ext = ext_of(name);
        match ext.as_str() {
            "zip" if self.archives => return Some(What::Zip),
            "cab" if self.archives => return Some(What::Cab),
            _ => {}
        }
        if hit || self.text.is_none() || it.size > MAX_FILE {
            None
        } else if document(&ext) {
            Some(What::Document)
        } else {
            (!BINARY.contains(&ext.as_str())).then_some(What::Text)
        }
    }
    fn push(&self, jobs: &mut Vec<Job>) {
        if !jobs.is_empty() {
            lk(&self.queue).jobs.extend(jobs.drain(..));
            self.more.notify_all();
        }
    }
    fn full(&self) -> bool {
        lk(&self.queue).jobs.len() >= FULL
    }
    fn next(&self, cancel: &AtomicBool) -> Option<Job> {
        let mut q = lk(&self.queue);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if q.walked || q.jobs.len() >= EARLY {
                return q.jobs.pop_front();
            }
            q = self.more.wait_timeout(q, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// One of the threads.
    fn work(&self, tx: &Sender<Item>, cancel: &AtomicBool) {
        unsafe { SetThreadPriority(GetCurrentThread(), -2 /*THREAD_PRIORITY_LOWEST*/) };
        let mut buf = vec![0u8; CHUNK];
        while let Some(j) = self.next(cancel) {
            let path = join_path(&j.dir, &j.item.name_str());
            // one strange file must not end the search
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.look(j, &path, tx, &mut buf, cancel))).is_err() {
                warn!("search: reading {path} failed");
            }
        }
    }

    fn look(&self, j: Job, path: &str, tx: &Sender<Item>, buf: &mut [u8], cancel: &AtomicBool) -> Option<()> {
        // it may have gone online-only since it was listed; the flag keeps even that from downloading it
        let f = std::fs::OpenOptions::new().read(true).custom_flags(0x0010_0000 /*FILE_FLAG_OPEN_NO_RECALL*/).open(from_wz(&long_path(path))).ok()?;
        if online_only(f.metadata().ok()?.file_attributes()) {
            return None;
        }
        let text = self.text.as_ref();
        let found = match j.what {
            What::Text => {
                let mut left = MAX_FILE;
                text?.is_in(&mut &f, buf, &mut left, cancel)
            }
            What::Document => {
                let (mut left, mut found) = (MAX_UNPACKED, false);
                zip_entries(&f, |e| {
                    if has_text(&e.name) {
                        if let Some(r) = e.open(&f) {
                            found = text.is_some_and(|t| t.is_in(&mut XmlText::new(r), buf, &mut left, cancel));
                        }
                    }
                    !found && left > 0 && !cancel.load(Ordering::Relaxed)
                });
                found
            }
            What::Zip => {
                let mut left = MAX_UNPACKED;
                zip_entries(&f, |e| {
                    let name = file_name(&e.name);
                    // folders end with a slash
                    if !e.name.ends_with('/') {
                        let mut hit = self.names.has(name);
                        let ext = ext_of(name);
                        if !hit && text.is_some() && left > 0 && e.size > 0 && e.size <= MAX_FILE && !document(&ext) && !BINARY.contains(&ext.as_str()) {
                            if let (Some(t), Some(mut r)) = (text, e.open(&f)) {
                                hit = t.is_in(&mut *r, buf, &mut left, cancel);
                            }
                        }
                        if hit {
                            let _ = tx.send(inner(path, &e.name, e.size, e.time));
                        }
                    }
                    !cancel.load(Ordering::Relaxed)
                });
                return None;
            }
            What::Cab => {
                cab_entries(&f, |name, size, time| {
                    if self.names.has(file_name(name)) {
                        let _ = tx.send(inner(path, name, size, time));
                    }
                    !cancel.load(Ordering::Relaxed)
                });
                return None;
            }
        };
        if found {
            let mut it = j.item;
            let e = it.extra_mut();
            e.target = Some(Loc::Local(path.to_string()));
            e.info = j.dir.to_string();
            let _ = tx.send(it);
        }
        None
    }
}

/// A file inside an archive, `name` with its folders.
fn inner(path: &str, name: &str, size: u64, mtime: u64) -> Item {
    let clean = name.replace(char::is_control, "_");
    let (dir, last) = clean.rsplit_once('/').unwrap_or(("", clean.as_str()));
    let mut it = Item::new(last, Kind::File);
    it.size = size;
    it.mtime = mtime;
    let e = it.extra_mut();
    e.target = Some(Loc::Local(path.to_string()));
    e.info = if dir.is_empty() { path.to_string() } else { format!("{path} > {}", dir.replace('/', "\\")) };
    e.orig = clean.clone();
    it
}

// ------------------------------------------------------------------ text
/// The words to find in one encoding: for each letter the bytes of its small and capital form.
struct Needle {
    steps: Vec<Vec<Vec<u8>>>,
    first: [bool; 256],
    longest: usize,
}
impl Needle {
    fn new(q: &str, bytes: impl Fn(char) -> Option<Vec<u8>>) -> Option<Needle> {
        let mut n = Needle { steps: Vec::new(), first: [false; 256], longest: 0 };
        for c in q.chars() {
            let mut forms: Vec<Vec<u8>> = bytes(c).into_iter().collect();
            let mut up = c.to_uppercase();
            if let (Some(u), None) = (up.next(), up.next()) {
                forms.extend(bytes(u).filter(|b| !forms.contains(b)));
            }
            n.longest += forms.iter().map(|f| f.len()).max()?;
            n.steps.push(forms);
        }
        n.steps.first()?.iter().for_each(|f| n.first[f[0] as usize] = true);
        Some(n)
    }
    /// `step`: bytes from one letter to the next possible one.
    fn is_in(&self, b: &[u8], step: usize) -> bool {
        (0..b.len()).step_by(step).any(|i| self.first[b[i] as usize] && self.starts(&b[i..]))
    }
    fn starts(&self, mut b: &[u8]) -> bool {
        for forms in &self.steps {
            match forms.iter().find(|f| b.starts_with(f)) {
                Some(f) => b = &b[f.len()..],
                None => return false,
            }
        }
        true
    }
}

struct Text {
    /// UTF-8, and the ANSI code page where that is something else.
    bytes: Vec<Needle>,
    le: Needle,
    be: Needle,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Enc {
    Bytes,
    Le,
    Be,
    Binary,
}

fn ansi(c: char) -> Option<Vec<u8>> {
    let mut w = [0u16; 2];
    let w = c.encode_utf16(&mut w);
    let (mut out, mut lost) = ([0u8; 8], 0);
    let n = unsafe { WideCharToMultiByte(0 /*CP_ACP*/, 0x400 /*WC_NO_BEST_FIT_CHARS*/, w.as_ptr(), w.len() as i32, out.as_mut_ptr(), 8, std::ptr::null(), &mut lost) };
    (n > 0 && lost == 0).then(|| out[..n as usize].to_vec())
}

impl Text {
    /// None when there is nothing to look for in files: patterns with * and ? are for names.
    fn new(names: &Names) -> Option<Text> {
        let q = &names.q;
        if names.glob || q.trim().is_empty() || names.pat.len() > 1000 {
            return None;
        }
        let mut bytes = vec![Needle::new(q, |c| Some(c.to_string().into_bytes()))?];
        if !q.is_ascii() && unsafe { GetACP() } != 65001 {
            bytes.extend(Needle::new(q, ansi));
        }
        let wide = |c: char| c.encode_utf16(&mut [0; 2]).to_vec();
        Some(Text {
            bytes,
            le: Needle::new(q, |c| Some(wide(c).iter().flat_map(|u| u.to_le_bytes()).collect()))?,
            be: Needle::new(q, |c| Some(wide(c).iter().flat_map(|u| u.to_be_bytes()).collect()))?,
        })
    }

    /// Reads until it is found. `left`: bytes that may still be read, less those that were.
    fn is_in(&self, r: &mut dyn Read, buf: &mut [u8], left: &mut u64, cancel: &AtomicBool) -> bool {
        let mut have = 0;
        let mut enc = None;
        loop {
            let mut end = false;
            while have < buf.len() && !end {
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
                match r.read(&mut buf[have..]) {
                    Ok(0) => end = true,
                    Ok(n) => {
                        have += n;
                        *left = left.saturating_sub(n as u64);
                        end = *left == 0;
                    }
                    // (also XmlText, for a piece without any text)
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                        *left = left.saturating_sub(XML_PIECE as u64);
                        end = *left == 0;
                    }
                    // what came before the damaged part still counts
                    Err(_) => end = true,
                }
            }
            let enc = *enc.get_or_insert_with(|| encoding(&buf[..have]));
            let (needles, step) = match enc {
                Enc::Bytes => (&self.bytes[..], 1),
                Enc::Le => (std::slice::from_ref(&self.le), 2),
                Enc::Be => (std::slice::from_ref(&self.be), 2),
                Enc::Binary => return false,
            };
            if needles.iter().any(|n| n.is_in(&buf[..have], step)) {
                return true;
            }
            if end {
                return false;
            }
            // it may be cut in two here: the end stays for the next round
            let keep = needles.iter().map(|n| n.longest).max().unwrap_or(0).min(have);
            buf.copy_within(have - keep..have, 0);
            have = keep;
        }
    }
}

fn encoding(b: &[u8]) -> Enc {
    if b.starts_with(&[0xFF, 0xFE]) {
        return Enc::Le;
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return Enc::Be;
    }
    let b = &b[..b.len().min(8192)];
    let mut zeros = [0usize; 2];
    b.iter().enumerate().filter(|x| *x.1 == 0).for_each(|x| zeros[x.0 & 1] += 1);
    // UTF-16 without a mark: one byte of most letters is zero, and hardly ever the other
    match zeros {
        [0, 0] => Enc::Bytes,
        [e, o] if o * 5 >= b.len() && e * 20 <= o => Enc::Le,
        [e, o] if e * 5 >= b.len() && o * 20 <= e => Enc::Be,
        _ => Enc::Binary,
    }
}

/// The text of an XML part of a document, as UTF-8. A word may be in several elements, so only
/// the end of paragraphs, cells and the like separates.
struct XmlText<R> {
    src: R,
    input: Vec<u8>,
    out: Vec<u8>,
    given: usize,
    state: Xml,
    /// The tag or entity being read (its beginning), and the last byte of it.
    tag: Vec<u8>,
    prev: u8,
    /// Inside of something that isn't shown.
    mute: bool,
}
/// Of the XML, read at a time.
const XML_PIECE: usize = 32 << 10;
enum Xml {
    Text,
    Tag,
    Entity,
}
impl<R: Read> XmlText<R> {
    fn new(src: R) -> XmlText<R> {
        XmlText { src, input: vec![0; XML_PIECE], out: Vec::new(), given: 0, state: Xml::Text, tag: Vec::new(), prev: 0, mute: false }
    }
    fn eat(&mut self, c: u8) {
        match self.state {
            Xml::Text if c == b'<' || c == b'&' => {
                self.tag.clear();
                self.prev = 0;
                self.state = if c == b'<' { Xml::Tag } else { Xml::Entity };
            }
            Xml::Text => {
                if !self.mute {
                    self.out.push(c);
                }
            }
            Xml::Tag if c == b'>' => {
                self.tag_ends();
                self.state = Xml::Text;
            }
            Xml::Tag => {
                if self.tag.len() < 256 {
                    self.tag.push(c);
                }
                self.prev = c;
            }
            Xml::Entity if c == b';' || self.tag.len() > 12 => {
                if let (Some(c), false) = (entity(&self.tag), self.mute) {
                    self.out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                self.state = Xml::Text;
            }
            Xml::Entity => self.tag.push(c),
        }
    }
    fn tag_ends(&mut self) {
        let t = &self.tag;
        let closes = t.first() == Some(&b'/');
        let empty = self.prev == b'/';
        let name = t[closes as usize..].split(|c| c.is_ascii_whitespace() || *c == b'/').next().unwrap_or(&[]);
        let name = name.rsplit(|c| *c == b':').next().unwrap_or(&[]);
        match name {
            // a cell of a sheet; with t="s" it only has the number of a shared text
            b"c" => {
                self.mute = !closes && !empty && t.windows(6).any(|w| w == b" t=\"s\"");
                self.out.push(b'\n');
            }
            // formulas, field codes
            b"f" | b"instrText" if !empty => self.mute = !closes,
            b"p" | b"h" | b"si" | b"row" | b"br" | b"cr" | b"line-break" => self.out.push(b'\n'),
            b"tab" | b"s" => self.out.push(b' '),
            _ => {}
        }
    }
}
fn entity(t: &[u8]) -> Option<char> {
    match t {
        b"lt" => Some('<'),
        b"gt" => Some('>'),
        b"amp" => Some('&'),
        b"quot" => Some('"'),
        b"apos" => Some('\''),
        _ => {
            let n = std::str::from_utf8(t).ok()?.strip_prefix('#')?;
            char::from_u32(match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            })
        }
    }
}
impl<R: Read> Read for XmlText<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if self.given == self.out.len() {
            self.out.clear();
            self.given = 0;
            let n = self.src.read(&mut self.input)?;
            if n == 0 {
                return Ok(0);
            }
            for i in 0..n {
                self.eat(self.input[i]);
            }
            if self.out.is_empty() {
                // giving nothing would look like the end
                return Err(io::ErrorKind::Interrupted.into());
            }
        }
        let n = b.len().min(self.out.len() - self.given);
        b[..n].copy_from_slice(&self.out[self.given..self.given + n]);
        self.given += n;
        Ok(n)
    }
}

// ------------------------------------------------------------------ archives
fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(d: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(o..o.checked_add(8)?)?.try_into().ok()?))
}
/// Fill `b` from a place in the file.
fn read_at(f: &File, mut at: u64, mut b: &mut [u8]) -> Option<()> {
    while !b.is_empty() {
        let n = f.seek_read(b, at).ok().filter(|n| *n > 0)?;
        at = at.checked_add(n as u64)?;
        b = &mut b[n..];
    }
    Some(())
}
/// Names from before UTF-8 are in the code page of the console, or in UTF-8 without saying so.
fn old_name(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    let mut w = vec![0u16; b.len()];
    let n = unsafe { MultiByteToWideChar(1 /*CP_OEMCP*/, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), w.len() as i32) };
    String::from_utf16_lossy(&w[..(n.max(0) as usize).min(w.len())])
}
fn dos_time(date: u16, time: u16) -> u64 {
    let (mut l, mut u): (FILETIME, FILETIME) = (zeroed(), zeroed());
    if unsafe { DosDateTimeToFileTime(date, time, &mut l) != 0 && LocalFileTimeToFileTime(&l, &mut u) != 0 } {
        u.to_u64()
    } else {
        0
    }
}

#[derive(Clone)]
pub(crate) struct Entry {
    /// With its folders, separated by /.
    pub name: String,
    pub flags: u16,
    pub method: u16,
    packed: u64,
    pub size: u64,
    pub time: u64,
    pub crc: u32,
    at: u64,
}

/// The files of a ZIP, from the list at its end, until `each` says false.
pub(crate) fn zip_entries(f: &File, mut each: impl FnMut(&Entry) -> bool) -> Option<()> {
    let len = f.metadata().ok()?.len();
    // the end record is last, before a comment of up to 64 KB
    let tail = len.min(22 + 0xFFFF);
    let mut b = vec![0u8; tail as usize];
    read_at(f, len - tail, &mut b)?;
    let end = b.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let (mut count, mut size, mut from) = (u16_at(&b, end + 10)? as u64, u32_at(&b, end + 12)? as u64, u32_at(&b, end + 16)? as u64);
    let mut list_end = len - tail + end as u64;
    if count == 0xFFFF || size == 0xFFFF_FFFF || from == 0xFFFF_FFFF {
        // ZIP64: a larger end record, whose place is right before this one
        if let Some(l) = end.checked_sub(20).map(|o| &b[o..o + 20]).filter(|l| l.starts_with(b"PK\x06\x07")) {
            list_end = u64_at(l, 8)?;
            let mut e = [0u8; 56];
            read_at(f, list_end, &mut e)?;
            if !e.starts_with(b"PK\x06\x06") {
                return None;
            }
            (count, size, from) = (u64_at(&e, 32)?, u64_at(&e, 40)?, u64_at(&e, 48)?);
        }
    }
    if size > MAX_DIR.min(len) {
        return None;
    }
    let mut list = vec![0u8; size as usize];
    // places count from the start of the archive, which may come after a program that unpacks it
    let mut start = list_end.checked_sub(size)?;
    read_at(f, start, &mut list)?;
    if !list.starts_with(b"PK\x01\x02") {
        start = from;
        read_at(f, start, &mut list)?;
    }
    let shift = start.saturating_sub(from);
    let d = &list[..];
    let mut o = 0usize;
    for _ in 0..count {
        if !d.get(o..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (nl, xl, cl) = (u16_at(d, o + 28)? as usize, u16_at(d, o + 30)? as usize, u16_at(d, o + 32)? as usize);
        let raw = d.get(o + 46..o + 46 + nl)?;
        let flags = u16_at(d, o + 8)?;
        let name = if flags & 0x800 != 0 { String::from_utf8_lossy(raw).into_owned() } else { old_name(raw) };
        let (mut size, mut packed, mut at) = (u32_at(d, o + 24)? as u64, u32_at(d, o + 20)? as u64, u32_at(d, o + 42)? as u64);
        // ZIP64: the real numbers are in an extra field, only those that didn't fit
        let extra = d.get(o + 46 + nl..o + 46 + nl + xl)?;
        let mut x = 0;
        while let (Some(id), Some(n)) = (u16_at(extra, x), u16_at(extra, x + 2)) {
            if id == 1 {
                let mut p = x + 4;
                for v in [&mut size, &mut packed, &mut at] {
                    if *v == 0xFFFF_FFFF {
                        *v = u64_at(extra, p)?;
                        p += 8;
                    }
                }
            }
            x += 4 + n as usize;
        }
        let e = Entry { name: name.replace('\\', "/"), flags, method: u16_at(d, o + 10)?, packed, size, time: dos_time(u16_at(d, o + 14)?, u16_at(d, o + 12)?), crc: u32_at(d, o + 16)?, at: at.saturating_add(shift) };
        if !each(&e) {
            return Some(());
        }
        o += 46 + nl + xl + cl;
    }
    Some(())
}
impl Entry {
    /// Its contents. None when they are encrypted, or packed in one of the rare ways.
    pub(crate) fn open<'a>(&self, f: &'a File) -> Option<Box<dyn Read + 'a>> {
        if self.flags & 1 != 0 {
            return None;
        }
        let mut h = [0u8; 30];
        read_at(f, self.at, &mut h)?;
        if !h.starts_with(b"PK\x03\x04") {
            return None;
        }
        let at = self.at.checked_add(30 + u16_at(&h, 26)? as u64 + u16_at(&h, 28)? as u64)?;
        let part = Part { f, at, left: self.packed };
        match self.method {
            0 => Some(Box::new(part)),
            8 => Some(Box::new(Inflate::new(part))),
            _ => None,
        }
    }
}

/// The files of a CAB: name with folders, size and time. Their contents aren't read.
fn cab_entries(f: &File, mut each: impl FnMut(&str, u64, u64) -> bool) -> Option<()> {
    let len = f.metadata().ok()?.len();
    let mut h = [0u8; 36];
    read_at(f, 0, &mut h)?;
    if !h.starts_with(b"MSCF") {
        return None;
    }
    let (from, count) = (u32_at(&h, 16)? as u64, u16_at(&h, 28)?);
    // each is 16 bytes and a name of up to 256
    let mut d = vec![0u8; len.checked_sub(from)?.min(count as u64 * (16 + 257)) as usize];
    read_at(f, from, &mut d)?;
    let mut o = 0usize;
    for _ in 0..count {
        let raw = d.get(o + 16..)?;
        let n = raw.iter().take(257).position(|c| *c == 0)?;
        let name = if u16_at(&d, o + 14)? & 0x80 != 0 { String::from_utf8_lossy(&raw[..n]).into_owned() } else { old_name(&raw[..n]) };
        if !each(&name.replace('\\', "/"), u32_at(&d, o)? as u64, dos_time(u16_at(&d, o + 10)?, u16_at(&d, o + 12)?)) {
            break;
        }
        o += 16 + n + 1;
    }
    Some(())
}

/// A stretch of a file.
struct Part<'a> {
    f: &'a File,
    at: u64,
    left: u64,
}
impl Read for Part<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.left.min(b.len() as u64) as usize;
        if n == 0 {
            return Ok(0);
        }
        let n = self.f.seek_read(&mut b[..n], self.at)?;
        self.at = self.at.saturating_add(n as u64);
        self.left -= n as u64;
        Ok(n)
    }
}

// ------------------------------------------------------------------ inflate (RFC 1951)
/// How far back a repetition can reach.
const WINDOW: usize = 32 << 10;
const FAST: u32 = 10;

/// Canonical Huffman code: codes of up to `FAST` bits from a table (symbol * 16 + length), the
/// longer ones from how many there are of each length and the symbols in order.
struct Codes {
    fast: [u16; 1 << FAST],
    count: [u16; 16],
    symbols: Vec<u16>,
}
impl Codes {
    fn new(lengths: &[u8]) -> Option<Codes> {
        let mut c = Codes { fast: [0; 1 << FAST], count: [0; 16], symbols: Vec::new() };
        lengths.iter().for_each(|&l| c.count[l as usize & 15] += 1);
        c.count[0] = 0;
        let mut left = 1i32;
        for n in &c.count[1..] {
            left = left * 2 - *n as i32;
            if left < 0 {
                return None;
            }
        }
        for l in 1..16u8 {
            c.symbols.extend(lengths.iter().enumerate().filter(|x| *x.1 == l).map(|x| x.0 as u16));
        }
        let (mut code, mut i) = (0u32, 0);
        for l in 1..=FAST {
            for _ in 0..c.count[l as usize] {
                // the bits of a code come in the other order
                let from = (code.reverse_bits() >> (32 - l)) as usize;
                for e in c.fast[from..].iter_mut().step_by(1 << l) {
                    *e = c.symbols[i] << 4 | l as u16;
                }
                code += 1;
                i += 1;
            }
            code <<= 1;
        }
        Some(c)
    }
}

enum Block {
    /// The header of the next one comes.
    None,
    Stored(usize),
    /// Letters and lengths, distances.
    Packed(Box<(Codes, Codes)>),
}
struct Inflate<R> {
    src: R,
    input: Vec<u8>,
    at: usize,
    end: usize,
    buf: u64,
    bits: u32,
    /// Bytes read after the end of the input: zeros.
    over: u32,
    out: Vec<u8>,
    given: usize,
    block: Block,
    last: bool,
    done: bool,
}
impl<R: Read> Inflate<R> {
    fn new(src: R) -> Inflate<R> {
        Inflate { src, input: vec![0; 32 << 10], at: 0, end: 0, buf: 0, bits: 0, over: 0, out: Vec::new(), given: 0, block: Block::None, last: false, done: false }
    }
    fn need(&mut self, n: u32) {
        while self.bits < n {
            if self.at == self.end {
                self.at = 0;
                self.end = self.src.read(&mut self.input).unwrap_or(0);
            }
            let b = if self.at < self.end {
                self.at += 1;
                self.input[self.at - 1]
            } else {
                self.over += 1;
                0
            };
            self.buf |= (b as u64) << self.bits;
            self.bits += 8;
        }
    }
    fn get(&mut self, n: u32) -> usize {
        self.need(n);
        let v = self.buf & ((1 << n) - 1);
        self.buf >>= n;
        self.bits -= n;
        v as usize
    }
    fn symbol(&mut self, c: &Codes) -> Option<usize> {
        self.need(15);
        let e = c.fast[self.buf as usize & ((1 << FAST) - 1)];
        if e != 0 {
            self.get(e as u32 & 15);
            return Some(e as usize >> 4);
        }
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for l in 1..16 {
            code |= (self.buf >> (l - 1) & 1) as i32;
            let n = c.count[l] as i32;
            if code - n < first {
                self.get(l as u32);
                return c.symbols.get((index + code - first) as usize).map(|s| *s as usize);
            }
            index += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        None
    }

    fn header(&mut self) -> Option<Block> {
        self.last = self.get(1) == 1;
        match self.get(2) {
            0 => {
                // from the next whole byte on
                self.get(self.bits % 8);
                let n = self.get(16);
                (self.get(16) == n ^ 0xFFFF).then_some(Block::Stored(n))
            }
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                Some(Block::Packed(Box::new((Codes::new(&l)?, Codes::new(&[5; 30])?))))
            }
            2 => {
                let (nl, nd, nc) = (self.get(5) + 257, self.get(5) + 1, self.get(4) + 4);
                let mut l = [0u8; 19];
                for i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].into_iter().take(nc) {
                    l[i] = self.get(3) as u8;
                }
                let codes = Codes::new(&l)?;
                let mut l: Vec<u8> = Vec::new();
                while l.len() < nl + nd {
                    let (v, n) = match self.symbol(&codes)? {
                        16 => (*l.last()?, 3 + self.get(2)),
                        17 => (0, 3 + self.get(3)),
                        18 => (0, 11 + self.get(7)),
                        s => (s as u8, 1),
                    };
                    l.resize(l.len() + n, v);
                }
                if l.len() > nl + nd {
                    return None;
                }
                Some(Block::Packed(Box::new((Codes::new(&l[..nl])?, Codes::new(&l[nl..])?))))
            }
            _ => None,
        }
    }

    /// Unpacks until `until` bytes are there; true at the end of the block.
    fn packed(&mut self, (lit, dist): &(Codes, Codes), until: usize) -> Option<bool> {
        const LEN: [(usize, u32); 29] = [(3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0)];
        const DIST: [usize; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
        while self.out.len() < until {
            if self.over > 8 {
                return None;
            }
            match self.symbol(lit)? {
                s @ 0..=255 => self.out.push(s as u8),
                256 => return Some(true),
                s => {
                    let (base, more) = *LEN.get(s - 257)?;
                    let len = base + self.get(more);
                    let s = self.symbol(dist)?;
                    let far = *DIST.get(s)? + self.get((s as u32 / 2).saturating_sub(1));
                    let from = self.out.len().checked_sub(far)?;
                    for i in from..from + len {
                        let b = self.out[i];
                        self.out.push(b);
                    }
                }
            }
        }
        Some(false)
    }

    /// The next piece, after all of the last one was given.
    fn fill(&mut self) -> Option<()> {
        let old = self.out.len().saturating_sub(WINDOW);
        self.out.drain(..old);
        self.given = self.out.len();
        let until = self.given + WINDOW;
        while !self.done && self.out.len() < until {
            if self.over > 8 {
                return None;
            }
            match std::mem::replace(&mut self.block, Block::None) {
                Block::None if self.last => self.done = true,
                Block::None => self.block = self.header()?,
                Block::Stored(0) => {}
                Block::Stored(n) => {
                    if self.bits > 0 || self.at == self.end {
                        let b = self.get(8) as u8;
                        self.out.push(b);
                        self.block = Block::Stored(n - 1);
                    } else {
                        let k = n.min(self.end - self.at).min(until - self.out.len());
                        self.out.extend_from_slice(&self.input[self.at..self.at + k]);
                        self.at += k;
                        self.block = Block::Stored(n - k);
                    }
                }
                Block::Packed(c) => {
                    if !self.packed(&c, until)? {
                        self.block = Block::Packed(c);
                    }
                }
            }
        }
        Some(())
    }
}
impl<R: Read> Read for Inflate<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if self.given == self.out.len() && !self.done {
            self.fill().ok_or(io::ErrorKind::InvalidData)?;
        }
        let n = b.len().min(self.out.len() - self.given);
        b[..n].copy_from_slice(&self.out[self.given..self.given + n]);
        self.given += n;
        Ok(n)
    }
}
