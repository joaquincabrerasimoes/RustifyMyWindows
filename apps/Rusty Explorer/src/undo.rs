//! Conservative session history for completed local file operations.
use crate::sys::HWND;
use crate::transfer::Op;
use crate::util::{file_name, long_path, parent_path};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

/// What a file or folder was when we were done with it.
#[derive(Clone, PartialEq, Eq)]
struct Mark {
    dir: bool,
    len: u64,
    time: SystemTime,
    id: Option<(u32, u64)>,
}
#[repr(C)]
#[derive(Default)]
struct FileInfo {
    attrs: u32,
    times: [u32; 6],
    volume: u32,
    high: u32,
    low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(h: isize, info: *mut FileInfo) -> i32;
}

fn exists(p: &str) -> bool {
    std::fs::symlink_metadata(crate::util::from_wz(&long_path(p))).is_ok()
}
fn moved_source_gone(from: &str, to: &str) -> bool {
    !exists(from) && exists(to)
}
fn mark(p: &str) -> Result<Mark, String> {
    let meta = std::fs::symlink_metadata(crate::util::from_wz(&long_path(p))).map_err(|e| e.to_string())?;
    let id = unsafe {
        use crate::sys::*;
        // (a link is looked at itself, not what it points to)
        let h = CreateFileW(
            long_path(p).as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | 0x0020_0000, /*FILE_FLAG_OPEN_REPARSE_POINT*/
            0,
        );
        if h == INVALID_HANDLE_VALUE {
            None
        } else {
            let mut info = FileInfo::default();
            let id = (GetFileInformationByHandle(h, &mut info) != 0)
                .then_some((info.volume, (info.index_high as u64) << 32 | info.index_low as u64));
            CloseHandle(h);
            id
        }
    };
    Ok(Mark {
        dir: meta.is_dir(),
        len: meta.len(),
        time: meta.modified().map_err(|e| e.to_string())?,
        id,
    })
}
/// The same one, whatever was written in it since: enough to put it back where it was, which loses nothing.
fn same_one(p: &str, expected: &Mark) -> bool {
    mark(p).is_ok_and(|m| m.dir == expected.dir && m.id == expected.id && (m.id.is_some() || m.dir || (m.len == expected.len && m.time == expected.time)))
}
/// Nobody wrote in it either (a folder is asked about its contents, `untouched`).
fn same(p: &str, expected: &Mark) -> bool {
    same_one(p, expected) && (expected.dir || mark(p).is_ok_and(|m| m.len == expected.len && m.time == expected.time))
}
/// Everything in a folder is what we put there.
fn untouched(dir: &str, inside: &HashMap<String, Mark>) -> bool {
    let Ok(list) = std::fs::read_dir(crate::util::from_wz(&long_path(dir))) else { return false };
    for e in list {
        let Ok(e) = e else { return false };
        let p = crate::util::join_path(dir, &e.file_name().to_string_lossy());
        let Some(m) = inside.get(&p.to_lowercase()) else { return false };
        if !same(&p, m) || (m.dir && !untouched(&p, inside)) {
            return false;
        }
    }
    true
}
/// What several files get as a name: without the extension, when it is the one of the file that was named.
pub fn base_name(typed: &str, old: &str) -> String {
    let (base, ext) = crate::util::split_ext(typed);
    if !ext.is_empty() && ext.eq_ignore_ascii_case(crate::util::split_ext(old).1) { base.to_string() } else { typed.to_string() }
}

