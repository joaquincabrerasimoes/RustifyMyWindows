//! The gallery's files: finding them, the dates of the photos (remembered between runs), favorites
//! and folders, and noticing changes.

use crate::exif;
use crate::files::{self, Item};
use crate::gui::wz;
use crate::work::{Event, Post};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const APP: &str = "RustyPhotos";

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: isize, out: *mut *mut u16) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> isize;
    fn FindNextChangeNotification(h: isize) -> i32;
    fn FindCloseChangeNotification(h: isize) -> i32;
    fn WaitForMultipleObjects(n: u32, h: *const isize, all: i32, ms: u32) -> u32;
    fn CreateEventW(sa: *const c_void, manual: i32, set: i32, name: *const u16) -> isize;
    fn SetEvent(h: isize) -> i32;
    fn CloseHandle(h: isize) -> i32;
}

/// The Pictures folder, wherever it was moved to.
pub fn pictures() -> PathBuf {
    const PICTURES: Guid = Guid(0x33E28130, 0x4E1E, 0x4676, [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB]);
    let mut p = std::ptr::null_mut::<u16>();
    unsafe {
        let ok = SHGetKnownFolderPath(&PICTURES, 0, 0, &mut p) >= 0;
        let s = crate::com::wide(p);
        crate::com::CoTaskMemFree(p as *mut c_void);
        if ok && !s.is_empty() {
            return s.into();
        }
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Pictures")
}

fn data(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(APP).join(name)
}

/// One path per line.
pub fn read_paths(name: &str) -> Vec<PathBuf> {
    std::fs::read_to_string(data(name)).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(PathBuf::from).collect()
}

pub fn write_paths<'a>(name: &str, paths: impl Iterator<Item = &'a PathBuf>) -> Result<(), String> {
    let text: String = paths.map(|p| format!("{}\n", p.display())).collect();
    write_text(&data(name), &text)
}

fn write_text(file: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    files::replace(file, |p| std::fs::write(p, text).map_err(|e| e.to_string()))
}

/// Read the folders on a thread. `current` holds the number of the newest scan: an older one stops.
pub fn scan(post: Post, id: u64, current: Arc<AtomicU64>, roots: Vec<PathBuf>) {
    let _ = std::thread::Builder::new().name("library".into()).spawn(move || {
        let stopped = || current.load(Ordering::Relaxed) != id;
        let (mut items, error) = find(&roots, &stopped);
        if stopped() {
            return;
        }
        let mut dates = Dates::load();
        let missing: Vec<(usize, PathBuf)> = items.iter_mut().enumerate().filter_map(|(i, x)| dates.apply(x).then(|| (i, x.path.clone()))).collect();
        dates.keep_only(&items);
        let known: Vec<(u64, i64)> = missing.iter().map(|(i, _)| (items[*i].size, items[*i].modified)).collect();
        post.send(Event::Library(id, items, error));
        // the dates that aren't known yet come from the files, a batch at a time
        let (mut batch, mut last) = (vec![], Instant::now());
        for ((i, path), (size, modified)) in missing.into_iter().zip(known) {
            if stopped() {
                break;
            }
            let taken = photo_date(&path);
            dates.add(path, size, modified, taken);
            batch.extend(taken.map(|t| (i, t)));
            if last.elapsed() > Duration::from_secs(3) {
                post.send(Event::Dates(id, std::mem::take(&mut batch), false));
                last = Instant::now();
            }
        }
        post.send(Event::Dates(id, batch, true));
        dates.save();
    });
}

/// All the pictures and videos under some folders, each once.
pub fn find(roots: &[PathBuf], stopped: &dyn Fn() -> bool) -> (Vec<Item>, Option<String>) {
    let mut items = vec![];
    let mut seen = HashSet::new();
    let mut error = None;
    for r in roots {
        let mut todo = vec![(r.clone(), true)];
        while let Some((dir, is_root)) = todo.pop() {
            if stopped() || !seen.insert(dir.to_string_lossy().to_lowercase()) {
                continue;
            }
            match files::list(&dir) {
                Ok((i, d)) => {
                    items.extend(i);
                    todo.extend(d.into_iter().map(|d| (d, false)));
                }
                Err(e) if is_root => error = Some(tf!("{0} can't be read: {1}", dir.display(), e)),
                Err(_) => {}
            }
        }
    }
    (items, error)
}

/// The date a photo was taken, from the start of its file.
pub fn photo_date(path: &Path) -> Option<i64> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(128 << 10).read_to_end(&mut head).ok()?;
    exif::read(&head)?.taken
}

