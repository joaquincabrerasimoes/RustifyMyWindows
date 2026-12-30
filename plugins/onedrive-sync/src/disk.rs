//! The local side: listing the folder, renames, the Recycle Bin, names. Paths inside the synced
//! folder are relative ("Documents\\a.txt"); `key` is their case-insensitive form.
#![allow(non_snake_case)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *const c_void, disp: u32, flags: u32, tmpl: isize) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn GetFileInformationByHandle(h: isize, info: *mut [u32; 13]) -> i32;
    fn GetFileInformationByHandleEx(h: isize, class: u32, buf: *mut c_void, len: u32) -> i32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn GetVolumeInformationW(root: *const u16, name: *mut u16, nl: u32, serial: *mut u32, maxc: *mut u32, flags: *mut u32, fs: *mut u16, fl: u32) -> i32;
    fn GetLastError() -> u32;
    fn FindFirstChangeNotificationW(path: *const u16, sub: i32, filter: u32) -> isize;
    fn FindNextChangeNotification(h: isize) -> i32;
    fn FindCloseChangeNotification(h: isize) -> i32;
    fn WaitForSingleObject(h: isize, ms: u32) -> u32;
    fn CreateMutexW(sa: *const c_void, owner: i32, name: *const u16) -> isize;
}
#[link(name = "shell32")]
extern "system" {
    fn SHFileOperationW(op: *mut SHFILEOPSTRUCTW) -> i32;
}
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(r: *mut c_void, model: u32) -> i32;
}

#[repr(C)]
struct SHFILEOPSTRUCTW {
    hwnd: isize,
    wFunc: u32,
    pFrom: *const u16,
    pTo: *const u16,
    fFlags: u16,
    fAnyOperationsAborted: i32,
    hNameMappings: *mut c_void,
    lpszProgressTitle: *const u16,
}

const ATTR_HIDDEN: u32 = 0x2;
const ATTR_SYSTEM: u32 = 0x4;
const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_REPARSE: u32 = 0x400;
pub const ATTR_PINNED: u32 = 0x80000;
pub const ATTR_UNPINNED: u32 = 0x100000;
pub const ATTR_RECALL: u32 = 0x400000;

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A file or folder on this PC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loc {
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// FILETIME.
    pub mtime: u64,
    /// NTFS file ID: stays the same when the file is renamed or moved. 0: unknown.
    pub fid: u64,
    pub attrs: u32,
    /// CF_PLACEHOLDER_STATE_*: 0 for a plain file.
    pub state: u32,
}
impl Loc {
    pub fn placeholder(&self) -> bool {
        self.state & 0x1 != 0
    }
    pub fn in_sync(&self) -> bool {
        self.state & 0x8 != 0
    }
    /// Its content, or part of it, is only in OneDrive.
    pub fn online(&self) -> bool {
        !self.dir && self.state & 0x20 != 0
    }
    /// Online-only and never written to here: it can't have anything OneDrive doesn't.
    pub fn untouched_online(&self) -> bool {
        self.online() && self.in_sync()
    }
    /// "Always keep on this device".
    pub fn pinned(&self) -> bool {
        self.attrs & ATTR_PINNED != 0
    }
    /// "Free up space".
    pub fn unpinned(&self) -> bool {
        self.attrs & ATTR_UNPINNED != 0
    }
    pub fn same_file(&self, size: u64, mtime: u64) -> bool {
        self.size == size && self.mtime == mtime
    }
}

// ------------------------------------------------------------------ paths and names

pub fn key(path: &str) -> String {
    path.to_lowercase()
}
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}\\{name}") }
}
pub fn parent_of(path: &str) -> &str {
    path.rfind('\\').map(|i| &path[..i]).unwrap_or("")
}
pub fn name_of(path: &str) -> &str {
    path.rfind('\\').map(|i| &path[i + 1..]).unwrap_or(path)
}
/// Is `k` the folder `dir` or something in it (both keys)?
pub fn within(k: &str, dir: &str) -> bool {
    k == dir || (k.len() > dir.len() && k.starts_with(dir) && k.as_bytes()[dir.len()] == b'\\')
}
/// The full path, in the form without the 260 character limit.
pub fn abs(root: &str, path: &str) -> String {
    if path.is_empty() { format!(r"\\?\{root}") } else { format!(r"\\?\{root}\{path}") }
}

/// Files that are never synced, on either side: temporary files, Office locks, Explorer's own.
pub fn junk(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "desktop.ini" || n == "thumbs.db" || n == ".ds_store" || n.starts_with("~$") || n.starts_with(".~lock.") || n.ends_with(".tmp")
}
pub const TEMP_PREFIX: &str = ".rusty-sync-";