#[derive(Clone)]
enum Kind {
    Move {
        from: String,
        to: String,
    },
    Produced {
        path: String,
        /// Of a folder: all that was put in it, by its path in small letters.
        inside: HashMap<String, Mark>,
        receipt: Option<crate::recycle::Receipt>,
    },
    Deleted {
        path: String,
        receipt: crate::recycle::Receipt,
    },
}
#[derive(Clone)]
struct Item {
    kind: Kind,
    mark: Mark,
    applied: bool,
}
struct Record {
    op: Name,
    items: Vec<Item>,
    /// Folders that were only made for what moved: taken away by the next undo or redo, if nothing is in them.
    made: Vec<String>,
}
#[derive(Clone, Copy)]
enum Name {
    Move,
    Copy,
    Rename,
    New,
    Delete,
}
struct History {
    records: Vec<Record>,
    cursor: usize,
    busy: bool,
    pending: Vec<Record>,
    unavailable: Option<&'static str>,
    pending_barrier: Option<&'static str>,
}
static HISTORY: Mutex<History> = Mutex::new(History {
    records: Vec::new(),
    cursor: 0,
    busy: false,
    pending: Vec::new(),
    unavailable: None,
    pending_barrier: None,
});
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
pub struct Hold;
pub fn hold() -> Hold {
    IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
    Hold
}
impl Drop for Hold {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}
pub fn unsupported(reason: &'static str) {
    let mut h = HISTORY.lock().unwrap();
    if h.busy {
        h.pending_barrier = Some(reason);
        return;
    }
    h.records.clear();
    h.pending.clear();
    h.cursor = 0;
    h.unavailable = Some(reason);
}
fn push(op: Name, items: Vec<Item>) {
    push_with(op, items, Vec::new());
}
fn push_with(op: Name, items: Vec<Item>, made: Vec<String>) {
    if items.is_empty() {
        return;
    }
    let mut h = HISTORY.lock().unwrap();
    h.unavailable = None;
    if h.busy {
        h.pending.push(Record { op, items, made });
        return;
    }
    let cursor = h.cursor;
    h.records.truncate(cursor);
    h.records.push(Record { op, items, made });
    if h.records.len() > 50 {
        h.records.remove(0);
    }
    h.cursor = h.records.len();
}
/// What a transfer did: pairs of where each came from and is now; a folder that was made has no first.
pub fn transfer(op: Op, pairs: Vec<(String, String)>) {
    if pairs.is_empty() {
        return;
    }
    // (many files take a while to look at: not while the transfer's window waits)
    let hold = hold();
    std::thread::spawn(move || {
        let _hold = hold;
        let (dirs, files): (Vec<_>, Vec<_>) = pairs.into_iter().partition(|p| p.0.is_empty());
        let dirs: Vec<String> = dirs.into_iter().map(|d| d.1).collect();
        if op == Op::Move {
            moved(dirs, files);
        } else {
            push(Name::Copy, copied(dirs, files));
        }
    });
}
fn moved(dirs: Vec<String>, files: Vec<(String, String)>) {
    // only the folders something was moved to: an empty one that came along stays where it is now
    let mut used: HashSet<String> = HashSet::new();
    for (_, to) in &files {
        let mut up = parent_path(to);
        while let Some(p) = up.filter(|p| used.insert(p.to_lowercase())) {
            up = parent_path(&p);
        }
    }
    let items = files
        .into_iter()
        .filter(|(from, to)| moved_source_gone(from, to))
        .filter_map(|(from, to)| mark(&to).ok().map(|mark| Item { kind: Kind::Move { from, to }, mark, applied: true }))
        .collect();
    push_with(Name::Move, items, dirs.into_iter().filter(|d| used.contains(&d.to_lowercase())).collect());
}
/// A folder that was copied is one thing, with all that is in it.
fn copied(dirs: Vec<String>, files: Vec<(String, String)>) -> Vec<Item> {
    let made: HashSet<String> = dirs.iter().map(|d| d.to_lowercase()).collect();
    // the topmost folder of ours a path is in
    let top = |p: &str| {
        let (mut up, mut found) = (parent_path(p), None);
        while let Some(d) = up.filter(|d| made.contains(&d.to_lowercase())) {
            up = parent_path(&d);
            found = Some(d.to_lowercase());
        }
        found
    };
    let mut inside: HashMap<String, HashMap<String, Mark>> = HashMap::new();
    let mut out = Vec::new();
    for p in files.into_iter().map(|f| f.1).chain(dirs) {
        let Ok(mark) = mark(&p) else { continue };
        match top(&p) {
            Some(t) => {
                inside.entry(t).or_default().insert(p.to_lowercase(), mark);
            }
            None => out.push(Item { kind: Kind::Produced { path: p, inside: HashMap::new(), receipt: None }, mark, applied: true }),
        }
    }
    for i in &mut out {
        if let Kind::Produced { path, inside: all, .. } = &mut i.kind {
            *all = inside.remove(&path.to_lowercase()).unwrap_or_default();
        }
    }
    out
}
pub fn renamed(from: String, to: String) {
    renamed_many(vec![(from, to)]);
}
pub fn renamed_many(pairs: Vec<(String, String)>) {
    let items = pairs
        .into_iter()
        .filter_map(|(from, to)| {
            let mark = mark(&to).ok()?;
            Some(Item {
                kind: Kind::Move { from, to },
                mark,
                applied: true,
            })
        })
        .collect();
    push(Name::Rename, items);
}
pub fn created(path: String) {
    if let Ok(mark) = mark(&path) {
        let h = HISTORY.lock().unwrap();
        let duplicate = h.records.last().is_some_and(|r| {
            matches!((&r.op, r.items.as_slice()),
            (Name::New, [Item { kind: Kind::Produced { path: p, .. }, mark: m, .. }]) if p == &path && m.id == mark.id)
        });
        drop(h);
        if duplicate {
            return;
        }
        push(
            Name::New,
            vec![Item {
                kind: Kind::Produced { path, inside: HashMap::new(), receipt: None },
                mark,
                applied: true,
            }],
        );
    }
}
pub fn deleted_many(done: Vec<(String, crate::recycle::Receipt)>) {
    let items = done
        .into_iter()
        .filter_map(|(path, receipt)| {
            let mark = mark(&receipt.item).ok()?;
            Some(Item {
                kind: Kind::Deleted { path, receipt },
                mark,
                applied: true,
            })
        })
        .collect();
    push(Name::Delete, items);
}
fn label(r: &Record, undo: bool) -> String {
    let what = if r.items.len() == 1 {
        let p = match &r.items[0].kind {
            Kind::Move { to, .. } => to,
            Kind::Produced { path, .. } | Kind::Deleted { path, .. } => path,
        };
        file_name(p).to_string()
    } else {
        tf!("{0} items", r.items.len())
    };
    match (undo, r.op) {
        (true, Name::Move) => tf!("Undo move of {0}", what),
        (false, Name::Move) => tf!("Redo move of {0}", what),
        (true, Name::Copy) => tf!("Undo copy of {0}", what),
        (false, Name::Copy) => tf!("Redo copy of {0}", what),
        (true, Name::Rename) => tf!("Undo rename of {0}", what),
        (false, Name::Rename) => tf!("Redo rename of {0}", what),
        (true, Name::New) => tf!("Undo creation of {0}", what),
        (false, Name::New) => tf!("Redo creation of {0}", what),
        (true, Name::Delete) => tf!("Undo delete of {0}", what),
        (false, Name::Delete) => tf!("Redo delete of {0}", what),
    }
}
pub fn labels() -> (Option<String>, Option<String>) {
    if IN_FLIGHT.load(Ordering::SeqCst) != 0 || crate::transfer::active() {
        return (None, None);
    }
    let h = HISTORY.lock().unwrap();
    if h.busy {
        return (None, None);
    }
    (
        h.cursor
            .checked_sub(1)
            .and_then(|i| h.records.get(i))
            .map(|r| label(r, true)),
        h.records.get(h.cursor).map(|r| label(r, false)),
    )
}
fn move_exact(from: &str, to: &str, made: &mut Vec<String>) -> Result<(), String> {
    if exists(to) {
        return Err(tf!("Cannot undo: {0} already exists.", file_name(to)));
    }
    if let Some(parent) = parent_path(to) {
        let mut up = Some(parent.clone());
        while let Some(p) = up.filter(|p| !exists(p)) {
            up = parent_path(&p);
            made.push(p);
        }
        std::fs::create_dir_all(crate::util::from_wz(&long_path(&parent))).map_err(|e| e.to_string())?;
    }
    unsafe {
        if crate::sys::MoveFileExW(long_path(from).as_ptr(), long_path(to).as_ptr(), crate::sys::MOVEFILE_COPY_ALLOWED) == 0 {
            return Err(crate::util::last_error());
        }
    }
    Ok(())
}
fn step(item: &mut Item, undo: bool, made: &mut Vec<String>) -> Result<(), String> {
    if item.applied != undo {
        return Ok(());
    }
    match &mut item.kind {
        Kind::Move { from, to } => {
            let (src, dst) = if undo { (&*to, &*from) } else { (&*from, &*to) };
            if !same_one(src, &item.mark) {
                return Err(tf!("Cannot undo: {0} has changed.", file_name(src)));
            }
            move_exact(src, dst, made)?;
            item.mark = mark(dst)?;
        }
        Kind::Produced { path, inside, receipt } => {
            if undo {
                if !same(path, &item.mark) || (item.mark.dir && !untouched(path, inside)) {
                    return Err(tf!("Cannot undo: {0} has changed.", file_name(path)));
                }
                let r = crate::recycle::put_tracked(path)?;
                item.mark = mark(&r.item)?;
                *receipt = Some(r);
            } else {
                let r = receipt
                    .as_ref()
                    .ok_or_else(|| tr!("The Recycle Bin item is unavailable.").to_string())?;
                if !same_one(&r.item, &item.mark) {
                    return Err(tr!("The Recycle Bin item has changed.").into());
                }
                crate::recycle::restore_tracked(r, path)?;
                item.mark = mark(path)?;
                *receipt = None;
            }
        }
        Kind::Deleted { path, receipt } => {
            if undo {
                if !same_one(&receipt.item, &item.mark) {
                    return Err(tr!("The Recycle Bin item has changed.").into());
                }
                crate::recycle::restore_tracked(receipt, path)?;
                item.mark = mark(path)?;
            } else {
                if !same_one(path, &item.mark) {
                    return Err(tf!("Cannot undo: {0} has changed.", file_name(path)));
                }
                *receipt = crate::recycle::put_tracked(path)?;
                item.mark = mark(&receipt.item)?;
            }
        }
    }
    item.applied = !undo;
    Ok(())
}
pub fn run(hwnd: HWND, undo: bool) {
    if IN_FLIGHT.load(Ordering::SeqCst) != 0 || crate::transfer::active() {
        return;
    }
    if undo {
        let message = {
            let h = HISTORY.lock().unwrap();
            if h.cursor == 0 {
                h.unavailable
            } else {
                None
            }
        };
        if let Some(message) = message {
            crate::dialogs::info(hwnd, message);
            return;
        }
    }
    let (index, mut record) = {
        let mut h = HISTORY.lock().unwrap();
        if h.busy {
            return;
        }
        let Some(index) = (if undo { h.cursor.checked_sub(1) } else { Some(h.cursor) }) else {
            return;
        };
        let Some(record) = h.records.get(index).map(|r| Record {
            op: r.op,
            items: r.items.clone(),
            made: r.made.clone(),
        }) else {
            return;
        };
        h.busy = true;
        (index, record)
    };
    std::thread::spawn(move || {
        let mut error = None;
        let mut changed = Vec::new();
        for item in &record.items {
            match &item.kind {
                Kind::Move { from, to } => {
                    changed.extend(parent_path(from));
                    changed.extend(parent_path(to));
                }
                Kind::Produced { path, .. } | Kind::Deleted { path, .. } => changed.extend(parent_path(path)),
            }
        }
        let eps: Vec<crate::transfer::Ep> = record
            .items
            .iter()
            .map(|i| {
                crate::transfer::Ep::Local(match &i.kind {
                    Kind::Move { to, .. } => to.clone(),
                    Kind::Produced { path, .. } | Kind::Deleted { path, .. } => path.clone(),
                })
            })
            .collect();
        let job = crate::transfer::quiet_labeled(crate::transfer::Op::Move, &eps, label(&record, undo));
        job.total_files
            .store(record.items.len() as u64, std::sync::atomic::Ordering::Relaxed);
        job.phase.store(crate::transfer::RUNNING, std::sync::atomic::Ordering::Relaxed);
        let order: Vec<usize> = if undo {
            // the last one first: a name may have been free only because of the one before
            (0..record.items.len()).rev().collect()
        } else {
            (0..record.items.len()).collect()
        };
        let mut made = Vec::new();
        let mut cancelled = false;
        for index in order {
            if !job.go() {
                cancelled = true;
                break;
            }
            let item = &mut record.items[index];
            // one that can't go back doesn't keep the others
            if let Err(e) = step(item, undo, &mut made) {
                job.err(e.clone());
                error.get_or_insert(e);
            }
            job.done_files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        crate::transfer::finish(&job, &eps);
        // (RemoveDirectory only takes an empty one; the deepest go first)
        let mut old = std::mem::replace(&mut record.made, made);
        old.sort_by_key(|p| std::cmp::Reverse(p.len()));
        for d in old {
            if !record.made.contains(&d) {
                let _ = std::fs::remove_dir(crate::util::from_wz(&long_path(&d)));
            }
        }
        let mut h = HISTORY.lock().unwrap();
        h.records[index] = record;
        // after a cancel the rest can still be undone; what failed doesn't stay in the way of what is older
        if !cancelled || !undo {
            h.cursor = if undo { index } else { index + 1 };
        }
        if let Some(reason) = h.pending_barrier.take() {
            h.records.clear();
            h.pending.clear();
            h.cursor = 0;
            h.unavailable = Some(reason);
        }
        if !h.pending.is_empty() {
            let cursor = h.cursor;
            h.records.truncate(cursor);
            let pending = std::mem::take(&mut h.pending);
            h.records.extend(pending);
            if h.records.len() > 50 {
                let extra = h.records.len() - 50;
                h.records.drain(..extra);
            }
            h.cursor = h.records.len();
        }
        h.busy = false;
        drop(h);
        for path in changed {
            crate::app::location_changed(&path);
        }
        crate::app::location_changed("shell:recycle");
        if let Some(e) = error {
            crate::dialogs::error(hwnd, &e);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_and_conflicting_files_are_rejected() {
        let d = std::env::temp_dir().join(format!("rusty-undo-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let a = d.join("a");
        let b = d.join("b");
        std::fs::write(&a, b"one").unwrap();
        let m = mark(a.to_str().unwrap()).unwrap();
        std::fs::write(&a, b"different").unwrap();
        assert!(!same(a.to_str().unwrap(), &m));
        std::fs::write(&b, b"conflict").unwrap();
        assert!(move_exact(a.to_str().unwrap(), b.to_str().unwrap(), &mut vec![]).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn moved_files_require_completed_cleanup() {
        let d = std::env::temp_dir().join(format!("rusty-undo-move-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let from = d.join("from");
        let to = d.join("to");
        std::fs::write(&from, b"content").unwrap();
        std::fs::write(&to, b"content").unwrap();
        assert!(!moved_source_gone(from.to_str().unwrap(), to.to_str().unwrap()));
        std::fs::remove_file(&from).unwrap();
        assert!(moved_source_gone(from.to_str().unwrap(), to.to_str().unwrap()));
        std::fs::remove_dir_all(d).unwrap();
    }
    fn folder(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rusty-undo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn s(p: &std::path::Path) -> String {
        p.to_string_lossy().into_owned()
    }
    /// A copied folder is one item, and only while nobody touched what is in it.
    #[test]
    fn a_copied_folder_is_one_thing() {
        let d = folder("copy");
        let (top, sub) = (d.join("Top"), d.join("Top").join("sub"));
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(top.join("one"), b"1").unwrap();
        std::fs::write(sub.join("two"), b"2").unwrap();
        std::fs::write(d.join("alone"), b"3").unwrap();
        let pair = |p: std::path::PathBuf| (s(&p), s(&p));
        let items = copied(vec![s(&top), s(&sub)], vec![pair(top.join("one")), pair(sub.join("two")), pair(d.join("alone"))]);
        assert_eq!(items.len(), 2);
        let all = items.iter().find_map(|i| match &i.kind { Kind::Produced { path, inside, .. } if *path == s(&top) => Some(inside.clone()), _ => None }).unwrap();
        assert_eq!(all.len(), 3);
        assert!(untouched(&s(&top), &all));
        std::fs::write(sub.join("mine"), b"x").unwrap();
        assert!(!untouched(&s(&top), &all));
        std::fs::remove_file(sub.join("mine")).unwrap();
        assert!(untouched(&s(&top), &all));
        std::fs::write(sub.join("two"), b"changed").unwrap();
        assert!(!untouched(&s(&top), &all));
        std::fs::remove_dir_all(d).unwrap();
    }
    /// What was written after a move goes back with the file; the folder it was in comes back too.
    #[test]
    fn a_move_goes_back_with_what_was_written() {
        let d = folder("moved");
        let (from, to) = (d.join("was").join("file"), d.join("file"));
        std::fs::write(&to, b"one").unwrap();
        let mut i = Item { kind: Kind::Move { from: s(&from), to: s(&to) }, mark: mark(&s(&to)).unwrap(), applied: true };
        std::fs::write(&to, b"one and more").unwrap();
        let mut made = vec![];
        step(&mut i, true, &mut made).unwrap();
        assert_eq!(std::fs::read(&from).unwrap(), b"one and more");
        assert_eq!(made, vec![s(&d.join("was"))]);
        // another file under that name isn't ours
        std::fs::remove_file(&from).unwrap();
        std::fs::write(d.join("filler"), b"x").unwrap();
        std::fs::write(&from, b"another").unwrap();
        if mark(&s(&from)).unwrap().id != i.mark.id {
            assert!(step(&mut i, false, &mut made).is_err());
        }
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn names_of_several() {
        assert_eq!(base_name("Trip.jpg", "a.JPG"), "Trip");
        assert_eq!(base_name("v1.2", "a.jpg"), "v1.2");
    }
    #[test]
    fn recycled_receipt_restores_only_to_a_free_name() {
        let d = std::env::temp_dir().join(format!("rusty-undo-bin-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let item = d.join("$RTEST");
        let info = d.join("$ITEST");
        let original = d.join("original");
        std::fs::write(&item, b"saved").unwrap();
        std::fs::write(&info, b"metadata").unwrap();
        std::fs::write(&original, b"conflict").unwrap();
        let receipt = crate::recycle::Receipt {
            item: item.to_string_lossy().into_owned(),
            info: info.to_string_lossy().into_owned(),
        };
        assert!(crate::recycle::restore_tracked(&receipt, original.to_str().unwrap()).is_err());
        assert_eq!(std::fs::read(&original).unwrap(), b"conflict");
        std::fs::remove_file(&original).unwrap();
        crate::recycle::restore_tracked(&receipt, original.to_str().unwrap()).unwrap();
        assert_eq!(std::fs::read(&original).unwrap(), b"saved");
        assert!(!info.exists());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn several_renames_share_one_record_and_replay() {
        let d = std::env::temp_dir().join(format!("rusty-undo-rename-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let a = d.join("a");
        let b = d.join("b");
        let x = d.join("x");
        let y = d.join("y");
        std::fs::write(&a, b"first").unwrap();
        std::fs::write(&b, b"second").unwrap();
        std::fs::rename(&a, &x).unwrap();
        std::fs::rename(&b, &y).unwrap();
        renamed_many(vec![
            (a.to_string_lossy().into_owned(), x.to_string_lossy().into_owned()),
            (b.to_string_lossy().into_owned(), y.to_string_lossy().into_owned()),
        ]);
        let mut record = HISTORY.lock().unwrap().records.last().unwrap().items.clone();
        assert_eq!(record.len(), 2);
        for item in &mut record {
            step(item, true, &mut vec![]).unwrap();
        }
        assert_eq!(std::fs::read(&a).unwrap(), b"first");
        assert_eq!(std::fs::read(&b).unwrap(), b"second");
        for item in record.iter_mut().rev() {
            step(item, false, &mut vec![]).unwrap();
        }
        assert_eq!(std::fs::read(&x).unwrap(), b"first");
        assert_eq!(std::fs::read(&y).unwrap(), b"second");
        std::fs::remove_dir_all(d).unwrap();
    }
}
