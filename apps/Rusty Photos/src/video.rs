//! Playing videos with Windows' Media Engine (Media Foundation). The engine plays the sound and
//! hands over the pictures, which are drawn on a WIC bitmap at the size they are shown.

use crate::call;
use crate::com::*;
use crate::gui::{wz, HRESULT};
use crate::pic::Pic;
use crate::wic::Wic;
use crate::work::{Event, Post};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CLSID_ENGINE_FACTORY: Guid = Guid(0xB44392DA, 0x499B, 0x446B, [0xA4, 0xCB, 0x00, 0x5F, 0xEA, 0xD0, 0xE6, 0xD5]);
const IID_ENGINE_FACTORY: Guid = Guid(0x4D645ACE, 0x26AA, 0x4688, [0x9B, 0xE1, 0xDF, 0x35, 0x16, 0x99, 0x0B, 0x93]);
const IID_NOTIFY: Guid = Guid(0xFEE7C112, 0xE776, 0x42B5, [0x9B, 0xBF, 0x00, 0x48, 0x52, 0x4E, 0x2B, 0xD5]);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const CALLBACK: Guid = Guid(0xC60381B8, 0x83A4, 0x41F8, [0xA3, 0xD0, 0xDE, 0x05, 0x07, 0x68, 0x49, 0xA9]);
const OUTPUT_FORMAT: Guid = Guid(0x5066893C, 0x8CF9, 0x42BC, [0x8B, 0x8A, 0x47, 0x22, 0x12, 0xE5, 0x27, 0x26]);
const B8G8R8A8: u32 = 87; // DXGI_FORMAT_B8G8R8A8_UNORM

/// Pictures are drawn at up to this many pixels: the engine scales them without the graphics card.
const MAX_PIXELS: f64 = 2560.0 * 1440.0;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
}
#[link(name = "mfplat", kind = "raw-dylib")]
extern "system" {
    fn MFStartup(version: u32, flags: u32) -> HRESULT;
    fn MFShutdown() -> HRESULT;
    fn MFCreateAttributes(out: *mut *mut c_void, n: u32) -> HRESULT;
}
#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
}

#[derive(Clone, Default, Debug)]
pub struct State {
    /// The first picture is there.
    pub ready: bool,
    /// Its size.
    pub size: (u32, u32),
    /// Seconds.
    pub time: f64,
    pub length: f64,
    pub paused: bool,
    pub ended: bool,
    pub error: Option<String>,
}

pub enum Command {
    Play,
    Pause,
    Seek(f64),
    Volume(f64, bool),
    /// The size of the place it is shown in.
    Size(u32, u32),
}

#[derive(Default)]
pub struct Shared {
    pub state: Mutex<State>,
    pub frame: Mutex<Option<Arc<Pic>>>,
}

/// A video being played on its own thread, until dropped.
pub struct Player {
    pub shared: Arc<Shared>,
    tx: Sender<Command>,
}

impl Player {
    pub fn start(post: Post, path: PathBuf, size: (u32, u32), volume: f64, muted: bool, play: bool) -> Player {
        let (tx, rx) = channel();
        let shared: Arc<Shared> = Arc::default();
        shared.state.lock().unwrap().paused = !play;
        let out = shared.clone();
        let _ = std::thread::Builder::new().name("video".into()).spawn(move || {
            let r = run(&post, &path, &out, &rx, size, volume, muted, play);
            if let Err(e) = r {
                out.state.lock().unwrap().error = Some(e.0);
                post.send(Event::Frame);
            }
        });
        Player { shared, tx }
    }
    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
}

// ---- the object the engine calls with its events ----

#[repr(C)]
struct Notify {
    vtable: *const NotifyTable,
    refs: AtomicU32,
    /// MF_MEDIA_ENGINE_ERR and HRESULT of a failure.
    error: Arc<Mutex<Option<(usize, u32)>>>,
}
#[repr(C)]
struct NotifyTable {
    query: unsafe extern "system" fn(*mut Notify, *const Guid, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Notify) -> u32,
    release: unsafe extern "system" fn(*mut Notify) -> u32,
    event: unsafe extern "system" fn(*mut Notify, u32, usize, u32) -> HRESULT,
}
static TABLE: NotifyTable = NotifyTable { query: notify_query, add: notify_add, release: notify_release, event: notify_event };

