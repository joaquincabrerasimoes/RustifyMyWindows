//! The viewer: one picture or video at a time, and the others of its folder.

use super::*;
use crate::com::Error;
use crate::exif;
use crate::files::{self, Item};
use crate::pic::{Matrix, Mips};
use crate::video::{Command, Player};
use crate::wic::{Info, Wic};
use crate::work::{self, Job, Loaded, Playing, Thumb};
use std::sync::Arc;

/// Pictures are first decoded to this many pixels on their longer side: enough for most screens,
/// and quick. The full size follows when it is needed.
const SCREEN: u32 = 2560;
const SLIDE_MS: u32 = 4000;

pub struct Viewer {
    pub list: Vec<Item>,
    pub at: usize,
    /// Pictures decoded for the screen: this one and its neighbours.
    cache: Vec<(PathBuf, Loaded)>,
    /// The current picture at its full size.
    full: Option<(PathBuf, Mips)>,
    wants_full: bool,
    failed: Option<(PathBuf, String)>,
    /// Quarters it is turned by, only for looking at it.
    turn: u8,
    /// Screen pixels per picture pixel; None = fitted to the window.
    zoom: Option<f64>,
    /// The point of the picture (as it is turned) in the middle of the window.
    center: (f64, f64),
    stage: RECT,
    /// The last picture drawn, to draw again without computing it.
    drawn: Option<(DrawKey, Vec<u32>)>,
    pub info: bool,
    info_text: Option<(PathBuf, Result<Info, String>)>,
    slideshow: bool,
    playing: Option<Playing>,
    player: Option<Player>,
    volume: f64,
    muted: bool,
    seek: Option<f64>,
}

/// What a drawn picture depends on: its pixels, the matrix, the size and the background.
type DrawKey = (usize, Matrix, i32, i32, u32);

impl Viewer {
    pub fn new(settings: &HashMap<String, String>) -> Viewer {
        let get = |k: &str| settings.get(k).map(String::as_str);
        Viewer {
            list: vec![],
            at: 0,
            cache: vec![],
            full: None,
            wants_full: false,
            failed: None,
            turn: 0,
            zoom: None,
            center: (0.0, 0.0),
            stage: RECT::default(),
            drawn: None,
            info: get("info") == Some("1"),
            info_text: None,
            slideshow: false,
            playing: None,
            player: None,
            volume: get("volume").and_then(|v| v.parse().ok()).filter(|v| (0.0..=1.0).contains(v)).unwrap_or(1.0),
            muted: get("muted") == Some("1"),
            seek: None,
        }
    }

    /// Changed in the Control Panel. (The sound of a video that plays stays as it is.)
    pub fn set(&mut self, settings: &HashMap<String, String>) {
        self.info = settings.get("info").is_some_and(|v| v == "1");
        if self.player.is_none() {
            self.muted = settings.get("muted").is_some_and(|v| v == "1");
        }
    }

    pub fn settings(&self, out: &mut Vec<(&'static str, String)>) {
        out.extend([("info", (self.info as u8).to_string()), ("volume", self.volume.to_string()), ("muted", (self.muted as u8).to_string())]);
    }

    pub fn item(&self) -> Option<&Item> {
        self.list.get(self.at)
    }

    /// Stop the video or animation.
    pub fn stop(&mut self) {
        self.playing = None;
        self.player = None;
        self.seek = None;
    }

    fn cached(&self, p: &Path) -> Option<&Loaded> {
        self.cache.iter().find(|c| c.0 == p).map(|c| &c.1)
    }

    /// The current picture, as large as it is decoded.
    pub fn picture(&self) -> Option<&Mips> {
        let p = &self.item()?.path;
        self.full.as_ref().filter(|f| f.0 == *p).map(|f| &f.1).or_else(|| self.cached(p).map(|l| &l.mips))
    }

    pub fn is_animated(&self) -> bool {
        self.item().and_then(|i| self.cached(&i.path)).is_some_and(|l| l.animated)
    }

    pub fn info_read(&mut self, path: PathBuf, r: Result<Info, Error>) {
        if self.item().is_some_and(|i| i.path == path) {
            self.info_text = Some((path, r.map_err(|e| e.0)));
        }
    }

    /// The size of the picture as it is turned.
    fn turned_size(&self, m: &Mips) -> (f64, f64) {
        let (w, h) = (m.full.0 as f64, m.full.1 as f64);
        if self.turn % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        }
    }

    fn fit_scale(&self, w: f64, h: f64) -> f64 {
        (self.stage.w().max(1) as f64 / w).min(self.stage.h().max(1) as f64 / h).min(1.0)
    }

    fn scale(&self) -> f64 {
        let Some((w, h)) = self.picture().map(|m| self.turned_size(m)) else { return 1.0 };
        self.zoom.unwrap_or_else(|| self.fit_scale(w, h))
    }

    /// From the stage to the picture.
    fn matrix(&self, m: &Mips) -> Matrix {
        let (w, h) = self.turned_size(m);
        let s = self.scale();
        let (cx, cy) = if self.zoom.is_some() { self.center } else { (w / 2.0, h / 2.0) };
        // whole pixels, so that a picture at its own size isn't blurred
        let half = |v: i32, c: f64| ((v as f64 / 2.0 / s - c) * s).round() / s;
        let (ox, oy) = (half(self.stage.w(), cx), half(self.stage.h(), cy));
        let to_turned = Matrix([1.0 / s, 0.0, 0.0, 1.0 / s, -ox, -oy]);
        to_turned.then(&Matrix::quarters(self.turn, m.full.0 as f64, m.full.1 as f64).inverse())
    }

    /// Keep the picture in the window: no empty space on one side with more on the other.
    fn clamp(&mut self) {
        let Some((w, h)) = self.picture().map(|m| self.turned_size(m)) else { return };
        let s = self.scale();
        let one = |c: f64, size: f64, view: i32| {
            let half = view as f64 / 2.0 / s;
            if size <= half * 2.0 {
                size / 2.0
            } else {
                c.clamp(half, size - half)
            }
        };
        self.center = (one(self.center.0, w, self.stage.w()), one(self.center.1, h, self.stage.h()));
    }

