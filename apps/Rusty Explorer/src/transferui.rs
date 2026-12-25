//! The "Transfers" window: live progress of every copy/move/delete job with
//! speed, ETA, worker count, pause/resume/cancel and conflict resolution.
use crate::gfx::{self, g, sc, Fonts};
use crate::sys::*;
use crate::transfer::{self, Policy};
use crate::util::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::time::Instant;

static HWND_: AtomicIsize = AtomicIsize::new(0);
const WM_SHOW: u32 = WM_APP + 1;
const TIMER: usize = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn {
    Pause,
    Cancel,
    Policy(u8),
    Errors,
    Dismiss,
}

struct Speed {
    at: Instant,
    bytes: u64,
    bps: f64,
}

struct TransfersWnd {
    fonts: Fonts,
    bb: gfx::BackBuf,
    hover: Option<(u64, Btn)>,
    buttons: Vec<(RECT, u64, Btn)>,
    speeds: HashMap<u64, Speed>,
    scroll: gfx::VScroll,
    empty_since: Option<Instant>,
}

pub fn show() {
    let h = HWND_.load(Relaxed);
    if h != 0 {
        unsafe { PostMessageW(h, WM_SHOW, 0, 0) };
        return;
    }
    std::thread::Builder::new()
        .name("transfers-ui".into())
        .spawn(|| {
            com_init();
            register_class::<TransfersWnd>("BS_Transfers", 0, IDC_ARROW);
            let mi = monitor_info_at(cursor_pos());
            let dpi = unsafe { GetDpiForSystem() };
            let (w, h) = (sc(480, dpi), sc(150, dpi));
            let wa = mi.rcWork;
            let hwnd = create_window(
                TransfersWnd { fonts: Fonts::new(dpi), bb: Default::default(), hover: None, buttons: vec![], speeds: HashMap::new(), scroll: Default::default(), empty_since: None },
                "BS_Transfers",
                "Transfers",
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX,
                WS_EX_APPWINDOW,
                wa.right - w - sc(16, dpi),
                wa.bottom - h - sc(16, dpi),
                w,
                h,
                0,
            );
            if hwnd == 0 {
                return;
            }
            set_dark_titlebar(hwnd, gfx::is_dark());
            HWND_.store(hwnd, Relaxed);
            crate::app::register(hwnd);
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetTimer(hwnd, TIMER, 150, std::ptr::null());
            }
            message_loop();
            HWND_.store(0, Relaxed);
        })
        .ok();
}

fn panel_h(phase: u8, dpi: u32) -> i32 {
    match phase {
        transfer::WAITING => sc(118, dpi),
        _ => sc(96, dpi),
    }
}

