//! Screenshot and screen recording tool (Win+Shift+S): a frozen-screen overlay
//! to pick a rectangle, window, monitor or free form, then either a PNG (saved to
//! Pictures\Screenshots and copied to the clipboard) or an MP4 recording
//! (Videos\Screen Recordings) with a floating control bar. The notification opens the result in
//! the editor (editor.rs), which can also ask for a snip itself (`start_for`).
//!
//! Everything runs on a dedicated thread with its own message loop, so the
//! shell thread never blocks; the encoder runs on one more thread.
pub(crate) mod editor;
mod ink;
pub(crate) mod media;
mod ocr;
mod player;
mod share;
#[cfg(test)]
mod tests;

use crate::gfx::{self, sc, Fonts};
use crate::notify;
use crate::sys::*;
use crate::util::*;
pub use media::{load_picture, save_picture, save_png};
use media::{Dib, RecCtl};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[link(name = "user32")]
extern "system" {
    fn SetWindowDisplayAffinity(h: HWND, affinity: u32) -> BOOL;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreatePolygonRgn(p: *const POINT, n: i32, mode: i32) -> isize;
    fn ExtSelectClipRgn(dc: HDC, rgn: isize, mode: i32) -> i32;
    fn Polyline(dc: HDC, p: *const POINT, n: i32) -> BOOL;
}
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;
const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const IDC_CROSS: usize = 32515;
const SOURCE: &str = "Screen capture";

/// Glyphs (Segoe Fluent Icons / MDL2 Assets).
mod glyph {
    pub const RECT: char = '\u{F407}';
    pub const WINDOW: char = '\u{E737}';
    pub const FULL: char = '\u{E7F4}';
    pub const ALL: char = '\u{E740}';
    pub const FREE: char = '\u{F408}';
    pub const CAMERA: char = '\u{E722}';
    pub const VIDEO: char = '\u{E714}';
    pub const MIC: char = '\u{E720}';
    pub const MIC_OFF: char = '\u{EC54}';
    pub const VOLUME: char = '\u{E767}';
    pub const MUTE: char = '\u{E74F}';
    pub const CLOSE: char = '\u{E711}';
    pub const STOP: char = '\u{E71A}';
}

/// True while an overlay or a recording is active (one at a time).
static BUSY: AtomicBool = AtomicBool::new(false);
/// Set by a second Win+Shift+S while recording: stop the recording.
static STOP_REQ: AtomicBool = AtomicBool::new(false);
static RECORDING: AtomicBool = AtomicBool::new(false);
/// Options remembered between invocations: mode and video. Microphone and
/// system audio start from the defaults in Settings each time.
static LAST_MODE: AtomicU8 = AtomicU8::new(0);
static NEXT_MODE: AtomicU8 = AtomicU8::new(u8::MAX);
static LAST_VIDEO: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// The editor that asked for the capture running on this thread, and its message; 0 = none.
    static ASKED: std::cell::Cell<(HWND, u32)> = const { std::cell::Cell::new((0, 0)) };
}
/// What came out of a capture the editor asked for.
pub(crate) enum Outcome {
    Cancelled,
    Picture {
        w: u32,
        h: u32,
        px: Vec<u8>,
        /// Where it was saved, or why it wasn't.
        file: Result<String, String>,
        copied: bool,
    },
    Video(Result<String, String>),
}
/// Give the result to the editor that asked; hands it back when none did.
fn deliver(o: Outcome) -> Option<Outcome> {
    let (h, msg) = ASKED.with(|a| a.replace((0, 0)));
    if h == 0 {
        return Some(o);
    }
    post_box(h, msg, 0, o);
    None
}
/// Take a snip for the editor `hwnd`, on a thread of its own. It gets exactly one boxed
/// `Outcome` as `msg`. False when a capture is already running.
pub(crate) fn start_for(hwnd: HWND, msg: u32, mode: Mode, video: bool) -> bool {
    if BUSY.swap(true, Ordering::SeqCst) {
        return false;
    }
    NEXT_MODE.store(mode as u8, Ordering::SeqCst);
    if mode != Mode::All {
        LAST_MODE.store(mode as u8, Ordering::SeqCst);
    }
    LAST_VIDEO.store(video, Ordering::SeqCst);
    std::thread::spawn(move || {
        com_init();
        ASKED.with(|a| a.set((hwnd, msg)));
        let _ = std::panic::catch_unwind(|| {
            if open_overlay() {
                message_loop();
            }
        });
        RECORDING.store(false, Ordering::SeqCst);
        BUSY.store(false, Ordering::SeqCst);
        // nothing came out of it (cancelled, or a fault): the editor's window must come back
        deliver(Outcome::Cancelled);
    });
    true
}

/// Outcome of the last recording (for --record-test).
static LAST_RESULT: Mutex<Option<Result<String, String>>> = Mutex::new(None);