    /// Zoom to a scale, the point under x, y staying there.
    fn zoom_to(&mut self, new: f64, x: i32, y: i32) {
        let Some((w, h)) = self.picture().map(|m| self.turned_size(m)) else { return };
        let old = self.scale();
        if self.zoom.is_none() {
            self.center = (w / 2.0, h / 2.0);
        }
        let fit = self.fit_scale(w, h);
        let new = new.clamp(fit, 16f64.max(fit));
        if new <= fit * 1.0001 {
            self.zoom = None;
            return;
        }
        let (dx, dy) = (x as f64 - (self.stage.left + self.stage.right) as f64 / 2.0, y as f64 - (self.stage.top + self.stage.bottom) as f64 / 2.0);
        self.center.0 += dx / old - dx / new;
        self.center.1 += dy / old - dy / new;
        self.zoom = Some(new);
        self.clamp();
    }

    /// The decoded pixels aren't enough for what is on the screen.
    fn needs_full(&self) -> bool {
        self.picture().is_some_and(|m| m.reduced() && self.scale() * m.full.0 as f64 > m.top().w as f64 * 1.02) && self.item().is_some_and(|i| self.full.as_ref().is_none_or(|f| f.0 != i.path))
    }
}

impl Ui {
    /// Show a file and the others of its folder.
    pub fn open_file(&mut self, p: &Path) {
        let mut list = p.parent().map(files::neighbours).unwrap_or_default();
        let at = list.iter().position(|i| same_path(&i.path, p)).unwrap_or_else(|| {
            // hidden, or with an extension that isn't known: show it alone
            let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            list = vec![Item { path: p.to_path_buf(), size, modified: 0, date: 0, video: files::kind(p) == Some(files::Kind::Video), online_only: false }];
            0
        });
        self.open_list(list, at);
    }

    pub(super) fn open_list(&mut self, list: Vec<Item>, at: usize) {
        self.viewer.list = list;
        self.viewer.at = at;
        self.go(Screen::Viewer);
        self.show_current();
    }

    /// Start showing the current file.
    pub(super) fn show_current(&mut self) {
        let v = &mut self.viewer;
        v.stop();
        (v.turn, v.zoom, v.failed, v.wants_full) = (0, None, None, false);
        v.info_text = None;
        let Some(item) = v.item().cloned() else { return self.go(Screen::Gallery) };
        if v.full.as_ref().is_some_and(|f| f.0 != item.path) {
            v.full = None;
        }
        self.title(&files::name(&item.path));
        let v = &mut self.viewer;
        if item.video {
            let size = (v.stage.w().max(320) as u32, v.stage.h().max(240) as u32);
            v.player = Some(Player::start(self.post.clone(), item.path.clone(), size, v.volume, v.muted, !self.quiet));
        } else if v.cached(&item.path).is_some_and(|l| l.animated) {
            v.playing = Some(work::play_gif(self.post.clone(), item.path.clone()));
        }
        if self.viewer.info {
            self.read_info();
        }
        self.request();
        self.redraw();
    }

    fn read_info(&mut self) {
        let Some(i) = self.viewer.item() else { return };
        if !i.video && self.viewer.info_text.as_ref().is_none_or(|t| t.0 != i.path) {
            work::read_info(self.post.clone(), i.path.clone());
        }
    }

    /// Ask for the pictures that aren't decoded yet: this one, then the ones around it.
    fn request(&mut self) {
        let v = &mut self.viewer;
        let n = v.list.len();
        if n == 0 {
            return;
        }
        let around: Vec<usize> = [0, 1, n - 1, 2].iter().map(|d| (v.at + d) % n).collect();
        let mut jobs: Vec<Job> = vec![];
        for (k, &i) in around.iter().enumerate() {
            let x = &v.list[i];
            // only the picture asked for is worth a download
            let skip = x.video || k > 0 && (x.online_only || i == v.at) || v.cached(&x.path).is_some() || v.failed.as_ref().is_some_and(|f| f.0 == x.path);
            if !skip && !jobs.iter().any(|j| j.path == x.path) {
                jobs.push(Job { path: x.path.clone(), side: SCREEN });
            }
            if k == 0 && v.wants_full && !x.video && v.full.is_none() {
                jobs.push(Job { path: x.path.clone(), side: 0 });
            }
        }
        let keep: HashSet<PathBuf> = around.iter().map(|&i| v.list[i].path.clone()).collect();
        v.cache.retain(|c| keep.contains(&c.0));
        self.loader.want(jobs);
    }

    pub(super) fn picture_loaded(&mut self, path: PathBuf, full: bool, r: Result<Loaded, Error>) {
        let v = &mut self.viewer;
        let current = v.item().is_some_and(|i| i.path == path);
        match r {
            Ok(l) if full => {
                if current {
                    v.full = Some((path, l.mips));
                }
            }
            Ok(l) => {
                if current && l.animated && v.playing.is_none() && self.screen == Screen::Viewer {
                    v.playing = Some(work::play_gif(self.post.clone(), path.clone()));
                }
                v.cache.retain(|c| c.0 != path);
                v.cache.push((path, l));
            }
            Err(e) if current => v.failed = Some((path, e.0)),
            Err(_) => {}
        }
        // pictures the user has moved away from while they were decoded
        if v.cache.len() > 6 {
            self.request();
        }
    }

    pub(super) fn new_frame(&mut self) {
        let v = &mut self.viewer;
        if let (Some(p), Some(i)) = (&v.playing, v.list.get(v.at)) {
            if let Some(f) = p.frame.lock().unwrap().take() {
                if let Some(c) = v.cache.iter_mut().find(|c| c.0 == i.path) {
                    c.1.mips = Mips::single(f.clone(), (f.w, f.h));
                }
            }
        }
    }

