//! The window: live preview, toolbar on top, shutter bar at the bottom.

use crate::camera::{list_devices, Capture, Event, WM_EVENT};
use crate::gui::*;
use crate::live;
use crate::mf::{Device, Error, Frame, Mode};
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub const CLASS: &str = "RustyCameraWindow";
const APP: &str = "RustyCamera";

const TIMER_COUNTDOWN: usize = 1;
const TIMER_TOAST: usize = 2;
const TIMER_DEVICES: usize = 3;
const TIMER_FLASH: usize = 4;

// the bars are dark in both themes, so the picture stands out
const BAR: u32 = rgb(28, 28, 28);
const BAR_HOVER: u32 = rgb(60, 60, 60);
const STAGE: u32 = rgb(12, 12, 12);
const WHITE: u32 = rgb(255, 255, 255);
const GREY: u32 = rgb(150, 150, 150);
const RED: u32 = rgb(224, 49, 49);
const ACCENT: u32 = DARK.accent;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: isize, out: *mut *mut u16) -> i32;
    fn ShellExecuteW(h: HWND, verb: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoTaskMemFree(p: *mut c_void);
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    #[allow(clashing_extern_declarations)]
    fn GetLocalTime(t: *mut SystemTime);
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Device,
    Size,
    Timer,
    Grid,
    Mirror,
    Mic,
    Folder,
    Shutter,
    PhotoMode,
    VideoMode,
    Last,
    Privacy,
    Retry,
}

struct Ui {
    look: Look,
    hwnd: HWND,
    devices: Vec<Device>,
    /// The chosen camera's id, and the size chosen for it.
    device: String,
    size: Option<(u32, u32)>,
    /// Pictures a second at that size; 0: as many as there are.
    rate: u32,
    capture: Option<Capture>,
    captures: usize,
    modes: Vec<Mode>,
    mode: Option<Mode>,
    /// Why there is no picture; shown in its place.
    status: String,
    /// The status is about Windows' camera permission.
    denied: bool,
    video: bool,
    mirror: bool,
    grid: bool,
    mic: bool,
    /// Self-timer, in seconds.
    delay: u32,
    countdown: u32,
    /// A video was asked for; the time counts from when it really started.
    recording: bool,
    since: Option<Instant>,
    flash: bool,
    toast: String,
    last: Option<(String, Frame)>,
    hits: Vec<(RECT, Hit)>,
    hover: Option<Hit>,
}

pub fn run() {
    let s = load_settings(APP);
    let get = |k: &str| s.iter().find(|x| x.0 == k).map(|x| x.1.as_str());
    let ui = Ui {
        look: Look::new(),
        hwnd: 0,
        devices: vec![],
        device: get("camera").unwrap_or("").to_string(),
        size: get("size").and_then(|v| v.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))),
        rate: get("rate").and_then(|v| v.parse().ok()).unwrap_or(0),
        capture: None,
        captures: 0,
        modes: vec![],
        mode: None,
        status: tr!("Looking for cameras…").into(),
        denied: false,
        video: get("mode") == Some("video"),
        mirror: get("mirror") != Some("0"),
        grid: get("grid") == Some("1"),
        mic: get("microphone") != Some("0"),
        delay: get("timer").and_then(|v| v.parse().ok()).filter(|d| [0, 2, 5, 10].contains(d)).unwrap_or(0),
        countdown: 0,
        recording: false,
        since: None,
        flash: false,
        toast: String::new(),
        last: None,
        hits: vec![],
        hover: None,
    };
    crate::gui::run(CLASS, "Rusty Camera", 960, 680, ui);
}