/// Whether a new snip is a video, when the settings say it; None: like the last one.
pub(crate) fn fixed_start() -> Option<bool> {
    match crate::config::get().snip_start {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}
fn apply_start() {
    if let Some(video) = fixed_start() {
        LAST_VIDEO.store(video, Ordering::SeqCst);
    }
}

/// Win+Shift+S: open the snip overlay on its own thread. While recording, stops it.
pub fn start() {
    if BUSY.swap(true, Ordering::SeqCst) {
        if RECORDING.load(Ordering::SeqCst) {
            STOP_REQ.store(true, Ordering::SeqCst);
        }
        return;
    }
    apply_start();
    std::thread::spawn(|| {
        com_init();
        let _ = std::panic::catch_unwind(|| {
            if open_overlay() {
                message_loop();
            }
        });
        RECORDING.store(false, Ordering::SeqCst);
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// `--snip`: run the overlay (and any recording it starts) on this thread.
pub fn run_blocking() {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    apply_start();
    if open_overlay() {
        message_loop();
    }
    BUSY.store(false, Ordering::SeqCst);
}

/// `--record-test <seconds> <out.mp4>`: record the primary monitor's top-left
/// 640x360 with both audio sources, then exit. Returns the process exit code.
pub fn record_test(secs: f64, path: &str) -> i32 {
    let mi = monitor_info_at(POINT { x: 0, y: 0 });
    let m = mi.rcMonitor;
    let area = RECT { left: m.left, top: m.top, right: m.left + 640.min(m.right - m.left), bottom: m.top + 360.min(m.bottom - m.top) };
    BUSY.store(true, Ordering::SeqCst);
    if start_recording(area, 0, path.to_string(), true, true, true, Some(Duration::from_secs_f64(secs.max(0.5)))) {
        message_loop();
    }
    BUSY.store(false, Ordering::SeqCst);
    match LAST_RESULT.lock().ok().and_then(|mut r| r.take()) {
        Some(Ok(s)) => {
            debug!("record-test: {s}");
            println!("{s}");
            0
        }
        Some(Err(e)) => {
            warn!("record-test failed: {e}");
            eprintln!("record-test failed: {e}");
            1
        }
        None => 2,
    }
}

// ------------------------------------------------------------------ overlay
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Rect,
    Window,
    Full,
    /// Every monitor in one picture.
    All = 4,
    /// Any outline drawn by hand (pictures only).
    Free = 3,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Btn {
    Rect,
    Window,
    Full,
    All,
    Free,
    Shot,
    Video,
    Mic,
    Sys,
    Close,
}

struct Overlay {
    /// Virtual screen in screen coordinates; client (0,0) is its top-left.
    vs: RECT,
    shot: Option<Dib>,
    dim: Option<Dib>,
    /// Top-level windows and their frames (client coordinates), topmost first.
    wins: Vec<(HWND, RECT)>,
    mons: Vec<RECT>,
    mode: Mode,
    video: bool,
    mic: bool,
    sys: bool,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    /// Monitor the toolbar sits on (client coordinates).
    bar_mon: RECT,
    hot: Option<Btn>,
    drag: Option<POINT>,
    sel: Option<RECT>,
    /// The outline drawn so far (Mode::Free).
    path: Vec<POINT>,
}

unsafe extern "system" fn enum_windows(h: HWND, lp: LPARAM) -> BOOL {
    let v = &mut *(lp as *mut Vec<(HWND, RECT)>);
    if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
        return 1;
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4) == 0 && cloaked != 0 {
        return 1;
    }
    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TRANSPARENT != 0 {
        return 1;
    }
    let mut r = RECT::default();
    if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32) != 0 {
        GetWindowRect(h, &mut r);
    }
    if r.right - r.left > 1 && r.bottom - r.top > 1 {
        v.push((h, r));
    }
    1
}

fn window_rects() -> Vec<(HWND, RECT)> {
    let mut v: Vec<(HWND, RECT)> = Vec::new();
    unsafe { EnumWindows(enum_windows, &mut v as *mut _ as isize) };
    v
}

fn monitor_rects() -> Vec<RECT> {
    crate::taskbar::monitors()
        .into_iter()
        .map(|m| {
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            unsafe { GetMonitorInfoW(m, &mut mi) };
            mi.rcMonitor
        })
        .collect()
}

fn offset(r: &RECT, dx: i32, dy: i32) -> RECT {
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}
fn clip(a: &RECT, b: &RECT) -> RECT {
    RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) }
}
fn union(a: &RECT, b: &RECT) -> RECT {
    RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

/// Capture the screen, then show the overlay. Returns false if nothing was opened.
fn open_overlay() -> bool {
    STOP_REQ.store(false, Ordering::SeqCst);
    // Freeze first: everything below is measured before our window exists.
    let vs = media::virtual_screen();
    let Some(shot) = media::grab(&vs) else {
        warn!("capture: screen grab failed");
        return false;
    };
    if NEXT_MODE.swap(u8::MAX, Ordering::SeqCst) == Mode::All as u8 && monitor_rects().len() > 1 && !LAST_VIDEO.load(Ordering::SeqCst) {
        save_screenshot(&shot, &gfx::rc(0, 0, shot.w, shot.h), &[], true);
        return false;
    }
    let wins: Vec<(HWND, RECT)> = window_rects().iter().map(|(h, r)| (*h, offset(&clip(r, &vs), -vs.left, -vs.top))).filter(|(_, r)| gfx::width(r) > 1 && gfx::height(r) > 1).collect();
    let mons: Vec<RECT> = monitor_rects().iter().map(|r| offset(r, -vs.left, -vs.top)).collect();
    // Dimmed copy shown everywhere outside the selection.
    let Some(dim) = Dib::new(shot.w, shot.h) else { return false };
    unsafe { BitBlt(dim.dc, 0, 0, dim.w, dim.h, shot.dc, 0, 0, SRCCOPY) };
    gfx::alpha_fill(dim.dc, &gfx::rc(0, 0, dim.w, dim.h), 0, 120);

    let cur = cursor_pos();
    let hm = unsafe { MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST) };
    let dpi = crate::taskbar::monitor_dpi(hm);
    let bar_mon = offset(&monitor_info_at(cur).rcMonitor, -vs.left, -vs.top);
    let mode = match LAST_MODE.load(Ordering::SeqCst) {
        1 => Mode::Window,
        2 => Mode::Full,
        3 if !LAST_VIDEO.load(Ordering::SeqCst) => Mode::Free,
        _ => Mode::Rect,
    };
    // One read of the settings: two `config::get()` in this struct literal would both hold the
    // config lock until the end of the statement, and the second one deadlocked the shell's
    // UI thread (Shift+Win+S froze Rusty Explorer).
    let (mic, sys) = {
        let c = crate::config::get();
        (c.rec_mic, c.rec_sys_audio)
    };
    debug!("capture: overlay {}x{} at {},{}, {} windows, {} monitors, mode {:?}, video {}, mic {mic}, system audio {sys}", vs.right - vs.left, vs.bottom - vs.top, vs.left, vs.top, wins.len(), mons.len(), mode, LAST_VIDEO.load(Ordering::SeqCst), );
    let ov = Overlay {
        vs,
        shot: Some(shot),
        dim: Some(dim),
        wins,
        mons,
        mode,
        video: LAST_VIDEO.load(Ordering::SeqCst),
        mic,
        sys,
        dpi,
        fonts: Fonts::new(dpi),
        bb: gfx::BackBuf::plain(),
        bar_mon,
        hot: None,
        drag: None,
        sel: None,
        path: vec![],
    };
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Overlay>("BS_SnipOverlay", 0, IDC_CROSS));
    let hwnd = create_window(ov, "BS_SnipOverlay", tr!("Screen capture"), WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW, vs.left, vs.top, vs.right - vs.left, vs.bottom - vs.top, 0);
    if hwnd == 0 {
        warn!("capture: overlay window failed: {}", last_error());
        return false;
    }
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, vs.left, vs.top, vs.right - vs.left, vs.bottom - vs.top, SWP_SHOWWINDOW);
        // Pick the initial hover target without waiting for a mouse move.
        PostMessageW(hwnd, WM_MOUSEMOVE, 0, makelong(cur.x - vs.left, cur.y - vs.top));
    }
    force_foreground(hwnd);
    true
}