unsafe extern "system" fn notify_query(this: *mut Notify, iid: *const Guid, out: *mut *mut c_void) -> HRESULT {
    if *iid == IID_NOTIFY || *iid == IID_UNKNOWN {
        notify_add(this);
        *out = this as *mut c_void;
        return 0;
    }
    *out = null_mut();
    0x8000_4002u32 as i32 // E_NOINTERFACE
}
unsafe extern "system" fn notify_add(this: *mut Notify) -> u32 {
    (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn notify_release(this: *mut Notify) -> u32 {
    let n = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this));
    }
    n
}
unsafe extern "system" fn notify_event(this: *mut Notify, event: u32, p1: usize, p2: u32) -> HRESULT {
    // MF_MEDIA_ENGINE_EVENT_ERROR
    if event == 5 {
        *(*this).error.lock().unwrap() = Some((p1, p2));
    }
    0
}

/// Media Foundation for one thread.
struct Session;
impl Session {
    fn start() -> Result<Session, Error> {
        // loaded on first use (build.rs): calling it when it's missing would crash
        if unsafe { LoadLibraryW(wz("mfplat.dll").as_ptr()) } == 0 {
            return Err(Error::new(tr!("This Windows doesn't have Media Foundation, which plays videos.")));
        }
        check(unsafe { MFStartup(0x0002_0070, 0) }, tr!("Starting Media Foundation"))?;
        Ok(Session)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { MFShutdown() };
    }
}

/// Ends the engine before its last reference goes.
struct Engine(Com);
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { call!(self.0, 42) };
    }
}
impl Engine {
    fn number(&self, i: usize) -> f64 {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> f64 = std::mem::transmute(method(self.0 .0, i));
            f(self.0 .0)
        }
    }
    fn yes(&self, i: usize) -> bool {
        unsafe { call!(self.0, i) != 0 }
    }
}

/// Largest size with the video's shape inside the place it is shown in.
fn target(native: (u32, u32), place: (u32, u32)) -> (u32, u32) {
    let (w, h) = (native.0.max(1) as f64, native.1.max(1) as f64);
    let mut k = (place.0 as f64 / w).min(place.1 as f64 / h).max(0.01);
    k = k.min((MAX_PIXELS / (w * h)).sqrt());
    (((w * k) as u32).max(2), ((h * k) as u32).max(2))
}

