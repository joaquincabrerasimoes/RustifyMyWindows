//! Multithreaded transfer engine.
//!
//! * Copies run on a pool of worker threads (configurable, default = cores).
//! * Big local files (>= 64 MB) are split into 16 MB chunks copied in parallel
//!   with positional I/O, so a single huge file uses every worker.
//! * Small/medium files use CopyFileExW (kernel copy, SMB server-side offload).
//! * Rotational disks are detected (seek penalty) and get a sequential plan.
//! * FTP transfers open one connection per worker for parallel up/downloads.
//! * Same-volume moves are instant renames; cross-volume moves copy then delete.
//! * Conflicts can be resolved with Replace / Skip / Keep both / Keep newer.
use crate::config::{Threads, MAX_THREADS};
use crate::ftp::{self, FtpConn};
use crate::sys::*;
use crate::util::*;
use crate::vfs;
use core::ffi::c_void;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const CHUNK: u64 = 16 * 1024 * 1024;
const CHUNK_THRESHOLD: u64 = 64 * 1024 * 1024;
const IO_BUF: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ep {
    Local(String),
    Ftp(String, String),
    /// A file on the clipboard without a path here (see clipfiles.rs): its number in the list and
    /// its relative path. An empty path is all of them; only ever a source of a copy.
    Clip(u32, String),
    /// In a .zip file, with / (archive.rs); only ever a source of a copy.
    Archive(String, String),
}
impl Ep {
    pub fn name(&self) -> String {
        match self {
            Ep::Local(p) => file_name(p).to_string(),
            Ep::Ftp(_, p) => ftp::name_of(p),
            Ep::Clip(_, p) => file_name(p).to_string(),
            Ep::Archive(..) => self.loc().title(),
        }
    }
    pub fn join(&self, name: &str) -> Ep {
        match self {
            Ep::Local(p) => Ep::Local(join_path(p, name)),
            Ep::Ftp(id, p) => Ep::Ftp(id.clone(), ftp::join(p, name)),
            Ep::Clip(i, p) => Ep::Clip(*i, join_path(p, name)),
            Ep::Archive(f, p) => Ep::Archive(f.clone(), ftp::join(p, name).trim_start_matches('/').to_string()),
        }
    }
    pub fn parent(&self) -> Option<Ep> {
        match self {
            Ep::Local(p) => parent_path(p).map(Ep::Local),
            Ep::Ftp(id, p) => ftp::parent(p).map(|x| Ep::Ftp(id.clone(), x)),
            Ep::Clip(..) => None,
            Ep::Archive(..) => self.loc().parent().and_then(|l| l.ep()),
        }
    }
    pub fn loc(&self) -> vfs::Loc {
        match self {
            Ep::Local(p) => vfs::Loc::Local(p.clone()),
            Ep::Ftp(id, p) => vfs::Loc::Ftp(id.clone(), p.clone()),
            Ep::Clip(..) => vfs::Loc::ThisPc,
            Ep::Archive(f, p) => vfs::Loc::Archive(f.clone(), p.clone()),
        }
    }
    pub fn key(&self) -> String {
        self.loc().key()
    }
    fn same(&self, o: &Ep) -> bool {
        match (self, o) {
            (Ep::Local(a), Ep::Local(b)) => same_path(a, b),
            (Ep::Ftp(a, p), Ep::Ftp(b, q)) => a == b && p.trim_end_matches('/') == q.trim_end_matches('/'),
            _ => false,
        }
    }
    /// Is `self` equal to or inside `o`?
    fn within(&self, o: &Ep) -> bool {
        match (self, o) {
            (Ep::Local(a), Ep::Local(b)) => {
                let (a, b) = (a.to_ascii_lowercase(), b.trim_end_matches('\\').to_ascii_lowercase());
                a == b || a.starts_with(&format!("{b}\\"))
            }
            (Ep::Ftp(i, a), Ep::Ftp(j, b)) => {
                let b = b.trim_end_matches('/');
                i == j && (a == b || a.starts_with(&format!("{b}/")))
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Copy,
    Move,
    Delete,
    /// To the Recycle Bin (recycle.rs).
    Recycle,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    Ask,
    Replace,
    Skip,
    KeepBoth,
    Newer,
}
pub const SCANNING: u8 = 0;
pub const WAITING: u8 = 1;
pub const RUNNING: u8 = 2;
pub const DONE: u8 = 3;
pub const CANCELLED: u8 = 4;

pub struct Job {
    pub id: u64,
    pub op: Op,
    pub title: String,
    /// Where the items come from, for the details; empty when they have no common folder.
    pub from: String,
    pub dest: Option<Ep>,
    pub phase: AtomicU8,
    pub total_bytes: AtomicU64,
    pub done_bytes: AtomicU64,
    pub total_files: AtomicU64,
    pub done_files: AtomicU64,
    pub workers: AtomicU32,
    /// How many threads it should have; can change while it runs.
    pub want: AtomicU32,
    /// It can only have one.
    pub one: AtomicBool,
    pub paused: AtomicBool,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
    pub errors: Mutex<Vec<String>>,
    pub completed: Mutex<Vec<(String, String)>>,
    pub conflicts: AtomicU64,
    decision: Mutex<Option<Policy>>,
    /// While it waits for an answer about a folder that is there already: its name, and how many
    /// more there are to ask about.
    pub merging: Mutex<Option<(String, usize)>>,
    /// The answer: merge it, and the same for all.
    merge: Mutex<Option<(bool, bool)>>,
    cv: Condvar,
    pub started: Instant,
    pub finished: Mutex<Option<Instant>>,
}

impl Job {
    pub fn phase(&self) -> u8 {
        self.phase.load(Relaxed)
    }
    pub fn decide(&self, p: Policy) {
        *self.decision.lock().unwrap() = Some(p);
        self.cv.notify_all();
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
        self.paused.store(false, Relaxed);
        self.cv.notify_all();
    }
    fn wait_decision(&self) -> Option<Policy> {
        let mut g = self.decision.lock().unwrap();
        while g.is_none() && !self.cancel.load(Relaxed) {
            g = self.cv.wait_timeout(g, Duration::from_millis(200)).unwrap().0;
        }
        *g
    }
    /// The answer to `merging`.
    pub fn answer_merge(&self, merge: bool, all: bool) {
        *self.merge.lock().unwrap() = Some((merge, all));
    }
    /// Ask whether to merge the folder `name`. None when the job was cancelled.
    fn ask_merge(&self, name: String, more: usize) -> Option<(bool, bool)> {
        *self.merge.lock().unwrap() = None;
        *self.merging.lock().unwrap() = Some((name, more));
        self.phase.store(WAITING, Relaxed);
        // (not `cv`: a condition variable is only ever used with one mutex)
        let answer = loop {
            if self.cancel.load(Relaxed) {
                break None;
            }
            let a = self.merge.lock().unwrap().take();
            if a.is_some() {
                break a;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        self.phase.store(SCANNING, Relaxed);
        *self.merging.lock().unwrap() = None;
        answer
    }
    pub(crate) fn err(&self, s: String) {
        let mut e = self.errors.lock().unwrap();
        if e.len() < 10_000 {
            e.push(s);
        }
    }
    pub(crate) fn set_current(&self, s: &str) {
        if let Ok(mut c) = self.current.try_lock() {
            c.clear();
            c.push_str(s);
        }
    }
    /// Blocks while paused. Returns false if the job was cancelled.
    pub(crate) fn go(&self) -> bool {
        while self.paused.load(Relaxed) && !self.cancel.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(60));
        }
        !self.cancel.load(Relaxed)
    }
    pub fn is_finished(&self) -> bool {
        self.phase() >= DONE
    }
    /// One thread more or less. Those that are too many end after what they are doing.
    pub fn faster(&self, by: i32) {
        let n = self.want.load(Relaxed) as i32 + by;
        self.want.store(n.clamp(1, MAX_THREADS as i32) as u32, Relaxed);
    }
    /// Thread number `n` is still wanted.
    pub(crate) fn wanted(&self, n: usize) -> bool {
        n < self.want.load(Relaxed) as usize || n == 0
    }
}

/// The threads a job starts with, from the settings.
fn first_threads(op: Op, sources: &[Ep], dest: &Option<Ep>) -> usize {
    let ftp = sources.iter().chain(dest).any(|e| matches!(e, Ep::Ftp(..)));
    crate::config::threads(match op {
        _ if ftp => Threads::Ftp,
        Op::Copy => Threads::Copy,
        Op::Move => Threads::Move,
        Op::Delete => Threads::Delete,
        Op::Recycle => Threads::Recycle,
    })
}

/// Run `worker` on as many threads as the job wants, also when that changes, until `left` (how
/// much nobody has started with) is 0. A worker gets its number, and has to return when there
/// is nothing left, when the job is cancelled, or when it isn't `wanted` any more.
pub(crate) fn crew(job: &Job, left: &(dyn Fn() -> usize + Sync), worker: &(dyn Fn(usize) + Sync)) {
    struct Busy<'a>(&'a AtomicBool, &'a Job, &'a std::thread::Thread);
    impl Drop for Busy<'_> {
        fn drop(&mut self) {
            self.1.workers.fetch_sub(1, Relaxed);
            self.0.store(false, Release);
            self.2.unpark();
        }
    }
    let busy: Vec<AtomicBool> = (0..MAX_THREADS).map(|_| AtomicBool::new(false)).collect();
    let me = std::thread::current();
    std::thread::scope(|s| loop {
        let mut n_left = left();
        if n_left == 0 || job.cancel.load(Relaxed) {
            break;
        }
        for (n, b) in busy.iter().enumerate() {
            if n_left == 0 || !job.wanted(n) {
                break;
            }
            if !b.swap(true, Acquire) {
                n_left -= 1;
                job.workers.fetch_add(1, Relaxed);
                let end = Busy(b, job, &me);
                s.spawn(move || {
                    let _end = end;
                    worker(n);
                });
            }
        }
        std::thread::park_timeout(Duration::from_millis(50));
    });
}

/// A job whose window only opens when it takes a while (it is over before, most times).
pub(crate) fn quiet(op: Op, sources: &[Ep]) -> Arc<Job> {
    quiet_labeled(op, sources, describe(op, sources, &None))
}
pub(crate) fn quiet_labeled(op: Op, sources: &[Ep], title: String) -> Arc<Job> {
    let mut initial = new_job(op, sources, &None, Policy::Skip);
    initial.title = title;
    let job = Arc::new(initial);
    let j = job.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        if !j.is_finished() {
            JOBS.lock().unwrap().push(j);
            crate::transferui::show();
        }
    });
    job
}

