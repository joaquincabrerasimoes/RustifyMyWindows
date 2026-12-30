//! Sound pages: live level meters, a test sound for each output device and a
//! microphone test. The threads here hold only a weak reference to the page's
//! data, so they stop, and let go of the microphone, when the page closes.
use super::*;
use std::collections::HashMap;
use std::sync::Weak;
use std::time::{Duration, Instant};

const IID_METER: GUID = guid(0xC02216F6, 0x8C67, 0x4B5B, [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64]);
const IID_CAPTURE: GUID = guid(0xC8ADBD64, 0xE71E, 0x48A0, [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17]);
const IID_RENDER: GUID = guid(0xF294ACFC, 0x3146, 0x4483, [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2]);
const PK_ENUMERATOR: PropKey = PropKey(NAMES, 24);
/// AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
const CONVERT: u32 = 0x8000_0000 | 0x0800_0000;
const ACCESS_DENIED: HRESULT = 0x8007_0005u32 as i32;
/// How long the microphone test records.
const RECORD: Duration = Duration::from_secs(5);

type NoArgs = unsafe extern "system" fn(*mut c_void) -> HRESULT;
type OutU32 = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;

/// An open shared mode stream; stopped when dropped.
struct Stream {
    client: Com,
    service: Com,
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { self.client.f::<NoArgs>(11)(self.client.0) };
    }
}
/// `format`: a WAVEFORMATEX.
fn stream(dev: &Com, format: *const u8, flags: u32, service: &GUID) -> Result<Stream, HRESULT> {
    type Init = unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const u8, *const GUID) -> HRESULT;
    type Service = unsafe extern "system" fn(*mut c_void, *const GUID, Out) -> HRESULT;
    let client = activate(dev, &IID_AUDIO_CLIENT).ok_or(-1)?;
    unsafe {
        // shared, half a second of buffer
        let r = client.f::<Init>(3)(client.0, 0, flags, 5_000_000, 0, format, std::ptr::null());
        if r < 0 {
            return Err(r);
        }
        let mut p: *mut c_void = std::ptr::null_mut();
        let r = client.f::<Service>(14)(client.0, service, &mut p);
        if r < 0 || p.is_null() {
            return Err(r);
        }
        Ok(Stream { client, service: Com(p) })
    }
}

/// A recording stream in the device's own format.
struct Mic {
    s: Stream,
    /// The WAVEFORMATEX, with its extra bytes.
    format: Vec<u8>,
    frame: usize,
}
impl Mic {
    fn open(dev: &Com) -> Result<Mic, HRESULT> {
        type Format = unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> HRESULT;
        let ac = activate(dev, &IID_AUDIO_CLIENT).ok_or(-1)?;
        let format = unsafe {
            let mut p: *mut u8 = std::ptr::null_mut();
            let r = ac.f::<Format>(8)(ac.0, &mut p);
            if r < 0 || p.is_null() {
                return Err(r);
            }
            let extra = u16::from_le_bytes([*p.add(16), *p.add(17)]) as usize;
            let v = std::slice::from_raw_parts(p, 18 + extra).to_vec();
            CoTaskMemFree(p as *mut c_void);
            v
        };
        let s = stream(dev, format.as_ptr(), 0, &IID_CAPTURE)?;
        let r = unsafe { s.client.f::<NoArgs>(10)(s.client.0) };
        if r < 0 {
            return Err(r);
        }
        let frame = u16::from_le_bytes([format[12], format[13]]) as usize;
        Ok(Mic { s, format, frame })
    }
    /// Take what was recorded since the last call; false when the device is gone.
    fn read(&self, mut out: Option<&mut Vec<u8>>) -> bool {
        type Get = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> HRESULT;
        type Release = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
        let c = &self.s.service;
        loop {
            let (mut p, mut n, mut flags): (*mut u8, u32, u32) = (std::ptr::null_mut(), 0, 0);
            let r = unsafe { c.f::<Get>(3)(c.0, &mut p, &mut n, &mut flags, std::ptr::null_mut(), std::ptr::null_mut()) };
            if r < 0 {
                return false;
            }
            if n == 0 {
                return true; // AUDCLNT_S_BUFFER_EMPTY
            }
            let len = n as usize * self.frame;
            if let Some(o) = out.as_deref_mut() {
                if flags & 2 /*AUDCLNT_BUFFERFLAGS_SILENT*/ != 0 || p.is_null() {
                    o.resize(o.len() + len, 0);
                } else {
                    o.extend_from_slice(unsafe { std::slice::from_raw_parts(p, len) });
                }
            }
            unsafe { c.f::<Release>(4)(c.0, n) };
        }
    }
}