/// Can Windows hold a file with this name? Names come from the network, so this is also what
/// keeps "..\\x" out.
pub fn valid_name(n: &str) -> bool {
    if n.is_empty() || n == "." || n == ".." || n.ends_with(['.', ' ']) || n.encode_utf16().count() > 255 {
        return false;
    }
    if n.chars().any(|c| (c as u32) < 32 || "<>:\"/\\|?*".contains(c)) {
        return false;
    }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.chars().count() == 4 && stem.ends_with(|c: char| c.is_ascii_digit()));
    !device
}

// ------------------------------------------------------------------ listing

/// Everything in the synced folder.
#[derive(Default)]
pub struct Tree {
    pub items: HashMap<String, Loc>,
    /// What can't be read or isn't a plain file (links, another app's cloud files): neither it nor what
    /// is in it is touched, and it must never look deleted.
    pub blocked: HashSet<String>,
}

impl Tree {
    pub fn get(&self, path: &str) -> Option<&Loc> {
        self.items.get(&key(path))
    }
    pub fn is_blocked(&self, path: &str) -> bool {
        if self.blocked.is_empty() {
            return false;
        }
        let k = key(path);
        let mut p = k.as_str();
        while !p.is_empty() {
            if self.blocked.contains(p) {
                return true;
            }
            p = parent_of(p);
        }
        false
    }
    /// A file or folder was renamed on disk.
    pub fn moved(&mut self, from: &str, to: &str) {
        let f = key(from);
        let keys: Vec<String> = self.items.keys().filter(|k| within(k, &f)).cloned().collect();
        let taken: Vec<Loc> = keys.iter().filter_map(|k| self.items.remove(k)).collect();
        for mut l in taken {
            l.path = moved_path(&l.path, from, to);
            self.items.insert(key(&l.path), l);
        }
    }
}

/// `path` after its ancestor (or itself) `from` became `to`. Counted in parts, since changing
/// the case of a name can change its length.
pub fn moved_path(path: &str, from: &str, to: &str) -> String {
    let n = from.split('\\').count();
    let rest: Vec<&str> = path.split('\\').skip(n).collect();
    if rest.is_empty() { to.to_string() } else { format!("{to}\\{}", rest.join("\\")) }
}

struct Entry {
    name: String,
    attrs: u32,
    size: u64,
    mtime: u64,
    fid: u64,
    /// The reparse tag.
    tag: u32,
}

fn list(dir: &str, ids: bool) -> Result<Vec<Entry>, String> {
    unsafe {
        // FILE_LIST_DIRECTORY, share all, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS
        let h = CreateFileW(wz(dir).as_ptr(), 1, 7, std::ptr::null(), 3, 0x0200_0000, 0);
        if h == -1 {
            return Err(tf!("can't open the folder (error {0})", GetLastError()));
        }
        let mut out = vec![];
        let mut buf = vec![0u64; 8192];
        let bytes = buf.len() * 8;
        let mut class = 11; // FileIdBothDirectoryRestartInfo, then FileIdBothDirectoryInfo
        let r = loop {
            if GetFileInformationByHandleEx(h, class, buf.as_mut_ptr() as *mut c_void, bytes as u32) == 0 {
                let e = GetLastError();
                break if e == 18 || (class == 11 && e == 2) { Ok(()) } else { Err(e) };
            }
            class = 10;
            let base = buf.as_ptr() as *const u8;
            let mut at = 0usize;
            // FILE_ID_BOTH_DIR_INFO
            while at + 104 <= bytes {
                let p = base.add(at);
                let u = |o: usize| (p.add(o) as *const u32).read_unaligned();
                let q = |o: usize| (p.add(o) as *const u64).read_unaligned();
                let len = (u(60) as usize).min(bytes - at - 104) / 2;
                let name: Vec<u16> = (0..len).map(|i| (p.add(104 + i * 2) as *const u16).read_unaligned()).collect();
                let name = String::from_utf16_lossy(&name);
                if name != "." && name != ".." {
                    out.push(Entry { name, attrs: u(56), size: q(40), mtime: q(24), fid: if ids { q(96) } else { 0 }, tag: if u(56) & ATTR_REPARSE != 0 { u(64) } else { 0 } });
                }
                match u(0) as usize {
                    0 => break,
                    next => at += next,
                }
            }
        };
        CloseHandle(h);
        r.map(|_| out).map_err(|e| tf!("can't list the folder (error {0})", e))
    }
}