static JOBS: Mutex<Vec<Arc<Job>>> = Mutex::new(Vec::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn jobs() -> Vec<Arc<Job>> {
    JOBS.lock().unwrap().clone()
}
pub fn active() -> bool {
    JOBS.lock().unwrap().iter().any(|j| !j.is_finished())
}
pub fn remove(id: u64) {
    JOBS.lock().unwrap().retain(|j| j.id != id);
}

fn describe(op: Op, sources: &[Ep], dest: &Option<Ep>) -> String {
    let what = if let [Ep::Clip(..)] = sources { tr!("copied files").into() } else if sources.len() == 1 { format!("\"{}\"", sources[0].name()) } else { tf!("{0} items", sources.len()) };
    let to = dest.as_ref().map(|d| d.loc().title()).unwrap_or_default();
    match op {
        Op::Copy => tf!("Copying {0} to {1}", what, to),
        Op::Move => tf!("Moving {0} to {1}", what, to),
        Op::Delete => tf!("Deleting {0}", what),
        Op::Recycle => tf!("Moving {0} to the Recycle Bin", what),
    }
}

/// Why something can't be deleted, moved or renamed.
pub fn refusal(what: &str) -> String {
    tf!("\"{0}\" can't be deleted, moved or renamed: it is a drive, or a folder Windows needs to work.", what)
}
/// Start a transfer job in the background and show the transfers window.
pub fn start(op: Op, sources: Vec<Ep>, dest: Option<Ep>, policy: Policy) -> Arc<Job> {
    // nothing is taken away from an archive
    let op = if op == Op::Move && sources.iter().any(|e| matches!(e, Ep::Archive(..))) { Op::Copy } else { op };
    if op == Op::Delete {
        crate::undo::unsupported(tr!("Permanent deletion cannot be undone."));
    } else if matches!(dest, Some(Ep::Ftp(..))) || (op == Op::Move && sources.iter().any(|e| matches!(e, Ep::Ftp(..)))) {
        crate::undo::unsupported(tr!("What was done on a server cannot be undone."));
    }
    let job = Arc::new(new_job(op, &sources, &dest, policy));
    JOBS.lock().unwrap().push(job.clone());
    let j = job.clone();
    std::thread::Builder::new()
        .name(format!("transfer-{0}", job.id))
        .spawn(move || {
            let jj = j.clone();
            let srcs = sources.clone();
            // whatever asked for it
            if op != Op::Copy {
                if let Some(e) = sources.iter().find(|e| matches!(e, Ep::Local(p) if is_protected(p))) {
                    j.err(refusal(&e.loc().display()));
                    return finish(&j, &sources);
                }
            }
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || match op {
                Op::Delete => run_delete(&jj, &srcs, None),
                Op::Recycle => {} // recycle.rs does those
                _ => run_copy(&jj, &srcs, dest.as_ref().unwrap()),
            }));
            if r.is_err() {
                j.err(tr!("Internal error: the transfer stopped unexpectedly.").into());
            }
            finish(&j, &sources);
        })
        .ok();
    crate::transferui::show();
    job
}
fn new_job(op: Op, sources: &[Ep], dest: &Option<Ep>, policy: Policy) -> Job {
    Job {
        id: NEXT_ID.fetch_add(1, Relaxed),
        op,
        title: describe(op, sources, dest),
        from: origin(sources),
        dest: dest.clone(),
        phase: AtomicU8::new(SCANNING),
        total_bytes: AtomicU64::new(0),
        done_bytes: AtomicU64::new(0),
        total_files: AtomicU64::new(0),
        done_files: AtomicU64::new(0),
        workers: AtomicU32::new(0),
        want: AtomicU32::new(first_threads(op, sources, dest) as u32),
        one: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        cancel: AtomicBool::new(false),
        current: Mutex::new(String::new()),
        errors: Mutex::new(Vec::new()),
        completed: Mutex::new(Vec::new()),
        conflicts: AtomicU64::new(0),
        decision: Mutex::new(if policy == Policy::Ask { None } else { Some(policy) }),
        merging: Mutex::new(None),
        merge: Mutex::new(None),
        cv: Condvar::new(),
        started: Instant::now(),
        finished: Mutex::new(None),
    }
}
/// The folder all of them are in.
fn origin(sources: &[Ep]) -> String {
    if let [Ep::Clip(..), ..] = sources {
        return tr!("Clipboard").into();
    }
    let mut dirs = sources.iter().map(|s| s.parent().map(|p| p.loc().display()));
    let Some(Some(first)) = dirs.next() else { return String::new() };
    if dirs.all(|d| d.as_ref() == Some(&first)) { first } else { String::new() }
}
/// A job that does nothing, for the pictures of the Transfers window.
pub fn sample(op: Op, sources: &[Ep], dest: &str) -> Job {
    new_job(op, sources, &Some(Ep::Local(dest.into())), Policy::Ask)
}

