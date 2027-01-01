//! The capture thread: it owns the camera, publishes each frame for the preview, and takes the
//! photos and videos the window asks for. Everything that blocks happens here.

use crate::gui::{redraw, PostMessageW, HWND, WM_APP};
use crate::mf::{self, Camera, Device, Error, Frame, Microphone, Mode, Session, Writer, AUDIO_RATE};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// lParam: a boxed Event. wParam: the number of the capture that sent it (0: none).
pub const WM_EVENT: u32 = WM_APP + 1;

pub enum Event {
    Devices(Result<Vec<Device>, Error>),
    Opened(Vec<Mode>, Mode),
    /// The camera stopped.
    Failed(Error),
    /// A photo was saved, with its thumbnail.
    Photo(Result<(String, Frame), Error>),
    /// Recording started; false: without sound though it was wanted.
    Recording(bool),
    Video(Result<(String, Frame), Error>),
}

fn send(hwnd: HWND, capture: usize, e: Event) {
    let p = Box::into_raw(Box::new(e));
    unsafe {
        if PostMessageW(hwnd, WM_EVENT, capture, p as isize) == 0 {
            drop(Box::from_raw(p));
        }
    }
}

pub fn list_devices(hwnd: HWND) {
    std::thread::spawn(move || {
        let r = Session::start().and_then(|_s| mf::cameras());
        send(hwnd, 0, Event::Devices(r));
    });
}

/// What the window and the capture thread share.
#[derive(Default)]
pub struct Shared {
    stop: AtomicBool,
    pub mirror: AtomicBool,
    /// Take a photo into this file.
    pub photo: Mutex<Option<String>>,
    /// The file to record to, and whether with sound; None stops recording.
    pub record: Mutex<Option<(String, bool)>>,
    /// The newest frame, as previewed.
    pub frame: Mutex<Option<Arc<Frame>>>,
}

pub struct Capture {
    pub id: usize,
    pub shared: Arc<Shared>,
    thread: JoinHandle<()>,
}

impl Capture {
    /// Start capturing once the previous capture has let go of its camera.
    pub fn start(hwnd: HWND, id: usize, device: String, (size, rate): (Option<(u32, u32)>, u32), mirror: bool, previous: Option<Capture>) -> Capture {
        let shared = Arc::new(Shared::default());
        shared.mirror.store(mirror, Ordering::Relaxed);
        let s = shared.clone();
        if let Some(p) = &previous {
            p.stop();
        }
        let thread = std::thread::spawn(move || {
            if let Some(p) = previous {
                let _ = p.thread.join();
            }
            if let Err(e) = Session::start().and_then(|_mf| capture(hwnd, id, &device, (size, rate), &s)) {
                send(hwnd, id, Event::Failed(e));
            }
        });
        Capture { id, shared, thread }
    }

    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }

    /// Stop and wait, so that a video being recorded is finished. Gives up on a hung driver.
    pub fn close(self) {
        self.stop();
        let t = Instant::now();
        while !self.thread.is_finished() && t.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn capture(hwnd: HWND, id: usize, device: &str, (size, rate): (Option<(u32, u32)>, u32), s: &Shared) -> Result<(), Error> {
    let mut cam = Camera::open(device, size, rate)?;
    send(hwnd, id, Event::Opened(cam.modes.clone(), cam.mode));
    let mut raw = Frame::default();
    let mut rec: Option<Recording> = None;
    let mut result = Ok(());
    while !s.stop.load(Ordering::Relaxed) {
        match cam.read(&mut raw) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                result = Err(e);
                break;
            }
        }
        let mut view = raw.clone();
        if s.mirror.load(Ordering::Relaxed) {
            mirror(&mut view);
        }
        *s.frame.lock().unwrap() = Some(Arc::new(view));
        // paints are coalesced, so a slow window just skips frames
        redraw(hwnd);

        if let Some(path) = s.photo.lock().unwrap().take() {
            let frame = raw.clone();
            std::thread::spawn(move || {
                let r = Session::start().and_then(|_s| mf::save_jpeg(&path, &frame));
                send(hwnd, id, Event::Photo(r.map(|_| (path, thumbnail(&frame)))));
            });
        }

        let want = s.record.lock().unwrap().clone();
        match (&mut rec, want) {
            (None, Some((path, sound))) => match Recording::start(path, &raw, cam.mode, sound) {
                Ok(r) => {
                    send(hwnd, id, Event::Recording(!sound || r.writer.has_audio()));
                    rec = Some(r);
                }
                Err(e) => {
                    *s.record.lock().unwrap() = None;
                    send(hwnd, id, Event::Video(Err(e)));
                }
            },
            (Some(r), Some(_)) => {
                if let Err(e) = r.add(&raw) {
                    *s.record.lock().unwrap() = None;
                    // keep what was recorded until now, but report the failure
                    if let Some(r) = rec.take() {
                        let _ = r.finish();
                    }
                    send(hwnd, id, Event::Video(Err(e)));
                }
            }
            (Some(_), None) => {
                if let Some(r) = rec.take() {
                    send(hwnd, id, Event::Video(r.finish()));
                }
            }
            (None, None) => {}
        }
    }
    if let Some(r) = rec.take() {
        send(hwnd, id, Event::Video(r.finish()));
    }
    result
}