/// What is in one folder: key of the name -> (size, FILETIME, file ID). Folders are left out.
pub fn files_of(dir: &str) -> HashMap<String, (u64, u64, u64)> {
    list(dir, true).unwrap_or_default().into_iter().filter(|e| e.attrs & ATTR_DIRECTORY == 0).map(|e| (key(&e.name), (e.size, e.mtime, e.fid))).collect()
}

/// The NTFS file ID; 0 when it can't be had.
pub fn file_id(p: &str) -> u64 {
    unsafe {
        // no access needed, share all, OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        let h = CreateFileW(wz(p).as_ptr(), 0, 7, std::ptr::null(), 3, 0x0220_0000, 0);
        if h == -1 {
            return 0;
        }
        let mut i = [0u32; 13]; // BY_HANDLE_FILE_INFORMATION: the last two are the ID
        let ok = GetFileInformationByHandle(h, &mut i);
        CloseHandle(h);
        if ok != 0 { (i[11] as u64) << 32 | i[12] as u64 } else { 0 }
    }
}

type Want<'a> = &'a (dyn Fn(&str, bool) -> bool + Sync);
type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// List the synced folder, several folders at a time. `want(key, is folder)` leaves out what isn't
/// synced. It is all of it or an error: half a listing would look like deletions.
pub fn scan(root: &str, want: Want, clean: bool, stop: Stop) -> Result<Tree, String> {
    struct Todo {
        dirs: Vec<String>,
        busy: usize,
        failed: Option<String>,
    }
    let ids = is_ntfs(root);
    let todo = Mutex::new(Todo { dirs: vec![String::new()], busy: 0, failed: None });
    let more = Condvar::new();
    let work = || {
        let mut t = Tree::default();
        loop {
            let dir = {
                let mut g = crate::lk(&todo);
                loop {
                    if stop() {
                        g.failed.get_or_insert("stopped".into());
                    }
                    if g.failed.is_some() {
                        return t;
                    }
                    if let Some(d) = g.dirs.pop() {
                        g.busy += 1;
                        break d;
                    }
                    if g.busy == 0 {
                        return t;
                    }
                    g = more.wait_timeout(g, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
                }
            };
            let r = scan_one(root, &dir, ids, want, clean, &mut t);
            let mut g = crate::lk(&todo);
            g.busy -= 1;
            match r {
                Ok(dirs) => g.dirs.extend(dirs),
                Err(e) => g.failed = Some(e),
            }
            drop(g);
            more.notify_all();
        }
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 8);
    let parts: Vec<Tree> = std::thread::scope(|s| {
        let all: Vec<_> = (0..threads).map(|_| s.spawn(&work)).collect();
        all.into_iter()
            .map(|h| {
                h.join().unwrap_or_else(|_| {
                    crate::lk(&todo).failed = Some(tr!("listing the folder failed").into());
                    Tree::default()
                })
            })
            .collect()
    });
    if let Some(e) = crate::lk(&todo).failed.take() {
        return Err(e);
    }
    let mut t = Tree::default();
    t.items.reserve(parts.iter().map(|p| p.items.len()).sum());
    for p in parts {
        t.items.extend(p.items);
        t.blocked.extend(p.blocked);
    }
    Ok(t)
}

/// One folder of `scan`. Answers the folders in it.
fn scan_one(root: &str, dir: &str, ids: bool, want: Want, clean: bool, t: &mut Tree) -> Result<Vec<String>, String> {
    let mut dirs = vec![];
    let entries = match list(&abs(root, dir), ids) {
        Ok(v) => v,
        Err(e) if dir.is_empty() => return Err(format!("{root}: {e}")),
        Err(_) => {
            t.blocked.insert(key(dir));
            return Ok(dirs);
        }
    };
    for e in entries {
        let path = join(dir, &e.name);
        let is_dir = e.attrs & ATTR_DIRECTORY != 0;
        if junk(&e.name) {
            // downloads cut short by a crash or a shutdown
            if clean && !is_dir && e.name.starts_with(TEMP_PREFIX) {
                let _ = std::fs::remove_file(abs(root, &path));
            }
            continue;
        }
        let k = key(&path);
        if !want(&k, is_dir) {
            continue;
        }
        // a name that isn't valid UTF-16 couldn't be found again under the name read here
        let state = if e.tag != 0 { crate::cloud::state(e.attrs, e.tag) } else { 0 };
        if (e.attrs & ATTR_REPARSE != 0 && state == 0) || e.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) == ATTR_HIDDEN | ATTR_SYSTEM || e.name.contains('\u{fffd}') {
            t.blocked.insert(k);
            continue;
        }
        if is_dir {
            dirs.push(path.clone());
        }
        t.items.insert(k, Loc { path, dir: is_dir, size: if is_dir { 0 } else { e.size }, mtime: e.mtime, fid: e.fid, attrs: e.attrs, state });
    }
    Ok(dirs)
}