    /// Files are gone: go on with the next one.
    pub(super) fn viewer_removed(&mut self, gone: &[PathBuf]) {
        let v = &mut self.viewer;
        if v.list.is_empty() {
            return;
        }
        let before = v.list[..v.at].iter().filter(|i| gone.contains(&i.path)).count();
        let current = v.item().is_some_and(|i| gone.contains(&i.path));
        v.list.retain(|i| !gone.contains(&i.path));
        v.cache.retain(|c| !gone.contains(&c.0));
        v.at = (v.at - before).min(v.list.len().saturating_sub(1));
        if self.screen == Screen::Viewer && (current || self.viewer.player.is_none()) {
            self.show_current();
        }
    }

    fn step(&mut self, by: i32) {
        let n = self.viewer.list.len() as i32;
        if n > 1 {
            self.viewer.at = (self.viewer.at as i32 + by).rem_euclid(n) as usize;
            self.show_current();
        }
    }

    // ---- slideshow ----

    pub(super) fn set_slideshow(&mut self, on: bool) {
        if on == self.viewer.slideshow {
            return;
        }
        self.viewer.slideshow = on;
        self.timer(TIMER_SLIDE, if on { SLIDE_MS } else { 0 });
        if self.hwnd != 0 {
            shell::keep_awake(on);
            self.set_full_screen(on);
        }
        // a video doesn't belong in it
        if on && self.viewer.item().is_some_and(|i| i.video) {
            self.slide();
        }
    }

    /// The next picture of the slideshow, once this one was seen.
    pub(super) fn slide(&mut self) {
        let v = &self.viewer;
        let seen = v.item().is_none_or(|i| i.video) || v.picture().is_some() || v.failed.is_some();
        let n = v.list.len();
        if !seen || n == 0 {
            return;
        }
        match (1..n).map(|d| (v.at + d) % n).find(|&i| !v.list[i].video) {
            Some(i) => {
                self.viewer.at = i;
                self.show_current();
            }
            None if v.item().is_some_and(|i| i.video) => {
                self.set_slideshow(false);
                self.toast(tr!("There are only videos here."));
            }
            None => {}
        }
    }

    // ---- painting ----

    pub(super) fn paint_viewer(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.look.t;
        if self.full.is_some() {
            fill(dc, &RECT::new(0, 0, w, h), 0);
            self.paint_stage(dc, RECT::new(0, 0, w, h), 0);
            if !self.viewer.slideshow {
                self.paint_arrows(dc);
            }
            return;
        }
        let (bar, foot, strip) = (self.look.sc(48), self.look.sc(40), self.look.sc(76));
        let strip = if self.viewer.list.len() > 1 { strip } else { 0 };
        let side = if self.viewer.info { self.look.sc(290).min(w / 2) } else { 0 };
        let stage = RECT::new(0, bar, w - side, h - foot - strip);
        fill(dc, &stage, stage_color(&t));
        self.paint_stage(dc, stage, stage_color(&t));
        self.paint_arrows(dc);
        fill(dc, &RECT::new(0, 0, w, bar), t.bg);
        self.paint_top(dc, w, bar);
        fill(dc, &RECT::new(0, stage.bottom, w - side, h), t.bg);
        if strip > 0 {
            self.paint_strip(dc, RECT::new(0, stage.bottom, w - side, stage.bottom + strip));
        }
        self.paint_foot(dc, RECT::new(0, h - foot, w - side, h));
        if side > 0 {
            self.paint_info(dc, RECT::new(w - side, bar, w, h));
        }
    }