fn mirror(f: &mut Frame) {
    for row in f.px.chunks_exact_mut(f.w as usize * 4) {
        let n = f.w as usize;
        for x in 0..n / 2 {
            for c in 0..4 {
                row.swap(x * 4 + c, (n - 1 - x) * 4 + c);
            }
        }
    }
}

/// The picture shrunk to fit 160 x 160.
fn thumbnail(f: &Frame) -> Frame {
    let k = (f.w.max(f.h) as f32 / 160.0).max(1.0);
    let (w, h) = (((f.w as f32 / k) as u32).max(1), ((f.h as f32 / k) as u32).max(1));
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * f.h / h * f.w + x * f.w / w) * 4) as usize;
            px.extend_from_slice(&f.px[i..i + 4]);
        }
    }
    Frame { w, h, px }
}

// ---- video ----

struct Recording {
    path: String,
    writer: Writer,
    size: (u32, u32),
    thumb: Frame,
    start: Instant,
    frame_time: i64,
    last: i64,
    mic: Option<Mic>,
    /// Stereo frames written, and the time of the first.
    sound: u64,
    sound_start: Option<i64>,
}

/// The thread reading the microphone; it ends when this is dropped.
struct Mic {
    stop: Arc<AtomicBool>,
    data: Receiver<(Instant, Vec<i16>)>,
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn open_mic() -> Option<Mic> {
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, data) = channel();
    let (ready, opened) = channel();
    let s = stop.clone();
    std::thread::spawn(move || {
        let Ok(_mf) = Session::start() else { return };
        let Ok(mut mic) = Microphone::open() else { return };
        let _ = ready.send(());
        while !s.load(Ordering::Relaxed) {
            match mic.read() {
                Ok(pcm) => {
                    if tx.send((Instant::now(), pcm)).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let mic = Mic { stop, data };
    opened.recv_timeout(Duration::from_secs(2)).ok().map(|_| mic)
}

fn hns(d: Duration) -> i64 {
    (d.as_nanos() / 100) as i64
}

fn sound_time(frames: u64) -> i64 {
    (frames * 10_000_000 / AUDIO_RATE as u64) as i64
}

impl Recording {
    fn start(path: String, f: &Frame, mode: Mode, sound: bool) -> Result<Recording, Error> {
        let mic = if sound { open_mic() } else { None };
        let (num, den) = if mode.num > 0 && mode.den > 0 { (mode.num, mode.den) } else { (30, 1) };
        let writer = Writer::new(&path, f.w, f.h, num, den, mic.is_some())?;
        let frame_time = 10_000_000 * den as i64 / num as i64;
        let mut r = Recording { path, writer, size: (f.w, f.h), thumb: thumbnail(f), start: Instant::now(), frame_time, last: -1, mic, sound: 0, sound_start: None };
        r.add(f)?;
        Ok(r)
    }

    fn add(&mut self, f: &Frame) -> Result<(), Error> {
        if (f.w, f.h) != self.size {
            return Err(Error(tr!("The camera changed its resolution").into(), 0));
        }
        let t = hns(self.start.elapsed()).max(self.last + 1);
        self.last = t;
        self.writer.frame(f, t, self.frame_time)?;
        self.add_sound()
    }

    fn add_sound(&mut self) -> Result<(), Error> {
        let Some(mic) = &self.mic else { return Ok(()) };
        while let Ok((at, pcm)) = mic.data.try_recv() {
            let n = pcm.len() as u64 / 2;
            if n == 0 {
                continue;
            }
            // the first block ends when it arrived; the rest follow without gaps
            let first = *self.sound_start.get_or_insert_with(|| (hns(at.saturating_duration_since(self.start)) - sound_time(n)).max(0));
            let t = first + sound_time(self.sound);
            self.writer.sound(&pcm, t, sound_time(n))?;
            self.sound += n;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(String, Frame), Error> {
        let sound = self.add_sound();
        if self.mic.is_some() && self.sound == 0 {
            // a sound track with nothing in it can't be finished
            let silence = vec![0i16; AUDIO_RATE as usize / 5];
            let _ = self.writer.sound(&silence, 0, sound_time(silence.len() as u64 / 2));
        }
        self.writer.finish()?;
        sound?;
        Ok((self.path, self.thumb))
    }
}
