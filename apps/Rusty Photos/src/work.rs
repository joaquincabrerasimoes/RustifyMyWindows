//! The threads behind the window: decoding pictures for the viewer, thumbnails, animations. They
//! answer with events, which the window takes from a queue when it is told that there are some.

use crate::call;
use crate::com::*;
use crate::files::{self, Item};
use crate::gui::{wz, PostMessageW, HWND, WM_APP};
use crate::pic::{over, Mips, Pic};
use crate::wic::{File, Info, Wic, VIEW_PIXELS};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// There are events in the queue.
pub const WM_EVENTS: u32 = WM_APP + 1;

pub enum Event {
    /// The library's files (of a numbered scan), and why a folder couldn't be read.
    Library(u64, Vec<Item>, Option<String>),
    /// Dates read from the photos: (position in the list, date). The bool: no more to come.
    Dates(u64, Vec<(usize, i64)>, bool),
    /// Something changed in the library's folders.
    Changed,
    Thumb(PathBuf, i64, u32, Option<Pic>),
    /// A picture for the viewer, at its full size or for the screen.
    Loaded(PathBuf, bool, Result<Loaded, Error>),
    /// A new picture of an animation or video is ready.
    Frame,
    Info(PathBuf, Result<Info, Error>),
    /// The files that are gone, and an error.
    Deleted(Vec<PathBuf>, Option<String>),
    /// An edited picture was written, and whether its camera information was kept.
    Saved(Result<(PathBuf, bool), String>),
    /// A JPEG was turned in its file.
    Turned(PathBuf, Result<(), String>),
    Message(String),
    /// Data for the clipboard, and what to say once it is there.
    Copy(Vec<(u32, Vec<u8>)>, String),
}

#[derive(Clone)]
pub struct Loaded {
    pub mips: Mips,
    pub animated: bool,
}

#[derive(Clone)]
pub struct Post {
    pub tx: Sender<Event>,
    pub hwnd: HWND,
}

impl Post {
    pub fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        if self.hwnd != 0 {
            unsafe { PostMessageW(self.hwnd, WM_EVENTS, 0, 0) };
        }
    }
}

// ---- a queue whose waiting part is replaced as the user moves on ----

struct Queue<J> {
    state: Mutex<(Vec<J>, HashSet<J>)>,
    wake: Condvar,
}

impl<J: Clone + Eq + std::hash::Hash + Send + 'static> Queue<J> {
    fn empty() -> Arc<Queue<J>> {
        Arc::new(Queue { state: Mutex::new((vec![], HashSet::new())), wake: Condvar::new() })
    }

    fn start(threads: usize, name: &str, work: impl Fn(&Wic, J) + Send + Sync + 'static, failed: impl Fn(J, Error) + Send + Sync + 'static) -> Arc<Queue<J>> {
        let q = Queue::empty();
        let (work, failed) = (Arc::new(work), Arc::new(failed));
        for _ in 0..threads {
            let (q, work, failed) = (q.clone(), work.clone(), failed.clone());
            let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
                let wic = Wic::new();
                loop {
                    let mut s = q.state.lock().unwrap();
                    let job: J = loop {
                        match s.0.pop() {
                            Some(j) => break j,
                            None => s = q.wake.wait(s).unwrap(),
                        }
                    };
                    s.1.insert(job.clone());
                    drop(s);
                    match &wic {
                        Ok(w) => work(w, job.clone()),
                        Err(e) => failed(job.clone(), e.clone()),
                    }
                    q.state.lock().unwrap().1.remove(&job);
                }
            });
        }
        q
    }

    /// What is wanted now, the most urgent first. Jobs that wait and aren't wanted are dropped.
    fn want(&self, mut jobs: Vec<J>) {
        jobs.reverse();
        let mut s = self.state.lock().unwrap();
        jobs.retain(|j| !s.1.contains(j));
        s.0 = jobs;
        drop(s);
        self.wake.notify_all();
    }
}