#[allow(clippy::too_many_arguments)]
fn run(post: &Post, path: &std::path::Path, out: &Shared, rx: &std::sync::mpsc::Receiver<Command>, mut place: (u32, u32), volume: f64, muted: bool, play: bool) -> Result<(), Error> {
    let wic = Wic::new()?;
    let _session = Session::start()?;
    let failure = Arc::new(Mutex::new(None));
    let notify = Com(Box::into_raw(Box::new(Notify { vtable: &TABLE, refs: AtomicU32::new(1), error: failure.clone() })) as *mut c_void);
    let factory = instance(tr!("Starting the video player"), &CLSID_ENGINE_FACTORY, &IID_ENGINE_FACTORY)?;
    let engine = unsafe {
        let a = create("MFCreateAttributes", |p| MFCreateAttributes(p, 2))?;
        check(call!(a, 27, &CALLBACK => *const Guid, notify.0 => *mut c_void), tr!("Starting the video player"))?;
        check(call!(a, 21, &OUTPUT_FORMAT => *const Guid, B8G8R8A8 => u32), tr!("Starting the video player"))?;
        Engine(create(tr!("Starting the video player"), |p| call!(factory, 3, 0 => u32, a.0 => *mut c_void, p => *mut *mut c_void))?)
    };
    let e = &engine.0;
    let sound = |v: f64, m: bool| unsafe {
        call!(e, 37, v.clamp(0.0, 1.0) => f64);
        call!(e, 35, m as i32 => i32);
    };
    sound(volume, muted);
    unsafe {
        let url = SysAllocString(wz(&path.to_string_lossy()).as_ptr());
        let hr = call!(e, 6, url => *mut u16);
        SysFreeString(url);
        check(hr, tr!("Opening the video"))?;
        call!(e, 12);
        if play {
            call!(e, 32);
        }
    }
    let mut surface: Option<(Com, (u32, u32))> = None;
    let mut again = false;
    let mut shown = State::default();
    loop {
        // more often than a 60 Hz video needs; slower while nothing moves
        let idle = shown.paused && shown.ready && !again;
        match rx.recv_timeout(Duration::from_millis(if idle { 50 } else { 7 })) {
            Ok(c) => unsafe {
                match c {
                    Command::Play => {
                        call!(e, 32);
                    }
                    Command::Pause => {
                        call!(e, 33);
                    }
                    Command::Seek(t) => {
                        call!(e, 17, t => f64);
                    }
                    Command::Volume(v, m) => sound(v, m),
                    Command::Size(w, h) => {
                        again |= place != (w, h);
                        place = (w, h);
                    }
                }
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        if let Some((kind, hr)) = failure.lock().unwrap().take() {
            return Err(Error(
                match kind {
                    4 => tf!("Windows can't play this kind of video, or the file is damaged. (0x{0})", format!("{:08X}", hr)),
                    5 => tr!("This video is protected and can't be played here.").into(),
                    _ => tf!("The video can't be played. (0x{0})", format!("{:08X}", hr)),
                },
                hr,
            ));
        }
        let mut s = shown.clone();
        s.time = engine.number(16);
        let length = engine.number(19);
        s.length = if length.is_finite() { length } else { 0.0 };
        s.paused = engine.yes(20);
        s.ended = engine.yes(27);
        let mut fresh = false;
        unsafe {
            let mut pts = 0i64;
            if engine.yes(38) && (call!(e, 44, &mut pts => *mut i64) == 0 || again && shown.ready) {
                let (mut w, mut h) = (0u32, 0u32);
                check(call!(e, 40, &mut w => *mut u32, &mut h => *mut u32), tr!("Reading the video's size"))?;
                // the shape it is shown with: pixels aren't always square
                let (mut ax, mut ay) = (0u32, 0u32);
                if call!(e, 41, &mut ax => *mut u32, &mut ay => *mut u32) >= 0 && ax > 0 && ay > 0 {
                    w = (h as u64 * ax as u64 / ay as u64) as u32;
                }
                s.size = (w, h);
                let t = target(s.size, place);
                if surface.as_ref().is_none_or(|x| x.1 != t) {
                    surface = Some((wic.bitmap(t.0, t.1)?, t));
                }
                let bmp = &surface.as_ref().unwrap().0;
                let rect = [0i32, 0, t.0 as i32, t.1 as i32];
                if call!(e, 43, bmp.0 => *mut c_void, null() => *const f32, rect.as_ptr() => *const i32, null() => *const u32) >= 0 {
                    let mut pic = Pic::new(t.0, t.1)?;
                    let len = pic.px.len() * 4;
                    check(call!(bmp, 7, null() => *const i32, t.0 * 4 => u32, len as u32 => u32, pic.px.as_mut_ptr() as *mut u8 => *mut u8), tr!("Reading the video"))?;
                    pic.px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
                    *out.frame.lock().unwrap() = Some(Arc::new(pic));
                    s.ready = true;
                    again = false;
                    fresh = true;
                }
            }
        }
        let changed = s.paused != shown.paused || s.ended != shown.ended || s.length != shown.length || (s.time - shown.time).abs() > 0.2;
        if fresh || changed {
            *out.state.lock().unwrap() = s.clone();
            shown = s;
            post.send(Event::Frame);
        }
    }
}
