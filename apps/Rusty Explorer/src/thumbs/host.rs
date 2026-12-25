//! `--thumb-host`: the helper process that makes the thumbnails, and the way to it.
//!
//! A damaged file can crash the code that reads it (Windows' codecs, or the thumbnail handler
//! another program installed). In here that costs one thumbnail, not the desktop. It ends with
//! the process that started it, or once there has been nothing to do for a while.
//!
//! Finished thumbnails are kept in `%LOCALAPPDATA%\RustyExplorer\thumbs`, so a folder opens at
//! once the next time.
//!
//! Requests on stdin: id, box size, modification time, file size, length of the path, path.
//! Answers on stdout: id, 1 (made) or 0, transparency, width, height, pixels.
use super::make::{self, Kind};
use super::{Key, Thumb};
use crate::sys::*;
use crate::util::*;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Threads that make thumbnails, and requests under way at the same time.
pub fn threads() -> usize {
    (std::thread::available_parallelism().map_or(4, |n| n.get()) / 2).clamp(2, 8)
}

// ------------------------------------------------------------------ this end
struct Host {
    input: Mutex<ChildStdin>,
    link: Arc<Link>,
}
struct Link {
    child: Mutex<Child>,
    waiting: Mutex<HashMap<u32, Sender<Option<Thumb>>>>,
    gone: AtomicBool,
}
static HOST: Mutex<Option<Arc<Host>>> = Mutex::new(None);
/// Held to write by a request that has the helper for itself.
static ALONE: RwLock<()> = RwLock::new(());

fn start() -> Option<Arc<Host>> {
    let mut c = Command::new(exe_path());
    // no console window
    c.arg("--thumb-host").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000);
    let mut child = c.spawn().ok()?;
    let input = Mutex::new(child.stdin.take()?);
    let mut out = std::io::BufReader::with_capacity(1 << 18, child.stdout.take()?);
    let link = Arc::new(Link { child: Mutex::new(child), waiting: Mutex::default(), gone: AtomicBool::new(false) });
    let l = link.clone();
    std::thread::spawn(move || {
        while let Ok((id, t)) = answer(&mut out) {
            if let Some(tx) = lk(&l.waiting).remove(&id) {
                let _ = tx.send(t);
            }
        }
        l.gone.store(true, Ordering::SeqCst);
        // whoever still waits learns that nothing will come
        lk(&l.waiting).clear();
        let mut c = lk(&l.child);
        let _ = c.kill();
        let _ = c.wait();
    });
    Some(Arc::new(Host { input, link }))
}

fn num<const N: usize>(r: &mut impl Read) -> std::io::Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn answer(r: &mut impl Read) -> std::io::Result<(u32, Option<Thumb>)> {
    let id = u32::from_le_bytes(num(r)?);
    let [made, alpha] = num(r)?;
    if made == 0 {
        return Ok((id, None));
    }
    let (w, h) = (i32::from_le_bytes(num(r)?), i32::from_le_bytes(num(r)?));
    if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut b = vec![0u8; w as usize * h as usize * 4];
    r.read_exact(&mut b)?;
    let px = b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Ok((id, Some(Thumb { w, h, px, alpha: alpha != 0 })))
}

enum Out {
    Done(Option<Thumb>),
    /// The helper ended, or took too long and was ended.
    Lost,
    /// It doesn't start.
    NoHelper,
}

fn ask(key: &Key, path: &str) -> Out {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let host = {
        let mut h = lk(&HOST);
        if h.as_ref().is_none_or(|h| h.link.gone.load(Ordering::SeqCst)) {
            *h = start();
        }
        match &*h {
            Some(h) => h.clone(),
            None => return Out::NoHelper,
        }
    };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = channel();
    lk(&host.link.waiting).insert(id, tx);
    let mut m = Vec::with_capacity(path.len() + 28);
    m.extend(id.to_le_bytes());
    m.extend(key.px.to_le_bytes());
    m.extend(key.mtime.to_le_bytes());
    m.extend(key.size.to_le_bytes());
    m.extend((path.len() as u32).to_le_bytes());
    m.extend(path.as_bytes());
    let sent = { let mut i = lk(&host.input); i.write_all(&m).and_then(|_| i.flush()).is_ok() };
    // it may have ended before the request was on the list it cleared
    if !sent || host.link.gone.load(Ordering::SeqCst) {
        lk(&host.link.waiting).remove(&id);
        return Out::Lost;
    }
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(t) => Out::Done(t),
        Err(_) => {
            let _ = lk(&host.link.child).kill();
            Out::Lost
        }
    }
}

/// The thumbnail of a file, made in the helper. Blocks: worker threads only.
pub fn get(key: &Key, path: &str) -> Option<Thumb> {
    let first = {
        let _together = ALONE.read().unwrap_or_else(|e| e.into_inner());
        ask(key, path)
    };
    let last = match first {
        // it took others with it, or they took this one: once more, alone
        Out::Lost => {
            let _alone = ALONE.write().unwrap_or_else(|e| e.into_inner());
            ask(key, path)
        }
        o => o,
    };
    match last {
        Out::Done(t) => t,
        Out::Lost => {
            warn!("reading {path} for its thumbnail ended the helper: it keeps its icon");
            None
        }
        Out::NoHelper => super::extract(path, key.px),
    }
}