pub(crate) fn finish(job: &Job, sources: &[Ep]) {
    if matches!(job.op, Op::Copy | Op::Move) {
        crate::undo::transfer(job.op, job.completed.lock().unwrap().clone());
    }
    let cancelled = job.cancel.load(Relaxed);
    job.phase.store(if cancelled { CANCELLED } else { DONE }, Relaxed);
    *job.finished.lock().unwrap() = Some(Instant::now());
    // Refresh views of affected folders (FTP has no change notifications).
    let mut keys: Vec<String> = sources.iter().filter_map(|s| s.parent()).map(|p| p.key()).collect();
    if let Some(d) = &job.dest {
        keys.push(d.key());
    }
    keys.dedup();
    for k in keys {
        crate::app::location_changed(&k);
    }
    let errors = job.errors.lock().unwrap().len();
    let secs = job.started.elapsed().as_secs_f64();
    if !cancelled && secs > 2.0 {
        let bytes = job.done_bytes.load(Relaxed);
        let body = if errors > 0 {
            tf!("Finished with {0} error(s).", errors)
        } else if bytes > 0 {
            tf!("{0} in {1} ({2}/s)", fmt_size(bytes), fmt_duration(secs as u64), fmt_size((bytes as f64 / secs) as u64))
        } else {
            tf!("{0} items", fmt_count(job.done_files.load(Relaxed)))
        };
        let action = match &job.dest {
            Some(Ep::Local(p)) => crate::notify::Action::OpenPath(p.clone()),
            Some(d) => crate::notify::Action::OpenPath(d.key()),
            None => crate::notify::Action::None,
        };
        let title = match (job.op, errors > 0) {
            (Op::Copy, false) => tr!("Copy complete"),
            (Op::Move, false) => tr!("Move complete"),
            (Op::Delete | Op::Recycle, false) => tr!("Delete complete"),
            (Op::Copy, true) => tr!("Copy finished with errors"),
            (Op::Move, true) => tr!("Move finished with errors"),
            (Op::Delete | Op::Recycle, true) => tr!("Delete finished with errors"),
        };
        let send = if errors > 0 { crate::notify::send_warning } else { crate::notify::send };
        send(title, &format!("{}\n{}", job.title, body), "File transfers", action);
    }
}

// ------------------------------------------------------------------ planning
struct FTask {
    src: Ep,
    dst: Ep,
    size: u64,
    mtime: u64,
    attrs: u32,
    replace: bool,
    chunks_left: AtomicU32,
    failed: AtomicBool,
    succeeded: AtomicBool,
}
enum Work {
    Whole(usize),
    Chunk(usize, u64, u64),
}
#[derive(Default)]
struct Plan {
    dirs: Vec<Ep>,
    files: Vec<FTask>,
    /// Folders that are links to somewhere else (junctions): not copied.
    links: Vec<Ep>,
}

fn ftask(src: Ep, dst: Ep, size: u64, mtime: u64, attrs: u32) -> FTask {
    FTask { src, dst, size, mtime, attrs, replace: false, chunks_left: AtomicU32::new(0), failed: AtomicBool::new(false), succeeded: AtomicBool::new(false) }
}

fn scan(job: &Job, src: &Ep, dst: Ep, plan: &mut Plan, conn: &mut Option<(String, FtpConn)>) -> Result<(), String> {
    match src {
        Ep::Local(p) => {
            let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
            if unsafe { GetFileAttributesExW(long_path(p).as_ptr(), 0, &mut data) } == 0 {
                return Err(format!("{p}: {}", last_error()));
            }
            if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
                plan.files.push(ftask(src.clone(), dst, ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64, data.ftLastWriteTime.to_u64(), data.dwFileAttributes));
                return Ok(());
            }
            plan.dirs.push(dst.clone());
            if data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                plan.links.push(src.clone());
                return Ok(()); // don't follow junctions/symlinks (avoids cycles)
            }
            let mut stack = vec![(p.clone(), dst)];
            while let Some((dir, target)) = stack.pop() {
                if !job.go() {
                    return Ok(());
                }
                job.set_current(&dir);
                let r = vfs::for_each_entry(&dir, |fd| {
                    let name = from_wz(&fd.cFileName);
                    if name == "." || name == ".." {
                        return true;
                    }
                    let s = join_path(&dir, &name);
                    let t = target.join(&name);
                    if fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                        plan.dirs.push(t.clone());
                        if fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                            stack.push((s, t));
                        } else {
                            plan.links.push(Ep::Local(s));
                        }
                    } else {
                        let size = ((fd.nFileSizeHigh as u64) << 32) | fd.nFileSizeLow as u64;
                        plan.files.push(ftask(Ep::Local(s), t, size, fd.ftLastWriteTime.to_u64(), fd.dwFileAttributes));
                        job.total_bytes.fetch_add(size, Relaxed);
                        job.total_files.fetch_add(1, Relaxed);
                    }
                    true
                });
                if let Err(e) = r {
                    job.err(format!("{dir}: {e}"));
                }
            }
            Ok(())
        }
        Ep::Ftp(id, p) => {
            let c = ftp_conn_for(conn, id)?;
            // Is it a directory? List its parent and look for it.
            let parent = ftp::parent(p).unwrap_or("/".into());
            let name = ftp::name_of(p);
            let entries = c.list(&parent).map_err(|e| e.to_string())?;
            let Some(me) = entries.into_iter().find(|e| e.name == name) else {
                return Err(tf!("{0}: not found", p));
            };
            if !me.is_dir {
                plan.files.push(ftask(src.clone(), dst, me.size, me.mtime, 0));
                return Ok(());
            }
            plan.dirs.push(dst.clone());
            let mut stack = vec![(p.clone(), dst)];
            while let Some((dir, target)) = stack.pop() {
                if !job.go() {
                    return Ok(());
                }
                job.set_current(&dir);
                match c.list(&dir) {
                    Ok(list) => {
                        for e in list {
                            let s = ftp::join(&dir, &e.name);
                            let t = target.join(&e.name);
                            if e.is_dir {
                                plan.dirs.push(t.clone());
                                stack.push((s, t));
                            } else {
                                plan.files.push(ftask(Ep::Ftp(id.clone(), s), t, e.size, e.mtime, 0));
                                job.total_bytes.fetch_add(e.size, Relaxed);
                                job.total_files.fetch_add(1, Relaxed);
                            }
                        }
                    }
                    Err(e) => job.err(format!("{dir}: {e}")),
                }
            }
            Ok(())
        }
        Ep::Archive(file, inner) => {
            let a = crate::archive::get(file)?;
            let me = a.node(inner).ok_or_else(|| tf!("{0}: not found", inner))?;
            if let Some(size) = me.size() {
                plan.files.push(ftask(src.clone(), dst, size, me.mtime, 0));
                return Ok(());
            }
            if a.refused > 0 {
                job.err(tf!("{0} item(s) of the archive were left out: their names can't be used, or are there twice.", a.refused));
            }
            plan.dirs.push(dst.clone());
            let depth = inner.split('/').count();
            // (a folder comes before what is in it)
            for (_, n) in a.below(inner) {
                let target = n.path.split('/').skip(depth).fold(dst.clone(), |t, part| t.join(part));
                match n.size() {
                    None => plan.dirs.push(target),
                    Some(size) => {
                        plan.files.push(ftask(Ep::Archive(file.clone(), n.path.clone()), target, size, n.mtime, 0));
                        job.total_bytes.fetch_add(size, Relaxed);
                        job.total_files.fetch_add(1, Relaxed);
                    }
                }
            }
            Ok(())
        }
        Ep::Clip(..) => {
            let list = crate::clipfiles::Source::open()?;
            if list.refused > 0 {
                job.err(tf!("{0} item(s) were left out: their names point outside this folder.", list.refused));
            }
            // every folder on the way, parents first, also those the list leaves out
            let mut made = std::collections::HashSet::new();
            for e in &list.entries {
                let (mut target, mut path) = (dst.clone(), String::new());
                let parts: Vec<&str> = e.path.split('\\').collect();
                for (i, part) in parts.iter().enumerate() {
                    target = target.join(part);
                    path = format!("{path}\\{}", part.to_lowercase());
                    if (i + 1 < parts.len() || e.is_dir) && made.insert(path.clone()) {
                        plan.dirs.push(target.clone());
                    }
                }
                if !e.is_dir {
                    let size = e.size.unwrap_or(0);
                    plan.files.push(ftask(Ep::Clip(e.index, e.path.clone()), target, size, e.mtime, 0));
                    job.total_bytes.fetch_add(size, Relaxed);
                    job.total_files.fetch_add(1, Relaxed);
                }
            }
            Ok(())
        }
    }
}