// ---- pictures for the viewer ----

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Job {
    pub path: PathBuf,
    /// The longer side to decode for; 0 = the full size.
    pub side: u32,
}

pub struct Loader(Arc<Queue<Job>>);

impl Loader {
    /// Without a sender nothing is decoded yet.
    pub fn new(post: Option<Post>) -> Loader {
        let Some(post) = post else { return Loader(Queue::empty()) };
        let p2 = post.clone();
        Loader(Queue::start(2, "loader", move |w, j: Job| post.send(Event::Loaded(j.path.clone(), j.side == 0, load(w, &j))), move |j, e| p2.send(Event::Loaded(j.path, j.side == 0, Err(e)))))
    }
    pub fn want(&self, jobs: Vec<Job>) {
        self.0.want(jobs);
    }
}

fn load(w: &Wic, j: &Job) -> Result<Loaded, Error> {
    let d = w.read(&j.path, j.side, false, VIEW_PIXELS)?;
    let animated = d.frames > 1 && files::extension(&j.path) == "gif";
    Ok(Loaded { mips: Mips::new(d.pic, d.full)?, animated })
}

pub fn read_info(post: Post, path: PathBuf) {
    std::thread::spawn(move || {
        let r = Wic::new().and_then(|w| w.info(&path));
        post.send(Event::Info(path, r));
    });
}

// ---- thumbnails ----

/// Thumbnails are kept up to this much memory.
const CACHE_BYTES: usize = 200 << 20;

type ThumbJob = (PathBuf, i64, u32, bool);

struct Slot {
    modified: i64,
    side: u32,
    /// None: it can't be read.
    pic: Option<Arc<Pic>>,
    used: u64,
}

pub enum Thumb {
    Ready(Arc<Pic>),
    Waiting,
    Failed,
}

/// Square thumbnails of the files that were on the screen lately.
pub struct Thumbs {
    queue: Arc<Queue<ThumbJob>>,
    cache: HashMap<PathBuf, Slot>,
    bytes: usize,
    clock: u64,
    wanted: Vec<ThumbJob>,
}

impl Thumbs {
    pub fn new(post: Option<Post>) -> Thumbs {
        let queue = post.map_or_else(Queue::empty, Thumbs::threads);
        Thumbs { queue, cache: HashMap::new(), bytes: 0, clock: 0, wanted: vec![] }
    }

    fn threads(post: Post) -> Arc<Queue<ThumbJob>> {
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 6);
        let p2 = post.clone();
        Queue::start(threads, "thumbnails", move |w, j: ThumbJob| post.send(Event::Thumb(j.0.clone(), j.1, j.2, thumbnail(w, &j))), move |j, _| p2.send(Event::Thumb(j.0, j.1, j.2, None)))
    }

    /// The thumbnail of a file on the screen; it is asked for if it isn't there.
    pub fn get(&mut self, i: &Item, side: u32) -> Thumb {
        if i.online_only {
            return Thumb::Failed;
        }
        self.clock += 1;
        let old = self.cache.get_mut(&i.path);
        let fresh = old.as_ref().is_some_and(|s| s.modified == i.modified && (s.side >= side || s.pic.is_none()));
        if !fresh {
            self.wanted.push((i.path.clone(), i.modified, side, i.video));
        }
        match old {
            Some(s) => {
                s.used = self.clock;
                match &s.pic {
                    Some(p) => Thumb::Ready(p.clone()),
                    None if fresh => Thumb::Failed,
                    None => Thumb::Waiting,
                }
            }
            None => Thumb::Waiting,
        }
    }

    /// Everything on the screen was asked for: this is what the threads should do next.
    pub fn asked(&mut self) {
        self.queue.want(std::mem::take(&mut self.wanted));
    }

    pub fn put(&mut self, path: PathBuf, modified: i64, side: u32, pic: Option<Pic>) {
        self.clock += 1;
        let size = |s: &Slot| s.pic.as_ref().map_or(0, |p| p.px.len() * 4) + 200;
        let slot = Slot { modified, side, pic: pic.map(Arc::new), used: self.clock };
        self.bytes += size(&slot);
        if let Some(old) = self.cache.insert(path, slot) {
            self.bytes -= size(&old);
        }
        if self.bytes > CACHE_BYTES {
            // down to three quarters at once, so this doesn't happen for each new one
            let mut by_age: Vec<(u64, PathBuf)> = self.cache.iter().map(|(p, s)| (s.used, p.clone())).collect();
            by_age.sort();
            for (_, p) in by_age {
                if self.bytes < CACHE_BYTES * 3 / 4 {
                    break;
                }
                if let Some(s) = self.cache.remove(&p) {
                    self.bytes -= size(&s);
                }
            }
        }
    }

    pub fn forget(&mut self, path: &Path) {
        if let Some(s) = self.cache.remove(path) {
            self.bytes -= s.pic.as_ref().map_or(0, |p| p.px.len() * 4) + 200;
        }
    }
}

