//! What Spotify tells Windows for the media keys and the lock screen, and the commands it takes from there:
//! Windows.Media.Control (Windows 10 1809 or later), called through its interfaces' tables. One thread uses all of
//! this (`init` first).
#![allow(clippy::upper_case_acronyms)]
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant, SystemTime};

type Ptr = *mut c_void;
type HRESULT = i32;

#[repr(C)]
struct GUID(u32, u16, u16, [u8; 8]);

const MANAGER: &str = "Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager";
const IID_MANAGER_STATICS: GUID = GUID(0x2050c4ee, 0x11a0, 0x57de, [0xae, 0xd7, 0xc9, 0x7c, 0x70, 0x33, 0x82, 0x45]);
const IID_ASYNC_INFO: GUID = GUID(0x36, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_STREAM: GUID = GUID(0xC, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const CLSID_WIC: GUID = GUID(0xcacaf262, 0x9370, 0x4615, [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a]);
const IID_WIC: GUID = GUID(0xec5ec8a9, 0xc395, 0x4314, [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70]);
/// 32 bits: blue, green, red, alpha.
const WIC_BGRA: GUID = GUID(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0f]);
const LARGEST: usize = 8 << 20;

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn WindowsCreateString(src: *const u16, len: u32, out: *mut Ptr) -> HRESULT;
    fn WindowsDeleteString(s: Ptr) -> HRESULT;
    fn WindowsGetStringRawBuffer(s: Ptr, len: *mut u32) -> *const u16;
    fn RoGetActivationFactory(class: Ptr, iid: *const GUID, out: *mut Ptr) -> HRESULT;
    fn CoInitializeEx(reserved: Ptr, how: u32) -> HRESULT;
    fn CoCreateInstance(class: *const GUID, outer: Ptr, how: u32, iid: *const GUID, out: *mut Ptr) -> HRESULT;
}
#[link(name = "shcore", kind = "raw-dylib")]
extern "system" {
    fn CreateStreamOverRandomAccessStream(stream: Ptr, iid: *const GUID, out: *mut Ptr) -> HRESULT;
}

/// The thread that reads it can wait for what Windows does by itself (MTA).
pub fn init() {
    unsafe { CoInitializeEx(null_mut(), 0) };
}

// ------------------------------------------------------------------ interfaces, by slot

struct Com(Ptr);
impl Com {
    /// The function at this place of its table. The caller says what it takes.
    unsafe fn f<F: Copy>(&self, slot: usize) -> F {
        std::mem::transmute_copy(&*(*(self.0 as *const *const Ptr)).add(slot))
    }
    fn query(&self, iid: &GUID) -> Option<Com> {
        made(|out| unsafe { self.f::<unsafe extern "system" fn(Ptr, *const GUID, *mut Ptr) -> HRESULT>(0)(self.0, iid, out) })
    }
    fn object(&self, slot: usize) -> Option<Com> {
        made(|out| unsafe { self.f::<unsafe extern "system" fn(Ptr, *mut Ptr) -> HRESULT>(slot)(self.0, out) })
    }
    fn text(&self, slot: usize) -> String {
        let mut h = null_mut();
        if unsafe { self.f::<unsafe extern "system" fn(Ptr, *mut Ptr) -> HRESULT>(slot)(self.0, &mut h) } != 0 || h.is_null() {
            return String::new();
        }
        let mut n = 0;
        unsafe {
            let p = WindowsGetStringRawBuffer(h, &mut n);
            let s = if p.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize)) };
            WindowsDeleteString(h);
            s
        }
    }
    /// (T is what the method writes: i32, i64, or u8 for a boolean)
    fn value<T: Copy + Default>(&self, slot: usize) -> Option<T> {
        let mut v = T::default();
        (unsafe { self.f::<unsafe extern "system" fn(Ptr, *mut T) -> HRESULT>(slot)(self.0, &mut v) } == 0).then_some(v)
    }
    fn yes(&self, slot: usize) -> bool {
        self.value::<u8>(slot).is_some_and(|v| v != 0)
    }
    /// This is something that Windows is doing: wait for it.
    fn done(self, most: Duration) -> Option<Com> {
        let info = self.query(&IID_ASYNC_INFO)?;
        let from = Instant::now();
        loop {
            // (0: not yet, 1: done)
            match info.value::<i32>(7)? {
                1 => return Some(self),
                0 if from.elapsed() < most => std::thread::sleep(Duration::from_millis(5)),
                0 => {
                    unsafe { info.f::<unsafe extern "system" fn(Ptr) -> HRESULT>(9)(info.0) };
                    return None;
                }
                _ => return None,
            }
        }
    }
    fn result(self, most: Duration) -> Option<Com> {
        self.done(most)?.object(8)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { self.f::<unsafe extern "system" fn(Ptr) -> u32>(2)(self.0) };
    }
}
fn made(f: impl FnOnce(*mut Ptr) -> HRESULT) -> Option<Com> {
    let mut p = null_mut();
    (f(&mut p) == 0 && !p.is_null()).then(|| Com(p))
}