/// Play samples to the end, or until `go_on` says no.
fn play_pcm(dev: &Com, format: &[u8], data: &[u8], go_on: impl Fn() -> bool) -> bool {
    type Get = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> HRESULT;
    type Release = unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT;
    let frame = u16::from_le_bytes([format[12], format[13]]).max(1) as usize;
    let Ok(s) = stream(dev, format.as_ptr(), CONVERT, &IID_RENDER) else { return false };
    let mut size = 0u32;
    let mut at = 0;
    let mut started = false;
    unsafe {
        if s.client.f::<OutU32>(4)(s.client.0, &mut size) < 0 {
            return false;
        }
        while go_on() {
            let mut queued = 0u32;
            if s.client.f::<OutU32>(6)(s.client.0, &mut queued) < 0 {
                return false;
            }
            let n = (size.saturating_sub(queued) as usize).min((data.len() - at) / frame);
            if n > 0 {
                let mut p: *mut u8 = std::ptr::null_mut();
                if s.service.f::<Get>(3)(s.service.0, n as u32, &mut p) < 0 || p.is_null() {
                    return false;
                }
                std::ptr::copy_nonoverlapping(data[at..].as_ptr(), p, n * frame);
                s.service.f::<Release>(4)(s.service.0, n as u32, 0);
                at += n * frame;
            } else if queued == 0 {
                break;
            }
            if !started {
                started = s.client.f::<NoArgs>(10)(s.client.0) >= 0;
                if !started {
                    return false;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    true
}

/// A soft tone in the left channel, then in the right one: 16 bit stereo.
fn chime(rate: u32) -> Vec<u8> {
    let mut out = vec![];
    let len = rate as usize * 7 / 10;
    for (right, hz) in [(false, 523.25f64), (true, 659.25)] {
        for i in 0..len {
            let t = i as f64 / rate as f64;
            // quick rise, slow fall
            let env = (t / 0.01).min(1.0) * (-5.0 * t).exp() * (1.0 - i as f64 / len as f64);
            let v = ((t * hz * std::f64::consts::TAU).sin() * env * 0.35 * 32767.0) as i16;
            let (l, r) = if right { (0, v) } else { (v, 0) };
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
    }
    out
}

fn meter(dev: &Com) -> Option<Com> {
    activate(dev, &IID_METER)
}
/// None when the device is gone.
fn peak(m: &Com) -> Option<f32> {
    let mut v = 0f32;
    let r = unsafe { m.f::<unsafe extern "system" fn(*mut c_void, *mut f32) -> HRESULT>(3)(m.0, &mut v) };
    (r == 0).then(|| v.clamp(0.0, 1.0))
}
/// Where the bar ends for a peak: 60 dB, so that quiet speech shows too.
fn shown(peak: f32) -> f32 {
    if peak <= 0.001 { 0.0 } else { (1.0 + peak.log10() / 3.0).clamp(0.0, 1.0) }
}

#[derive(Clone, PartialEq)]
enum Phase {
    /// Test sound of an output device.
    Sound,
    Recording,
    Playing,
}
#[derive(Clone, Copy, PartialEq)]
enum Block {
    /// A Bluetooth headset plays in lower quality while its microphone is open.
    Bluetooth,
    Denied,
    Failed,
}
#[derive(Default)]
struct State {
    /// Devices whose meter is on the page: id, input, where.
    wanted: Vec<(String, bool, RECT)>,
    level: HashMap<String, f32>,
    blocked: HashMap<String, Block>,
    /// The test that runs; `run` tells an ended one from its successor.
    test: Option<(String, Phase)>,
    run: u32,
    /// Loudest level (0 to 1) of the last microphone test, or why there is none.
    result: HashMap<String, Result<f32, Block>>,
}

pub struct Levels {
    st: Arc<Mutex<State>>,
}
impl Levels {
    pub fn new(hwnd: HWND) -> Levels {
        let st = Arc::new(Mutex::new(State::default()));
        let weak = Arc::downgrade(&st);
        std::thread::spawn(move || {
            com_init();
            watch(hwnd, weak);
        });
        Levels { st }
    }
    /// Before drawing: forget the meters of the last paint.
    pub fn begin(&self) {
        self.st.lock().unwrap().wanted.clear();
    }
    /// The level of a device and its test button (`id`).
    pub fn draw(&self, p: &mut Pen, dev: &str, capture: bool, level: i32, id: u32) {
        let mut st = self.st.lock().unwrap();
        let test = st.test.as_ref().filter(|t| t.0 == dev).map(|t| t.1.clone());
        if capture {
            let result;
            let desc = match (&test, st.result.get(dev), st.blocked.get(dev)) {
                (Some(Phase::Recording), ..) => tr!("Recording. Say something..."),
                (Some(_), ..) => tr!("Playing what was recorded"),
                (_, Some(Err(b)), _) => why(*b),
                (_, Some(Ok(v)), _) => {
                    result = if *v < 0.01 { tr!("Nothing was heard. Check that the microphone isn't muted.").to_string() } else { tf!("The loudest moment reached {0}% of the highest level", (v * 100.0).round()) };
                    &result
                }
                (_, _, Some(b)) => why(*b),
                _ => tr!("Records 5 seconds, then plays them back"),
            };
            p.native_row(tr!("Test your microphone"), desc, level, Ctl::Button(if test.is_some() { tr!("Stop") } else { tr!("Start test") }.into()), true, id);
        } else {
            p.native_row(tr!("Play a test sound"), tr!("First on the left, then on the right"), level, Ctl::Button(if test.is_some() { tr!("Stop") } else { tr!("Test") }.into()), true, id);
        }
        let y = p.y;
        p.native_row(if capture { tr!("Input level") } else { tr!("Output level") }, "", level, Ctl::None, true, 0);
        let w = p.s(230).min(p.w / 2);
        let r = crate::gfx::rcw(p.x + p.w - p.s(16) - w, (y + p.y) / 2 - p.s(4), w, p.s(8));
        if r.bottom >= p.clip.top && r.top <= p.clip.bottom {
            let v = st.level.get(dev).copied().unwrap_or(0.0);
            crate::gfx::round_fill(p.dc, &r, p.s(4), p.t.border);
            if v > 0.0 {
                let on = crate::gfx::rcw(r.left, r.top, ((w as f32 * v) as i32).max(p.s(8)), p.s(8));
                crate::gfx::round_fill(p.dc, &on, p.s(4), p.t.accent);
            }
        }
        st.wanted.push((dev.to_string(), capture, r));
    }

    /// The test button of a device: start, or stop the test that runs.
    pub fn test(&self, hwnd: HWND, dev: String, capture: bool) {
        let mut st = self.st.lock().unwrap();
        st.run += 1;
        let run = st.run;
        let stop = st.test.take().is_some_and(|t| t.0 == dev);
        if !stop {
            st.test = Some((dev.clone(), if capture { Phase::Recording } else { Phase::Sound }));
            st.result.remove(&dev);
            let weak = Arc::downgrade(&self.st);
            std::thread::spawn(move || {
                com_init();
                let r = if capture { test_mic(hwnd, &weak, run, &dev) } else { test_sound(&weak, run, &dev) };
                if let Some(st) = weak.upgrade() {
                    let mut st = st.lock().unwrap();
                    if st.run == run {
                        st.test = None;
                        if let Some(r) = r {
                            st.result.insert(dev, r);
                        }
                    }
                }
                invalidate(hwnd);
            });
        }
        drop(st);
        invalidate(hwnd);
    }
}

fn why(b: Block) -> &'static str {
    match b {
        Block::Bluetooth => tr!("The level shows during a test. Bluetooth sound can get worse while the microphone is in use."),
        Block::Denied => tr!("Windows doesn't let apps use the microphone. See Microphone privacy."),
        Block::Failed => tr!("The device couldn't be opened. Another app may be using it alone."),
    }
}
fn block(r: HRESULT) -> Block {
    if r == ACCESS_DENIED { Block::Denied } else { Block::Failed }
}

/// True while the page is open and test `run` wasn't stopped.
fn running(st: &Weak<Mutex<State>>, run: u32) -> bool {
    st.upgrade().is_some_and(|s| s.lock().unwrap().run == run)
}
fn test_sound(st: &Weak<Mutex<State>>, run: u32, id: &str) -> Option<Result<f32, Block>> {
    let f = Fmt::new(2, 48000, 16, 16, 0, true);
    let ok = device_by_id(id).is_some_and(|d| play_pcm(&d, &f.0, &chime(48000), || running(st, run)));
    if !ok {
        warn!("test sound: the device couldn't play");
    }
    None
}
fn test_mic(hwnd: HWND, st: &Weak<Mutex<State>>, run: u32, id: &str) -> Option<Result<f32, Block>> {
    let Some(dev) = device_by_id(id) else { return Some(Err(Block::Failed)) };
    let mic = match Mic::open(&dev) {
        Ok(m) => m,
        Err(e) => return Some(Err(block(e))),
    };
    let m = meter(&dev);
    let (mut data, mut top) = (vec![], 0f32);
    let start = Instant::now();
    while start.elapsed() < RECORD {
        if !running(st, run) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(30));
        if !mic.read(Some(&mut data)) {
            return Some(Err(Block::Failed));
        }
        top = top.max(m.as_ref().and_then(peak).unwrap_or(0.0));
    }
    let format = mic.format.clone();
    drop(mic);
    {
        let st = st.upgrade()?;
        let mut st = st.lock().unwrap();
        if st.run != run {
            return None;
        }
        st.test = Some((id.to_string(), Phase::Playing));
    }
    invalidate(hwnd);
    let out = create(&CLSID_ENUMERATOR, &IID_ENUMERATOR).map(|en| default_of(&en, wca::RENDER, 1)).and_then(|id| device_by_id(&id));
    if !out.is_some_and(|d| play_pcm(&d, &format, &data, || running(st, run))) {
        warn!("microphone test: the recording couldn't be played");
    }
    Some(Ok(top))
}

struct Open {
    id: String,
    meter: Option<Com>,
    /// The microphone's meter only moves while something records.
    mic: Option<Mic>,
    /// Since when it doesn't answer (the audio service was restarted, say): opened again after a while.
    dead: Option<Instant>,
}
/// Follow the meters on the page until it closes.
fn watch(hwnd: HWND, st: Weak<Mutex<State>>) {
    let mut open: Vec<Open> = vec![];
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let seen = unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(GetAncestor(hwnd, 2 /*GA_ROOT*/)) == 0 };
        let wanted: Vec<(String, bool, RECT)> = match st.upgrade() {
            None => return,
            Some(_) if !seen => vec![],
            Some(s) => s.lock().unwrap().wanted.clone(),
        };
        open.retain(|o| wanted.iter().any(|w| w.0 == o.id) && !o.dead.is_some_and(|t| t.elapsed() > Duration::from_secs(2)));
        let mut blocked: Vec<(String, Option<Block>)> = vec![];
        for (id, capture, _) in &wanted {
            if open.iter().any(|o| o.id == *id) {
                continue;
            }
            let dev = device_by_id(id);
            let mut o = Open { id: id.clone(), meter: dev.as_ref().and_then(meter), mic: None, dead: None };
            if let Some(d) = dev.as_ref().filter(|_| *capture) {
                if store_text(d, &PK_ENUMERATOR).to_uppercase().starts_with("BTH") {
                    blocked.push((id.clone(), Some(Block::Bluetooth)));
                } else {
                    match Mic::open(d) {
                        Ok(m) => {
                            o.mic = Some(m);
                            blocked.push((id.clone(), None));
                        }
                        Err(e) => blocked.push((id.clone(), Some(block(e)))),
                    }
                }
            }
            open.push(o);
        }
        let levels: Vec<f32> = open
            .iter_mut()
            .map(|o| {
                let gone = o.mic.as_ref().is_some_and(|m| !m.read(None));
                let v = o.meter.as_ref().and_then(peak);
                if (gone || v.is_none()) && o.dead.is_none() {
                    o.dead = Some(Instant::now());
                }
                shown(v.unwrap_or(0.0))
            })
            .collect();
        let Some(s) = st.upgrade() else { return };
        let mut s = s.lock().unwrap();
        for (id, b) in blocked {
            let old = match b {
                Some(b) => s.blocked.insert(id, b),
                None => s.blocked.remove(&id),
            };
            if old != b {
                invalidate(hwnd);
            }
        }
        for (o, v) in open.iter().zip(levels) {
            let old = s.level.get(&o.id).copied().unwrap_or(0.0);
            // falls slower than it rises
            let v = if v >= old { v } else { (old - 0.06).max(v) };
            if (v - old).abs() > 0.002 {
                s.level.insert(o.id.clone(), v);
                for w in wanted.iter().filter(|w| w.0 == o.id) {
                    unsafe { InvalidateRect(hwnd, &w.2, 0) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_scale() {
        assert_eq!(shown(0.0), 0.0);
        assert_eq!(shown(1.0), 1.0);
        assert!((shown(0.1) - 2.0 / 3.0).abs() < 1e-4);
    }
    #[test]
    fn test_sound_is_left_then_right() {
        let c = chime(8000);
        let ch = |r: std::ops::Range<usize>, k: usize| c[r].chunks(4).any(|f| f[k] != 0 || f[k + 1] != 0);
        let half = c.len() / 2;
        assert!(ch(0..half, 0) && !ch(0..half, 2));
        assert!(!ch(half..c.len(), 0) && ch(half..c.len(), 2));
    }
}
