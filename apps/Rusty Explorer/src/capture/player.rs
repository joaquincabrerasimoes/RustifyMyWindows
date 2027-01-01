//! Playing a video in Rusty Snipping Tool, with Windows' Media Engine (Media Foundation), on a thread of its own. The
//! engine plays the sound and hands over the pictures, drawn on a WIC bitmap at the size they are shown. (Rusty Photos
//! has the same engine in its `video.rs`.)
use super::media::{self, check};
use crate::gfx;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CLSID_ENGINE_FACTORY: GUID = guid(0xB44392DA, 0x499B, 0x446B, [0xA4, 0xCB, 0x00, 0x5F, 0xEA, 0xD0, 0xE6, 0xD5]);
const IID_ENGINE_FACTORY: GUID = guid(0x4D645ACE, 0x26AA, 0x4688, [0x9B, 0xE1, 0xDF, 0x35, 0x16, 0x99, 0x0B, 0x93]);
const IID_NOTIFY: GUID = guid(0xFEE7C112, 0xE776, 0x42B5, [0x9B, 0xBF, 0x00, 0x48, 0x52, 0x4E, 0x2B, 0xD5]);
const IID_UNKNOWN: GUID = guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const CALLBACK: GUID = guid(0xC60381B8, 0x83A4, 0x41F8, [0xA3, 0xD0, 0xDE, 0x05, 0x07, 0x68, 0x49, 0xA9]);
const OUTPUT_FORMAT: GUID = guid(0x5066893C, 0x8CF9, 0x42BC, [0x8B, 0x8A, 0x47, 0x22, 0x12, 0xE5, 0x27, 0x26]);
const BGR32: GUID = guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x0E]);
const B8G8R8A8: u32 = 87; // DXGI_FORMAT_B8G8R8A8_UNORM

/// Pictures are drawn at up to this many pixels: the engine scales them without the graphics card.
const MAX_PIXELS: f64 = 2560.0 * 1440.0;

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
}

#[derive(Clone, Default)]
pub struct State {
    /// Seconds.
    pub time: f64,
    pub length: f64,
    pub playing: bool,
    pub ended: bool,
    pub error: Option<String>,
}
pub struct Frame {
    pub w: i32,
    pub h: i32,
    px: Vec<u8>,
}
impl Frame {
    /// In the middle of `area`, as large as fits.
    pub fn draw(&self, dc: HDC, area: &RECT) {
        let k = (gfx::width(area) as f64 / self.w as f64).min(gfx::height(area) as f64 / self.h as f64);
        // (the picture of this size is on its way while the window changes its own)
        let (w, h) = if (k - 1.0).abs() < 0.01 { (self.w, self.h) } else { ((self.w as f64 * k) as i32, (self.h as f64 * k) as i32) };
        unsafe {
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = self.w;
            bi.bmiHeader.biHeight = -self.h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            SetStretchBltMode(dc, 3 /*COLORONCOLOR*/);
            let (x, y) = ((area.left + area.right - w) / 2, (area.top + area.bottom - h) / 2);
            StretchDIBits(dc, x, y, w, h, 0, 0, self.w, self.h, self.px.as_ptr() as *const c_void, &bi, DIB_RGB_COLORS, SRCCOPY);
        }
    }
}

enum Command {
    Play(bool),
    Seek(f64),
    Mute(bool),
    Size(i32, i32),
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    frame: Mutex<Option<Arc<Frame>>>,
    /// The window was told and hasn't looked yet.
    told: AtomicBool,
}