fn manager() -> Option<Com> {
    let name: Vec<u16> = MANAGER.encode_utf16().collect();
    let mut h = null_mut();
    if unsafe { WindowsCreateString(name.as_ptr(), name.len() as u32, &mut h) } != 0 {
        return None;
    }
    let statics = made(|out| unsafe { RoGetActivationFactory(h, &IID_MANAGER_STATICS, out) });
    unsafe { WindowsDeleteString(h) };
    statics?.object(6)?.result(Duration::from_secs(3))
}

// ------------------------------------------------------------------ Spotify

#[derive(Clone, Copy)]
pub enum Command {
    Previous,
    Toggle,
    Next,
}

#[derive(Clone)]
pub struct Cover {
    pub path: String,
    /// The part of it to show, in 0..1: left, top, width, height.
    pub cut: [f32; 4],
}

#[derive(Clone)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_toggle: bool,
    pub can_next: bool,
    /// How much of it was played, 0..1. None: not known.
    pub done: Option<f32>,
    pub cover: Option<Cover>,
}
impl Track {
    pub fn whole(&self) -> String {
        if self.artist.is_empty() { self.title.clone() } else { format!("{} \u{2013} {}", self.title, self.artist) }
    }
}

pub struct Session {
    /// Of the plugin: the covers go there, for Rusty Explorer to read them.
    folder: String,
    manager: Option<Com>,
    /// Which track the cover is of, and how many times more to ask for it: Spotify gives the name first.
    of: String,
    again: u32,
    cover: Option<Cover>,
}
impl Session {
    pub fn new(folder: &str) -> Session {
        Session { folder: folder.into(), manager: None, of: String::new(), again: 0, cover: None }
    }
    /// The one of Spotify, from its own page (Spotify.exe) or from the Store (SpotifyAB.SpotifyMusic_...).
    fn session(&mut self) -> Option<Com> {
        if self.manager.is_none() {
            self.manager = manager();
        }
        let Some(list) = self.manager.as_ref()?.object(7) else {
            // (Windows' service was started again)
            self.manager = None;
            return None;
        };
        let n = list.value::<u32>(7)?.min(64);
        (0..n)
            .filter_map(|i| made(|out| unsafe { list.f::<unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> HRESULT>(6)(list.0, i, out) }))
            .find(|s| s.text(6).to_ascii_lowercase().contains("spotify"))
    }
    /// None: Spotify isn't open, or has played nothing yet.
    pub fn read(&mut self) -> Option<Track> {
        let s = self.session()?;
        let about = s.object(7)?.result(Duration::from_millis(1500))?;
        let mut t = Track { title: about.text(6), artist: about.text(9), playing: false, can_prev: false, can_toggle: false, can_next: false, done: None, cover: None };
        if t.title.is_empty() {
            return None;
        }
        if t.artist.is_empty() {
            t.artist = about.text(8);
        }
        if let Some(p) = s.object(9) {
            // (4: playing)
            t.playing = p.value::<i32>(7) == Some(4);
            if let Some(c) = p.object(6) {
                (t.can_next, t.can_prev, t.can_toggle) = (c.yes(12), c.yes(13), c.yes(16));
            }
        }
        t.done = s.object(8).and_then(|l| played(&l, t.playing));
        let of = format!("{}\n{}\n{}", t.title, t.artist, about.text(10));
        if of != self.of {
            self.of = of;
            self.again = 4;
        }
        if self.again > 0 {
            self.again -= 1;
            match about.object(15).and_then(|r| picture(&r)) {
                Some((bytes, cut)) => self.keep(&bytes, cut),
                // (the one of the last track stays until then, not longer)
                None if self.again == 0 => self.cover = None,
                None => {}
            }
        }
        t.cover = self.cover.clone();
        Some(t)
    }
    pub fn command(&mut self, c: Command) {
        let slot = match c {
            Command::Next => 16,
            Command::Previous => 17,
            Command::Toggle => 20,
        };
        if let Some(op) = self.session().and_then(|s| s.object(slot)) {
            op.done(Duration::from_secs(2));
        }
    }
    /// Write the cover, with a name of its own: Rusty Explorer may still be reading the last one, which stays until the
    /// next. Nothing more is kept of what was played.
    fn keep(&mut self, bytes: &[u8], cut: [f32; 4]) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut h);
        let path = format!(r"{}\cover-{:016x}.img", self.folder, h.finish());
        let last = self.cover.as_ref().map(|c| c.path.clone());
        if last.as_ref() == Some(&path) {
            return;
        }
        if std::fs::write(&path, bytes).is_err() {
            self.cover = None;
            return;
        }
        for f in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let p = format!(r"{}\{name}", self.folder);
            if name.starts_with("cover-") && name.ends_with(".img") && p != path && Some(&p) != last.as_ref() {
                let _ = std::fs::remove_file(p);
            }
        }
        self.cover = Some(Cover { path, cut });
    }
}

