//! The "Transfers" window: live progress of every copy/move/delete job with
//! speed, ETA, worker count, pause/resume/cancel and conflict resolution. "More details"
//! draws the speed over the progress and lists where from, where to and what is left.
use crate::gfx::{self, g, sc, Fonts};
use crate::sys::*;
use crate::transfer::{self, Job, Policy};
use crate::util::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::time::Instant;

static HWND_: AtomicIsize = AtomicIsize::new(0);
const WM_SHOW: u32 = WM_APP + 1;
const TIMER: usize = 1;
const CANCEL_ALL: u8 = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn {
    Pause,
    Cancel,
    /// One thread less, one more.
    Slower,
    Faster,
    /// An answer: 0 to 3 about files, 4 to 7 about folders to merge, or `CANCEL_ALL`.
    Policy(u8),
    Errors,
    Dismiss,
    /// More or fewer details (of all jobs: its id is 0).
    Details,
}

struct Speed {
    at: Instant,
    amount: u64,
    /// Bytes per second, or items when there are no bytes to count.
    bps: f64,
    /// The graph: the speed at each point of the progress, 0 to 1.
    points: Vec<(f32, f32)>,
}
impl Speed {
    fn new(at: Instant, amount: u64) -> Speed {
        Speed { at, amount, bps: 0.0, points: vec![] }
    }
    /// Remember the speed at `frac`. Points closer than a pixel share one, so a job of days
    /// takes no more memory than one of seconds.
    fn point(&mut self, frac: f64) {
        let (x, v) = (frac.clamp(0.0, 1.0) as f32, self.bps as f32);
        match self.points.last_mut() {
            Some(l) if x < l.0 + 1.0 / 500.0 => l.1 = v,
            _ => self.points.push((x, v)),
        }
    }
}

/// What a job counts: done, total, and whether they are bytes.
pub fn amounts(j: &Job) -> (u64, u64, bool) {
    let total = j.total_bytes.load(Relaxed);
    if total > 0 { (j.done_bytes.load(Relaxed), total, true) } else { (j.done_files.load(Relaxed), j.total_files.load(Relaxed), false) }
}
pub fn fraction(j: &Job) -> f64 {
    let (done, total, _) = amounts(j);
    if total > 0 { (done as f64 / total as f64).min(1.0) } else { 0.0 }
}
fn rate(v: f64, bytes: bool) -> String {
    if bytes { format!("{}/s", fmt_size(v as u64)) } else { format!("{} items/s", fmt_count(v.round() as u64)) }
}