impl TransfersWnd {
    fn fit(&self, hwnd: HWND, n: usize, extra: i32) {
        let dpi = self.fonts.dpi;
        let want = (sc(96, dpi) * n.clamp(1, 4) as i32 + extra).max(sc(96, dpi));
        let wr = window_rect(hwnd);
        let cr = client_rect(hwnd);
        let nc = (wr.bottom - wr.top) - cr.bottom;
        let cur = cr.bottom;
        if (cur - want).abs() > sc(4, dpi) && unsafe { IsZoomed(hwnd) } == 0 {
            let mi = monitor_info_of(hwnd);
            let newh = want + nc;
            let top = (wr.bottom - newh).max(mi.rcWork.top);
            unsafe { SetWindowPos(hwnd, 0, wr.left, top, wr.right - wr.left, newh, SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }

    fn paint(&mut self, hwnd: HWND) {
        let t = gfx::theme();
        let jobs = transfer::jobs();
        let dpi = self.fonts.dpi;
        let f = &self.fonts;
        let mut buttons = Vec::new();
        let hover = self.hover;
        let speeds = &self.speeds;
        let scroll = &mut self.scroll;
        gfx::paint(hwnd, &mut self.bb, |dc, r| {
            gfx::fill(dc, &r, t.surface);
            let total_h: i32 = jobs.iter().map(|j| panel_h(j.phase(), dpi)).sum();
            scroll.set(total_h, r.bottom);
            let mut y = -scroll.pos;
            if jobs.is_empty() {
                gfx::text(dc, "No transfers", &r, t.dim, f.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            for j in &jobs {
                let ph = j.phase();
                let h = panel_h(ph, dpi);
                let pr = gfx::rc(0, y, r.right, y + h);
                y += h;
                if pr.bottom < 0 || pr.top > r.bottom {
                    continue;
                }
                let m = sc(14, dpi);
                let inner = gfx::inflate(&pr, -m, -sc(10, dpi));
                gfx::hline(dc, 0, r.right, pr.bottom - 1, t.border);
                // Buttons (top right)
                let bsz = sc(28, dpi);
                let mut bx = inner.right - bsz;
                let add_btn = |b: Btn, glyph: char, color: u32, x: i32, buttons: &mut Vec<(RECT, u64, Btn)>| {
                    let br = gfx::rcw(x, inner.top - sc(2, dpi), bsz, bsz);
                    if hover == Some((j.id, b)) {
                        gfx::round_fill(dc, &br, sc(4, dpi), t.hover);
                    }
                    gfx::glyph(dc, f.icon_sm, glyph, &br, color);
                    buttons.push((br, j.id, b));
                };
                let finished = j.is_finished();
                if finished {
                    add_btn(Btn::Dismiss, g::CLOSE, t.dim, bx, &mut buttons);
                } else {
                    add_btn(Btn::Cancel, g::CLOSE, t.dim, bx, &mut buttons);
                    bx -= bsz + sc(2, dpi);
                    let paused = j.paused.load(Relaxed);
                    add_btn(Btn::Pause, if paused { g::PLAY } else { g::PAUSE }, t.dim, bx, &mut buttons);
                }
                let title_r = gfx::rc(inner.left, inner.top, bx - sc(6, dpi), inner.top + sc(22, dpi));
                gfx::label(dc, &j.title, &title_r, t.text, f.bold);
                let bar = gfx::rc(inner.left, inner.top + sc(30, dpi), inner.right, inner.top + sc(30 + 6, dpi));
                let total = j.total_bytes.load(Relaxed);
                let done = j.done_bytes.load(Relaxed);
                let files = j.total_files.load(Relaxed);
                let dfiles = j.done_files.load(Relaxed);
                let frac = if total > 0 { done as f64 / total as f64 } else if files > 0 { dfiles as f64 / files as f64 } else { 0.0 };
                let line1 = gfx::rc(inner.left, bar.bottom + sc(6, dpi), inner.right, bar.bottom + sc(26, dpi));
                let line2 = gfx::rc(inner.left, line1.bottom, inner.right, line1.bottom + sc(18, dpi));
                let errors = j.errors.lock().unwrap().len();
                match ph {
                    transfer::SCANNING => {
                        // Indeterminate bar.
                        gfx::round_fill(dc, &bar, sc(3, dpi), t.border);
                        let w = gfx::width(&bar) / 4;
                        let ms = j.started.elapsed().as_millis() as i32;
                        let x = bar.left + (ms / 4) % (gfx::width(&bar) + w) - w;
                        let seg = gfx::rc(x.max(bar.left), bar.top, (x + w).min(bar.right), bar.bottom);
                        if seg.right > seg.left {
                            gfx::round_fill(dc, &seg, sc(3, dpi), t.accent);
                        }
                        gfx::label(dc, &format!("Preparing... {} items found ({})", fmt_count(files), fmt_size(total)), &line1, t.dim, f.ui);
                        let cur = j.current.lock().unwrap().clone();
                        gfx::text(dc, &cur, &line2, t.dim, f.small, DT_SINGLELINE | DT_PATH_ELLIPSIS);
                    }
                    transfer::WAITING => {
                        gfx::progress_bar(dc, &bar, 0.0, &t, t.accent);
                        let n = j.conflicts.load(Relaxed);
                        gfx::label(dc, &format!("{} item(s) already exist in the destination.", fmt_count(n)), &line1, t.warn, f.ui);
                        let labels = [("Replace", 0u8), ("Skip", 1), ("Keep both", 2), ("Keep newer", 3)];
                        let mut x = inner.left;
                        let by = line1.bottom + sc(6, dpi);
                        for (l, k) in labels {
                            let tw = gfx::measure(dc, f.ui, l) + sc(20, dpi);
                            let br = gfx::rcw(x, by, tw, sc(28, dpi));
                            let hot = hover == Some((j.id, Btn::Policy(k)));
                            gfx::round_fill(dc, &br, sc(4, dpi), if hot { t.accent } else { t.input });
                            gfx::round_frame(dc, &br, sc(4, dpi), t.border);
                            gfx::text(dc, l, &br, if hot { t.accent_text } else { t.text }, f.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                            buttons.push((br, j.id, Btn::Policy(k)));
                            x = br.right + sc(8, dpi);
                        }
                    }
                    _ => {
                        let color = if ph == transfer::CANCELLED {
                            t.dim
                        } else if errors > 0 {
                            t.warn
                        } else if j.paused.load(Relaxed) {
                            t.warn
                        } else {
                            t.accent
                        };
                        gfx::progress_bar(dc, &bar, if finished && ph == transfer::DONE && errors == 0 { 1.0 } else { frac }, &t, color);
                        let bps = speeds.get(&j.id).map(|s| s.bps).unwrap_or(0.0);
                        let text1 = if finished {
                            let el = j.finished.lock().unwrap().map(|f| f.duration_since(j.started).as_secs_f64()).unwrap_or(0.0);
                            let avg = if el > 0.0 { done as f64 / el } else { 0.0 };
                            match (ph, errors) {
                                (transfer::CANCELLED, _) => "Cancelled".to_string(),
                                (_, 0) if total > 0 => format!("Done: {} in {} ({}/s average)", fmt_size(done), fmt_duration(el as u64), fmt_size(avg as u64)),
                                (_, 0) => format!("Done: {} items", fmt_count(dfiles)),
                                (_, e) => format!("Finished with {e} error(s)"),
                            }
                        } else if total > 0 {
                            let left = total.saturating_sub(done);
                            let eta = if bps > 1.0 { fmt_duration((left as f64 / bps) as u64) } else { "--:--".into() };
                            format!(
                                "{} of {}  ·  {}/{} files  ·  {}/s  ·  {} left  ·  {} threads",
                                fmt_size(done),
                                fmt_size(total),
                                fmt_count(dfiles),
                                fmt_count(files),
                                fmt_size(bps as u64),
                                eta,
                                j.workers.load(Relaxed)
                            )
                        } else {
                            format!("{}/{} items", fmt_count(dfiles), fmt_count(files))
                        };
                        gfx::label(dc, &text1, &line1, if j.paused.load(Relaxed) { t.warn } else { t.dim }, f.ui);
                        if finished && errors > 0 {
                            let l = "Show errors";
                            let tw = gfx::measure(dc, f.ui, l) + sc(20, dpi);
                            let br = gfx::rcw(inner.left, line2.top, tw, sc(22, dpi));
                            let hot = hover == Some((j.id, Btn::Errors));
                            gfx::round_fill(dc, &br, sc(4, dpi), if hot { t.hover } else { t.input });
                            gfx::text(dc, l, &br, t.text, f.small, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                            buttons.push((br, j.id, Btn::Errors));
                        } else if !finished {
                            let cur = j.current.lock().unwrap().clone();
                            let s = if j.paused.load(Relaxed) { "Paused".to_string() } else { cur };
                            gfx::text(dc, &s, &line2, t.dim, f.small, DT_SINGLELINE | DT_PATH_ELLIPSIS);
                        }
                    }
                }
            }
            let track = gfx::rc(r.right - sc(12, dpi), 0, r.right, r.bottom);
            scroll.draw(dc, &track, &t, dpi);
        });
        self.buttons = buttons;
    }

    fn tick(&mut self, hwnd: HWND) {
        let jobs = transfer::jobs();
        let now = Instant::now();
        for j in &jobs {
            let done = j.done_bytes.load(Relaxed);
            let s = self.speeds.entry(j.id).or_insert(Speed { at: now, bytes: done, bps: 0.0 });
            let dt = now.duration_since(s.at).as_secs_f64();
            if dt >= 0.5 {
                let inst = (done.saturating_sub(s.bytes)) as f64 / dt;
                s.bps = if s.bps == 0.0 { inst } else { s.bps * 0.7 + inst * 0.3 };
                s.at = now;
                s.bytes = done;
            }
            // Auto-dismiss clean finished jobs after a few seconds.
            if let Some(f) = *j.finished.lock().unwrap() {
                if j.errors.lock().unwrap().is_empty() && f.elapsed().as_secs() >= 4 {
                    transfer::remove(j.id);
                }
            }
        }
        self.speeds.retain(|id, _| jobs.iter().any(|j| j.id == *id));
        let jobs = transfer::jobs();
        if jobs.is_empty() {
            let since = *self.empty_since.get_or_insert(now);
            if since.elapsed().as_millis() > 300 {
                unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
        } else {
            self.empty_since = None;
            let waiting = jobs.iter().filter(|j| j.phase() == transfer::WAITING).count() as i32;
            self.fit(hwnd, jobs.len(), waiting * sc(22, self.fonts.dpi));
            unsafe {
                if IsWindowVisible(hwnd) == 0 {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
        invalidate(hwnd);
    }

    fn click(&mut self, hwnd: HWND, x: i32, y: i32) {
        let Some(&(_, id, b)) = self.buttons.iter().find(|(r, _, _)| gfx::hit(r, x, y)) else { return };
        let Some(j) = transfer::jobs().into_iter().find(|j| j.id == id) else { return };
        match b {
            Btn::Pause => {
                let p = !j.paused.load(Relaxed);
                j.paused.store(p, Relaxed);
            }
            Btn::Cancel => j.cancel(),
            Btn::Dismiss => transfer::remove(id),
            Btn::Policy(k) => j.decide(match k {
                0 => Policy::Replace,
                1 => Policy::Skip,
                2 => Policy::KeepBoth,
                _ => Policy::Newer,
            }),
            Btn::Errors => {
                let errs = j.errors.lock().unwrap().clone();
                let mut s: String = errs.iter().take(25).map(|e| format!("• {e}\n")).collect();
                if errs.len() > 25 {
                    s.push_str(&format!("...and {} more.", errs.len() - 25));
                }
                message_box(hwnd, &s, &j.title, MB_OK | MB_ICONWARNING);
            }
        }
        invalidate(hwnd);
    }
}

impl Wnd for TransfersWnd {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                self.paint(hwnd);
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_TIMER => {
                self.tick(hwnd);
                Some(0)
            }
            WM_SHOW => {
                unsafe {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    }
                }
                self.tick(hwnd);
                Some(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = (x_of(lp), y_of(lp));
                track_leave(hwnd);
                let h = self.buttons.iter().find(|(r, _, _)| gfx::hit(r, x, y)).map(|(_, id, b)| (*id, *b));
                if h != self.hover {
                    self.hover = h;
                    invalidate(hwnd);
                }
                if self.scroll.dragging() {
                    let cr = client_rect(hwnd);
                    let track = gfx::rc(cr.right - sc(12, self.fonts.dpi), 0, cr.right, cr.bottom);
                    self.scroll.drag_to(y, &track);
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hover = None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (x_of(lp), y_of(lp));
                let cr = client_rect(hwnd);
                let track = gfx::rc(cr.right - sc(12, self.fonts.dpi), 0, cr.right, cr.bottom);
                if self.scroll.press(x, y, &track) {
                    unsafe { SetCapture(hwnd) };
                } else {
                    self.click(hwnd, x, y);
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.scroll.release() {
                    unsafe { ReleaseCapture() };
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                self.scroll.by(-d * sc(40, self.fonts.dpi) / 120);
                invalidate(hwnd);
                Some(0)
            }
            WM_CLOSE => {
                unsafe { ShowWindow(hwnd, SW_HIDE) };
                Some(0)
            }
            WM_DPICHANGED => {
                self.fonts = Fonts::new(hiword(wp) as u32);
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                Some(0)
            }
            crate::app::WM_APP_THEME => {
                set_dark_titlebar(hwnd, gfx::is_dark());
                invalidate(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            _ => None,
        }
    }
}

/// Whether the transfers window is currently shown.
pub fn visible() -> bool {
    let h = HWND_.load(std::sync::atomic::Ordering::SeqCst);
    h != 0 && unsafe { crate::sys::IsWindowVisible(h) } != 0
}