/// Let the helper go (nothing has been asked for a while).
pub fn rest() {
    lk(&HOST).take();
}

// ------------------------------------------------------------------ the helper
struct Request {
    id: u32,
    key: Key,
    path: String,
}

fn request(r: &mut impl Read) -> std::io::Result<Request> {
    let id = u32::from_le_bytes(num(r)?);
    let px = i32::from_le_bytes(num(r)?);
    let (mtime, size) = (u64::from_le_bytes(num(r)?), u64::from_le_bytes(num(r)?));
    let len = u32::from_le_bytes(num(r)?);
    if len > 1 << 18 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut b = vec![0; len as usize];
    r.read_exact(&mut b)?;
    let path = String::from_utf8_lossy(&b).into_owned();
    Ok(Request { id, key: Key::new(&path, mtime, size, px), path })
}

fn reply(id: u32, t: Option<&Thumb>) {
    let mut m = Vec::with_capacity(16 + t.map_or(0, |t| t.px.len() * 4));
    m.extend(id.to_le_bytes());
    m.extend([t.is_some() as u8, t.is_some_and(|t| t.alpha) as u8]);
    if let Some(t) = t {
        m.extend(t.w.to_le_bytes());
        m.extend(t.h.to_le_bytes());
        t.px.iter().for_each(|p| m.extend(p.to_le_bytes()));
    }
    let sent = lk(&OUTPUT).as_mut().is_some_and(|o| o.write_all(&m).is_ok());
    if !sent {
        std::process::exit(0);
    }
}

static OUTPUT: Mutex<Option<File>> = Mutex::new(None);
#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(which: u32) -> HANDLE;
    fn SetStdHandle(which: u32, h: HANDLE) -> BOOL;
}
/// Take the standard input (-10) or output (-11) away from everything else in the process. A
/// DLL's C runtime looks at them when it loads, and would wait until our read of the input ends;
/// and some codecs print.
fn own(which: i32) -> Option<File> {
    unsafe {
        let h = GetStdHandle(which as u32);
        SetStdHandle(which as u32, 0);
        (h != 0 && h != -1).then(|| File::from_raw_handle(h as _))
    }
}

pub fn run() {
    // a crash in here is expected and handled by the other end: no message box about it
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | 0x0002 /*SEM_NOGPFAULTERRORBOX*/ | SEM_NOOPENFILEERRORBOX) };
    let Some(input) = own(-10) else { return };
    *lk(&OUTPUT) = own(-11);
    let (tx, rx) = channel::<Request>();
    let (later_tx, later_rx) = channel::<Request>();
    let (rx, later_rx) = (Arc::new(Mutex::new(rx)), Arc::new(Mutex::new(later_rx)));
    fn next(rx: &Mutex<Receiver<Request>>) -> Option<Request> {
        lk(rx).recv().ok()
    }
    for _ in 0..threads() {
        let (rx, later) = (rx.clone(), later_tx.clone());
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
            while let Some(r) = next(&rx) {
                match make::kind(&ext_of(file_name(&r.path))).and_then(|k| ours(&r, k)) {
                    Some((t, slow)) => {
                        reply(r.id, Some(&t));
                        if slow {
                            store(&dir(), &r.key, &t);
                        }
                    }
                    None => drop(later.send(r)),
                }
            }
        });
    }
    // what is not for us, or didn't work: Windows and the handlers installed in it, which want
    // a single-threaded apartment
    for _ in 0..4 {
        let rx = later_rx.clone();
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            while let Some(r) = next(&rx) {
                reply(r.id, super::extract(&r.path, r.key.px).as_ref());
            }
        });
    }
    std::thread::spawn(|| tidy(&dir(), 300 << 20));
    let mut input = std::io::BufReader::new(input);
    while let Ok(r) = request(&mut input) {
        let _ = tx.send(r);
    }
    std::process::exit(0);
}

/// From the disk or made now, and whether it took long enough to be worth keeping.
fn ours(r: &Request, kind: Kind) -> Option<(Thumb, bool)> {
    if let Some(t) = load(&dir(), &r.key) {
        return Some((t, false));
    }
    let t0 = Instant::now();
    let t = std::panic::catch_unwind(|| make::make(&r.path, kind, r.key.px)).ok().flatten()?;
    Some((t, t0.elapsed() >= Duration::from_millis(4)))
}