/// (is folder, size, FILETIME) now.
pub fn stat(p: &str) -> Option<(bool, u64, u64)> {
    use std::os::windows::fs::MetadataExt;
    let m = std::fs::symlink_metadata(p).ok()?;
    Some((m.is_dir(), if m.is_dir() { 0 } else { m.file_size() }, m.last_write_time()))
}
pub fn attributes(p: &str) -> u32 {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p).map_or(0, |m| m.file_attributes())
}
/// Is the file still what the listing saw?
pub fn unchanged(root: &str, l: &Loc) -> bool {
    stat(&abs(root, &l.path)).is_some_and(|(d, s, m)| d == l.dir && (d || l.same_file(s, m)))
}

pub fn unix_to_filetime(t: i64) -> u64 {
    ((t + 11_644_473_600).max(0) as u64) * 10_000_000
}
pub fn filetime_to_unix(t: u64) -> i64 {
    (t / 10_000_000) as i64 - 11_644_473_600
}

// ------------------------------------------------------------------ changes

/// Rename. Fails when the target exists, unless `replace`.
pub fn rename(from: &str, to: &str, replace: bool) -> Result<(), String> {
    if unsafe { MoveFileExW(wz(from).as_ptr(), wz(to).as_ptr(), replace as u32) } != 0 {
        return Ok(());
    }
    Err(match unsafe { GetLastError() } {
        5 | 32 | 33 => tr!("it's in use, or read-only").into(),
        80 | 183 => tr!("something with that name is already there").into(),
        e => tf!("could not be renamed (error {0})", e),
    })
}

/// Send files to the Recycle Bin (their full paths, without the `\\\\?\\` prefix).
pub fn recycle(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let mut from: Vec<u16> = vec![];
    for p in paths {
        from.extend(p.encode_utf16());
        from.push(0);
    }
    from.push(0);
    unsafe {
        let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
        op.wFunc = 3; // FO_DELETE
        op.pFrom = from.as_ptr();
        op.fFlags = 0x40 | 0x10 | 0x4 | 0x400; // ALLOWUNDO, NOCONFIRMATION, SILENT, NOERRORUI
        SHFileOperationW(&mut op);
    }
}

/// COM for the shell calls of this thread.
pub fn com_init() {
    unsafe { CoInitializeEx(std::ptr::null_mut(), 2) };
}

pub fn free_space(dir: &str) -> Option<u64> {
    let mut avail = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(wz(dir).as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(avail)
}

/// File IDs only survive renames for certain on NTFS.
pub fn is_ntfs(root: &str) -> bool {
    let mut fs = [0u16; 32];
    let drive = wz(&format!("{}\\", &root[..2]));
    let ok = unsafe { GetVolumeInformationW(drive.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 32) };
    ok != 0 && String::from_utf16_lossy(&fs).trim_end_matches('\0') == "NTFS"
}

/// Tells when something changes in a folder (and its subfolders).
pub struct Watch(isize);
impl Watch {
    pub fn new(dir: &str) -> Option<Watch> {
        // names of files and folders, attributes (keep on this device, free up space), sizes, times
        let h = unsafe { FindFirstChangeNotificationW(wz(dir).as_ptr(), 1, 1 | 2 | 4 | 8 | 16) };
        (h != -1 && h != 0).then_some(Watch(h))
    }
    /// Wait up to `ms` for a change.
    pub fn wait(&self, ms: u32) -> bool {
        unsafe {
            if WaitForSingleObject(self.0, ms) != 0 {
                return false;
            }
            FindNextChangeNotification(self.0);
            true
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

/// Each Rusty Explorer process has a copy of the plugin running; only the one that holds this
/// lock syncs. The thread keeps it until the process ends.
pub struct Leader(isize);
impl Leader {
    /// `slot`: of which account (`Shared::slot`).
    pub fn new(slot: &str) -> Leader {
        Leader(unsafe { CreateMutexW(std::ptr::null(), 0, wz(&format!(r"Local\RustyExplorer.OneDriveSync{slot}")).as_ptr()) })
    }
    /// Try to take it, for up to `ms`.
    pub fn take(&self, ms: u32) -> bool {
        if self.0 == 0 {
            std::thread::sleep(std::time::Duration::from_millis(ms as u64));
            return false;
        }
        matches!(unsafe { WaitForSingleObject(self.0, ms) }, 0 | 0x80)
    }
}