fn ftp_conn_for<'a>(slot: &'a mut Option<(String, FtpConn)>, id: &str) -> Result<&'a mut FtpConn, String> {
    if slot.as_ref().map(|(i, _)| i != id).unwrap_or(true) {
        if let Some((old, c)) = slot.take() {
            ftp::give_back(&old, c);
        }
        let c = ftp::connect(id).map_err(|e| e.to_string())?;
        *slot = Some((id.to_string(), c));
    }
    Ok(&mut slot.as_mut().unwrap().1)
}

/// Does a destination exist? Returns its modification time.
fn dest_exists(dst: &Ep, ftp_cache: &mut HashMap<String, Vec<ftp::FtpEntry>>, conn: &mut Option<(String, FtpConn)>) -> Option<u64> {
    match dst {
        Ep::Local(p) => {
            let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
            if unsafe { GetFileAttributesExW(long_path(p).as_ptr(), 0, &mut d) } != 0 {
                Some(d.ftLastWriteTime.to_u64())
            } else {
                None
            }
        }
        Ep::Ftp(id, p) => {
            let parent = ftp::parent(p).unwrap_or("/".into());
            let key = format!("{id}|{parent}");
            if !ftp_cache.contains_key(&key) {
                let list = ftp_conn_for(conn, id).ok().and_then(|c| c.list(&parent).ok()).unwrap_or_default();
                ftp_cache.insert(key.clone(), list);
            }
            let name = ftp::name_of(p);
            ftp_cache[&key].iter().find(|e| e.name == name).map(|e| e.mtime)
        }
        Ep::Clip(..) | Ep::Archive(..) => None,
    }
}

fn keep_both_name(dst: &Ep, ftp_cache: &mut HashMap<String, Vec<ftp::FtpEntry>>, conn: &mut Option<(String, FtpConn)>) -> Ep {
    let parent = dst.parent().unwrap_or(dst.clone());
    let name = dst.name();
    let (stem, ext) = split_ext(&name);
    for i in 2..10_000 {
        let cand = parent.join(&format!("{stem} ({i}){ext}"));
        if dest_exists(&cand, ftp_cache, conn).is_none() {
            return cand;
        }
    }
    dst.clone()
}

/// Copy into the same folder: "name - Copy", "name - Copy (2)".
fn copy_name(dst: &Ep, ftp_cache: &mut HashMap<String, Vec<ftp::FtpEntry>>, conn: &mut Option<(String, FtpConn)>) -> Ep {
    let parent = dst.parent().unwrap_or(dst.clone());
    let name = dst.name();
    let (stem, ext) = split_ext(&name);
    let first = parent.join(&tf!("{0} - Copy{1}", stem, ext));
    if dest_exists(&first, ftp_cache, conn).is_none() {
        return first;
    }
    for i in 2..10_000 {
        let cand = parent.join(&tf!("{0} - Copy ({1}){2}", stem, i, ext));
        if dest_exists(&cand, ftp_cache, conn).is_none() {
            return cand;
        }
    }
    first
}

fn is_rotational(path: &str) -> bool {
    static CACHE: Mutex<Option<HashMap<u8, bool>>> = Mutex::new(None);
    let b = path.as_bytes();
    if path.starts_with("\\\\") || b.len() < 2 || b[1] != b':' {
        return false; // network paths love parallelism
    }
    let letter = b[0].to_ascii_uppercase();
    if let Some(v) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&letter) {
        return *v;
    }
    let root = format!("{}:\\", letter as char);
    let mut seek = false;
    unsafe {
        if GetDriveTypeW(wz(&root).as_ptr()) != DRIVE_REMOTE {
            let h = CreateFileW(wz(&format!("\\\\.\\{}:", letter as char)).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null_mut(), OPEN_EXISTING, 0, 0);
            if h != INVALID_HANDLE_VALUE {
                let q = STORAGE_PROPERTY_QUERY { PropertyId: 7, QueryType: 0, AdditionalParameters: [0; 4] };
                let mut d = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
                let mut ret = 0u32;
                if DeviceIoControl(
                    h,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    &q as *const _ as *const c_void,
                    std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                    &mut d as *mut _ as *mut c_void,
                    std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
                    &mut ret,
                    std::ptr::null_mut(),
                ) != 0
                {
                    seek = d.IncursSeekPenalty != 0;
                }
                CloseHandle(h);
            }
        }
    }
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(letter, seek);
    seek
}

fn is_folder(e: &Ep, ftp_cache: &mut HashMap<String, Vec<ftp::FtpEntry>>, conn: &mut Option<(String, FtpConn)>) -> bool {
    match e {
        Ep::Local(p) => {
            let a = unsafe { GetFileAttributesW(long_path(p).as_ptr()) };
            a != INVALID_FILE_ATTRIBUTES && a & FILE_ATTRIBUTE_DIRECTORY != 0
        }
        Ep::Ftp(id, p) => {
            // (this lists its folder)
            if dest_exists(e, ftp_cache, conn).is_none() {
                return false;
            }
            let key = format!("{id}|{}", ftp::parent(p).unwrap_or("/".into()));
            let name = ftp::name_of(p);
            ftp_cache.get(&key).is_some_and(|l| l.iter().any(|x| x.name == name && x.is_dir))
        }
        Ep::Archive(f, p) => crate::archive::get(f).is_ok_and(|a| a.node(p).is_some_and(|n| n.size().is_none())),
        Ep::Clip(..) => false,
    }
}
/// Ask about each folder that would be merged into one of the same name (Folder Options). Returns
/// what is left to copy or move: a skipped folder isn't touched at all, so it is out of what a
/// move deletes in the end too. None when the job was cancelled.
fn ask_merges(job: &Job, sources: &[Ep], dest: &Ep, ftp_cache: &mut HashMap<String, Vec<ftp::FtpEntry>>, conn: &mut Option<(String, FtpConn)>) -> Option<Vec<Ep>> {
    let clash: Vec<bool> = sources
        .iter()
        .map(|s| {
            let target = dest.join(&s.name());
            !matches!(s, Ep::Clip(..)) && !s.same(&target) && is_folder(s, ftp_cache, conn) && is_folder(&target, ftp_cache, conn)
        })
        .collect();
    let mut left = clash.iter().filter(|c| **c).count();
    let mut for_all = None;
    let mut keep = Vec::with_capacity(sources.len());
    for (s, clash) in sources.iter().zip(clash) {
        if clash {
            left -= 1;
            let merge = match for_all {
                Some(m) => m,
                None => {
                    let (m, all) = job.ask_merge(s.name(), left)?;
                    if all {
                        for_all = Some(m);
                    }
                    m
                }
            };
            if !merge {
                continue;
            }
        }
        keep.push(s.clone());
    }
    Some(keep)
}