// ------------------------------------------------------------------ kept on the disk
pub fn dir() -> String {
    std::env::var("RE_THUMBS_DIR").unwrap_or_else(|_| format!("{}\\RustyExplorer\\thumbs", std::env::var("LOCALAPPDATA").unwrap_or_else(|_| temp_dir()).trim_end_matches('\\')))
}
/// The file's name says all that a thumbnail depends on, and nothing about the file.
fn name(k: &Key) -> String {
    let fnv = |seed: u64| {
        let all = [k.path.as_bytes(), &k.mtime.to_le_bytes(), &k.size.to_le_bytes(), &k.px.to_le_bytes(), b"1"];
        all.iter().flat_map(|b| b.iter()).fold(seed, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
    };
    format!("{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x9e37_79b9_7f4a_7c15))
}

pub fn load(dir: &str, k: &Key) -> Option<Thumb> {
    let base = format!("{dir}\\{}", name(k));
    ["jpg", "png"].iter().map(|e| format!("{base}.{e}")).find(|p| path_exists(p)).and_then(|p| make::picture(&p, k.px))
}
pub fn store(dir: &str, k: &Key, t: &Thumb) {
    let _ = std::fs::create_dir_all(dir);
    let mut b = Vec::with_capacity(t.px.len() * 4);
    for p in &t.px {
        let a = p >> 24;
        // files keep colors apart from transparency
        let c = |v: u32| if a == 0 { 0 } else { ((v & 255) * 255 / a).min(255) as u8 };
        b.extend([c(*p), c(p >> 8), c(p >> 16), a as u8]);
    }
    let file = format!("{dir}\\{}.{}", name(k), if t.alpha { "png" } else { "jpg" });
    if let Err(e) = crate::capture::media::save_picture(&file, t.w as u32, t.h as u32, &b) {
        debug!("a thumbnail wasn't kept: {e}");
    }
}
/// Over `max` bytes, the oldest go until a third is free.
pub fn tidy(dir: &str, max: u64) {
    let Ok(d) = std::fs::read_dir(dir) else { return };
    let mut all: Vec<_> = d.flatten().filter_map(|e| Some((e.metadata().ok()?, e.path()))).filter(|(m, _)| m.is_file()).filter_map(|(m, p)| Some((m.modified().ok()?, m.len(), p))).collect();
    let mut sum: u64 = all.iter().map(|x| x.1).sum();
    if sum <= max {
        return;
    }
    all.sort();
    for (_, len, p) in all {
        if sum <= max / 3 * 2 {
            break;
        }
        if std::fs::remove_file(p).is_ok() {
            sum -= len;
        }
    }
}

// ------------------------------------------------------------------ for developers
/// `--thumb-shot <folder> <out.png> [box] [old]`: the thumbnails of a folder on one sheet, and
/// how long they took. `old`: only by the handlers installed in Windows.
pub fn shot(folder: &str, out: &str, px: i32, old: bool) {
    let mut files: Vec<(Key, String)> = vec![];
    for e in std::fs::read_dir(folder.replace('/', "\\")).into_iter().flatten().flatten() {
        let (Ok(m), p) = (e.metadata(), e.path().to_string_lossy().into_owned()) else { continue };
        if m.is_file() && super::ext_supported(&ext_of(file_name(&p))) {
            use std::os::windows::fs::MetadataExt;
            files.push((Key::new(&p, m.last_write_time(), m.len(), px), p));
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    let (at, done) = (AtomicU32::new(0), Mutex::new(vec![]));
    let t0 = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..if old { 4 } else { threads() } {
            s.spawn(|| {
                unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
                while let Some((k, p)) = files.get(at.fetch_add(1, Ordering::Relaxed) as usize) {
                    let t1 = Instant::now();
                    let t = if old { super::extract(p, px) } else { get(k, p) };
                    lk(&done).push((p.clone(), t1.elapsed().as_secs_f64() * 1000.0, t));
                }
            });
        }
    });
    let all = t0.elapsed().as_secs_f64() * 1000.0;
    let mut done = done.into_inner().unwrap();
    done.sort_by(|a, b| a.0.cmp(&b.0));
    let cols = 6;
    let (w, h) = (cols * (px + 8), ((done.len() as i32 + cols - 1) / cols).max(1) * (px + 8));
    let mut sheet = [128u8, 128, 128, 255].repeat((w * h) as usize);
    for (i, (p, ms, t)) in done.iter().enumerate() {
        println!("{ms:8.1} ms  {:>9}  {}", t.as_ref().map_or("none".into(), |t| format!("{}x{}", t.w, t.h)), file_name(p));
        let (x0, y0) = (i as i32 % cols * (px + 8) + 4, i as i32 / cols * (px + 8) + 4);
        if let Some(t) = t.as_ref().filter(|t| t.w <= px && t.h <= px) {
            for (n, c) in t.px.iter().enumerate() {
                let o = (((y0 + n as i32 / t.w) * w + x0 + n as i32 % t.w) * 4) as usize;
                let a = 255 - (c >> 24);
                (0..3).for_each(|k| sheet[o + k] = ((c >> (k * 8) & 255) + 128 * a / 255).min(255) as u8);
            }
        }
    }
    println!("{all:8.1} ms  in all, {} files, {} without", done.len(), done.iter().filter(|d| d.2.is_none()).count());
    if let Err(e) = crate::capture::media::save_picture(out, w as u32, h as u32, &sheet) {
        println!("{e}");
    }
}