/// How much was played by now: Spotify says it only now and then, with the time of that.
fn played(l: &Com, playing: bool) -> Option<f32> {
    // (units of 100 ns; the time since 1601)
    let (start, end, at, when) = (l.value::<i64>(6)?, l.value::<i64>(7)?, l.value::<i64>(10)?, l.value::<i64>(11)?);
    let whole = end - start;
    if whole <= 0 {
        return None;
    }
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos() as i64 / 100 + 116_444_736_000_000_000;
    let since = if playing && when > 0 { (now - when).clamp(0, whole) } else { 0 };
    Some(((at - start + since) as f64 / whole as f64).clamp(0.0, 1.0) as f32)
}

// ------------------------------------------------------------------ the cover

/// The file Spotify gives, and which part of it is the cover.
fn picture(r: &Com) -> Option<(Vec<u8>, [f32; 4])> {
    let source = r.object(6)?.result(Duration::from_secs(2))?;
    let stream = made(|out| unsafe { CreateStreamOverRandomAccessStream(source.0, &IID_STREAM, out) })?;
    let mut all = vec![];
    let mut part = vec![0u8; 64 << 10];
    loop {
        let mut n = 0u32;
        let hr = unsafe { stream.f::<unsafe extern "system" fn(Ptr, *mut u8, u32, *mut u32) -> HRESULT>(3)(stream.0, part.as_mut_ptr(), part.len() as u32, &mut n) };
        if hr < 0 || all.len() > LARGEST {
            return None;
        }
        if n == 0 {
            break;
        }
        all.extend_from_slice(&part[..(n as usize).min(part.len())]);
    }
    // (what Rusty Explorer reads)
    if ![&b"\x89PNG"[..], b"\xFF\xD8\xFF"].iter().any(|m| all.starts_with(m)) {
        return None;
    }
    unsafe { stream.f::<unsafe extern "system" fn(Ptr, i64, u32, *mut u64) -> HRESULT>(5)(stream.0, 0, 0, null_mut()) };
    let cut = pixels(&stream).map_or([0.0, 0.0, 1.0, 1.0], |(px, w, h)| part_of(&px, w, h));
    Some((all, cut))
}
fn pixels(stream: &Com) -> Option<(Vec<u8>, usize, usize)> {
    unsafe {
        let wic = made(|out| CoCreateInstance(&CLSID_WIC, null_mut(), 1, &IID_WIC, out))?;
        let file = made(|out| wic.f::<unsafe extern "system" fn(Ptr, Ptr, *const GUID, u32, *mut Ptr) -> HRESULT>(4)(wic.0, stream.0, null(), 0, out))?;
        let frame = made(|out| file.f::<unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> HRESULT>(13)(file.0, 0, out))?;
        let plain = wic.object(10)?;
        if plain.f::<unsafe extern "system" fn(Ptr, Ptr, *const GUID, u32, Ptr, f64, u32) -> HRESULT>(8)(plain.0, frame.0, &WIC_BGRA, 0, null_mut(), 0.0, 0) != 0 {
            return None;
        }
        let (mut w, mut h) = (0u32, 0u32);
        plain.f::<unsafe extern "system" fn(Ptr, *mut u32, *mut u32) -> HRESULT>(3)(plain.0, &mut w, &mut h);
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut px = vec![0u8; (w * h * 4) as usize];
        let hr = plain.f::<unsafe extern "system" fn(Ptr, *const c_void, u32, u32, *mut u8) -> HRESULT>(7)(plain.0, null(), w * 4, px.len() as u32, px.as_mut_ptr());
        (hr == 0).then_some((px, w as usize, h as usize))
    }
}
/// The square in the middle. Spotify can give the cover in a frame, with its own name under it (234 of 300 pixels, at the
/// top): then what is inside, when both sides are of one color down to the corners.
fn part_of(px: &[u8], w: usize, h: usize) -> [f32; 4] {
    if w == h && w >= 100 {
        let at = |x: usize, y: usize| &px[(y * w / 100 * w + x * w / 100) * 4..][..4];
        let first = at(1, 5);
        let same = |p: &[u8]| p.iter().zip(first).all(|(a, b)| a.abs_diff(*b) < 10);
        if [1, 5, 9, 90, 94, 98].iter().all(|x| (5..=95).step_by(10).all(|y| same(at(*x, y)))) {
            return [34.0 / 300.0, 0.0, 232.0 / 300.0, 232.0 / 300.0];
        }
    }
    let side = w.min(h) as f32;
    let (kw, kh) = (side / w as f32, side / h as f32);
    [(1.0 - kw) / 2.0, (1.0 - kh) / 2.0, kw, kh]
}