// ------------------------------------------------------------------ copy / move
fn run_copy(job: &Job, sources: &[Ep], dest: &Ep) {
    // Refuse to copy a folder into itself.
    for s in sources {
        if dest.within(s) {
            job.err(tf!("\"{0}\" can't be copied into itself.", s.name()));
            return;
        }
    }
    let mut conn: Option<(String, FtpConn)> = None;
    let mut ftp_cache: HashMap<String, Vec<ftp::FtpEntry>> = HashMap::new();

    let quiet = crate::config::get().hide_merge_conflicts;
    let asks = job.decision.lock().unwrap().is_none();
    let asked;
    let sources = if quiet || !asks {
        sources
    } else {
        match ask_merges(job, sources, dest, &mut ftp_cache, &mut conn) {
            Some(v) if !v.is_empty() => {
                asked = v;
                &asked[..]
            }
            _ => return, // cancelled, or nothing left
        }
    };

    // Fast path: same-volume local move is just a rename.
    if job.op == Op::Move {
        if let Ep::Local(d) = dest {
            let vol = volume_of(d);
            let all_same = sources.iter().all(|s| matches!(s, Ep::Local(p) if volume_of(p) == vol));
            if all_same {
                let mut rest = Vec::new();
                job.total_files.store(sources.len() as u64, Relaxed);
                job.phase.store(RUNNING, Relaxed);
                for s in sources {
                    let Ep::Local(sp) = s else { continue };
                    let target = dest.join(&s.name());
                    if s.same(&target) {
                        job.done_files.fetch_add(1, Relaxed);
                        continue;
                    }
                    let Ep::Local(tp) = &target else { continue };
                    if path_exists(tp) {
                        rest.push(s.clone()); // conflicts go through the full path
                        continue;
                    }
                    job.set_current(sp);
                    if unsafe { MoveFileExW(long_path(sp).as_ptr(), long_path(tp).as_ptr(), 0) } == 0 {
                        job.err(format!("{sp}: {}", last_error()));
                    } else {
                        job.completed.lock().unwrap().push((sp.clone(), tp.clone()));
                    }
                    job.done_files.fetch_add(1, Relaxed);
                }
                if rest.is_empty() {
                    return;
                }
                job.done_files.store(0, Relaxed);
                job.total_files.store(0, Relaxed);
                job.phase.store(SCANNING, Relaxed);
                return copy_plan(job, &rest, dest, &mut conn, &mut ftp_cache);
            }
        }
    }
    copy_plan(job, sources, dest, &mut conn, &mut ftp_cache);
    if let Some((id, c)) = conn {
        ftp::give_back(&id, c);
    }
}

fn copy_plan(job: &Job, sources: &[Ep], dest: &Ep, conn: &mut Option<(String, FtpConn)>, ftp_cache: &mut HashMap<String, Vec<ftp::FtpEntry>>) {
    let trace = std::env::var_os("BS_TRACE").is_some();
    let t0 = Instant::now();
    // ---- scan
    let mut plan = Plan::default();
    for s in sources {
        if !job.go() {
            return;
        }
        let mut target = if let Ep::Clip(..) = s { dest.clone() } else { dest.join(&s.name()) };
        if s.same(&target) {
            if job.op == Op::Move {
                continue;
            }
            target = copy_name(&target, ftp_cache, conn);
        }
        let before = plan.files.len();
        if let Err(e) = scan(job, s, target, &mut plan, conn) {
            job.err(e);
        }
        // Top level single files are not counted inside scan's directory walk.
        for f in &plan.files[before..] {
            if matches!(&f.src, x if x == s) {
                job.total_bytes.fetch_add(f.size, Relaxed);
                job.total_files.fetch_add(1, Relaxed);
            }
        }
    }

    if trace { eprintln!("TRACE scan {:?}", t0.elapsed()); }
    // ---- conflicts
    // Local destinations: list each destination folder once (a missing folder
    // means no conflicts at all) instead of probing every file.
    let mut conflicts: Vec<(usize, u64)> = Vec::new();
    let mut local_dirs: HashMap<String, HashMap<String, u64>> = HashMap::new();
    for (i, f) in plan.files.iter().enumerate() {
        let found = match &f.dst {
            Ep::Local(p) => {
                let (dir, name) = match p.rfind('\\') {
                    Some(k) => (&p[..k], &p[k + 1..]),
                    None => ("", p.as_str()),
                };
                let names = local_dirs.entry(dir.to_lowercase()).or_insert_with(|| {
                    let mut m = HashMap::new();
                    let _ = crate::vfs::for_each_entry(dir, |fd: &WIN32_FIND_DATAW| {
                        let n = from_wz(&fd.cFileName);
                        if n != "." && n != ".." {
                            m.insert(n.to_lowercase(), fd.ftLastWriteTime.to_u64());
                        }
                        true
                    });
                    m
                });
                names.get(&name.to_lowercase()).copied()
            }
            Ep::Ftp(..) | Ep::Clip(..) | Ep::Archive(..) => dest_exists(&f.dst, ftp_cache, conn),
        };
        if let Some(mt) = found {
            conflicts.push((i, mt));
        }
    }
    if !conflicts.is_empty() {
        job.conflicts.store(conflicts.len() as u64, Relaxed);
        job.phase.store(WAITING, Relaxed);
        let decision = match *job.decision.lock().unwrap() {
            Some(p) if p != Policy::Ask => Some(p),
            _ => None,
        };
        let policy = match decision.or_else(|| job.wait_decision()) {
            Some(p) => p,
            None => return, // cancelled
        };
        let mut skip = vec![false; plan.files.len()];
        for (i, dst_mtime) in conflicts {
            match policy {
                Policy::Replace | Policy::Ask => plan.files[i].replace = true,
                Policy::Skip => skip[i] = true,
                Policy::Newer => {
                    if plan.files[i].mtime > dst_mtime {
                        plan.files[i].replace = true;
                    } else {
                        skip[i] = true;
                    }
                }
                Policy::KeepBoth => {
                    let nd = keep_both_name(&plan.files[i].dst, ftp_cache, conn);
                    plan.files[i].dst = nd;
                }
            }
        }
        let mut idx = 0;
        plan.files.retain(|f| {
            let keep = !skip[idx];
            idx += 1;
            if !keep {
                job.total_bytes.fetch_sub(f.size, Relaxed);
                job.total_files.fetch_sub(1, Relaxed);
            }
            keep
        });
    }
    if !job.go() {
        return;
    }
    job.phase.store(RUNNING, Relaxed);

    if trace { eprintln!("TRACE conflicts {:?}", t0.elapsed()); }
    // ---- directories (sequential, parents first)
    let mut created_dirs = Vec::new();
    for d in &plan.dirs {
        match d {
            Ep::Local(p) => unsafe {
                if CreateDirectoryW(long_path(p).as_ptr(), std::ptr::null_mut()) == 0 {
                    let e = GetLastError();
                    if e != ERROR_ALREADY_EXISTS {
                        job.err(format!("{p}: {}", error_text(e)));
                    }
                } else {
                    created_dirs.push(p.clone());
                }
            },
            Ep::Ftp(id, p) => {
                if let Ok(c) = ftp_conn_for(conn, id) {
                    let _ = c.mkdir(p);
                }
            }
            Ep::Clip(..) | Ep::Archive(..) => {}
        }
    }
    if let Some((id, c)) = conn.take() {
        ftp::give_back(&id, c);
    }

    if trace { eprintln!("TRACE dirs {:?}", t0.elapsed()); }
    // ---- work list
    let all_local = plan.files.iter().all(|f| matches!((&f.src, &f.dst), (Ep::Local(_), Ep::Local(_))));
    let rotational = all_local
        && plan.files.first().is_some_and(|f| match (&f.src, &f.dst) {
            (Ep::Local(a), Ep::Local(b)) => is_rotational(a) || is_rotational(b),
            _ => false,
        });
    let mut work: Vec<Work> = Vec::new();
    let mut order: Vec<usize> = (0..plan.files.len()).collect();
    order.sort_by(|&a, &b| plan.files[b].size.cmp(&plan.files[a].size)); // largest first
    for &i in &order {
        let f = &plan.files[i];
        let chunkable = !rotational && f.size >= CHUNK_THRESHOLD && matches!((&f.src, &f.dst), (Ep::Local(_), Ep::Local(_)));
        if chunkable && precreate(f).is_ok() {
            let n = f.size.div_ceil(CHUNK);
            f.chunks_left.store(n as u32, Relaxed);
            for c in 0..n {
                let off = c * CHUNK;
                work.push(Work::Chunk(i, off, CHUNK.min(f.size - off)));
            }
        } else {
            work.push(Work::Whole(i));
        }
    }
    // Spread chunks of big files evenly among the small files: big files are
    // bandwidth-bound and small files latency-bound, so running both at once
    // keeps the disk busy instead of doing one kind after the other.
    let (chunks, wholes): (Vec<Work>, Vec<Work>) = work.into_iter().partition(|w| matches!(w, Work::Chunk(..)));
    let work: Vec<Work> = {
        let (nc, total) = (chunks.len(), chunks.len() + wholes.len());
        let mut out = Vec::with_capacity(total);
        let (mut ci, mut wi) = (chunks.into_iter(), wholes.into_iter());
        let mut placed = 0;
        for k in 0..total {
            // Chunk number j goes to about position j * total / nc.
            let take_chunk = placed < (k + 1) * nc / total.max(1);
            let next = if take_chunk { ci.next().or_else(|| wi.next()) } else { wi.next().or_else(|| ci.next()) };
            if let Some(w) = next {
                placed += matches!(w, Work::Chunk(..)) as usize;
                out.push(w);
            }
        }
        out
    };
    // the clipboard's owner gives one file at a time
    let clip = plan.files.iter().any(|f| matches!(f.src, Ep::Clip(..)));
    if rotational || clip {
        job.want.store(1, Relaxed);
        job.one.store(clip, Relaxed);
    }

    // ---- execute
    let next = AtomicUsize::new(0);
    let plan_ref = &plan;
    let work_ref = &work;
    crew(job, &|| work_ref.len().saturating_sub(next.load(Relaxed)), &|n| {
                let mut buf = vec![0u8; IO_BUF];
                let mut conns: HashMap<String, FtpConn> = HashMap::new();
                let mut clip = None;
                while job.wanted(n) {
                    let k = next.fetch_add(1, Relaxed);
                    if k >= work_ref.len() || !job.go() {
                        break;
                    }
                    match work_ref[k] {
                        Work::Whole(i) => {
                            let f = &plan_ref.files[i];
                            job.set_current(&f.src.name());
                            match copy_whole(job, f, &mut conns, &mut clip) {
                                Ok(()) => { f.succeeded.store(true, Relaxed); }
                                Err(e) if !job.cancel.load(Relaxed) => job.err(format!("{}: {e}", display_ep(&f.src))),
                                Err(_) => {}
                            }
                            job.done_files.fetch_add(1, Relaxed);
                        }
                        Work::Chunk(i, off, len) => {
                            let f = &plan_ref.files[i];
                            job.set_current(&f.src.name());
                            if !f.failed.load(Relaxed) {
                                if let Err(e) = copy_chunk(job, f, off, len, &mut buf) {
                                    if !f.failed.swap(true, Relaxed) && !job.cancel.load(Relaxed) {
                                        job.err(format!("{}: {e}", display_ep(&f.src)));
                                    }
                                }
                            }
                            if f.chunks_left.fetch_sub(1, Relaxed) == 1 {
                                finalize_chunked(f);
                                if !f.failed.load(Relaxed) && !job.cancel.load(Relaxed) { f.succeeded.store(true, Relaxed); }
                                job.done_files.fetch_add(1, Relaxed);
                            }
                        }
                    }
                }
                for (id, c) in conns {
                    ftp::give_back(&id, c);
                }
    });

    if trace { eprintln!("TRACE copy {:?}", t0.elapsed()); }
    // ---- move: remove sources once everything was copied
    if job.op == Op::Move && !job.cancel.load(Relaxed) && job.errors.lock().unwrap().is_empty() {
        job.set_current(tr!("Removing originals..."));
        // (what was in the destination already isn't an original)
        let from: Vec<Ep> = sources.iter().filter(|s| !s.same(&dest.join(&s.name()))).cloned().collect();
        run_delete(job, &from, Some(&plan));
        if let Some(l) = plan.links.first() {
            job.err(tf!("{0}: links to other folders stay where they are ({1})", display_ep(l), plan.links.len()));
        }
    }
    for f in &plan.files {
        if f.succeeded.load(Relaxed) && !f.replace {
            match (&f.src, &f.dst) {
                (Ep::Local(src), Ep::Local(dst)) => job.completed.lock().unwrap().push((src.clone(), dst.clone())),
                // from an archive, a server or the clipboard: only a copy
                (_, Ep::Local(dst)) if job.op == Op::Copy => job.completed.lock().unwrap().push((dst.clone(), dst.clone())),
                _ => {}
            }
        }
    }
    // (a folder that was made for them has nothing it came from)
    job.completed.lock().unwrap().extend(created_dirs.into_iter().map(|dir| (String::new(), dir)));
}