    fn paint_top(&mut self, dc: HDC, w: i32, bar: i32) {
        let t = self.look.t;
        let (pad, n) = (self.look.sc(6), self.look.sc(36));
        let Some(item) = self.viewer.item().cloned() else { return };
        self.icon(dc, RECT::new(pad, pad, pad + n, pad + n), "\u{E72B}", tr!("All photos (Esc)"), false, Hit::ToGallery);
        let favorite = self.favorites.contains(&item.path);
        let mut buttons = vec![
            ("\u{E712}", tr!("More"), false, Hit::More),
            ("\u{E740}", tr!("Full screen (F11)"), false, Hit::FullScreen),
            ("\u{E786}", tr!("Slideshow (F5)"), false, Hit::Slideshow),
            ("\u{E946}", tr!("Information (I)"), self.viewer.info, Hit::Info),
            (if favorite { "\u{EB52}" } else { "\u{EB51}" }, tr!("Favorite (F)"), favorite, Hit::Favorite),
            ("\u{E74D}", tr!("Delete (Del)"), false, Hit::Delete),
        ];
        if !item.video {
            buttons.push(("\u{E7AD}", tr!("Turn (Ctrl+R)"), false, Hit::Rotate));
            buttons.push(("\u{E70F}", tr!("Edit (Ctrl+E)"), false, Hit::Edit));
        }
        let mut x = w - pad;
        for (glyph, tip, on, hit) in buttons {
            self.icon(dc, RECT::new(x - n, pad, x, pad + n), glyph, tip, on, hit);
            x -= n + self.look.sc(2);
        }
        let left = pad * 2 + n;
        let name = files::name(&item.path);
        let font = self.look.font(14, 600);
        let nw = text_width(dc, &name, font).min((x - left).max(0));
        text(dc, &RECT::new(left, 0, left + nw, bar), &name, font, t.text, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let count = format!("{} of {}", self.viewer.at + 1, self.viewer.list.len());
        text(dc, &RECT::new(left + nw + pad * 2, 0, x, bar), &count, self.look.font(13, 400), t.muted, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }

    fn paint_stage(&mut self, dc: HDC, stage: RECT, back: u32) {
        self.hits.push((stage, Hit::Stage));
        self.viewer.stage = stage;
        let Some(item) = self.viewer.item().cloned() else { return };
        if item.video {
            return self.paint_video(dc, stage);
        }
        if let Some((_, why)) = &self.viewer.failed {
            let why = why.clone();
            return self.paint_failure(dc, stage, &why);
        }
        self.viewer.clamp();
        if self.viewer.needs_full() && !self.viewer.wants_full {
            self.viewer.wants_full = true;
            self.request();
        }
        let v = &mut self.viewer;
        let Some(m) = v.picture().cloned() else {
            text(dc, &stage, if item.online_only { "Downloading\u{2026}" } else { "Opening\u{2026}" }, self.look.font(15, 400), self.look.t.muted, CENTER);
            return;
        };
        let matrix = v.matrix(&m);
        let key = (Arc::as_ptr(m.top()) as usize, matrix, stage.w(), stage.h(), back);
        if v.drawn.as_ref().is_none_or(|d| d.0 != key) {
            let mut px = v.drawn.take().map(|d| d.1).unwrap_or_default();
            px.resize((stage.w() * stage.h()) as usize, 0);
            m.draw(&matrix, stage.w() as usize, 0, &mut px, pixel(back));
            v.drawn = Some((key, px));
        }
        if let Some((_, px)) = &v.drawn {
            blit(dc, stage.left, stage.top, stage.w(), px);
        }
        if self.viewer.turn != 0 {
            let s = tr!("Save this turn in the file");
            let bw = self.button_width(dc, s);
            let x = (stage.left + stage.right - bw) / 2;
            let y = stage.bottom - self.look.sc(50);
            self.button(dc, RECT::new(x, y, x + bw, y + self.look.sc(34)), s, true, Hit::KeepTurn);
        }
    }

    fn paint_failure(&mut self, dc: HDC, stage: RECT, why: &str) {
        let t = self.look.t;
        let ink = if self.full.is_some() { rgb(240, 240, 240) } else { t.text };
        let mid = (stage.top + stage.bottom) / 2;
        let pad = self.look.sc(70);
        text(dc, &RECT::new(stage.left, mid - self.look.sc(100), stage.right, mid - self.look.sc(40)), "\u{E7BA}", self.look.icons(40), t.muted, CENTER);
        text(dc, &RECT::new(stage.left + pad, mid - self.look.sc(24), stage.right - pad, mid + self.look.sc(64)), why, self.look.font(15, 400), ink, DT_CENTER | DT_WORDBREAK);
        let s = tr!("Open with another program");
        let bw = self.button_width(dc, s);
        let x = (stage.left + stage.right - bw) / 2;
        self.button(dc, RECT::new(x, mid + self.look.sc(70), x + bw, mid + self.look.sc(104)), s, false, Hit::OpenOther);
    }

    fn paint_video(&mut self, dc: HDC, stage: RECT) {
        let Some(p) = &self.viewer.player else { return };
        p.send(Command::Size(stage.w() as u32, stage.h() as u32));
        let state = p.shared.state.lock().unwrap().clone();
        let frame = p.shared.frame.lock().unwrap().clone();
        if let Some(e) = state.error {
            return self.paint_failure(dc, stage, &e);
        }
        if let Some(f) = frame {
            // a new size takes a moment: until then the last picture is stretched
            let r = fit(&stage, f.w as f64, f.h as f64, true);
            if (r.w() - f.w as i32).abs() <= 2 {
                blit(dc, r.left, r.top, f.w as i32, &f.px);
            } else {
                picture(dc, &r, f.w as i32, f.h as i32, crate::pic::bytes(&f.px));
            }
        } else {
            text(dc, &stage, "Opening\u{2026}", self.look.font(15, 400), self.look.t.muted, CENTER);
        }
        // play, position and sound, over the picture
        let (n, pad) = (self.look.sc(40), self.look.sc(12));
        let bar = RECT::new(stage.left + pad, stage.bottom - n - pad, stage.right - pad, stage.bottom - pad);
        let playing = !state.paused && !state.ended;
        let idle = self.full.is_some() && playing && !bar.inset(-n).contains(self.mouse.0, self.mouse.1) && self.drag != Drag::Seek;
        if idle {
            return;
        }
        let (white, dark) = (rgb(245, 245, 245), rgb(28, 28, 28));
        round_rect(dc, &bar, self.look.sc(8), dark);
        let play = RECT::new(bar.left, bar.top, bar.left + n, bar.bottom);
        let mute = RECT::new(bar.right - n, bar.top, bar.right, bar.bottom);
        for (r, glyph, hit) in [(play, if playing { "\u{E769}" } else { "\u{E768}" }, Hit::Play), (mute, if self.viewer.muted { "\u{E74F}" } else { "\u{E767}" }, Hit::Mute)] {
            if self.hover == Some(hit) {
                round_rect(dc, &r.inset(self.look.sc(4)), self.look.sc(5), rgb(70, 70, 70));
            }
            text(dc, &r, glyph, self.look.icons(15), white, CENTER);
        }
        let time = self.viewer.seek.unwrap_or(state.time).clamp(0.0, state.length.max(0.0));
        let clock = |s: f64| {
            let s = s as u64;
            if s >= 3600 {
                format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
            } else {
                format!("{}:{:02}", s / 60, s % 60)
            }
        };
        let tw = self.look.sc(if state.length >= 3600.0 { 130 } else { 96 });
        text(dc, &RECT::new(mute.left - tw, bar.top, mute.left, bar.bottom), &format!("{} / {}", clock(time), clock(state.length)), self.look.font(12, 400), white, CENTER);
        let track = RECT::new(play.right + pad, bar.top, mute.left - tw - pad, bar.bottom);
        let mid = (bar.top + bar.bottom) / 2;
        let line = |x: i32| RECT::new(track.left, mid - self.look.sc(2), x, mid + self.look.sc(2));
        let x = track.left + (track.w() as f64 * if state.length > 0.0 { time / state.length } else { 0.0 }) as i32;
        fill(dc, &line(track.right), rgb(95, 95, 95));
        fill(dc, &line(x), DARK.accent);
        let k = self.look.sc(6);
        ellipse(dc, &RECT::new(x - k, mid - k, x + k, mid + k), white, white, 1);
        self.hits.extend([(bar, Hit::Play), (track, Hit::Seek), (play, Hit::Play), (mute, Hit::Mute)]);
        self.tips.push((Hit::Mute, tr!("Sound (M)").into()));
    }

    pub(super) fn seek_to_mouse(&mut self, done: bool) {
        let Some(p) = &self.viewer.player else { return };
        let length = p.shared.state.lock().unwrap().length;
        if let Some((r, _)) = self.hits.iter().find(|h| h.1 == Hit::Seek) {
            let t = ((self.mouse.0 - r.left) as f64 / r.w().max(1) as f64).clamp(0.0, 1.0) * length;
            if self.viewer.seek != Some(t) || done {
                p.send(Command::Seek(t));
            }
            self.viewer.seek = Some(t);
        }
        if done {
            self.viewer.seek = None;
        }
        self.redraw();
    }

    fn paint_arrows(&mut self, dc: HDC) {
        if self.viewer.list.len() < 2 {
            return;
        }
        let s = self.viewer.stage;
        let (n, pad) = (self.look.sc(44), self.look.sc(12));
        let mid = (s.top + s.bottom) / 2;
        for (x, glyph, h) in [(s.left + pad, "\u{E76B}", Hit::Previous), (s.right - pad - n, "\u{E76C}", Hit::Next)] {
            let r = RECT::new(x, mid - n / 2, x + n, mid + n / 2);
            // only when the mouse is over that side of the picture
            let near = s.contains(self.mouse.0, self.mouse.1) && (self.mouse.0 < s.left + s.w() / 4) == (h == Hit::Previous) && (self.mouse.0 < s.left + s.w() / 4 || self.mouse.0 > s.right - s.w() / 4);
            if near || self.focus == Some(h) {
                ellipse(dc, &r, if self.hover == Some(h) { rgb(70, 70, 70) } else { rgb(36, 36, 36) }, rgb(110, 110, 110), 1);
                text(dc, &r, glyph, self.look.icons(16), rgb(245, 245, 245), CENTER);
            }
            self.hits.push((r, h));
        }
    }

    fn paint_strip(&mut self, dc: HDC, r: RECT) {
        let (n, gap) = (self.look.sc(60), self.look.sc(4));
        let mid = (r.left + r.right) / 2;
        let y = r.top + (r.h() - n) / 2;
        let around = (r.w() / 2 / (n + gap)) as usize + 1;
        let at = self.viewer.at;
        let mut order: Vec<usize> = (at.saturating_sub(around)..(at + around + 1).min(self.viewer.list.len())).collect();
        order.sort_by_key(|i| i.abs_diff(at));
        for i in order {
            let x = mid - n / 2 + (i as i32 - at as i32) * (n + gap);
            let b = RECT::new(x, y, x + n, y + n);
            let item = &self.viewer.list[i];
            match self.thumbs.get(item, n as u32) {
                Thumb::Ready(p) => {
                    let back = pixel(self.look.t.card);
                    let px: Vec<u32> = p.px.iter().map(|&c| crate::pic::over(c, back)).collect();
                    picture(dc, &b, p.w as i32, p.h as i32, crate::pic::bytes(&px));
                }
                _ => {
                    fill(dc, &b, self.look.t.card);
                    text(dc, &b, if item.video { "\u{E714}" } else { "\u{E8B9}" }, self.look.icons(16), self.look.t.muted, CENTER);
                }
            }
            if i == at || self.hover == Some(Hit::Strip(i)) {
                let (c, k) = (if i == at { self.look.t.accent } else { self.look.t.muted }, self.look.sc(3));
                for e in [RECT::new(b.left, b.top, b.right, b.top + k), RECT::new(b.left, b.bottom - k, b.right, b.bottom), RECT::new(b.left, b.top, b.left + k, b.bottom), RECT::new(b.right - k, b.top, b.right, b.bottom)] {
                    fill(dc, &e, c);
                }
            }
            if b.right > r.left && b.left < r.right {
                self.hits.push((b, Hit::Strip(i)));
            }
        }
        self.thumbs.asked();
    }

    fn paint_foot(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        let (pad, n) = (self.look.sc(8), self.look.sc(32));
        let Some(item) = self.viewer.item().cloned() else { return };
        let mut about = files::size_text(item.size);
        if let Some(m) = self.viewer.picture() {
            about = format!("{} \u{00D7} {}   {about}", m.full.0, m.full.1);
        }
        if let Some(s) = self.viewer.player.as_ref().map(|p| p.shared.state.lock().unwrap().size).filter(|s| s.0 > 0) {
            about = format!("{} \u{00D7} {}   {about}", s.0, s.1);
        }
        text(dc, &RECT::new(r.left + pad * 2, r.top, r.right, r.bottom), &about, self.look.font(13, 400), t.muted, DT_VCENTER | DT_SINGLELINE);
        if self.viewer.picture().is_none() || item.video {
            return;
        }
        let y = r.top + (r.h() - n) / 2;
        let mut x = r.right - pad;
        self.icon(dc, RECT::new(x - n, y, x, y + n), "\u{E8A3}", tr!("Zoom in (+)"), false, Hit::ZoomIn);
        x -= n;
        let label = format!("{:.0}%", self.viewer.scale() * 100.0);
        let lw = self.look.sc(58);
        self.button(dc, RECT::new(x - lw, y, x, y + n), &label, false, Hit::Fit);
        self.tips.push((Hit::Fit, tr!("Fit the window, or actual size (0)").into()));
        x -= lw;
        self.icon(dc, RECT::new(x - n, y, x, y + n), "\u{E71F}", tr!("Zoom out (-)"), false, Hit::ZoomOut);
    }

    fn paint_info(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        fill(dc, &r, t.bg);
        let Some(item) = self.viewer.item().cloned() else { return };
        let mut rows: Vec<(&str, String)> = vec![(tr!("Name"), files::name(&item.path)), (tr!("Folder"), item.path.parent().map(|p| p.display().to_string()).unwrap_or_default()), (tr!("File size"), files::size_text(item.size))];
        if item.modified != 0 {
            rows.push((tr!("Changed"), files::date_text(item.modified)));
        }
        if let Some(s) = self.viewer.player.as_ref().map(|p| p.shared.state.lock().unwrap().clone()).filter(|s| s.ready) {
            rows.push((tr!("Size"), format!("{} \u{00D7} {}", s.size.0, s.size.1)));
        }
        match &self.viewer.info_text {
            Some((_, Ok(i))) => rows.extend(info_rows(i)),
            Some((_, Err(e))) => rows.push((tr!("Contents"), e.clone())),
            None if !item.video => rows.push((tr!("Contents"), "Reading\u{2026}".into())),
            None => {}
        }
        let pad = self.look.sc(16);
        let mut y = r.top + pad;
        text(dc, &RECT::new(r.left + pad, y, r.right, y + self.look.sc(24)), tr!("Information"), self.look.font(16, 600), t.text, DT_SINGLELINE | DT_VCENTER);
        y += self.look.sc(36);
        for (name, value) in rows {
            if y > r.bottom {
                break;
            }
            text(dc, &RECT::new(r.left + pad, y, r.right - pad, y + self.look.sc(18)), name, self.look.font(12, 400), t.muted, DT_SINGLELINE);
            y += self.look.sc(18);
            // two lines are enough for all but very long folders
            let font = self.look.font(14, 400);
            let lines = if text_width(dc, &value, font) > r.w() - pad * 2 { 2 } else { 1 };
            text(dc, &RECT::new(r.left + pad, y, r.right - pad, y + self.look.sc(20) * lines), &value, font, t.text, DT_WORDBREAK | DT_END_ELLIPSIS | 0x2000);
            y += self.look.sc(20) * lines + self.look.sc(10);
        }
    }

    // ---- input ----

    pub(super) fn viewer_wheel(&mut self, x: i32, y: i32, notches: f64, ctrl: bool) {
        if self.viewer.item().is_some_and(|i| i.video) {
            if !ctrl {
                self.viewer.volume = (self.viewer.volume + notches * 0.05).clamp(0.0, 1.0);
                self.viewer.muted = false;
                self.send_volume();
                self.toast(tf!("Volume {0}%", format!("{:.0}", self.viewer.volume * 100.0)));
            }
            return;
        }
        let s = self.viewer.stage;
        if self.full.is_none() && y > s.bottom {
            self.step(if notches > 0.0 { -1 } else { 1 });
        } else {
            let to = self.viewer.scale() * 1.2f64.powf(notches);
            self.viewer.zoom_to(to, x, y);
        }
    }

    fn send_volume(&self) {
        if let Some(p) = &self.viewer.player {
            p.send(Command::Volume(self.viewer.volume, self.viewer.muted));
        }
    }

    pub(super) fn pan(&mut self, x: i32, y: i32) {
        let Drag::Pan(px, py) = self.drag else { return };
        if self.viewer.zoom.is_some() {
            let s = self.viewer.scale();
            self.viewer.center.0 -= (x - px) as f64 / s;
            self.viewer.center.1 -= (y - py) as f64 / s;
            self.viewer.clamp();
            self.redraw();
        }
        self.drag = Drag::Pan(x, y);
    }

    pub(super) fn stage_double_click(&mut self) {
        if self.viewer.item().is_some_and(|i| i.video) {
            self.set_full_screen(self.full.is_none());
        } else {
            let (x, y) = self.mouse;
            self.fit_or_actual(x, y);
        }
    }

    fn fit_or_actual(&mut self, x: i32, y: i32) {
        if self.viewer.zoom.is_some() {
            self.viewer.zoom = None;
        } else {
            self.viewer.zoom_to(1.0, x, y);
        }
    }

    fn middle(&self) -> (i32, i32) {
        let s = self.viewer.stage;
        ((s.left + s.right) / 2, (s.top + s.bottom) / 2)
    }

    fn leave_viewer(&mut self) {
        let path = self.viewer.item().map(|i| i.path.clone());
        self.go(Screen::Gallery);
        if let Some(p) = path {
            self.gallery_follow(&p);
        }
    }

    pub(super) fn viewer_click(&mut self, h: Hit) {
        let Some(item) = self.viewer.item().cloned() else { return };
        let (mx, my) = self.middle();
        match h {
            Hit::ToGallery => self.leave_viewer(),
            Hit::Previous => self.step(-1),
            Hit::Next => self.step(1),
            Hit::Strip(i) => {
                if i < self.viewer.list.len() && i != self.viewer.at {
                    self.viewer.at = i;
                    self.show_current();
                }
            }
            Hit::Edit => self.open_editor(),
            Hit::Rotate => self.turn(1),
            Hit::KeepTurn => self.keep_turn(),
            Hit::Delete => self.delete(vec![item]),
            Hit::Favorite => {
                let on = !self.favorites.contains(&item.path);
                self.set_favorite(&[item.path], on);
            }
            Hit::Info => {
                self.viewer.info = !self.viewer.info;
                if self.viewer.info {
                    self.read_info();
                }
            }
            Hit::Slideshow => self.set_slideshow(!self.viewer.slideshow),
            Hit::FullScreen => self.set_full_screen(self.full.is_none()),
            Hit::More => {
                if let Some((r, _)) = self.hits.iter().find(|x| x.1 == Hit::More).copied() {
                    self.viewer_menu(r.left, r.bottom);
                }
            }
            Hit::ZoomIn | Hit::ZoomOut => {
                let to = self.viewer.scale() * if h == Hit::ZoomIn { 1.25 } else { 0.8 };
                self.viewer.zoom_to(to, mx, my);
            }
            Hit::Fit => self.fit_or_actual(mx, my),
            Hit::Play => self.play_or_pause(),
            Hit::Mute => {
                self.viewer.muted = !self.viewer.muted;
                self.send_volume();
            }
            Hit::OpenOther => shell::open_with(self.hwnd, &item.path),
            _ => {}
        }
    }

    fn play_or_pause(&mut self) {
        if let Some(p) = &self.viewer.player {
            let s = p.shared.state.lock().unwrap().clone();
            if s.ended {
                p.send(Command::Seek(0.0));
            }
            p.send(if s.paused || s.ended { Command::Play } else { Command::Pause });
        }
    }

    fn turn(&mut self, quarters: u8) {
        if self.viewer.picture().is_none() || self.viewer.item().is_some_and(|i| i.video) {
            return;
        }
        self.viewer.turn = (self.viewer.turn + quarters) % 4;
        self.viewer.zoom = None;
    }

    /// Write the turn into the file.
    fn keep_turn(&mut self) {
        let Some(item) = self.viewer.item().cloned() else { return };
        if !matches!(files::extension(&item.path).as_str(), "jpg" | "jpeg" | "jpe" | "jfif") {
            // only JPEG files have a mark for it that every program reads
            return self.toast(tr!("This kind of file has to be written again to turn it. Use Edit to save it."));
        }
        let (post, turn) = (self.post.clone(), self.viewer.turn);
        std::thread::spawn(move || {
            let r = std::fs::read(&item.path)
                .map_err(|e| tf!("The file can't be read: {0}", e))
                .and_then(|d| exif::turn_jpeg(d, turn).ok_or_else(|| tr!("This file can't be turned without writing it again. Use Edit to save it.").to_string()))
                .and_then(|d| files::replace(&item.path, |p| std::fs::write(p, d).map_err(|e| tf!("The file couldn't be written: {0}", e))));
            post.send(Event::Turned(item.path, r));
        });
    }

    pub(super) fn turn_saved(&mut self, path: PathBuf, r: Result<(), String>) {
        match r {
            Ok(()) => {
                self.file_changed(&path);
                self.toast(tr!("Saved. The picture itself wasn't compressed again."));
            }
            Err(e) => self.toast(e),
        }
    }

    /// Forget what is known of a file that was written, and show it again.
    pub(super) fn file_changed(&mut self, path: &Path) {
        self.thumbs.forget(path);
        let v = &mut self.viewer;
        v.cache.retain(|c| c.0 != path);
        if v.full.as_ref().is_some_and(|f| f.0 == path) {
            v.full = None;
        }
        if let Some(new) = path.parent().and_then(|d| files::list(d).ok()).and_then(|l| l.0.into_iter().find(|i| i.path == path)) {
            if let Some(i) = v.list.iter_mut().find(|i| i.path == path) {
                *i = Item { date: i.date, ..new };
            }
        }
        if self.screen == Screen::Viewer && self.viewer.item().is_some_and(|i| i.path == path) {
            self.show_current();
        }
    }

    pub(super) fn viewer_menu(&mut self, x: i32, y: i32) {
        let Some(item) = self.viewer.item().cloned() else { return };
        let p = item.path;
        let mut items = vec![(tr!("Copy"), 0), (tr!("Copy file"), 1), ("", 0), (tr!("Open with…"), 2), (tr!("Show in its folder"), 3), ("Print\u{2026}", 4), (tr!("Set as desktop background"), 5), ("", 0), (tr!("Choose default programs…"), 6)];
        if item.video {
            items.retain(|i| !matches!(i.0, "Copy" | "Print\u{2026}" | "Set as desktop background"));
        }
        let shown: Vec<(&str, bool)> = items.iter().map(|i| (i.0, false)).collect();
        match self.menu(x, y, &shown).map(|i| items[i].1) {
            Some(0) => self.copy_picture(),
            Some(1) => self.copy_files(&[p]),
            Some(2) => shell::open_with(self.hwnd, &p),
            Some(3) => {
                if !shell::show_in_folder(&p) {
                    self.toast(tr!("The folder couldn't be opened."));
                }
            }
            Some(4) => {
                if !shell::execute(self.hwnd, "print", &p.to_string_lossy()) {
                    self.toast(tr!("This Windows has no program that prints this kind of picture."));
                }
            }
            Some(5) => self.set_background(p),
            Some(6) => {
                shell::execute(self.hwnd, "open", "ms-settings:defaultapps?registeredAppMachine=Rusty%20Photos");
            }
            _ => {}
        }
    }

    /// The picture (as it is turned) and its file, for the clipboard.
    fn copy_picture(&mut self) {
        let Some(item) = self.viewer.item().cloned() else { return };
        let (post, turn) = (self.post.clone(), self.viewer.turn);
        std::thread::spawn(move || {
            let r = Wic::new().and_then(|w| w.read(&item.path, 0, false, 40_000_000)).and_then(|d| d.pic.oriented([1, 6, 3, 8][turn as usize & 3]));
            post.send(match r {
                Ok(p) => Event::Copy(vec![(shell::CF_DIB, shell::dib(&p)), (shell::CF_HDROP, shell::file_list(&[item.path]))], tr!("Copied").into()),
                Err(e) => Event::Message(e.0),
            });
        });
    }

    fn set_background(&mut self, p: PathBuf) {
        let post = self.post.clone();
        let turn = self.viewer.turn;
        std::thread::spawn(move || {
            let simple = turn == 0 && matches!(files::extension(&p).as_str(), "jpg" | "jpeg" | "png" | "bmp");
            let file = if simple {
                Ok(p)
            } else {
                // the desktop only reads the common formats: give it a copy
                let copy = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(APP).join("background.jpg");
                let make = || {
                    let _ = std::fs::create_dir_all(copy.parent().unwrap_or(&copy));
                    let w = Wic::new().map_err(|e| e.0)?;
                    let pic = w.read(&p, 7680, false, crate::wic::VIEW_PIXELS).and_then(|d| d.pic.oriented([1, 6, 3, 8][turn as usize & 3])).map_err(|e| e.0)?;
                    files::replace(&copy, |t| w.write(t, crate::wic::Format::Jpeg, pic.w, pic.h, None, |y, out| out.copy_from_slice(&pic.px[y * pic.w as usize..][..out.len()])).map_err(|e| e.0))
                };
                make().map(|_| copy)
            };
            post.send(Event::Message(match file {
                Ok(f) if shell::set_background(&f) => tr!("Set as the desktop background").into(),
                Ok(_) => tr!("The desktop background couldn't be changed.").into(),
                Err(e) => e,
            }));
        });
    }

    pub(super) fn viewer_key(&mut self, vk: usize, ctrl: bool, _shift: bool) -> bool {
        let video = self.viewer.item().is_some_and(|i| i.video);
        let (mx, my) = self.middle();
        let panning = self.viewer.zoom.is_some();
        match (vk, ctrl) {
            (0x1B, _) => {
                if self.viewer.slideshow {
                    self.set_slideshow(false);
                } else if self.full.is_some() {
                    self.set_full_screen(false);
                } else {
                    self.leave_viewer();
                }
            }
            (0x25, true) if video => self.jump(-10.0),
            (0x27, true) if video => self.jump(10.0),
            (0x25 | 0x21, false) => self.step(-1),
            (0x27 | 0x22, false) => self.step(1),
            // up and down move over a zoomed picture, left and right with Ctrl
            (0x26 | 0x28, _) | (0x25 | 0x27, true) if panning => {
                let d = self.look.sc(80) as f64 / self.viewer.scale();
                let c = &mut self.viewer.center;
                match vk {
                    0x25 => c.0 -= d,
                    0x27 => c.0 += d,
                    0x26 => c.1 -= d,
                    _ => c.1 += d,
                }
                self.viewer.clamp();
            }
            (0x24, _) => {
                self.viewer.at = 0;
                self.show_current();
            }
            (0x23, _) => {
                self.viewer.at = self.viewer.list.len().saturating_sub(1);
                self.show_current();
            }
            (0x20, _) if video => self.play_or_pause(),
            (0x20, _) => self.step(1),
            (0xBB | 0x6B, _) => self.viewer_click(Hit::ZoomIn),
            (0xBD | 0x6D, _) => self.viewer_click(Hit::ZoomOut),
            (0x30 | 0x60, _) => self.fit_or_actual(mx, my),
            (0x2E, _) => self.viewer_click(Hit::Delete),
            (0x74, _) => self.viewer_click(Hit::Slideshow),
            (0x7A, _) => {
                if self.viewer.slideshow {
                    self.set_slideshow(false);
                } else {
                    self.viewer_click(Hit::FullScreen);
                }
            }
            (0x45, true) => self.viewer_click(Hit::Edit),
            (0x52, true) => self.turn(1),
            (0x43, true) if video => {
                if let Some(p) = self.viewer.item().map(|i| i.path.clone()) {
                    self.copy_files(&[p]);
                }
            }
            (0x43, true) => self.copy_picture(),
            (0x50, true) if !video => {
                if let Some(p) = self.viewer.item().map(|i| i.path.clone()) {
                    if !shell::execute(self.hwnd, "print", &p.to_string_lossy()) {
                        self.toast(tr!("This Windows has no program that prints this kind of picture."));
                    }
                }
            }
            (0x46, false) => self.viewer_click(Hit::Favorite),
            (0x49, false) => self.viewer_click(Hit::Info),
            (0x4D, false) if video => self.viewer_click(Hit::Mute),
            _ => return false,
        }
        true
    }

    fn jump(&mut self, by: f64) {
        if let Some(p) = &self.viewer.player {
            let s = p.shared.state.lock().unwrap().clone();
            p.send(Command::Seek((s.time + by).clamp(0.0, s.length)));
        }
    }
}

/// The part of the information that comes from inside the picture.
fn info_rows(i: &Info) -> Vec<(&'static str, String)> {
    let mut v = vec![(tr!("Size"), format!("{} \u{00D7} {} ({:.1} megapixels)", i.size.0, i.size.1, i.size.0 as f64 * i.size.1 as f64 / 1e6))];
    if i.animated {
        v.push((tr!("Animation"), tf!("{0} frames", i.frames)));
    } else if i.frames > 1 {
        v.push((tr!("Pages"), tf!("{0} (the first is shown)", i.frames)));
    }
    if let Some(t) = i.taken {
        v.push((tr!("Taken"), files::date_text(t)));
    }
    let camera = match (&i.maker, &i.model) {
        (Some(a), Some(b)) if !b.to_lowercase().starts_with(&a.to_lowercase()) => Some(format!("{a} {b}")),
        (a, b) => b.clone().or(a.clone()),
    };
    v.extend(camera.map(|c| (tr!("Camera"), c)));
    v.extend(i.lens.clone().map(|l| (tr!("Lens"), l)));
    let mut shot = vec![];
    if let Some(e) = i.exposure {
        shot.push(if e < 0.3 { format!("1/{:.0} s", 1.0 / e) } else { format!("{} s", (e * 10.0).round() / 10.0) });
    }
    shot.extend(i.aperture.map(|a| format!("f/{}", (a * 10.0).round() / 10.0)));
    shot.extend(i.iso.map(|s| format!("ISO {s:.0}")));
    shot.extend(i.focal.map(|f| format!("{} mm", (f * 10.0).round() / 10.0)));
    if !shot.is_empty() {
        v.push((tr!("Exposure"), shot.join("   ")));
    }
    v
}
