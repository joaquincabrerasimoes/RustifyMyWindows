//! The files opened last and the folders opened most, for the Recent page of the file manager
//! (`Loc::Recent`). The list is our own, `recent.txt` next to the settings; Windows' isn't read
//! or written. Each part has its switch in Folder Options, and nothing is kept while it is off.
//!
//! A line is `f|d <tab> last opened (FILETIME) <tab> times opened <tab> path`. Several processes
//! write it: always under the mutex, and whole or not at all.
use crate::config;
use crate::sys::*;
use crate::util::*;
use crate::vfs::{Item, Kind, Loc};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(sa: *const core::ffi::c_void, owned: BOOL, name: *const u16) -> HANDLE;
    fn ReleaseMutex(h: HANDLE) -> BOOL;
}

/// Entries kept, and shown, of each kind.
const KEEP: usize = 150;
const SHOW_FILES: usize = 50;
const SHOW_FOLDERS: usize = 12;
const DAY: u64 = 24 * 3600 * 10_000_000;

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    folder: bool,
    last: u64,
    times: u32,
    path: String,
}

/// `clear` was called this many times: what was waiting to be written before it is dropped.
static CLEARED: AtomicU64 = AtomicU64::new(0);
static WRITER: Mutex<Option<Sender<(bool, String, u64)>>> = Mutex::new(None);

fn wanted(folder: bool) -> bool {
    let c = config::get();
    if folder { c.frequent_folders } else { c.recent_files }
}

/// A file was opened. Programs, shortcuts and what we put in the temporary folder ourselves (a
/// file of an FTP server) aren't documents of the user.
pub fn file(path: &str) {
    let ours = join_path(&temp_dir(), "RustyExplorer\\").to_lowercase();
    let absolute = path.starts_with("\\\\") || path.get(1..3) == Some(":\\");
    if absolute && !matches!(ext_of(path).as_str(), "exe" | "com" | "scr" | "lnk" | "url") && !path.to_lowercase().starts_with(&ours) {
        add(false, path);
    }
}
/// The file manager went to a folder.
pub fn folder(path: &str) {
    if !is_root_path(path) {
        add(true, path);
    }
}
fn add(folder: bool, path: &str) {
    if path.is_empty() || path.contains(['\t', '\r', '\n']) || !wanted(folder) {
        return;
    }
    let mut w = WRITER.lock().unwrap();
    if w.is_none() {
        let (tx, rx) = std::sync::mpsc::channel::<(bool, String, u64)>();
        let t = std::thread::Builder::new().name("recent".into()).spawn(move || {
            while let Ok((folder, path, cleared)) = rx.recv() {
                write(folder, &path, cleared);
            }
        });
        if t.is_err() {
            return;
        }
        *w = Some(tx);
    }
    if let Some(tx) = w.as_ref() {
        let _ = tx.send((folder, path.to_string(), CLEARED.load(Ordering::SeqCst)));
    }
}

fn store() -> String {
    join_path(&config::config_dir(), "recent.txt")
}

/// Run `f` while no other process touches the list.
fn locked<R>(f: impl FnOnce() -> R) -> Option<R> {
    unsafe {
        let m = CreateMutexW(std::ptr::null(), 0, wz("Local\\RustyExplorerRecent").as_ptr());
        if m == 0 {
            return None;
        }
        // (0x80: its owner ended while holding it; the file is whole anyway)
        let ok = matches!(WaitForSingleObject(m, 5000), 0 | 0x80);
        let r = if ok { Some(f()) } else { None };
        if ok {
            ReleaseMutex(m);
        }
        CloseHandle(m);
        r
    }
}