fn display_ep(e: &Ep) -> String {
    match e {
        Ep::Local(p) => p.clone(),
        Ep::Ftp(_, p) | Ep::Clip(_, p) => p.clone(),
        Ep::Archive(..) => e.loc().display(),
    }
}

fn precreate(f: &FTask) -> Result<(), String> {
    let Ep::Local(d) = &f.dst else { return Err(tr!("not local").into()) };
    unsafe {
        if f.replace {
            SetFileAttributesW(long_path(d).as_ptr(), FILE_ATTRIBUTE_NORMAL);
        }
        let h = CreateFileW(long_path(d).as_ptr(), GENERIC_WRITE, 0, std::ptr::null_mut(), if f.replace { CREATE_ALWAYS } else { CREATE_NEW }, FILE_ATTRIBUTE_NORMAL, 0);
        if h == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        // Reserve the full size up front: no fragmentation, parallel writes anywhere.
        SetFilePointerEx(h, f.size as i64, std::ptr::null_mut(), 0);
        SetEndOfFile(h);
        CloseHandle(h);
    }
    Ok(())
}

fn finalize_chunked(f: &FTask) {
    let Ep::Local(d) = &f.dst else { return };
    unsafe {
        if f.failed.load(Relaxed) {
            DeleteFileW(long_path(d).as_ptr());
            return;
        }
        let h = CreateFileW(long_path(d).as_ptr(), FILE_WRITE_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null_mut(), OPEN_EXISTING, 0, 0);
        if h != INVALID_HANDLE_VALUE {
            let ft = FILETIME::from_u64(f.mtime);
            SetFileTime(h, std::ptr::null(), std::ptr::null(), &ft);
            CloseHandle(h);
        }
        if f.attrs != 0 {
            SetFileAttributesW(long_path(d).as_ptr(), f.attrs & !FILE_ATTRIBUTE_DIRECTORY);
        }
    }
}

fn copy_chunk(job: &Job, f: &FTask, off: u64, len: u64, buf: &mut [u8]) -> Result<(), String> {
    let (Ep::Local(s), Ep::Local(d)) = (&f.src, &f.dst) else { return Err(tr!("bad chunk").into()) };
    unsafe {
        let src = Handle(CreateFileW(long_path(s).as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null_mut(), OPEN_EXISTING, 0, 0));
        if src.0 == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let dst = Handle(CreateFileW(long_path(d).as_ptr(), GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null_mut(), OPEN_EXISTING, 0, 0));
        if dst.0 == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        let mut pos = off;
        let end = off + len;
        while pos < end {
            if !job.go() {
                return Err(tr!("Cancelled").into());
            }
            let want = (end - pos).min(buf.len() as u64) as u32;
            let mut ov: OVERLAPPED = zeroed();
            ov.Offset = pos as u32;
            ov.OffsetHigh = (pos >> 32) as u32;
            let mut got = 0u32;
            if ReadFile(src.0, buf.as_mut_ptr(), want, &mut got, &mut ov) == 0 {
                return Err(last_error());
            }
            if got == 0 {
                return Err(tr!("Unexpected end of file").into());
            }
            let mut ov2: OVERLAPPED = zeroed();
            ov2.Offset = pos as u32;
            ov2.OffsetHigh = (pos >> 32) as u32;
            let mut put = 0u32;
            if WriteFile(dst.0, buf.as_ptr(), got, &mut put, &mut ov2) == 0 || put != got {
                return Err(last_error());
            }
            pos += got as u64;
            job.done_bytes.fetch_add(got as u64, Relaxed);
        }
    }
    Ok(())
}