impl Overlay {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn buttons(&self) -> Vec<Btn> {
        let mut v = vec![Btn::Rect, Btn::Window, Btn::Full];
        if !self.video {
            if self.mons.len() > 1 {
                v.push(Btn::All);
            }
            v.push(Btn::Free);
        }
        v.extend([Btn::Shot, Btn::Video]);
        if self.video {
            v.push(Btn::Mic);
            v.push(Btn::Sys);
        }
        v.push(Btn::Close);
        v
    }
    /// (bar rect, [(button, rect)]) in client coordinates.
    fn layout(&self) -> (RECT, Vec<(Btn, RECT)>) {
        let (b, pad, gap) = (self.s(36), self.s(6), self.s(13));
        let btns = self.buttons();
        let groups = if self.video { 3 } else { 2 }; // separators before shot/mic/close
        let w = pad * 2 + b * btns.len() as i32 + gap * groups;
        let h = b + pad * 2;
        let m = &self.bar_mon;
        let x = (m.left + m.right) / 2 - w / 2;
        let y = m.top + self.s(16);
        let bar = gfx::rcw(x, y, w, h);
        let mut out = Vec::new();
        let mut cx = x + pad;
        for (i, k) in btns.iter().enumerate() {
            if i > 0 && matches!(k, Btn::Shot | Btn::Mic | Btn::Close) {
                cx += gap;
            }
            out.push((*k, gfx::rcw(cx, y + pad, b, b)));
            cx += b;
        }
        (bar, out)
    }
    fn hit_button(&self, x: i32, y: i32) -> Option<Btn> {
        self.layout().1.into_iter().find(|(_, r)| gfx::hit(r, x, y)).map(|(b, _)| b)
    }
    fn over_bar(&self, x: i32, y: i32) -> bool {
        gfx::hit(&self.layout().0, x, y)
    }
    /// Area to repaint for a selection (frame + size label around it).
    fn decor(&self, r: &Option<RECT>) -> Option<RECT> {
        r.map(|r| gfx::inflate(&r, self.s(4), self.s(34)))
    }
    fn set_sel(&mut self, hwnd: HWND, sel: Option<RECT>) {
        if sel == self.sel {
            return;
        }
        let old = self.decor(&self.sel);
        self.sel = sel;
        let new = self.decor(&self.sel);
        let dirty = match (old, new) {
            (Some(a), Some(b)) => Some(union(&a, &b)),
            (a, b) => a.or(b),
        };
        if let Some(d) = dirty {
            unsafe { InvalidateRect(hwnd, &d, 0) };
        }
    }
    /// Start over: nothing selected.
    fn drop_path(&mut self, hwnd: HWND) {
        if !self.path.is_empty() {
            self.path.clear();
            invalidate(hwnd);
        }
        self.set_sel(hwnd, None);
    }
    fn target_at(&self, x: i32, y: i32) -> Option<RECT> {
        match self.mode {
            Mode::Rect | Mode::Free => None,
            Mode::Window => self.wins.iter().find(|w| gfx::hit(&w.1, x, y)).map(|w| w.1),
            Mode::Full => self.mons.iter().find(|r| gfx::hit(r, x, y)).copied(),
            Mode::All => Some(gfx::rc(0, 0, gfx::width(&self.vs), gfx::height(&self.vs))),
        }
    }
    fn invalidate_bar(&self, hwnd: HWND, old: RECT) {
        let r = gfx::inflate(&union(&old, &self.layout().0), self.s(2), self.s(2));
        unsafe { InvalidateRect(hwnd, &r, 0) };
    }
    fn press(&mut self, hwnd: HWND, b: Btn) {
        let old = self.layout().0;
        match b {
            Btn::Rect => self.mode = Mode::Rect,
            Btn::Window => self.mode = Mode::Window,
            Btn::Full => self.mode = Mode::Full,
            Btn::All => {
                self.finish(hwnd, gfx::rc(0, 0, gfx::width(&self.vs), gfx::height(&self.vs)), 0);
                return;
            }
            Btn::Free => self.mode = Mode::Free,
            Btn::Shot => self.video = false,
            Btn::Video => {
                self.video = true;
                if matches!(self.mode, Mode::Free | Mode::All) {
                    self.mode = Mode::Rect;
                }
            }
            Btn::Mic => self.mic = !self.mic,
            Btn::Sys => self.sys = !self.sys,
            Btn::Close => {
                cancel(hwnd);
                return;
            }
        }
        LAST_MODE.store(self.mode as u8, Ordering::SeqCst);
        LAST_VIDEO.store(self.video, Ordering::SeqCst);
        if matches!(b, Btn::Rect | Btn::Window | Btn::Full | Btn::Free) {
            self.set_sel(hwnd, None);
        }
        self.invalidate_bar(hwnd, old);
    }