/// Pictures\Camera Roll, where Windows' Camera app saves too.
fn folder() -> std::path::PathBuf {
    const PICTURES: Guid = Guid(0x33E28130, 0x4E1E, 0x4676, [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB]);
    let mut p = std::ptr::null_mut::<u16>();
    let pictures = unsafe {
        let r = SHGetKnownFolderPath(&PICTURES, 0, 0, &mut p);
        let s = if r >= 0 && !p.is_null() {
            let n = (0..).take_while(|&i| *p.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        } else {
            format!("{}\\Pictures", std::env::var("USERPROFILE").unwrap_or_default())
        };
        CoTaskMemFree(p as *mut c_void);
        s
    };
    std::path::PathBuf::from(pictures).join("Camera Roll")
}

fn new_file(prefix: &str, ext: &str) -> std::io::Result<String> {
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    let mut t = SystemTime::default();
    unsafe { GetLocalTime(&mut t) };
    let name = format!("{prefix} {:04}-{:02}-{:02} {:02}.{:02}.{:02}.{:03}.{ext}", t.year, t.month, t.day, t.hour, t.minute, t.second, t.ms);
    Ok(dir.join(name).to_string_lossy().into_owned())
}

fn open(target: &str) {
    unsafe { ShellExecuteW(0, std::ptr::null(), wz(target).as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
}

/// A page of the settings: in Rusty Explorer's Control Panel when it is installed beside this program, in Windows' own otherwise.
fn open_settings(uri: &str) {
    let explorer = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.join("Rusty Explorer").join("rusty-explorer.exe")));
    let ours = explorer.filter(|e| e.is_file()).is_some_and(|e| std::process::Command::new(e).args(["--control-panel", uri]).spawn().is_ok());
    if !ours {
        open(uri);
    }
}

/// The largest rectangle with the picture's shape, centered.
fn fit(r: &RECT, w: i32, h: i32) -> RECT {
    let (w, h) = (w.max(1) as i64, h.max(1) as i64);
    let (rw, rh) = (r.w().max(1) as i64, r.h().max(1) as i64);
    let (pw, ph) = if rw * h > rh * w { (rh * w / h, rh) } else { (rw, rw * h / w) };
    let x = r.left + ((rw - pw) / 2) as i32;
    let y = r.top + ((rh - ph) / 2) as i32;
    RECT::new(x, y, x + pw as i32, y + ph as i32)
}

impl Ui {
    fn save(&self) {
        let on = |b: bool| (b as u8).to_string();
        save_settings(
            APP,
            &[
                ("camera", self.device.clone()),
                ("size", self.size.map(|(w, h)| format!("{w}x{h}")).unwrap_or_default()),
                ("rate", self.rate.to_string()),
                ("mode", if self.video { "video" } else { "photo" }.into()),
                ("mirror", on(self.mirror)),
                ("grid", on(self.grid)),
                ("microphone", on(self.mic)),
                ("timer", self.delay.to_string()),
            ],
        );
    }

    fn start(&mut self) {
        self.captures += 1;
        self.mode = None;
        self.modes.clear();
        self.denied = false;
        self.status = tr!("Starting the camera…").into();
        self.capture = Some(Capture::start(self.hwnd, self.captures, self.device.clone(), (self.size, self.rate), self.mirror, self.capture.take()));
        redraw(self.hwnd);
    }

    fn devices_changed(&mut self, r: Result<Vec<Device>, Error>) {
        match r {
            Ok(d) => self.devices = d,
            Err(e) => {
                self.devices.clear();
                self.status = e.0;
                return;
            }
        }
        if self.devices.is_empty() {
            if let Some(c) = &self.capture {
                c.stop();
            }
            self.mode = None;
            self.denied = false;
            self.status = tr!("No camera found. Connect one and it will show up here.").into();
            return;
        }
        if let Some(d) = self.devices.iter().find(|d| same_camera(&d.id, &self.device)) {
            self.device = d.id.clone();
        }
        let known = self.devices.iter().any(|d| d.id == self.device);
        if !known {
            self.device = self.devices[0].id.clone();
            (self.size, self.rate) = (None, 0);
        }
        // leave a working camera alone
        if !known || self.mode.is_none() {
            self.start();
        }
    }

    fn failed(&mut self, e: Error) {
        self.mode = None;
        self.cancel_countdown();
        self.denied = e.1 == 0x8007_0005;
        self.status = match e.1 {
            0x8007_0005 => tr!("Windows doesn't let desktop apps use the camera. Turn on camera access in Settings.").into(),
            // MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED, sharing violation
            0xC00D_3704 | 0xC00D_3EA3 | 0x8007_0020 => tr!("Another app is using the camera. Close it and try again.").into(),
            // MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED
            0xC00D_3EA2 => tr!("The camera was disconnected.").into(),
            _ => tf!("The camera can't be used. {0}", e.0),
        };
    }

    fn event(&mut self, capture: usize, e: Event) {
        let current = self.capture.as_ref().is_some_and(|c| c.id == capture);
        match e {
            Event::Devices(d) => self.devices_changed(d),
            Event::Opened(modes, mode) if current => {
                self.modes = modes;
                self.mode = Some(mode);
                self.status.clear();
            }
            Event::Failed(e) if current => self.failed(e),
            Event::Recording(sound_ok) if current => {
                self.since = Some(Instant::now());
                self.live(true);
                if !sound_ok {
                    self.toast(tr!("Recording without sound: the microphone can't be used"));
                }
            }
            Event::Photo(r) => self.saved(r, tr!("Photo")),
            Event::Video(r) => {
                if current {
                    self.recording = false;
                    self.since = None;
                    self.live(false);
                }
                self.saved(r, tr!("Video"));
            }
            _ => {}
        }
        redraw(self.hwnd);
    }

    fn saved(&mut self, r: Result<(String, Frame), Error>, what: &str) {
        match r {
            Ok(last) => {
                self.toast(&tf!("{0} saved in Camera Roll", what));
                self.last = Some(last);
            }
            Err(e) => self.toast(&tf!("{0} not saved. {1}", what, e.0)),
        }
    }

    fn toast(&mut self, s: &str) {
        self.toast = s.to_string();
        unsafe { SetTimer(self.hwnd, TIMER_TOAST, 4000, std::ptr::null()) };
        redraw(self.hwnd);
    }

    fn cancel_countdown(&mut self) {
        self.countdown = 0;
        unsafe { KillTimer(self.hwnd, TIMER_COUNTDOWN) };
    }

    // ---- actions ----

    /// The card of Rusty Explorer that says how long the recording is, also while this window is behind others.
    fn live(&self, on: bool) {
        if !on {
            live::end(self.hwnd, "recording");
            return;
        }
        let what = if self.mic { tr!("Video with sound") } else { tr!("Video without sound") };
        live::show(
            self.hwnd,
            vec![
                ("id", "recording".into()),
                ("app", "Rusty Camera".into()),
                ("title", tr!("Recording").into()),
                ("text", what.into()),
                ("glyph", "E714".into()),
                ("color", "#E03131".into()),
                ("since", 0f64.into()),
                ("buttons", live::json::Json::Arr(vec![live::button("stop", tr!("Stop"))])),
            ],
        );
    }

    fn shutter(&mut self) {
        if self.mode.is_none() {
            return;
        }
        if self.recording {
            // the file is ready when Event::Video comes back
            if let Some(c) = &self.capture {
                *c.shared.record.lock().unwrap() = None;
            }
        } else if self.countdown > 0 {
            self.cancel_countdown();
        } else if self.delay > 0 {
            self.countdown = self.delay;
            unsafe { SetTimer(self.hwnd, TIMER_COUNTDOWN, 1000, std::ptr::null()) };
        } else {
            self.take();
        }
    }

    fn take(&mut self) {
        let file = if self.video { new_file(tr!("Video"), "mp4") } else { new_file(tr!("Photo"), "jpg") };
        let path = match file {
            Ok(p) => p,
            Err(e) => return self.toast(&tf!("Can't write to Camera Roll: {0}", e)),
        };
        let Some(c) = &self.capture else { return };
        if self.video {
            *c.shared.record.lock().unwrap() = Some((path, self.mic));
            self.recording = true;
        } else {
            *c.shared.photo.lock().unwrap() = Some(path);
            self.flash = true;
            unsafe { SetTimer(self.hwnd, TIMER_FLASH, 90, std::ptr::null()) };
        }
    }

    fn enabled(&self, h: Hit) -> bool {
        match h {
            Hit::Shutter => self.mode.is_some(),
            // these would restart the camera or change the video being recorded
            Hit::Device | Hit::Size | Hit::Mic | Hit::PhotoMode | Hit::VideoMode | Hit::Timer => !self.recording && self.countdown == 0,
            _ => true,
        }
    }

    fn click(&mut self, h: Hit) {
        if !self.enabled(h) {
            return;
        }
        match h {
            Hit::Shutter => self.shutter(),
            Hit::Device => {
                let items: Vec<(String, bool)> = self.devices.iter().map(|d| (d.name.clone(), d.id == self.device)).collect();
                if let Some(d) = self.pick(h, &items).and_then(|i| self.devices.get(i).cloned()) {
                    if d.id != self.device || self.mode.is_none() {
                        self.device = d.id;
                        (self.size, self.rate) = (None, 0);
                        self.start();
                    }
                }
            }
            Hit::Size => {
                let now = self.mode.map(|m| (m.w, m.h));
                let items: Vec<(String, bool)> = self.modes.iter().map(|m| (format!("{} \u{00D7} {}   {:.0} fps", m.w, m.h, m.fps()), Some((m.w, m.h)) == now)).collect();
                if let Some(m) = self.pick(h, &items).and_then(|i| self.modes.get(i).copied()) {
                    self.size = Some((m.w, m.h));
                    // (the fastest of that size: it was chosen without one)
                    let slower = std::mem::take(&mut self.rate) != 0;
                    if self.size != now || slower {
                        self.start();
                    }
                }
            }
            Hit::Timer => {
                self.delay = match self.delay {
                    0 => 2,
                    2 => 5,
                    5 => 10,
                    _ => 0,
                }
            }
            Hit::Grid => self.grid = !self.grid,
            Hit::Mirror => {
                self.mirror = !self.mirror;
                if let Some(c) = &self.capture {
                    c.shared.mirror.store(self.mirror, Ordering::Relaxed);
                }
            }
            Hit::Mic => self.mic = !self.mic,
            Hit::PhotoMode => self.video = false,
            Hit::VideoMode => self.video = true,
            Hit::Folder => {
                let dir = folder();
                let _ = std::fs::create_dir_all(&dir);
                open(&dir.to_string_lossy());
            }
            Hit::Last => {
                if let Some((path, _)) = &self.last {
                    open(path);
                }
            }
            Hit::Privacy => open_settings("ms-settings:privacy-webcam"),
            Hit::Retry => {
                self.status = tr!("Looking for cameras…").into();
                self.denied = false;
                list_devices(self.hwnd);
            }
        }
        self.save();
        redraw(self.hwnd);
    }

    fn pick(&mut self, h: Hit, items: &[(String, bool)]) -> Option<usize> {
        let r = self.hits.iter().find(|x| x.1 == h)?.0;
        if items.is_empty() {
            return None;
        }
        self.hover = None;
        menu(self.hwnd, r.left, r.bottom, items)
    }

    // ---- painting ----

    fn hot(&self, h: Hit) -> bool {
        self.hover == Some(h) && self.enabled(h)
    }

    /// An icon button of the top bar; lit when its option is on.
    fn icon(&mut self, dc: HDC, r: RECT, glyph: &str, label: &str, on: bool, h: Hit) {
        if self.hot(h) {
            round_rect(dc, &r, self.look.sc(6), BAR_HOVER);
        }
        let color = if on { ACCENT } else if self.enabled(h) { WHITE } else { GREY };
        let mid = r.top + self.look.sc(24);
        text(dc, &RECT::new(r.left, r.top + self.look.sc(4), r.right, mid), glyph, self.look.icons(16), color, CENTER);
        text(dc, &RECT::new(r.left, mid, r.right, r.bottom), label, self.look.font(11, 400), color, CENTER);
        self.hits.push((r, h));
    }

    /// A text button; returns its right edge.
    fn label(&mut self, dc: HDC, x: i32, y: i32, height: i32, s: &str, on: bool, h: Hit) -> i32 {
        let font = self.look.font(14, if on { 600 } else { 400 });
        let r = RECT::new(x, y, x + text_width(dc, s, font) + self.look.sc(24), y + height);
        if self.hot(h) {
            round_rect(dc, &r, self.look.sc(6), BAR_HOVER);
        }
        let color = if on { ACCENT } else if self.enabled(h) { WHITE } else { GREY };
        text(dc, &r, s, font, color, CENTER);
        self.hits.push((r, h));
        r.right
    }

    fn paint_top(&mut self, dc: HDC, w: i32, bar: i32) {
        fill(dc, &RECT::new(0, 0, w, bar), BAR);
        let pad = self.look.sc(6);
        let bw = self.look.sc(60);
        let delay = if self.delay == 0 { tr!("Timer").to_string() } else { format!("{} s", self.delay) };
        let icons = [
            ("\u{E916}", delay.as_str(), self.delay > 0, Hit::Timer),
            ("\u{E80A}", tr!("Grid"), self.grid, Hit::Grid),
            ("\u{E8AB}", tr!("Mirror"), self.mirror, Hit::Mirror),
            ("\u{E720}", if self.mic { tr!("Mic on") } else { tr!("Mic off") }, self.mic, Hit::Mic),
            ("\u{E838}", tr!("Folder"), false, Hit::Folder),
        ];
        let mut x = w - pad - bw * icons.len() as i32;
        let left_end = x;
        for (glyph, label, on, h) in icons {
            self.icon(dc, RECT::new(x, pad, x + bw, bar - pad), glyph, label, on, h);
            x += bw;
        }
        // camera and size, as far as there is room
        let mut x = pad;
        if let Some(name) = self.devices.iter().find(|d| d.id == self.device).map(|d| d.name.clone()) {
            let short: String = name.chars().take(28).collect();
            let s = format!("{short}  \u{25BE}");
            if x + text_width(dc, &s, self.look.font(14, 400)) + self.look.sc(24) < left_end {
                x = self.label(dc, x, pad, bar - pad * 2, &s, false, Hit::Device);
            }
        }
        if let Some(m) = self.mode {
            let s = format!("{} \u{00D7} {}  \u{25BE}", m.w, m.h);
            if x + text_width(dc, &s, self.look.font(14, 400)) + self.look.sc(24) < left_end {
                self.label(dc, x, pad, bar - pad * 2, &s, false, Hit::Size);
            }
        }
    }

    fn paint_stage(&mut self, dc: HDC, r: RECT) {
        fill(dc, &r, STAGE);
        let frame = self.capture.as_ref().filter(|_| self.mode.is_some()).and_then(|c| c.shared.frame.lock().unwrap().clone());
        if let Some(f) = frame {
            let p = fit(&r, f.w as i32, f.h as i32);
            if self.flash {
                fill(dc, &p, WHITE);
            } else {
                picture(dc, &p, f.w as i32, f.h as i32, &f.px);
            }
            if self.grid {
                for i in 1..3 {
                    let (x, y) = (p.left + p.w() * i / 3, p.top + p.h() * i / 3);
                    fill(dc, &RECT::new(x, p.top, x + 1, p.bottom), rgb(210, 210, 210));
                    fill(dc, &RECT::new(p.left, y, p.right, y + 1), rgb(210, 210, 210));
                }
            }
        } else if !self.status.is_empty() {
            let mid = (r.top + r.bottom) / 2;
            let pad = self.look.sc(24);
            text(dc, &RECT::new(r.left, mid - self.look.sc(90), r.right, mid - self.look.sc(24)), "\u{E722}", self.look.icons(48), GREY, CENTER);
            text(dc, &RECT::new(r.left + pad, mid - self.look.sc(10), r.right - pad, mid + self.look.sc(50)), &self.status, self.look.font(16, 400), WHITE, DT_CENTER | DT_WORDBREAK);
            if !self.status.ends_with('\u{2026}') {
                let (s, h) = if self.denied { (tr!("Open camera settings"), Hit::Privacy) } else { (tr!("Try again"), Hit::Retry) };
                let w = text_width(dc, s, self.look.font(14, 600)) + self.look.sc(24);
                self.label(dc, (r.left + r.right - w) / 2, mid + self.look.sc(54), self.look.sc(34), s, true, h);
            }
        }
        if self.countdown > 0 {
            text(dc, &r, &self.countdown.to_string(), self.look.font(140, 600), WHITE, CENTER);
        }
        if self.recording {
            let secs = self.since.map_or(0, |s| s.elapsed().as_secs());
            let s = if self.since.is_some() { format!("\u{25CF}  {:02}:{:02}", secs / 60, secs % 60) } else { "Starting\u{2026}".into() };
            self.pill(dc, &r, r.top + self.look.sc(12), &s, RED);
        }
        if !self.toast.is_empty() {
            let s = self.toast.clone();
            self.pill(dc, &r, r.bottom - self.look.sc(48), &s, BAR);
        }
    }

    fn pill(&self, dc: HDC, r: &RECT, y: i32, s: &str, bg: u32) {
        let font = self.look.font(14, 600);
        let w = (text_width(dc, s, font) + self.look.sc(32)).min(r.w());
        let x = (r.left + r.right - w) / 2;
        let p = RECT::new(x, y, x + w, y + self.look.sc(34));
        round_rect(dc, &p, self.look.sc(17), bg);
        text(dc, &p.inset(self.look.sc(8)), s, font, WHITE, CENTER | DT_END_ELLIPSIS);
    }

    fn paint_bottom(&mut self, dc: HDC, w: i32, r: RECT) {
        fill(dc, &r, BAR);
        let (cx, cy) = (w / 2, (r.top + r.bottom) / 2);
        // shutter: a ring with a disc (photo), a red disc (video) or a red square (recording)
        let rad = self.look.sc(32);
        let ring = RECT::new(cx - rad, cy - rad, cx + rad, cy + rad);
        let on = self.enabled(Hit::Shutter);
        ellipse(dc, &ring, BAR, if on { WHITE } else { GREY }, self.look.sc(3));
        let color = match (on, self.video) {
            (false, _) => GREY,
            (true, true) => RED,
            (true, false) if self.hot(Hit::Shutter) => rgb(225, 225, 225),
            _ => WHITE,
        };
        if self.recording {
            round_rect(dc, &ring.inset(self.look.sc(20)), self.look.sc(3), RED);
        } else {
            ellipse(dc, &ring.inset(self.look.sc(if self.hot(Hit::Shutter) { 6 } else { 7 })), color, color, 1);
        }
        self.hits.push((ring, Hit::Shutter));
        // photo / video
        let h = self.look.sc(34);
        let x = self.label(dc, self.look.sc(12), cy - h / 2, h, tr!("Photo"), !self.video, Hit::PhotoMode);
        self.label(dc, x, cy - h / 2, h, tr!("Video"), self.video, Hit::VideoMode);
        // the last photo or video
        let n = self.look.sc(64);
        let slot = RECT::new(w - self.look.sc(16) - n, cy - n / 2, w - self.look.sc(16), cy + n / 2);
        if let Some((_, f)) = &self.last {
            let p = fit(&slot, f.w as i32, f.h as i32);
            fill(dc, &p.inset(-self.look.sc(2)), if self.hover == Some(Hit::Last) { ACCENT } else { GREY });
            picture(dc, &p, f.w as i32, f.h as i32, &f.px);
            self.hits.push((slot, Hit::Last));
        }
    }
}

/// The same camera, whatever a program wants of it: that is the last part of its path.
fn same_camera(a: &str, b: &str) -> bool {
    let of = |s: &str| s.split("#{").next().unwrap_or("").to_lowercase();
    !a.is_empty() && of(a) == of(b)
}

impl App for Ui {
    fn look(&mut self) -> &mut Look {
        &mut self.look
    }

    fn min_size(&self) -> (i32, i32) {
        (480, 420)
    }

    fn created(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        list_devices(hwnd);
    }

    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        self.hits.clear();
        let (top, bottom) = (self.look.sc(56), self.look.sc(92));
        self.paint_stage(dc, RECT::new(0, top, w, h - bottom));
        self.paint_top(dc, w, top);
        self.paint_bottom(dc, w, RECT::new(0, h - bottom, w, h));
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let at = |ui: &Ui| {
            let (x, y) = mouse(lp);
            ui.hits.iter().rev().find(|h| h.0.contains(x, y)).map(|h| h.1)
        };
        match msg {
            _ if is_settings_message(msg, APP) => {
                let had = (self.device.clone(), self.size, self.rate);
                for (k, v) in load_settings(APP) {
                    match k.as_str() {
                        // not in the middle of a video
                        "mode" if !self.recording => self.video = v == "video",
                        "grid" => self.grid = v == "1",
                        "microphone" => self.mic = v != "0",
                        "timer" => self.delay = v.parse().ok().filter(|d| [0, 2, 5, 10].contains(d)).unwrap_or(0),
                        "mirror" if !self.recording && self.mirror != (v != "0") => {
                            self.mirror = v != "0";
                            self.start();
                        }
                        // (the plugin of Logitech's cameras chooses these)
                        "camera" if !self.recording && !v.is_empty() => {
                            self.device = self.devices.iter().find(|d| same_camera(&d.id, &v)).map_or(had.0.clone(), |d| d.id.clone());
                        }
                        "size" if !self.recording => self.size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))),
                        "rate" if !self.recording => self.rate = v.parse().unwrap_or(0),
                        _ => {}
                    }
                }
                if had != (self.device.clone(), self.size, self.rate) {
                    self.start();
                }
                redraw(hwnd);
            }
            WM_EVENT => {
                let e = unsafe { Box::from_raw(lp as *mut Event) };
                self.event(wp, *e);
            }
            WM_MOUSEMOVE => {
                let h = at(self);
                if h != self.hover {
                    self.hover = h;
                    redraw(hwnd);
                }
                track_leave(hwnd);
            }
            WM_MOUSELEAVE => {
                self.hover = None;
                redraw(hwnd);
            }
            WM_LBUTTONUP => {
                if let Some(h) = at(self) {
                    self.click(h);
                }
            }
            WM_KEYDOWN => {
                // bit 30: the key was already down
                let repeat = lp & (1 << 30) != 0;
                match wp {
                    0x20 | 0x0D if !repeat => self.click(Hit::Shutter),
                    0x1B if self.countdown > 0 => {
                        self.cancel_countdown();
                        redraw(hwnd);
                    }
                    _ => return None,
                }
            }
            WM_TIMER => {
                match wp {
                    TIMER_COUNTDOWN => {
                        self.countdown = self.countdown.saturating_sub(1);
                        if self.countdown == 0 {
                            self.cancel_countdown();
                            self.take();
                        }
                    }
                    TIMER_TOAST => {
                        self.toast.clear();
                        unsafe { KillTimer(hwnd, TIMER_TOAST) };
                    }
                    TIMER_FLASH => {
                        self.flash = false;
                        unsafe { KillTimer(hwnd, TIMER_FLASH) };
                    }
                    TIMER_DEVICES => {
                        unsafe { KillTimer(hwnd, TIMER_DEVICES) };
                        list_devices(hwnd);
                    }
                    _ => {}
                }
                redraw(hwnd);
            }
            live::WM_COPYDATA => {
                let (_, what, _) = live::event(lp)?;
                match what.as_str() {
                    "button" if self.recording => self.shutter(),
                    "click" => _ = activate_running(CLASS),
                    _ => {}
                }
                redraw(hwnd);
                return Some(1);
            }
            WM_DEVICECHANGE => {
                // several arrive per device; look once they settle
                unsafe { SetTimer(hwnd, TIMER_DEVICES, 800, std::ptr::null()) };
                return Some(1);
            }
            WM_CLOSE => {
                self.save();
                if let Some(c) = self.capture.take() {
                    c.close();
                }
                // photos are written on their own threads
                std::thread::sleep(Duration::from_millis(if self.flash { 500 } else { 0 }));
                unsafe { DestroyWindow(hwnd) };
            }
            _ => return None,
        }
        Some(0)
    }
}