/// Dates already read: path -> (size, last change, date taken).
struct Dates {
    known: HashMap<PathBuf, (u64, i64, Option<i64>)>,
    changed: bool,
}

impl Dates {
    fn file() -> PathBuf {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(APP).join("dates.txt")
    }
    fn load() -> Dates {
        let text = std::fs::read_to_string(Dates::file()).unwrap_or_default();
        Dates { known: text.lines().filter_map(Dates::line).collect(), changed: false }
    }
    fn line(l: &str) -> Option<(PathBuf, (u64, i64, Option<i64>))> {
        let mut p = l.splitn(4, '\t');
        let (size, modified, taken) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok());
        Some((PathBuf::from(p.next()?), (size, modified, taken)))
    }
    /// Give an item its known date. True: the file has to be read for it.
    fn apply(&self, x: &mut Item) -> bool {
        if x.video || x.online_only || !matches!(files::extension(&x.path).as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "tif" | "tiff" | "dng" | "nef" | "nrw" | "arw" | "cr2" | "pef" | "srw" | "sr2") {
            return false;
        }
        match self.known.get(&x.path) {
            Some((size, modified, taken)) if *size == x.size && *modified == x.modified => {
                x.date = taken.unwrap_or(x.modified);
                false
            }
            _ => true,
        }
    }
    fn add(&mut self, path: PathBuf, size: u64, modified: i64, taken: Option<i64>) {
        self.known.insert(path, (size, modified, taken));
        self.changed = true;
    }
    fn keep_only(&mut self, items: &[Item]) {
        let there: HashSet<&PathBuf> = items.iter().map(|i| &i.path).collect();
        let n = self.known.len();
        self.known.retain(|p, _| there.contains(p));
        self.changed |= self.known.len() != n;
    }
    fn save(&self) {
        if self.changed {
            let text: String = self.known.iter().map(|(p, (s, m, t))| format!("{s}\t{m}\t{}\t{}\n", t.map_or("-".into(), |t| t.to_string()), p.display())).collect();
            // only a cache: without it the dates are read again
            let _ = write_text(&Dates::file(), &text);
        }
    }
}

/// Tells when files change in some folders, until dropped.
pub struct Watcher(isize);

impl Watcher {
    pub fn start(post: Post, roots: &[PathBuf]) -> Watcher {
        const FILTER: u32 = 0x1 | 0x2 | 0x8 | 0x10; // names, folder names, size, last write
        let stop = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        let mut handles = vec![stop];
        // WaitForMultipleObjects takes 64
        for r in roots.iter().take(63) {
            let h = unsafe { FindFirstChangeNotificationW(wz(&r.to_string_lossy()).as_ptr(), 1, FILTER) };
            if h != -1 && h != 0 {
                handles.push(h);
            }
        }
        std::thread::spawn(move || unsafe {
            let mut since: Option<Instant> = None;
            let ended = loop {
                // once it has been quiet for a moment, or has gone on for long
                let wait = if since.is_some() { 1500 } else { u32::MAX };
                let r = WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, wait) as usize;
                if r == 0 || r >= handles.len() && r != 0x102 {
                    break r == 0;
                }
                if r == 0x102 || since.is_some_and(|s| s.elapsed() > Duration::from_secs(15)) {
                    post.send(Event::Changed);
                    since = None;
                }
                if r != 0x102 {
                    since = since.or(Some(Instant::now()));
                    if FindNextChangeNotification(handles[r]) == 0 {
                        // the folder is gone (a drive was removed)
                        FindCloseChangeNotification(handles.remove(r));
                    }
                }
            };
            for h in &handles[1..] {
                FindCloseChangeNotification(*h);
            }
            if ended {
                CloseHandle(stop);
            }
        });
        Watcher(stop)
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        unsafe { SetEvent(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_lines() {
        let (p, v) = Dates::line("10\t-5\t99\tC:\\a\tb.jpg").unwrap();
        assert_eq!((p, v), (PathBuf::from("C:\\a\tb.jpg"), (10, -5, Some(99))));
        assert_eq!(Dates::line("10\t-5\t-\tC:\\a.jpg").unwrap().1 .2, None);
        assert!(Dates::line("x").is_none());
    }

    #[test]
    fn finds_everything_once() {
        let dir = std::env::temp_dir().join(format!("rusty-photos-find-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["a.jpg", "note.txt", "sub\\b.png", "sub\\c.mp4"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let (items, e) = find(&[dir.clone(), dir.join("sub"), dir.join("missing")], &|| false);
        assert_eq!(items.len(), 3);
        assert_eq!(items.iter().filter(|i| i.video).count(), 1);
        assert!(e.unwrap().contains("missing"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