    fn paint(&mut self, hwnd: HWND) {
        let t = gfx::theme();
        let (bar, btns) = self.layout();
        let (Some(shot), Some(dim)) = (self.shot.as_ref(), self.dim.as_ref()) else { return };
        let sel = self.sel;
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        let fonts = &self.fonts;
        let (mode, video, mic, sys, hot) = (self.mode, self.video, self.mic, self.sys, self.hot);
        let path = &self.path;
        gfx::paint(hwnd, &mut self.bb, |dc, rc| unsafe {
            BitBlt(dc, 0, 0, rc.right, rc.bottom, dim.dc, 0, 0, SRCCOPY);
            if path.len() > 1 {
                // the free form: what is inside it so far, and its outline
                let rgn = CreatePolygonRgn(path.as_ptr(), path.len() as i32, 2 /*WINDING*/);
                let saved = SaveDC(dc);
                if rgn != 0 {
                    ExtSelectClipRgn(dc, rgn, 1 /*RGN_AND*/);
                    BitBlt(dc, 0, 0, rc.right, rc.bottom, shot.dc, 0, 0, SRCCOPY);
                }
                RestoreDC(dc, saved);
                DeleteObject(rgn);
                let pen = CreatePen(PS_SOLID, s(2), t.accent);
                let old = SelectObject(dc, pen);
                Polyline(dc, path.as_ptr(), path.len() as i32);
                SelectObject(dc, old);
                DeleteObject(pen);
            } else if let Some(r) = sel {
                BitBlt(dc, r.left, r.top, gfx::width(&r), gfx::height(&r), shot.dc, r.left, r.top, SRCCOPY);
                gfx::frame(dc, &gfx::inflate(&r, 1, 1), t.accent);
                let label = format!("{} \u{00D7} {}", gfx::width(&r), gfx::height(&r));
                let lw = gfx::measure(dc, fonts.small, &label) + s(16);
                let lh = s(22);
                let ly = if r.bottom + s(6) + lh <= rc.bottom { r.bottom + s(6) } else { (r.top - s(6) - lh).max(r.top + s(6)) };
                let lr = gfx::rcw(r.left.max(0).min(rc.right - lw), ly, lw, lh);
                gfx::round_fill(dc, &lr, s(4), t.flyout);
                gfx::text(dc, &label, &lr, t.text, fonts.small, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            }
            // Toolbar.
            gfx::round_fill(dc, &bar, s(8), t.flyout);
            gfx::round_frame(dc, &bar, s(8), t.border);
            let mut prev: Option<RECT> = None;
            for (b, r) in &btns {
                if let Some(p) = prev {
                    if r.left - p.right > s(4) {
                        gfx::vline(dc, (p.right + r.left) / 2, r.top + s(8), r.bottom - s(8), t.border);
                    }
                }
                prev = Some(*r);
                let selected = match b {
                    Btn::Rect => mode == Mode::Rect,
                    Btn::Window => mode == Mode::Window,
                    Btn::Full => mode == Mode::Full,
                    Btn::All => mode == Mode::All,
                    Btn::Free => mode == Mode::Free,
                    Btn::Shot => !video,
                    Btn::Video => video,
                    Btn::Mic => mic,
                    Btn::Sys => sys,
                    Btn::Close => false,
                };
                let inner = gfx::inflate(r, -s(2), -s(2));
                if selected {
                    gfx::round_fill(dc, &inner, s(4), t.sel);
                } else if hot == Some(*b) {
                    gfx::round_fill(dc, &inner, s(4), t.hover);
                }
                let g = match b {
                    Btn::Rect => glyph::RECT,
                    Btn::Window => glyph::WINDOW,
                    Btn::Full => glyph::FULL,
                    Btn::All => glyph::ALL,
                    Btn::Free => glyph::FREE,
                    Btn::Shot => glyph::CAMERA,
                    Btn::Video => glyph::VIDEO,
                    Btn::Mic => {
                        if mic {
                            glyph::MIC
                        } else {
                            glyph::MIC_OFF
                        }
                    }
                    Btn::Sys => {
                        if sys {
                            glyph::VOLUME
                        } else {
                            glyph::MUTE
                        }
                    }
                    Btn::Close => glyph::CLOSE,
                };
                let c = if selected { t.text } else if matches!(b, Btn::Mic | Btn::Sys) { t.dim } else { t.text };
                gfx::glyph(dc, fonts.icon, g, r, c);
            }
            // Hint under the toolbar.
            let hint = match (mode, video) {
                (Mode::Rect, false) => tr!("Drag to select an area to capture"),
                (Mode::Rect, true) => tr!("Drag to select an area to record"),
                (Mode::Free, _) => tr!("Draw around what to capture"),
                (Mode::Window, false) => tr!("Click a window to capture it"),
                (Mode::Window, true) => tr!("Click a window to record it"),
                (Mode::Full, false) => tr!("Click a screen to capture it"),
                (Mode::Full, true) => tr!("Click a screen to record it"),
                (Mode::All, _) => tr!("Capture all displays"),
            };
            let hw = gfx::measure(dc, fonts.small, hint) + s(20);
            let hr = gfx::rcw((bar.left + bar.right) / 2 - hw / 2, bar.bottom + s(8), hw, s(24));
            gfx::round_fill(dc, &hr, s(4), t.flyout);
            gfx::text(dc, hint, &hr, t.dim, fonts.small, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        });
    }

    /// Selection made (`win`: a window, else 0): close the overlay and produce the screenshot or start recording.
    fn finish(&mut self, hwnd: HWND, r: RECT, win: HWND) {
        let r = clip(&r, &gfx::rc(0, 0, gfx::width(&self.vs), gfx::height(&self.vs)));
        if gfx::width(&r) < 2 || gfx::height(&r) < 2 {
            return;
        }
        let screen = offset(&r, self.vs.left, self.vs.top);
        let all = r.left == 0 && r.top == 0 && gfx::width(&r) == gfx::width(&self.vs) && gfx::height(&r) == gfx::height(&self.vs);
        let shot = self.shot.take();
        let path = std::mem::take(&mut self.path);
        let (video, mic, sys) = (self.video, self.mic, self.sys);
        unsafe {
            ReleaseCapture();
            ShowWindow(hwnd, SW_HIDE);
            DestroyWindow(hwnd); // `self` is gone after this line
        }
        if video {
            if win != 0 {
                // the one that was in front comes back when the overlay goes, and could cover it
                force_foreground(win);
            }
            if !start_recording(screen, win, media::output_path(&folders::VIDEOS, "%USERPROFILE%\\Videos", "Screen Recordings", tr!("Recording"), "mp4"), mic || sys, mic, sys, None) {
                deliver(Outcome::Video(Err(tr!("The recording couldn't start.").into())));
                unsafe { PostQuitMessage(0) };
            }
        } else {
            if let Some(shot) = shot {
                save_screenshot(&shot, &r, &path, all);
            }
            unsafe { PostQuitMessage(0) };
        }
    }
}

/// The box around a free-form outline.
fn outline_box(p: &[POINT]) -> Option<RECT> {
    let r = gfx::rc(p.iter().map(|p| p.x).min()?, p.iter().map(|p| p.y).min()?, p.iter().map(|p| p.x).max()? + 1, p.iter().map(|p| p.y).max()? + 1);
    (p.len() > 2).then_some(r)
}

fn cancel(hwnd: HWND) {
    unsafe {
        ReleaseCapture();
        DestroyWindow(hwnd);
        PostQuitMessage(0);
    }
}

/// `path`: the outline of a free-form snip (client coordinates), else empty.
fn save_screenshot(shot: &Dib, r: &RECT, path: &[POINT], all: bool) {
    let (w, h, mut px) = shot.crop(r);
    if all {
        // where there is no display
        let vs = media::virtual_screen();
        let displays = monitor_rects();
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                if !displays.iter().any(|m| x + vs.left >= m.left && x + vs.left < m.right && y + vs.top >= m.top && y + vs.top < m.bottom) {
                    let i = (y as usize * w as usize + x as usize) * 4;
                    px[i..i + 4].fill(0);
                }
            }
        }
    }
    if path.len() > 2 {
        let outline: Vec<ink::Pt> = path.iter().map(|p| ink::pt((p.x - r.left) as f32 + 0.5, (p.y - r.top) as f32 + 0.5)).collect();
        ink::keep_inside(&mut px, w as i32, h as i32, &outline);
    }
    let copied = media::copy_picture(w, h, &px);
    let path = media::output_path(&folders::PICTURES, "%USERPROFILE%\\Pictures", "Screenshots", tr!("Screenshot"), "png");
    let file = media::save_picture(&path, w, h, &px).map(|_| path.clone());
    if let Err(e) = &file {
        warn!("capture: saving {path} failed: {e}");
    }
    let Some(Outcome::Picture { file, .. }) = deliver(Outcome::Picture { w, h, px, file, copied }) else { return };
    let open = crate::config::get().snip_open;
    match file {
        Ok(path) if open => editor::launch(&path),
        Ok(path) => {
            let body = format!("{}{}", file_name(&path), if copied { tr!("\nAlso copied to the clipboard.") } else { "" });
            notify::send(tr!("Screenshot saved"), &body, SOURCE, notify::Action::Snip(path));
        }
        Err(e) => {
            let body = if copied { tf!("Copied to the clipboard, but saving failed: {0}", e) } else { e };
            notify::send_warning(tr!("Screenshot not saved"), &body, SOURCE, notify::Action::None);
        }
    }
}