fn parse(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            let folder = match p.next()? {
                "f" => false,
                "d" => true,
                _ => return None,
            };
            let last = p.next()?.parse().ok()?;
            let times = p.next()?.parse().ok()?;
            let path = p.next()?.to_string();
            if path.is_empty() { None } else { Some(Entry { folder, last, times, path }) }
        })
        .collect()
}
/// None when the file is there but can't be read: it must not be replaced by an empty one then.
fn read() -> Option<Vec<Entry>> {
    match std::fs::read_to_string(store()) {
        Ok(t) => Some(parse(&t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(vec![]),
        Err(_) => None,
    }
}

/// How much a folder is used: each visit counts less as time passes since the last one.
fn score(e: &Entry, now: u64) -> f64 {
    e.times as f64 / (1.0 + now.saturating_sub(e.last) as f64 / DAY as f64 / 7.0)
}
/// The best of a kind first.
fn ranked(all: &[Entry], folder: bool, now: u64) -> Vec<Entry> {
    let mut v: Vec<Entry> = all.iter().filter(|e| e.folder == folder).cloned().collect();
    if folder {
        v.sort_by(|a, b| score(b, now).total_cmp(&score(a, now)));
    } else {
        v.sort_by(|a, b| b.last.cmp(&a.last));
    }
    v
}

fn write(folder: bool, path: &str, cleared: u64) {
    if !folder && is_dir(path) {
        return;
    }
    let done = locked(|| {
        // the switch may have been turned off, or the list cleared, since
        if cleared != CLEARED.load(Ordering::SeqCst) || !wanted(folder) {
            return false;
        }
        let Some(mut all) = read() else { return false };
        let now = now_filetime();
        match all.iter_mut().find(|e| e.folder == folder && e.path.eq_ignore_ascii_case(path)) {
            Some(e) => {
                e.last = now;
                e.times = e.times.saturating_add(1);
            }
            None => all.push(Entry { folder, last: now, times: 1, path: path.to_string() }),
        }
        save(&all, now)
    });
    if done == Some(true) {
        crate::app::location_changed("shell:recent");
    }
}
/// The caller holds the mutex.
fn save(all: &[Entry], now: u64) -> bool {
    let mut text = String::new();
    for kind in [false, true] {
        for e in ranked(all, kind, now).iter().take(KEEP) {
            text += &format!("{}\t{}\t{}\t{}\n", if e.folder { "d" } else { "f" }, e.last, e.times, e.path);
        }
    }
    let _ = std::fs::create_dir_all(config::config_dir());
    let tmp = format!("{}.tmp", store());
    std::fs::write(&tmp, text).is_ok() && unsafe { MoveFileExW(wz(&tmp).as_ptr(), wz(&store()).as_ptr(), MOVEFILE_REPLACE_EXISTING) } != 0
}

/// Take some files and folders off the list. Returns at once.
pub fn forget(paths: Vec<String>) {
    std::thread::spawn(move || {
        let done = locked(|| {
            let Some(mut all) = read() else { return false };
            all.retain(|e| !paths.iter().any(|p| p.eq_ignore_ascii_case(&e.path)));
            save(&all, now_filetime())
        });
        if done == Some(true) {
            crate::app::location_changed("shell:recent");
        }
    });
}

/// Forget everything.
pub fn clear() {
    CLEARED.fetch_add(1, Ordering::SeqCst);
    let _ = locked(|| {
        let _ = std::fs::remove_file(store());
        let _ = std::fs::remove_file(format!("{}.tmp", store()));
    });
    crate::app::location_changed("shell:recent");
}

/// What the Recent page shows: folders, then files. Reads the disk.
pub fn list() -> Vec<Item> {
    let (files, folders) = {
        let c = config::get();
        (c.recent_files, c.frequent_folders)
    };
    if !files && !folders {
        return vec![];
    }
    let all = locked(read).flatten().unwrap_or_default();
    let now = now_filetime();
    let mut v = vec![];
    for (folder, on, max) in [(true, folders, SHOW_FOLDERS), (false, files, SHOW_FILES)] {
        if on {
            v.extend(ranked(&all, folder, now).iter().filter_map(item).take(max));
        }
    }
    v
}
/// The folders of `list`, only where they are (they may be gone).
pub fn paths() -> Vec<String> {
    if !wanted(true) {
        return vec![];
    }
    let all = locked(read).flatten().unwrap_or_default();
    ranked(&all, true, now_filetime()).iter().map(|e| e.path.clone()).collect()
}
/// None when it is gone.
fn item(e: &Entry) -> Option<Item> {
    let mut it = Item::new(file_name(&e.path), if e.folder { Kind::Dir } else { Kind::File });
    // a network drive that is off would take long to answer: those are shown as they are
    let remote = e.path.starts_with("\\\\") || e.path.get(..3).is_some_and(|r| unsafe { GetDriveTypeW(wz(r).as_ptr()) } == DRIVE_REMOTE);
    if !remote {
        let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
        if unsafe { GetFileAttributesExW(long_path(&e.path).as_ptr(), 0, &mut d) } == 0 {
            return None;
        }
        it.attrs = d.dwFileAttributes;
        it.size = (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64;
        it.mtime = d.ftLastWriteTime.to_u64();
        if (it.attrs & FILE_ATTRIBUTE_DIRECTORY != 0) != e.folder {
            return None;
        }
    }
    let x = it.extra_mut();
    x.target = Some(Loc::Local(e.path.clone()));
    x.info = parent_path(&e.path).unwrap_or_default();
    Some(it)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_order() {
        let now = 100 * DAY;
        let all = parse(&format!("f\t{}\t1\tC:\\a.txt\nd\t{}\t9\tC:\\old\nd\t{}\t3\tC:\\new\nx\t1\t1\tC:\\no\nf\t{}\t5\tC:\\b.txt\n", now, now - 90 * DAY, now, now - DAY));
        assert_eq!(all.len(), 4);
        let names = |folder| ranked(&all, folder, now).into_iter().map(|e| e.path).collect::<Vec<_>>();
        assert_eq!(names(false), ["C:\\a.txt", "C:\\b.txt"]);
        assert_eq!(names(true), ["C:\\new", "C:\\old"]);
    }
}