struct CopyCtx<'a> {
    job: &'a Job,
    last: u64,
}
unsafe extern "system" fn copy_progress(_total: i64, done: i64, _s: i64, _sd: i64, _n: u32, _r: u32, _a: HANDLE, _b: HANDLE, data: *mut c_void) -> u32 {
    let ctx = &mut *(data as *mut CopyCtx);
    let d = done as u64;
    if d > ctx.last {
        ctx.job.done_bytes.fetch_add(d - ctx.last, Relaxed);
        ctx.last = d;
    }
    if ctx.job.go() {
        PROGRESS_CONTINUE
    } else {
        PROGRESS_CANCEL
    }
}

fn get_conn<'a>(conns: &'a mut HashMap<String, FtpConn>, id: &str) -> Result<&'a mut FtpConn, String> {
    if !conns.contains_key(id) {
        let c = ftp::connect(id).map_err(|e| e.to_string())?;
        conns.insert(id.to_string(), c);
    }
    Ok(conns.get_mut(id).unwrap())
}

pub(crate) fn set_local_mtime(path: &str, mtime: u64) {
    if mtime == 0 {
        return;
    }
    unsafe {
        let h = CreateFileW(long_path(path).as_ptr(), FILE_WRITE_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null_mut(), OPEN_EXISTING, 0, 0);
        if h != INVALID_HANDLE_VALUE {
            let ft = FILETIME::from_u64(mtime);
            SetFileTime(h, std::ptr::null(), std::ptr::null(), &ft);
            CloseHandle(h);
        }
    }
}

fn open_write(path: &str) -> std::io::Result<std::fs::File> {
    let lp = String::from_utf16_lossy(&long_path(path)[..]).trim_end_matches('\0').to_string();
    std::fs::File::create(lp)
}
fn open_read(path: &str) -> std::io::Result<std::fs::File> {
    let lp = String::from_utf16_lossy(&long_path(path)[..]).trim_end_matches('\0').to_string();
    std::fs::File::open(lp)
}

fn download(job: &Job, conns: &mut HashMap<String, FtpConn>, id: &str, src: &str, dst: &str, weight: f64) -> Result<(), String> {
    let file = open_write(dst).map_err(|e| e.to_string())?;
    let mut w = std::io::BufWriter::with_capacity(1 << 20, file);
    let c = get_conn(conns, id)?;
    let mut acc = 0f64;
    let r = c.retr(src, 0, &mut |data| {
        w.write_all(data)?;
        acc += data.len() as f64 * weight;
        let whole = acc as u64;
        if whole > 0 {
            job.done_bytes.fetch_add(whole, Relaxed);
            acc -= whole as f64;
        }
        Ok(job.go())
    });
    let flushed = w.flush();
    drop(w);
    if let Err(e) = r {
        if e.kind() != std::io::ErrorKind::Interrupted {
            conns.remove(id);
        }
        unsafe { DeleteFileW(long_path(dst).as_ptr()) };
        return Err(e.to_string());
    }
    flushed.map_err(|e| e.to_string())
}
fn upload(job: &Job, conns: &mut HashMap<String, FtpConn>, id: &str, src: &str, dst: &str, weight: f64) -> Result<(), String> {
    let mut file = open_read(src).map_err(|e| e.to_string())?;
    let c = get_conn(conns, id)?;
    let mut acc = 0f64;
    let r = c.stor(dst, &mut |buf| {
        if !job.go() {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, tr!("Cancelled")));
        }
        let n = file.read(buf)?;
        acc += n as f64 * weight;
        let whole = acc as u64;
        if whole > 0 {
            job.done_bytes.fetch_add(whole, Relaxed);
            acc -= whole as f64;
        }
        Ok(n)
    });
    if let Err(e) = r {
        if e.kind() != std::io::ErrorKind::Interrupted {
            conns.remove(id);
        }
        return Err(e.to_string());
    }
    Ok(())
}

/// One file of the clipboard to a local path; nothing is left behind when it fails.
fn from_clipboard(job: &Job, clip: &mut Option<crate::clipfiles::Source>, index: u32, path: &str, dst: &str) -> Result<(), String> {
    if clip.is_none() {
        *clip = Some(crate::clipfiles::Source::open()?);
    }
    let mut file = open_write(dst).map_err(|e| e.to_string())?;
    let r = clip.as_ref().unwrap().read(index, path, &mut file, &mut |n| {
        job.done_bytes.fetch_add(n, Relaxed);
        job.go()
    });
    drop(file);
    if r.is_err() {
        unsafe { DeleteFileW(long_path(dst).as_ptr()) };
    }
    r
}

fn from_archive(job: &Job, file: &str, inner: &str, dst: &str) -> Result<(), String> {
    crate::archive::save(file, inner, dst, &mut |n| {
        job.done_bytes.fetch_add(n, Relaxed);
        job.go()
    })
}

fn copy_whole(job: &Job, f: &FTask, conns: &mut HashMap<String, FtpConn>, clip: &mut Option<crate::clipfiles::Source>) -> Result<(), String> {
    match (&f.src, &f.dst) {
        (Ep::Local(s), Ep::Local(d)) => unsafe {
            if f.replace {
                SetFileAttributesW(long_path(d).as_ptr(), FILE_ATTRIBUTE_NORMAL);
            }
            let mut ctx = CopyCtx { job, last: 0 };
            let flags = COPY_FILE_ALLOW_DECRYPTED_DESTINATION | if f.size > 256 * 1024 * 1024 { COPY_FILE_NO_BUFFERING } else { 0 }
                | if f.replace { 0 } else { COPY_FILE_FAIL_IF_EXISTS };
            let ok = CopyFileExW(long_path(s).as_ptr(), long_path(d).as_ptr(), Some(copy_progress), &mut ctx as *mut CopyCtx as *mut c_void, std::ptr::null_mut(), flags);
            if ok == 0 {
                let e = GetLastError();
                job.done_bytes.fetch_sub(ctx.last.min(job.done_bytes.load(Relaxed)), Relaxed);
                if e == ERROR_REQUEST_ABORTED {
                    DeleteFileW(long_path(d).as_ptr());
                    return Err(tr!("Cancelled").into());
                }
                return Err(error_text(e));
            }
            if f.size > ctx.last {
                job.done_bytes.fetch_add(f.size - ctx.last, Relaxed);
            }
            Ok(())
        },
        (Ep::Ftp(id, s), Ep::Local(d)) => {
            download(job, conns, id, s, d, 1.0)?;
            set_local_mtime(d, f.mtime);
            Ok(())
        }
        (Ep::Local(s), Ep::Ftp(id, d)) => upload(job, conns, id, s, d, 1.0),
        (Ep::Ftp(a, s), Ep::Ftp(b, d)) => {
            // Relay through a temporary file.
            let tmp = join_path(&temp_dir(), &format!("rusty-explorer-{}-{}.tmp", job.id, now_filetime()));
            let r = download(job, conns, a, s, &tmp, 0.5).and_then(|_| upload(job, conns, b, &tmp, d, 0.5));
            unsafe { DeleteFileW(long_path(&tmp).as_ptr()) };
            r
        }
        (Ep::Clip(i, s), Ep::Local(d)) => {
            if f.replace {
                unsafe { SetFileAttributesW(long_path(d).as_ptr(), FILE_ATTRIBUTE_NORMAL) };
            }
            from_clipboard(job, clip, *i, s, d)?;
            if f.mtime != 0 {
                set_local_mtime(d, f.mtime);
            }
            Ok(())
        }
        (Ep::Clip(i, s), Ep::Ftp(id, d)) => {
            let tmp = join_path(&temp_dir(), &format!("rusty-explorer-{}-{}.tmp", job.id, now_filetime()));
            from_clipboard(job, clip, *i, s, &tmp)?;
            let r = upload(job, conns, id, &tmp, d, 0.0);
            unsafe { DeleteFileW(long_path(&tmp).as_ptr()) };
            r
        }
        (Ep::Archive(z, s), Ep::Local(d)) => {
            if f.replace {
                unsafe { SetFileAttributesW(long_path(d).as_ptr(), FILE_ATTRIBUTE_NORMAL) };
            }
            from_archive(job, z, s, d)
        }
        (Ep::Archive(z, s), Ep::Ftp(id, d)) => {
            let tmp = join_path(&temp_dir(), &format!("rusty-explorer-{}-{:?}-{}.tmp", job.id, std::thread::current().id(), now_filetime()));
            from_archive(job, z, s, &tmp)?;
            let r = upload(job, conns, id, &tmp, d, 0.0);
            unsafe { DeleteFileW(long_path(&tmp).as_ptr()) };
            r
        }
        (_, Ep::Archive(..)) => Err(tr!("Files inside an archive can't be changed here. Extract them first.").into()),
        (_, Ep::Clip(..)) => Err(tr!("The clipboard is not a folder.").into()),
    }
}