impl Wnd for Overlay {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                self.paint(hwnd);
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_DPICHANGED => Some(0), // keep covering the virtual screen as is
            WM_SETCURSOR => {
                let p = cursor_pos();
                let (x, y) = (p.x - self.vs.left, p.y - self.vs.top);
                let c = if self.drag.is_none() && self.over_bar(x, y) { IDC_ARROW } else { IDC_CROSS };
                unsafe { SetCursor(LoadCursorW(0, c)) };
                Some(1)
            }
            WM_MOUSEMOVE => {
                let (x, y) = (x_of(lp), y_of(lp));
                if self.drag.is_some() && self.mode == Mode::Free {
                    let p = POINT { x: x.clamp(0, gfx::width(&self.vs)), y: y.clamp(0, gfx::height(&self.vs)) };
                    if self.path.last().is_some_and(|l| (l.x - p.x).abs() + (l.y - p.y).abs() >= 2) {
                        self.path.push(p);
                        // the closing edge moves with the pointer: the triangle it swept, and the line
                        let (a, b) = (self.path[0], self.path[self.path.len() - 2]);
                        let d = gfx::rc(a.x.min(b.x).min(p.x), a.y.min(b.y).min(p.y), a.x.max(b.x).max(p.x), a.y.max(b.y).max(p.y));
                        unsafe { InvalidateRect(hwnd, &gfx::inflate(&d, self.s(4), self.s(4)), 0) };
                    }
                    return Some(0);
                }
                if let Some(a) = self.drag {
                    let r = gfx::rc(a.x.min(x), a.y.min(y), a.x.max(x) + 1, a.y.max(y) + 1);
                    self.set_sel(hwnd, Some(r));
                    return Some(0);
                }
                let hot = self.hit_button(x, y);
                if hot != self.hot {
                    self.hot = hot;
                    let b = self.layout().0;
                    self.invalidate_bar(hwnd, b);
                }
                if self.over_bar(x, y) {
                    return Some(0);
                }
                let t = self.target_at(x, y);
                self.set_sel(hwnd, t);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (x_of(lp), y_of(lp));
                if let Some(b) = self.hit_button(x, y) {
                    self.press(hwnd, b);
                    return Some(0);
                }
                if self.over_bar(x, y) {
                    return Some(0);
                }
                match self.mode {
                    Mode::Rect | Mode::Free => {
                        self.drag = Some(POINT { x, y });
                        self.path = if self.mode == Mode::Free { vec![POINT { x, y }] } else { vec![] };
                        unsafe { SetCapture(hwnd) };
                        self.set_sel(hwnd, None);
                    }
                    _ => {
                        if let Some(r) = self.target_at(x, y) {
                            let win = self.wins.iter().find(|w| self.mode == Mode::Window && gfx::hit(&w.1, x, y)).map_or(0, |w| w.0);
                            self.finish(hwnd, r, win);
                        }
                    }
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.drag.take().is_some() {
                    unsafe { ReleaseCapture() };
                    if self.mode == Mode::Free {
                        self.sel = outline_box(&self.path);
                    }
                    match self.sel {
                        Some(r) if gfx::width(&r) >= 4 && gfx::height(&r) >= 4 => self.finish(hwnd, r, 0),
                        _ => self.drop_path(hwnd),
                    }
                }
                Some(0)
            }
            WM_RBUTTONDOWN => {
                if self.drag.take().is_some() {
                    unsafe { ReleaseCapture() };
                    self.drop_path(hwnd);
                } else {
                    cancel(hwnd);
                }
                Some(0)
            }
            WM_KEYDOWN => {
                if wp as u32 == VK_ESCAPE {
                    cancel(hwnd);
                } else if wp as u32 == 0x41 && key_down(VK_CONTROL) && !self.video && self.mons.len() > 1 {
                    self.finish(hwnd, gfx::rc(0, 0, gfx::width(&self.vs), gfx::height(&self.vs)), 0);
                }
                Some(0)
            }
            WM_CLOSE => {
                cancel(hwnd);
                Some(0)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ recording UI
struct Border;
impl Wnd for Border {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => unsafe {
                let mut ps: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                gfx::fill(dc, &client_rect(hwnd), gfx::theme().accent);
                EndPaint(hwnd, &ps);
                Some(0)
            },
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST => Some(-1), // HTTRANSPARENT
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecBtn {
    Mic,
    Sys,
    Stop,
}

struct RecBar {
    ctl: Arc<RecCtl>,
    worker: Option<std::thread::JoinHandle<Result<media::RecStats, String>>>,
    borders: Vec<HWND>,
    /// The window that is recorded, or 0.
    win: HWND,
    /// The area the border is around; None while the window can't be seen.
    around: Option<RECT>,
    path: String,
    audio: bool,
    auto_stop: Option<Duration>,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    hot: Option<RecBtn>,
    stopped: bool,
}

const T_TICK: usize = 1;
/// The window that is recorded may have moved.
const T_FOLLOW: usize = 2;

fn bar_size(dpi: u32, audio: bool) -> (i32, i32) {
    let btns = if audio { 3 } else { 1 };
    (sc(8 + 84 + 8, dpi) + sc(36, dpi) * btns + sc(8, dpi), sc(48, dpi))
}

/// The border around a recorded area (four thin windows just outside of it), and the control bar: below the area, else
/// above it, else inside its bottom edge.
fn surroundings(area: &RECT, dpi: u32, audio: bool) -> ([RECT; 4], POINT) {
    let mon = monitor_info_at(POINT { x: (area.left + area.right) / 2, y: (area.top + area.bottom) / 2 }).rcMonitor;
    let th = sc(2, dpi).max(2);
    let (l, t, r, b) = (area.left, area.top, area.right, area.bottom);
    let border = [gfx::rc(l - th, t - th, r + th, t), gfx::rc(l - th, b, r + th, b + th), gfx::rc(l - th, t, l, b), gfx::rc(r, t, r + th, b)];
    let (bw, bh) = bar_size(dpi, audio);
    let gap = sc(8, dpi);
    let y = if b + th + gap + bh <= mon.bottom {
        b + th + gap
    } else if t - th - gap - bh >= mon.top {
        t - th - gap - bh
    } else {
        (b - gap - bh).min(mon.bottom - gap - bh).max(mon.top)
    };
    let x = ((l + r) / 2 - bw / 2).clamp(mon.left, (mon.right - bw).max(mon.left));
    (border, POINT { x, y })
}

/// Show the recording border and control bar and start the encoder thread. `win`: the window to follow, else 0.
fn start_recording(area: RECT, win: HWND, path: String, audio: bool, mic: bool, sys: bool, auto_stop: Option<Duration>) -> bool {
    STOP_REQ.store(false, Ordering::SeqCst);
    let ctl = RecCtl::new(mic, sys);
    // (all of the window, also what is beyond the edge of the screen)
    let area = match if win != 0 { media::place_of(win) } else { media::Place::Hidden } {
        media::Place::At(r) => r,
        _ => area,
    };
    let worker = {
        let ctl = ctl.clone();
        let path = path.clone();
        std::thread::spawn(move || media::record(area, win, &path, audio, ctl))
    };
    RECORDING.store(true, Ordering::SeqCst);
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| {
        register_class::<Border>("BS_CaptureBorder", 0, IDC_ARROW);
        register_class::<RecBar>("BS_CaptureBar", 0, IDC_ARROW);
    });
    let center = POINT { x: (area.left + area.right) / 2, y: (area.top + area.bottom) / 2 };
    let hm = unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) };
    let dpi = crate::taskbar::monitor_dpi(hm);
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let (border, at) = surroundings(&area, dpi, audio);
    let mut borders = Vec::new();
    for rr in border {
        let h = create_window(Border, "BS_CaptureBorder", "", WS_POPUP, ex | WS_EX_TRANSPARENT, rr.left, rr.top, gfx::width(&rr), gfx::height(&rr), 0);
        if h != 0 {
            unsafe {
                SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
                crate::taskbar::keep_above(h);
                ShowWindow(h, SW_SHOWNOACTIVATE);
            }
            borders.push(h);
        }
    }
    let (bw, bh) = bar_size(dpi, audio);
    let bar = RecBar {
        ctl: ctl.clone(),
        worker: Some(worker),
        borders: borders.clone(),
        win,
        around: Some(area),
        path,
        audio,
        auto_stop,
        dpi,
        fonts: Fonts::new(dpi),
        bb: gfx::BackBuf::plain(),
        hot: None,
        stopped: false,
    };
    let hwnd = create_window(bar, "BS_CaptureBar", tr!("Screen recording"), WS_POPUP, ex, at.x, at.y, bw, bh, 0);
    if hwnd == 0 {
        // The worker (owned by the dropped bar state) is detached; stop it.
        warn!("capture: control bar window failed: {}", last_error());
        ctl.stop.store(true, Ordering::SeqCst);
        for h in borders {
            unsafe { DestroyWindow(h) };
        }
        RECORDING.store(false, Ordering::SeqCst);
        return false;
    }
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        crate::taskbar::keep_above(hwnd);
        let rgn = CreateRoundRectRgn(0, 0, bw + 1, bh + 1, sc(12, dpi), sc(12, dpi));
        SetWindowRgn(hwnd, rgn, 0);
        SetTimer(hwnd, T_TICK, 50, std::ptr::null());
        if win != 0 {
            SetTimer(hwnd, T_FOLLOW, 10, std::ptr::null());
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    true
}

impl RecBar {
    fn elapsed_ms(&self) -> u64 {
        match self.ctl.started.load(Ordering::SeqCst) {
            0 => 0,
            t => unsafe { GetTickCount64() }.saturating_sub(t),
        }
    }
    fn layout(&self) -> (RECT, Vec<(RecBtn, RECT)>) {
        let s = |v| sc(v, self.dpi);
        let (_, h) = bar_size(self.dpi, self.audio);
        let time = gfx::rc(s(8), 0, s(8 + 84), h);
        let mut v = Vec::new();
        let mut x = s(8 + 84 + 8);
        let kinds: &[RecBtn] = if self.audio { &[RecBtn::Mic, RecBtn::Sys, RecBtn::Stop] } else { &[RecBtn::Stop] };
        for k in kinds {
            v.push((*k, gfx::rcw(x, (h - s(36)) / 2, s(36), s(36))));
            x += s(36);
        }
        (time, v)
    }
    fn hit(&self, x: i32, y: i32) -> Option<RecBtn> {
        self.layout().1.into_iter().find(|(_, r)| gfx::hit(r, x, y)).map(|(b, _)| b)
    }
    /// Keep the border and this bar with the window.
    fn follow(&mut self, hwnd: HWND) {
        let now = match media::place_of(self.win) {
            media::Place::At(r) => Some(r),
            _ => None,
        };
        if now == self.around {
            return;
        }
        let back = self.around.is_none();
        self.around = now;
        let Some(area) = now else {
            // the bar stays: it has the button that stops
            for &b in &self.borders {
                unsafe { ShowWindow(b, SW_HIDE) };
            }
            return;
        };
        let (border, at) = surroundings(&area, self.dpi, self.audio);
        unsafe {
            for (&b, r) in self.borders.iter().zip(&border) {
                SetWindowPos(b, 0, r.left, r.top, gfx::width(r), gfx::height(r), SWP_NOZORDER | SWP_NOACTIVATE | if back { SWP_SHOWWINDOW } else { 0 });
            }
            SetWindowPos(hwnd, 0, at.x, at.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    /// Stop the recording, wait for the file to be finalized and report it.
    fn stop(&mut self, hwnd: HWND) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.ctl.stop.store(true, Ordering::SeqCst);
        unsafe {
            KillTimer(hwnd, T_TICK);
            KillTimer(hwnd, T_FOLLOW);
            for b in self.borders.drain(..) {
                DestroyWindow(b);
            }
            ShowWindow(hwnd, SW_HIDE);
        }
        let res = match self.worker.take().map(|w| w.join()) {
            Some(Ok(r)) => r,
            Some(Err(_)) => Err(tr!("The recorder stopped unexpectedly.").into()),
            None => Err(tr!("The recorder did not start.").into()),
        };
        let path = self.path.clone();
        let outcome = match res {
            Ok(st) => {
                let mut body = format!("{}  ({})", file_name(&path), fmt_duration(st.seconds.round() as u64));
                for n in &st.notes {
                    body.push_str(&format!("\n{n}"));
                }
                if deliver(Outcome::Video(Ok(path.clone()))).is_some() {
                    notify::send(tr!("Screen recording saved"), &body, SOURCE, notify::Action::Snip(path.clone()));
                }
                Ok(format!("{path}: {:.2}s, {} frames, {}x{}, audio={}{}", st.seconds, st.frames, st.width, st.height, st.audio, st.notes.iter().map(|n| format!("; {n}")).collect::<String>()))
            }
            Err(e) => {
                warn!("capture: recording failed: {e}");
                if deliver(Outcome::Video(Err(e.clone()))).is_some() {
                    notify::send_warning(tr!("Screen recording failed"), &e, SOURCE, notify::Action::None);
                }
                Err(e)
            }
        };
        if let Ok(mut r) = LAST_RESULT.lock() {
            *r = Some(outcome);
        }
        RECORDING.store(false, Ordering::SeqCst);
        unsafe {
            DestroyWindow(hwnd); // `self` is gone after this line
            PostQuitMessage(0);
        }
    }
}

impl Wnd for RecBar {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                let t = gfx::theme();
                let (time_r, btns) = self.layout();
                let dpi = self.dpi;
                let s = |v| sc(v, dpi);
                let secs = self.elapsed_ms() / 1000;
                let live = self.ctl.started.load(Ordering::SeqCst) != 0;
                let (mic, sys, hot) = (self.ctl.mic.load(Ordering::SeqCst), self.ctl.sys.load(Ordering::SeqCst), self.hot);
                let fonts = &self.fonts;
                gfx::paint(hwnd, &mut self.bb, |dc, rc| {
                    gfx::fill(dc, &rc, t.flyout);
                    gfx::round_frame(dc, &gfx::rc(0, 0, rc.right, rc.bottom), s(6), t.border);
                    // Recording dot blinks once a second.
                    let dot = gfx::rcw(time_r.left + s(4), (rc.bottom - s(10)) / 2, s(10), s(10));
                    if live && secs % 2 == 0 || !live {
                        gfx::round_fill(dc, &dot, s(5), if live { t.danger } else { t.dim });
                    }
                    let tr = gfx::rc(dot.right + s(8), 0, time_r.right, rc.bottom);
                    gfx::label(dc, &fmt_duration(secs), &tr, t.text, fonts.bold);
                    for (b, r) in &btns {
                        let inner = gfx::inflate(r, -s(2), -s(2));
                        if hot == Some(*b) {
                            gfx::round_fill(dc, &inner, s(4), t.hover);
                        }
                        let (g, c) = match b {
                            RecBtn::Mic => (if mic { glyph::MIC } else { glyph::MIC_OFF }, if mic { t.text } else { t.dim }),
                            RecBtn::Sys => (if sys { glyph::VOLUME } else { glyph::MUTE }, if sys { t.text } else { t.dim }),
                            RecBtn::Stop => (glyph::STOP, t.danger),
                        };
                        gfx::glyph(dc, fonts.icon, g, r, c);
                    }
                });
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let h = self.hit(x_of(lp), y_of(lp));
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                match self.hit(x_of(lp), y_of(lp)) {
                    Some(RecBtn::Mic) => {
                        let v = !self.ctl.mic.load(Ordering::SeqCst);
                        self.ctl.mic.store(v, Ordering::SeqCst);
                        invalidate(hwnd);
                    }
                    Some(RecBtn::Sys) => {
                        let v = !self.ctl.sys.load(Ordering::SeqCst);
                        self.ctl.sys.store(v, Ordering::SeqCst);
                        invalidate(hwnd);
                    }
                    Some(RecBtn::Stop) => self.stop(hwnd),
                    None => {}
                }
                Some(0)
            }
            WM_TIMER if wp == T_FOLLOW => {
                self.follow(hwnd);
                Some(0)
            }
            WM_TIMER => {
                let finished = self.worker.as_ref().is_some_and(|w| w.is_finished());
                let live = self.ctl.started.load(Ordering::SeqCst) != 0;
                let timed_out = live && self.auto_stop.is_some_and(|d| self.elapsed_ms() >= d.as_millis() as u64);
                if finished || timed_out || STOP_REQ.swap(false, Ordering::SeqCst) {
                    self.stop(hwnd);
                } else {
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_CLOSE => {
                self.stop(hwnd);
                Some(0)
            }
            _ => None,
        }
    }
}