fn thumbnail(w: &Wic, (path, _, side, video): &ThumbJob) -> Option<Pic> {
    let pic = if *video { shell_thumbnail(path, *side)? } else { w.read(path, *side, true, VIEW_PIXELS).ok()?.pic };
    pic.square(*side).ok()
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHCreateItemFromParsingName(name: *const u16, ctx: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn GetDIBits(dc: isize, bmp: isize, start: u32, lines: u32, bits: *mut c_void, info: *mut BitmapInfo, usage: u32) -> i32;
    fn CreateCompatibleDC(dc: isize) -> isize;
    fn DeleteDC(dc: isize) -> i32;
    fn DeleteObject(h: isize) -> i32;
}

/// BITMAPINFOHEADER, with room for the masks GetDIBits may add.
#[repr(C)]
#[derive(Default)]
struct BitmapInfo {
    size: u32,
    w: i32,
    h: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    image: u32,
    ppm: [i32; 2],
    colors: [u32; 2],
    masks: [u32; 4],
}

/// The thumbnail Windows makes for a video.
fn shell_thumbnail(path: &Path, side: u32) -> Option<Pic> {
    const IID_IMAGE_FACTORY: Guid = Guid(0xBCC18B79, 0xBA16, 0x442F, [0x80, 0xC4, 0x8A, 0x59, 0xC3, 0x0C, 0x46, 0x3B]);
    unsafe {
        let item = create("", |p| SHCreateItemFromParsingName(wz(&path.to_string_lossy()).as_ptr(), std::ptr::null_mut(), &IID_IMAGE_FACTORY, p)).ok()?;
        // SIZE is passed by value: 8 bytes in one register. The box is wide enough for 16:9.
        let n = side as u64 * 2;
        let mut hbm = 0isize;
        // SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY
        if call!(item, 3, n << 32 | n => u64, 1 | 8 => u32, &mut hbm => *mut isize) < 0 || hbm == 0 {
            return None;
        }
        let dc = CreateCompatibleDC(0);
        // the first call only tells the size
        let mut info = BitmapInfo { size: 40, ..BitmapInfo::default() };
        let mut out = None;
        if GetDIBits(dc, hbm, 0, 0, std::ptr::null_mut(), &mut info, 0) != 0 {
            let (w, h) = (info.w.max(0), info.h.abs());
            if let Ok(mut pic) = Pic::new(w as u32, h as u32) {
                // top-down, 32 bits
                let mut info = BitmapInfo { size: 40, w, h: -h, planes: 1, bits: 32, ..BitmapInfo::default() };
                if w > 0 && h > 0 && GetDIBits(dc, hbm, 0, h as u32, pic.px.as_mut_ptr() as *mut c_void, &mut info, 0) != 0 {
                    pic.px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
                    out = Some(pic);
                }
            }
        }
        DeleteDC(dc);
        DeleteObject(hbm);
        out
    }
}

// ---- animations ----

/// A picture that changes by itself. It stops when dropped.
pub struct Playing {
    pub frame: Arc<Mutex<Option<Arc<Pic>>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Play a GIF: one frame at a time is in memory, however long it is.
pub fn play_gif(post: Post, path: PathBuf) -> Playing {
    let p = Playing { frame: Arc::default(), stop: Arc::default() };
    let (frame, stop) = (p.frame.clone(), p.stop.clone());
    std::thread::spawn(move || {
        let _ = gif_loop(&path, &stop, |pic| {
            *frame.lock().unwrap() = Some(pic);
            post.send(Event::Frame);
        });
    });
    p
}

fn gif_loop(path: &Path, stop: &AtomicBool, mut show: impl FnMut(Arc<Pic>)) -> Result<(), Error> {
    let w = Wic::new()?;
    // from memory, so that the file can be deleted or replaced while it plays
    let f = w.open_copy(path)?;
    let mut size = w.gif_size(&f)?;
    if size.0 == 0 || size.1 == 0 {
        let first = w.gif_frame(&f, 0)?;
        size = (first.pic.w, first.pic.h);
    }
    if size.0 as u64 * size.1 as u64 > VIEW_PIXELS {
        return Err(Error::new(tr!("The picture is too large.")));
    }
    let mut next = Instant::now();
    loop {
        let mut canvas = Pic::new(size.0, size.1)?;
        for i in 0..f.frames {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let delay = compose(&w, &f, i, &mut canvas, &mut show)?;
            next = (next + delay).max(Instant::now());
            while !stop.load(Ordering::Relaxed) {
                let left = next.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                std::thread::sleep(left.min(Duration::from_millis(100)));
            }
        }
    }
}

/// Draw frame i on the canvas, show it, and leave the canvas ready for the next one.
fn compose(w: &Wic, f: &File, i: u32, canvas: &mut Pic, show: &mut impl FnMut(Arc<Pic>)) -> Result<Duration, Error> {
    let g = w.gif_frame(f, i)?;
    let before = (g.disposal == 3).then(|| canvas.clone());
    let (cw, ch) = (canvas.w as usize, canvas.h as usize);
    let (x, y) = (g.x as usize, g.y as usize);
    let n = (g.pic.w as usize).min(cw.saturating_sub(x));
    let rows = (g.pic.h as usize).min(ch.saturating_sub(y));
    for r in 0..rows {
        let src = &g.pic.px[r * g.pic.w as usize..][..n];
        for (d, s) in canvas.px[(y + r) * cw + x..][..n].iter_mut().zip(src) {
            if s >> 24 != 0 {
                *d = over(*s, *d);
            }
        }
    }
    show(Arc::new(canvas.clone()));
    if let Some(b) = before {
        *canvas = b;
    } else if g.disposal == 2 {
        for r in 0..rows {
            canvas.px[(y + r) * cw + x..][..n].fill(0);
        }
    }
    // like browsers: no delay, or almost none, means a tenth of a second
    Ok(Duration::from_millis(if g.delay < 20 { 100 } else { g.delay as u64 }))
}

/// Every frame of an animation once, without waiting.
#[cfg(test)]
pub fn play_once(path: &Path, mut show: impl FnMut(Arc<Pic>)) -> Result<(), Error> {
    let w = Wic::new()?;
    let f = w.open_copy(path)?;
    let size = w.gif_size(&f)?;
    if size.0 as u64 * size.1 as u64 > VIEW_PIXELS {
        return Err(Error::new("The picture is too large."));
    }
    let mut canvas = Pic::new(size.0, size.1)?;
    for i in 0..f.frames.min(50) {
        compose(&w, &f, i, &mut canvas, &mut show)?;
    }
    Ok(())
}