// ------------------------------------------------------------------ delete
/// Permanently delete sources (multithreaded). `moved`: this is the end of a move, which only
/// deletes the files that were copied. What was skipped, or appeared meanwhile, stays, and so do
/// the folders it is in.
fn run_delete(job: &Job, sources: &[Ep], moved: Option<&Plan>) {
    let own = moved.is_none();
    let mut files: Vec<Ep> = Vec::new();
    let mut dirs: Vec<Ep> = Vec::new();
    let mut conn: Option<(String, FtpConn)> = None;
    for s in sources {
        if !job.go() {
            return;
        }
        match s {
            Ep::Local(p) => {
                let a = unsafe { GetFileAttributesW(long_path(p).as_ptr()) };
                if a == INVALID_FILE_ATTRIBUTES {
                    continue;
                }
                if a & FILE_ATTRIBUTE_DIRECTORY == 0 {
                    files.push(s.clone());
                    continue;
                }
                dirs.push(s.clone());
                if a & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    continue;
                }
                let mut stack = vec![p.clone()];
                while let Some(d) = stack.pop() {
                    if own {
                        job.set_current(&d);
                    }
                    let _ = vfs::for_each_entry(&d, |fd| {
                        let name = from_wz(&fd.cFileName);
                        if name == "." || name == ".." {
                            return true;
                        }
                        let full = join_path(&d, &name);
                        if fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                            dirs.push(Ep::Local(full.clone()));
                            if fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                                stack.push(full);
                            }
                        } else {
                            files.push(Ep::Local(full));
                        }
                        true
                    });
                }
            }
            Ep::Ftp(id, p) => {
                let Ok(c) = ftp_conn_for(&mut conn, id) else { continue };
                let parent = ftp::parent(p).unwrap_or("/".into());
                let name = ftp::name_of(p);
                let is_dir = c.list(&parent).ok().and_then(|l| l.into_iter().find(|e| e.name == name)).map(|e| e.is_dir).unwrap_or(false);
                if !is_dir {
                    files.push(s.clone());
                    continue;
                }
                dirs.push(s.clone());
                let mut stack = vec![p.clone()];
                while let Some(d) = stack.pop() {
                    if let Ok(list) = c.list(&d) {
                        for e in list {
                            let full = ftp::join(&d, &e.name);
                            if e.is_dir {
                                dirs.push(Ep::Ftp(id.clone(), full.clone()));
                                stack.push(full);
                            } else {
                                files.push(Ep::Ftp(id.clone(), full));
                            }
                        }
                    }
                }
            }
            Ep::Clip(..) | Ep::Archive(..) => {}
        }
    }
    if let Some((id, c)) = conn {
        ftp::give_back(&id, c);
    }
    if let Some(plan) = moved {
        let copied: std::collections::HashSet<String> = plan.files.iter().map(|f| f.src.key()).collect();
        let id = |e: &Ep| e.key().trim_end_matches(['\\', '/']).to_lowercase();
        let mut stay = std::collections::HashSet::new();
        for f in files.iter().filter(|f| !copied.contains(&f.key())).chain(&plan.links) {
            let mut up = Some(f.clone());
            while let Some(e) = up {
                if !stay.insert(id(&e)) {
                    break; // the folders above it are in there
                }
                up = e.parent();
            }
        }
        files.retain(|f| copied.contains(&f.key()));
        dirs.retain(|d| !stay.contains(&id(d)));
    }
    if own {
        job.total_files.store((files.len() + dirs.len()) as u64, Relaxed);
        job.phase.store(RUNNING, Relaxed);
    }
    let next = AtomicUsize::new(0);
    let files_ref = &files;
    crew(job, &|| files_ref.len().saturating_sub(next.load(Relaxed)), &|n| {
                let mut conns: HashMap<String, FtpConn> = HashMap::new();
                while job.wanted(n) {
                    let k = next.fetch_add(1, Relaxed);
                    if k >= files_ref.len() || !job.go() {
                        break;
                    }
                    let r = match &files_ref[k] {
                        Ep::Local(p) => unsafe {
                            let w = long_path(p);
                            if DeleteFileW(w.as_ptr()) == 0 {
                                SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_NORMAL);
                                if DeleteFileW(w.as_ptr()) == 0 {
                                    Err(last_error())
                                } else {
                                    Ok(())
                                }
                            } else {
                                Ok(())
                            }
                        },
                        Ep::Ftp(id, p) => get_conn(&mut conns, id).and_then(|c| c.delete(p).map_err(|e| e.to_string())),
                        Ep::Clip(..) | Ep::Archive(..) => Ok(()),
                    };
                    if let Err(e) = r {
                        job.err(format!("{}: {e}", display_ep(&files_ref[k])));
                    }
                    if own {
                        job.done_files.fetch_add(1, Relaxed);
                    }
                }
                for (id, c) in conns {
                    ftp::give_back(&id, c);
                }
    });
    // Directories: deepest first.
    dirs.sort_by_key(|d| std::cmp::Reverse(display_ep(d).matches(['\\', '/']).count()));
    let mut conns: HashMap<String, FtpConn> = HashMap::new();
    for d in &dirs {
        if !job.go() {
            break;
        }
        let r = match d {
            Ep::Local(p) => unsafe {
                let w = long_path(p);
                SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_NORMAL | FILE_ATTRIBUTE_DIRECTORY);
                if RemoveDirectoryW(w.as_ptr()) == 0 {
                    Err(last_error())
                } else {
                    Ok(())
                }
            },
            Ep::Ftp(id, p) => get_conn(&mut conns, id).and_then(|c| c.rmdir(p).map_err(|e| e.to_string())),
            Ep::Clip(..) | Ep::Archive(..) => Ok(()),
        };
        if let Err(e) = r {
            job.err(format!("{}: {e}", display_ep(d)));
        }
        if own {
            job.done_files.fetch_add(1, Relaxed);
        }
    }
    for (id, c) in conns {
        ftp::give_back(&id, c);
    }
}

/// Send local files to the Recycle Bin (runs in the background).
pub fn recycle(paths: Vec<String>, hwnd: HWND) {
    if let Some(p) = paths.iter().find(|p| is_protected(p)) {
        return crate::dialogs::error(hwnd, &refusal(p));
    }
    let hold = crate::undo::hold();
    std::thread::spawn(move || {
        let _hold = hold;
        com_init();
        crate::recycle::delete(paths.clone(), hwnd);
        let mut parents: Vec<String> = paths.iter().filter_map(|p| parent_path(p)).collect();
        parents.dedup();
        for p in parents {
            crate::app::location_changed(&p);
        }
        crate::app::location_changed("shell:recycle");
    });
}