/// A video, from its first picture on, until dropped.
pub struct Player {
    shared: Arc<Shared>,
    tx: Sender<Command>,
}
impl Player {
    /// `msg` goes to the window whenever there is something new to draw.
    pub fn open(hwnd: HWND, msg: u32, path: &str, size: (i32, i32), muted: bool) -> Player {
        let (tx, rx) = channel();
        let shared: Arc<Shared> = Arc::default();
        let (out, path) = (shared.clone(), path.to_string());
        std::thread::spawn(move || {
            let tell = || {
                if !out.told.swap(true, Ordering::SeqCst) {
                    unsafe { PostMessageW(hwnd, msg, 0, 0) };
                }
            };
            if let Err(e) = run(&tell, &path, &out, &rx, size, muted) {
                warn!("snipping tool: a video can't be played: {e}");
                let mut s = out.state.lock().unwrap();
                s.playing = false;
                s.error = Some(e);
                drop(s);
                tell();
            }
        });
        Player { shared, tx }
    }
    pub fn state(&self) -> State {
        self.shared.state.lock().unwrap().clone()
    }
    pub fn frame(&self) -> Option<Arc<Frame>> {
        self.shared.told.store(false, Ordering::SeqCst);
        self.shared.frame.lock().unwrap().clone()
    }
    pub fn play(&self, on: bool) {
        self.shared.state.lock().unwrap().playing = on;
        let _ = self.tx.send(Command::Play(on));
    }
    /// Play or pause; at the end, from the start again (the engine doesn't by itself).
    pub fn toggle(&self) {
        let s = self.state();
        if !s.playing && s.length > 0.0 && s.time >= s.length - 0.1 {
            self.seek(0.0);
        }
        self.play(!s.playing);
    }
    pub fn seek(&self, t: f64) {
        let mut s = self.shared.state.lock().unwrap();
        let t = t.clamp(0.0, s.length.max(0.0));
        s.time = t;
        let _ = self.tx.send(Command::Seek(t));
    }
    pub fn mute(&self, on: bool) {
        let _ = self.tx.send(Command::Mute(on));
    }
    pub fn size(&self, w: i32, h: i32) {
        let _ = self.tx.send(Command::Size(w, h));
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
    query: unsafe extern "system" fn(*mut Notify, *const GUID, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Notify) -> u32,
    release: unsafe extern "system" fn(*mut Notify) -> u32,
    event: unsafe extern "system" fn(*mut Notify, u32, usize, u32) -> HRESULT,
}
static TABLE: NotifyTable = NotifyTable { query: notify_query, add: notify_add, release: notify_release, event: notify_event };

fn same(a: &GUID, b: &GUID) -> bool {
    let bytes = |g: &GUID| unsafe { *(g as *const GUID as *const [u8; 16]) };
    bytes(a) == bytes(b)
}
unsafe extern "system" fn notify_query(this: *mut Notify, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if same(&*iid, &IID_NOTIFY) || same(&*iid, &IID_UNKNOWN) {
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

type Plain = unsafe extern "system" fn(*mut c_void) -> i32;
type Number = unsafe extern "system" fn(*mut c_void) -> f64;
type SetNumber = unsafe extern "system" fn(*mut c_void, f64) -> HRESULT;
type SetYes = unsafe extern "system" fn(*mut c_void, i32) -> HRESULT;
type Pair = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;

/// IMFMediaEngine; ended before its last reference goes.
struct Engine(Com);
impl Drop for Engine {
    fn drop(&mut self) {
        self.call(42);
    }
}
impl Engine {
    fn call(&self, i: usize) -> i32 {
        unsafe { self.0.f::<Plain>(i)(self.0 .0) }
    }
    fn number(&self, i: usize) -> f64 {
        unsafe { self.0.f::<Number>(i)(self.0 .0) }
    }
    fn pair(&self, i: usize) -> Option<(u32, u32)> {
        let (mut a, mut b) = (0, 0);
        (unsafe { self.0.f::<Pair>(i)(self.0 .0, &mut a, &mut b) } >= 0 && a > 0 && b > 0).then_some((a, b))
    }
    fn mute(&self, on: bool) {
        unsafe { self.0.f::<SetYes>(35)(self.0 .0, on as i32) };
    }
}

/// Largest size with the video's shape inside the place it is shown in.
pub fn target(native: (u32, u32), place: (i32, i32)) -> (u32, u32) {
    let (w, h) = (native.0.max(1) as f64, native.1.max(1) as f64);
    let k = (place.0 as f64 / w).min(place.1 as f64 / h).min((MAX_PIXELS / (w * h)).sqrt()).max(0.01);
    (((w * k) as u32).max(2), ((h * k) as u32).max(2))
}

fn run(tell: &dyn Fn(), path: &str, out: &Shared, rx: &Receiver<Command>, mut place: (i32, i32), muted: bool) -> Result<(), String> {
    type SetUnknown = unsafe extern "system" fn(*mut c_void, *const GUID, *mut c_void) -> HRESULT;
    type NewEngine = unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut *mut c_void) -> HRESULT;
    type SetSource = unsafe extern "system" fn(*mut c_void, *mut u16) -> HRESULT;
    type Tick = unsafe extern "system" fn(*mut c_void, *mut i64) -> HRESULT;
    type Transfer = unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32, *const RECT, *const u32) -> HRESULT;
    type NewBitmap = unsafe extern "system" fn(*mut c_void, u32, u32, *const GUID, u32, *mut *mut c_void) -> HRESULT;
    type CopyPixels = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
    unsafe { CoInitializeEx(null_mut(), 0 /*COINIT_MULTITHREADED*/) };
    // loaded on first use (build.rs): calling it when it's missing would crash
    if unsafe { LoadLibraryW(wz("mfplat.dll").as_ptr()) } == 0 {
        return Err(tr!("This Windows doesn't have Media Foundation, which plays videos.").into());
    }
    let wic = media::wic_factory()?;
    let _session = media::MfSession::start()?;
    let failure = Arc::new(Mutex::new(None));
    let notify = Com(Box::into_raw(Box::new(Notify { vtable: &TABLE, refs: AtomicU32::new(1), error: failure.clone() })) as *mut c_void);
    let engine = unsafe {
        let mut p = null_mut();
        check(CoCreateInstance(&CLSID_ENGINE_FACTORY, null_mut(), 1 /*CLSCTX_INPROC_SERVER*/, &IID_ENGINE_FACTORY, &mut p), "IMFMediaEngineClassFactory")?;
        let factory = Com(p);
        let a = media::attributes(2)?;
        check(a.f::<SetUnknown>(27)(a.0, &CALLBACK, notify.0), "SetUnknown")?;
        media::set_u32(&a, &OUTPUT_FORMAT, B8G8R8A8)?;
        let mut p = null_mut();
        check(factory.f::<NewEngine>(3)(factory.0, 0, a.0, &mut p), "CreateInstance")?;
        Engine(Com(p))
    };
    engine.mute(muted);
    unsafe {
        let url = SysAllocString(wz(path).as_ptr());
        let hr = engine.0.f::<SetSource>(6)(engine.0 .0, url);
        SysFreeString(url);
        check(hr, "SetSource")?;
    }
    engine.call(12); // Load
    let mut surface: Option<(Com, (u32, u32))> = None;
    let (mut again, mut ready) = (false, false);
    let mut shown = State::default();
    loop {
        // more often than a 60 Hz video needs; slower while nothing moves
        let idle = ready && !shown.playing && !again;
        match rx.recv_timeout(Duration::from_millis(if idle { 50 } else { 7 })) {
            Ok(Command::Play(on)) => _ = engine.call(if on { 32 } else { 33 }),
            Ok(Command::Seek(t)) => _ = unsafe { engine.0.f::<SetNumber>(17)(engine.0 .0, t) },
            Ok(Command::Mute(on)) => engine.mute(on),
            Ok(Command::Size(w, h)) => {
                again |= place != (w, h);
                place = (w, h);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        if let Some((kind, hr)) = failure.lock().unwrap().take() {
            let hr = format!("{hr:08X}");
            return Err(match kind {
                4 => tf!("Windows can't play this kind of video, or the file is damaged. (0x{0})", hr),
                5 => tr!("This video is protected and can't be played here.").into(),
                _ => tf!("The video can't be played. (0x{0})", hr),
            });
        }
        let length = engine.number(19);
        let s = State {
            time: if length.is_finite() { engine.number(16).min(length) } else { engine.number(16) },
            length: if length.is_finite() { length } else { 0.0 },
            playing: engine.call(20) == 0 && engine.call(27) == 0,
            ended: engine.call(27) != 0,
            error: None,
        };
        let mut fresh = false;
        let mut pts = 0i64;
        if engine.call(38) != 0 && (unsafe { engine.0.f::<Tick>(44)(engine.0 .0, &mut pts) } == 0 || again && ready) {
            if let Some((mut w, h)) = engine.pair(40) {
                // the shape it is shown with: pixels aren't always square
                if let Some((ax, ay)) = engine.pair(41) {
                    w = (h as u64 * ax as u64 / ay as u64) as u32;
                }
                let t = target((w, h), place);
                if surface.as_ref().is_none_or(|x| x.1 != t) {
                    let mut p = null_mut();
                    check(unsafe { wic.f::<NewBitmap>(17)(wic.0, t.0, t.1, &BGR32, 2 /*WICBitmapCacheOnLoad*/, &mut p) }, "CreateBitmap")?;
                    surface = Some((Com(p), t));
                }
                let bmp = &surface.as_ref().unwrap().0;
                let to = gfx::rc(0, 0, t.0 as i32, t.1 as i32);
                if unsafe { engine.0.f::<Transfer>(43)(engine.0 .0, bmp.0, null(), &to, null()) } >= 0 {
                    let mut px = vec![0u8; t.0 as usize * t.1 as usize * 4];
                    check(unsafe { bmp.f::<CopyPixels>(7)(bmp.0, null(), t.0 * 4, px.len() as u32, px.as_mut_ptr()) }, "CopyPixels")?;
                    *out.frame.lock().unwrap() = Some(Arc::new(Frame { w: t.0 as i32, h: t.1 as i32, px }));
                    (ready, again, fresh) = (true, false, true);
                }
            }
        }
        let changed = s.playing != shown.playing || s.ended != shown.ended || s.length != shown.length || (s.time - shown.time).abs() > 0.05;
        if fresh || changed {
            *out.state.lock().unwrap() = s.clone();
            shown = s;
            tell();
        }
    }
}