/// The speed graph, like the one of Windows: across is the progress, up is the speed, and the
/// line is the speed now.
fn graph(dc: HDC, r: &RECT, frac: f64, s: Option<&Speed>, label: &str, color: COLORREF, t: &gfx::Theme, f: &Fonts) {
    let dpi = f.dpi;
    gfx::fill(dc, r, t.bg);
    let (w, h) = (gfx::width(r), gfx::height(r));
    let done = (w as f64 * frac.clamp(0.0, 1.0)).round() as i32;
    gfx::fill(dc, &gfx::rc(r.left, r.top, r.left + done, r.bottom), gfx::blend(color, t.bg, 0.35));
    let line = |on: bool| gfx::blend(t.text, if on { gfx::blend(color, t.bg, 0.35) } else { t.bg }, 0.10);
    for i in 1..10 {
        let x = r.left + w * i / 10;
        gfx::vline(dc, x, r.top, r.bottom, line(x < r.left + done));
    }
    for i in 1..5 {
        let y = r.top + h * i / 5;
        gfx::hline(dc, r.left, r.left + done, y, line(true));
        gfx::hline(dc, r.left + done, r.right, y, line(false));
    }
    if let Some(s) = s.filter(|s| !s.points.is_empty()) {
        // room above the highest point for the label of the line
        let peak = s.points.iter().fold(s.bps as f32, |a, p| a.max(p.1)).max(1.0) * 1.5;
        let up = |v: f32| (h as f32 * v / peak).round() as i32;
        let mut k = 0;
        for x in 0..done {
            let at = x as f32 / w as f32;
            while k + 1 < s.points.len() && s.points[k + 1].0 <= at {
                k += 1;
            }
            let (a, b) = (s.points[k], s.points.get(k + 1).copied().unwrap_or(s.points[k]));
            let v = if b.0 > a.0 { a.1 + (b.1 - a.1) * ((at - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { a.1 };
            gfx::fill(dc, &gfx::rcw(r.left + x, r.bottom - up(v), 1, up(v)), color);
        }
        if !label.is_empty() {
            let y = (r.bottom - up(s.bps as f32)).min(r.bottom - sc(2, dpi));
            gfx::fill(dc, &gfx::rcw(r.left, y, w, sc(1, dpi).max(1)), t.text);
            let lr = gfx::rc(r.left + sc(6, dpi), y - sc(19, dpi), r.right - sc(6, dpi), y - sc(1, dpi));
            gfx::text(dc, label, &lr, t.text, f.ui, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        }
    }
    gfx::frame(dc, r, t.border);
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
            let mi = monitor_info_in_use();
            let dpi = unsafe { GetDpiForSystem() };
            let (w, h) = (sc(480, dpi), sc(150, dpi));
            let wa = mi.rcWork;
            let hwnd = create_window(
                new_wnd(dpi),
                "BS_Transfers",
                tr!("Transfers"),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX,
                WS_EX_APPWINDOW,
                (wa.left + wa.right - w) / 2,
                (wa.top + wa.bottom - h) / 2,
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
                // shows it, at its size
                SendMessageW(hwnd, WM_SHOW, 0, 0);
                SetTimer(hwnd, TIMER, 150, std::ptr::null());
            }
            message_loop();
            HWND_.store(0, Relaxed);
        })
        .ok();
}

const FOOTER: i32 = 36;
const GRAPH: i32 = 92;
const LINE: i32 = 19;

fn panel_h(j: &Job, details: bool, dpi: u32) -> i32 {
    match j.phase() {
        transfer::WAITING => sc(118, dpi),
        _ if details => sc(10 + 50 + GRAPH + 8 + 12, dpi) + sc(LINE, dpi) * lines(j),
        _ => sc(96, dpi),
    }
}
/// How many lines are under the graph. The same from start to end, so the window keeps its size.
fn lines(j: &Job) -> i32 {
    4 + !j.from.is_empty() as i32 + j.dest.is_some() as i32
}
/// The lines under the graph of a job that is running.
fn facts(j: &Job, bps: f64) -> Vec<(&'static str, String)> {
    let (done, total, bytes) = amounts(j);
    let left = total.saturating_sub(done);
    let paused = j.paused.load(Relaxed);
    let mut v = vec![(tr!("Name"), j.current.lock().unwrap().clone())];
    if !j.from.is_empty() {
        v.push((tr!("From"), j.from.clone()));
    }
    if let Some(d) = &j.dest {
        v.push((tr!("To"), d.loc().display()));
    }
    v.push((tr!("Time remaining"), if paused { tr!("Paused").into() } else if bps > 0.5 { fmt_duration((left as f64 / bps).ceil() as u64) } else { tr!("Calculating...").into() }));
    let files = j.total_files.load(Relaxed).saturating_sub(j.done_files.load(Relaxed));
    v.push((tr!("Items remaining"), if bytes { format!("{} ({})", fmt_count(files), fmt_size(left)) } else { fmt_count(files) }));
    let so_far = if bytes { format!("{} of {}", fmt_size(done), fmt_size(total)) } else { tf!("{0} of {1} items", fmt_count(done), fmt_count(total)) };
    v.push((tr!("Done"), so_far));
    v
}
fn new_wnd(dpi: u32) -> TransfersWnd {
    TransfersWnd { fonts: Fonts::new(dpi), bb: Default::default(), hover: None, buttons: vec![], speeds: HashMap::new(), scroll: Default::default(), empty_since: None }
}

impl TransfersWnd {
    fn track(&self, hwnd: HWND) -> RECT {
        let cr = client_rect(hwnd);
        gfx::rc(cr.right - sc(12, self.fonts.dpi), 0, cr.right, cr.bottom - sc(FOOTER, self.fonts.dpi))
    }
    /// Before it is shown: to the middle of the monitor the user is at.
    fn center(&self, hwnd: HWND) {
        let wa = monitor_info_in_use().rcWork;
        // twice: the monitor may have another scale, which changes the size
        for _ in 0..2 {
            let r = window_rect(hwnd);
            let (x, y) = ((wa.left + wa.right - (r.right - r.left)) / 2, (wa.top + wa.bottom - (r.bottom - r.top)) / 2);
            unsafe { SetWindowPos(hwnd, 0, x, y.max(wa.top), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }
    fn fit(&self, hwnd: HWND, jobs: &[std::sync::Arc<Job>]) {
        let dpi = self.fonts.dpi;
        let details = crate::config::get().transfer_details;
        let want = jobs.iter().take(if details { 2 } else { 4 }).map(|j| panel_h(j, details, dpi)).sum::<i32>().max(sc(96, dpi)) + sc(FOOTER, dpi);
        let wr = window_rect(hwnd);
        let cr = client_rect(hwnd);
        let nc = (wr.bottom - wr.top) - cr.bottom;
        let cur = cr.bottom;
        if (cur - want).abs() > sc(4, dpi) && unsafe { IsZoomed(hwnd) } == 0 {
            let mi = monitor_info_of(hwnd);
            let newh = (want + nc).min(mi.rcWork.bottom - mi.rcWork.top);
            // its middle stays where it is
            let top = (wr.top - (newh - (wr.bottom - wr.top)) / 2).min(mi.rcWork.bottom - newh).max(mi.rcWork.top);
            unsafe { SetWindowPos(hwnd, 0, wr.left, top, wr.right - wr.left, newh, SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }

    fn paint(&mut self, hwnd: HWND) {
        let details = crate::config::get().transfer_details;
        let jobs = transfer::jobs();
        let mut bb = std::mem::take(&mut self.bb);
        gfx::paint(hwnd, &mut bb, |dc, r| self.draw(dc, r, &jobs, details));
        self.bb = bb;
    }

    fn draw(&mut self, dc: HDC, r: RECT, jobs: &[std::sync::Arc<Job>], details: bool) {
        let t = gfx::theme();
        let dpi = self.fonts.dpi;
        let f = &self.fonts;
        let mut buttons = Vec::new();
        let hover = self.hover;
        let speeds = &self.speeds;
        let scroll = &mut self.scroll;
        let foot = gfx::rc(0, r.bottom - sc(FOOTER, dpi), r.right, r.bottom);
        // first: it covers what is scrolled under it
        buttons.push((foot, 0, Btn::Details));
        {
            let r = gfx::rc(0, 0, r.right, foot.top);
            gfx::fill(dc, &r, t.surface);
            let total_h: i32 = jobs.iter().map(|j| panel_h(j, details, dpi)).sum();
            scroll.set(total_h, r.bottom);
            let mut y = -scroll.pos;
            if jobs.is_empty() {
                gfx::text(dc, tr!("No transfers"), &r, t.dim, f.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            for j in jobs {
                let ph = j.phase();
                let h = panel_h(j, details, dpi);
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
                    if ph == transfer::RUNNING && !j.one.load(Relaxed) {
                        // -  4 threads  +
                        let want = j.want.load(Relaxed);
                        let dim = |off: bool| if off { t.border } else { t.text };
                        bx -= bsz + sc(8, dpi);
                        add_btn(Btn::Faster, g::ADD, dim(want >= crate::config::MAX_THREADS), bx, &mut buttons);
                        let w = sc(66, dpi);
                        bx -= w;
                        let r = gfx::rcw(bx, inner.top - sc(2, dpi), w, bsz);
                        gfx::text(dc, &tn!(want, "{0} thread", "{0} threads", want), &r, t.dim, f.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                        bx -= bsz;
                        add_btn(Btn::Slower, '\u{E738}', dim(want <= 1), bx, &mut buttons);
                    }
                }
                let title_r = gfx::rc(inner.left, inner.top, bx - sc(6, dpi), inner.top + sc(22, dpi));
                gfx::label(dc, &j.title, &title_r, t.text, f.bold);
                let bar = gfx::rc(inner.left, inner.top + sc(30, dpi), inner.right, inner.top + sc(30 + 6, dpi));
                // waiting for an answer looks the same in both views
                let details = details && ph != transfer::WAITING;
                let big = gfx::rc(inner.left, inner.top + sc(20, dpi), inner.right, inner.top + sc(46, dpi));
                let gr = gfx::rcw(inner.left, inner.top + sc(50, dpi), gfx::width(&inner), sc(GRAPH, dpi));
                let bar = if details { gfx::rc(bar.left, gr.bottom, bar.right, gr.bottom + sc(2, dpi)) } else { bar };
                let total = j.total_bytes.load(Relaxed);
                let done = j.done_bytes.load(Relaxed);
                let files = j.total_files.load(Relaxed);
                let dfiles = j.done_files.load(Relaxed);
                let frac = fraction(j);
                let line1 = gfx::rc(inner.left, bar.bottom + sc(6, dpi), inner.right, bar.bottom + sc(26, dpi));
                let line2 = gfx::rc(inner.left, line1.bottom, inner.right, line1.bottom + sc(18, dpi));
                let errors = j.errors.lock().unwrap().len();
                match ph {
                    transfer::SCANNING => {
                        // Indeterminate bar.
                        let bar = if details {
                            gfx::label(dc, tr!("Preparing"), &big, t.text, f.title);
                            graph(dc, &gr, 0.0, None, "", t.accent, &t, f);
                            gfx::rc(gr.left + sc(1, dpi), gr.bottom - sc(5, dpi), gr.right - sc(1, dpi), gr.bottom - sc(1, dpi))
                        } else {
                            gfx::round_fill(dc, &bar, sc(3, dpi), t.border);
                            bar
                        };
                        let w = gfx::width(&bar) / 4;
                        let ms = j.started.elapsed().as_millis() as i32;
                        let x = bar.left + (ms / 4) % (gfx::width(&bar) + w) - w;
                        let seg = gfx::rc(x.max(bar.left), bar.top, (x + w).min(bar.right), bar.bottom);
                        if seg.right > seg.left {
                            gfx::round_fill(dc, &seg, sc(3, dpi), t.accent);
                        }
                        gfx::label(dc, &tf!("Preparing... {0} items found ({1})", fmt_count(files), fmt_size(total)), &line1, t.dim, f.ui);
                        let cur = j.current.lock().unwrap().clone();
                        gfx::text(dc, &cur, &line2, t.dim, f.small, DT_SINGLELINE | DT_PATH_ELLIPSIS);
                    }
                    transfer::WAITING => {
                        gfx::progress_bar(dc, &bar, 0.0, &t, t.accent);
                        let n = j.conflicts.load(Relaxed);
                        let merging = j.merging.lock().unwrap().clone();
                        let ask = match &merging {
                            Some((name, _)) => tf!("The destination already has a folder \"{0}\". Merge them?", name),
                            None => tf!("{0} item(s) already exist in the destination.", fmt_count(n)),
                        };
                        gfx::label(dc, &ask, &line1, t.warn, f.ui);
                        let labels: &[(&str, u8)] = match &merging {
                            Some((_, 0)) => &[(tr!("Merge"), 4), (tr!("Skip"), 5), (tr!("Cancel"), CANCEL_ALL)],
                            Some(_) => &[(tr!("Merge"), 4), (tr!("Skip"), 5), (tr!("Merge all"), 6), (tr!("Skip all"), 7), (tr!("Cancel"), CANCEL_ALL)],
                            None => &[(tr!("Replace"), 0), (tr!("Skip"), 1), (tr!("Keep both"), 2), (tr!("Keep newer"), 3)],
                        };
                        let mut x = inner.left;
                        let by = line1.bottom + sc(6, dpi);
                        for &(l, k) in labels {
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
                        let speed = speeds.get(&j.id);
                        let bps = speed.map(|s| s.bps).unwrap_or(0.0);
                        let shown = if finished && ph == transfer::DONE && errors == 0 { 1.0 } else { frac };
                        if details {
                            let head = match ph {
                                transfer::CANCELLED => tr!("Cancelled").to_string(),
                                transfer::DONE => tr!("Finished").to_string(),
                                _ if j.paused.load(Relaxed) => tf!("Paused - {0}% complete", (frac * 100.0) as u32),
                                _ => tf!("{0}% complete", (frac * 100.0) as u32),
                            };
                            gfx::label(dc, &head, &big, t.text, f.title);
                            let label = if finished || j.paused.load(Relaxed) { String::new() } else { tf!("Speed: {0}", rate(bps, total > 0)) };
                            graph(dc, &gr, shown, speed, &label, color, &t, f);
                            if !finished {
                                let mut y = bar.bottom + sc(6, dpi);
                                for (name, value) in facts(j, bps) {
                                    let name = format!("{name}:");
                                    let w = gfx::measure(dc, f.ui, &name) + sc(6, dpi);
                                    gfx::label(dc, &name, &gfx::rcw(inner.left, y, w, sc(LINE, dpi)), t.dim, f.ui);
                                    gfx::text(dc, &value, &gfx::rc(inner.left + w, y, inner.right, y + sc(LINE, dpi)), t.text, f.ui, DT_SINGLELINE | DT_VCENTER | DT_PATH_ELLIPSIS | DT_NOPREFIX);
                                    y += sc(LINE, dpi);
                                }
                                continue;
                            }
                        } else {
                            gfx::progress_bar(dc, &bar, shown, &t, color);
                        }
                        let text1 = if finished {
                            let el = j.finished.lock().unwrap().map(|f| f.duration_since(j.started).as_secs_f64()).unwrap_or(0.0);
                            let avg = if el > 0.0 { done as f64 / el } else { 0.0 };
                            match (ph, errors) {
                                (transfer::CANCELLED, _) => tr!("Cancelled").to_string(),
                                (_, 0) if total > 0 => tf!("Done: {0} in {1} ({2}/s average)", fmt_size(done), fmt_duration(el as u64), fmt_size(avg as u64)),
                                (_, 0) => tf!("Done: {0} items", fmt_count(dfiles)),
                                (_, e) => tf!("Finished with {0} error(s)", e),
                            }
                        } else if total > 0 {
                            let left = total.saturating_sub(done);
                            let eta = if bps > 1.0 { fmt_duration((left as f64 / bps) as u64) } else { "--:--".into() };
                            format!(
                                "{} of {}  ·  {}/{} files  ·  {}/s  ·  {} left",
                                fmt_size(done),
                                fmt_size(total),
                                fmt_count(dfiles),
                                fmt_count(files),
                                fmt_size(bps as u64),
                                eta
                            )
                        } else {
                            format!("{}/{} items", fmt_count(dfiles), fmt_count(files))
                        };
                        gfx::label(dc, &text1, &line1, if j.paused.load(Relaxed) { t.warn } else { t.dim }, f.ui);
                        if finished && errors > 0 {
                            let l = tr!("Show errors");
                            let tw = gfx::measure(dc, f.ui, l) + sc(20, dpi);
                            let br = gfx::rcw(inner.left, line2.top, tw, sc(22, dpi));
                            let hot = hover == Some((j.id, Btn::Errors));
                            gfx::round_fill(dc, &br, sc(4, dpi), if hot { t.hover } else { t.input });
                            gfx::text(dc, l, &br, t.text, f.small, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                            buttons.push((br, j.id, Btn::Errors));
                        } else if !finished {
                            let cur = j.current.lock().unwrap().clone();
                            let s = if j.paused.load(Relaxed) { tr!("Paused").to_string() } else { cur };
                            gfx::text(dc, &s, &line2, t.dim, f.small, DT_SINGLELINE | DT_PATH_ELLIPSIS);
                        }
                    }
                }
            }
            let track = gfx::rc(r.right - sc(12, dpi), 0, r.right, r.bottom);
            scroll.draw(dc, &track, &t, dpi);
        }
        gfx::fill(dc, &foot, if hover == Some((0, Btn::Details)) { t.hover } else { t.surface });
        gfx::hline(dc, 0, foot.right, foot.top, t.border);
        gfx::glyph(dc, f.icon_sm, if details { g::CHEVRON_UP } else { g::CHEVRON_DOWN }, &gfx::rcw(sc(12, dpi), foot.top, sc(20, dpi), gfx::height(&foot)), t.text);
        gfx::text(dc, if details { tr!("Fewer details") } else { tr!("More details") }, &gfx::rc(sc(40, dpi), foot.top, foot.right, foot.bottom), t.text, f.ui, DT_SINGLELINE | DT_VCENTER);
        self.buttons = buttons;
    }

    fn tick(&mut self, hwnd: HWND) {
        let jobs = transfer::jobs();
        let now = Instant::now();
        for j in &jobs {
            let (done, ..) = amounts(j);
            let s = self.speeds.entry(j.id).or_insert_with(|| Speed::new(now, done));
            let dt = now.duration_since(s.at).as_secs_f64();
            if j.phase() != transfer::RUNNING || j.paused.load(Relaxed) {
                // time that doesn't count
                s.at = now;
                s.amount = done;
            } else if dt >= 0.3 {
                let inst = (done.saturating_sub(s.amount)) as f64 / dt;
                s.bps = if s.bps == 0.0 { inst } else { s.bps * 0.8 + inst * 0.2 };
                s.at = now;
                s.amount = done;
                s.point(fraction(j));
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
            self.fit(hwnd, &jobs);
            unsafe {
                if IsWindowVisible(hwnd) == 0 {
                    self.center(hwnd);
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
        invalidate(hwnd);
    }

    fn click(&mut self, hwnd: HWND, x: i32, y: i32) {
        let Some(&(_, id, b)) = self.buttons.iter().find(|(r, _, _)| gfx::hit(r, x, y)) else { return };
        if b == Btn::Details {
            crate::config::update(|c| c.transfer_details = !c.transfer_details);
            self.scroll.pos = 0;
            self.tick(hwnd);
            return;
        }
        let Some(j) = transfer::jobs().into_iter().find(|j| j.id == id) else { return };
        match b {
            Btn::Pause => {
                let p = !j.paused.load(Relaxed);
                j.paused.store(p, Relaxed);
            }
            Btn::Cancel => j.cancel(),
            Btn::Slower => j.faster(-1),
            Btn::Faster => j.faster(1),
            Btn::Dismiss => transfer::remove(id),
            Btn::Details => {}
            Btn::Policy(CANCEL_ALL) => j.cancel(),
            // the folders to merge
            Btn::Policy(k @ 4..=7) => {
                j.answer_merge(k == 4 || k == 6, k >= 6);
                // a double click must not answer about the next folder too
                self.buttons.retain(|x| x.1 != id || !matches!(x.2, Btn::Policy(_)));
            }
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
                    s.push_str(&tf!("...and {0} more.", errs.len() - 25));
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
                // (fits its contents first)
                self.tick(hwnd);
                unsafe {
                    if IsWindowVisible(hwnd) == 0 {
                        self.center(hwnd);
                    }
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    }
                }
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
                    let track = self.track(hwnd);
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
                let track = self.track(hwnd);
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

/// `--quick-shot`: the window in each state, with made-up jobs.
pub fn screenshots(dir: &str) {
    use transfer::{sample, Ep, Op};
    let dpi = unsafe { GetDpiForSystem() };
    let mb = 1u64 << 20;
    let src = [Ep::Local(r"D:\Games\Some big file.zip".into())];
    for (name, phase, frac, paused, details) in [
        ("transfer_compact", transfer::RUNNING, 0.4, false, false),
        ("transfer_details", transfer::RUNNING, 0.85, false, true),
        ("transfer_start", transfer::RUNNING, 0.04, false, true),
        ("transfer_paused", transfer::RUNNING, 0.5, true, true),
        ("transfer_scanning", transfer::SCANNING, 0.0, false, true),
        ("transfer_done", transfer::DONE, 1.0, false, true),
        ("transfer_waiting", transfer::WAITING, 0.0, false, true),
    ] {
        let j = sample(Op::Copy, &src, r"C:\Users\Me\Desktop");
        j.phase.store(phase, Relaxed);
        j.paused.store(paused, Relaxed);
        j.total_bytes.store(2600 * mb, Relaxed);
        j.done_bytes.store((2600.0 * frac) as u64 * mb, Relaxed);
        j.total_files.store(3, Relaxed);
        j.done_files.store((3.0 * frac) as u64, Relaxed);
        j.want.store(4, Relaxed);
        j.conflicts.store(2, Relaxed);
        *j.current.lock().unwrap() = tr!("Some big file.zip").into();
        if phase == transfer::DONE {
            *j.finished.lock().unwrap() = Some(Instant::now());
        }
        let mut s = Speed::new(Instant::now(), 0);
        for i in 0..=(frac * 100.0) as i32 {
            let x = i as f64 / 100.0;
            s.bps = (700.0 + 250.0 * (x * 9.0).sin() + if i > 45 { -300.0 } else { 0.0 }) * mb as f64;
            s.point(x);
        }
        let mut w = new_wnd(dpi);
        w.speeds.insert(j.id, s);
        let h = panel_h(&j, details, dpi) + sc(FOOTER, dpi);
        let jobs = [std::sync::Arc::new(j)];
        gfx::draw_to_png(&format!("{dir}\\{name}.png"), sc(466, dpi), h, |dc, r| w.draw(dc, r, &jobs, details));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_points_stay_few() {
        let mut s = Speed::new(Instant::now(), 0);
        for i in 0..100_000 {
            s.bps = i as f64;
            s.point(i as f64 / 100_000.0);
        }
        assert!(s.points.len() <= 501, "{}", s.points.len());
        assert!(s.points.windows(2).all(|p| p[0].0 < p[1].0));
        assert_eq!(s.points.last().unwrap().1, 99_999.0);
        // a retry takes the progress back: the last point changes, none goes backwards
        s.point(0.2);
        assert!(s.points.windows(2).all(|p| p[0].0 < p[1].0));
    }
}

/// The window is hidden or minimized: a live notification says how it goes.
pub fn out_of_sight() -> bool {
    let h = HWND_.load(std::sync::atomic::Ordering::SeqCst);
    !visible() || unsafe { crate::sys::IsIconic(h) } != 0
}
/// Whether the transfers window is currently shown.
pub fn visible() -> bool {
    let h = HWND_.load(std::sync::atomic::Ordering::SeqCst);
    h != 0 && unsafe { crate::sys::IsWindowVisible(h) } != 0
}
