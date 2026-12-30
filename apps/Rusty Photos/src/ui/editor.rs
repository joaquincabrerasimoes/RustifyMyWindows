//! The editor's window: tools on the right, the picture with its changes on the left.

use super::*;
use crate::com::Error;
use crate::edit::{filter_sample, Edit, History, Painter, Rect, Stroke, Tool, ADJUSTMENTS, FILTERS};
use crate::files;
use crate::pic::{Matrix, Mips, Pic};
use crate::wic::{Format, Wic, EDIT_PIXELS};
use std::sync::Arc;

const TABS: [(&str, &str); 4] = [("\u{E7A8}", "Crop"), ("\u{E706}", "Adjust"), ("\u{E790}", "Filters"), ("\u{E70F}", "Draw")];
const RATIOS: [(&str, f64); 9] = [("Free", 0.0), ("Original", -1.0), ("Square", 1.0), ("4:3", 4.0 / 3.0), ("3:2", 1.5), ("16:9", 16.0 / 9.0), ("3:4", 0.75), ("2:3", 2.0 / 3.0), ("9:16", 9.0 / 16.0)];
const COLORS: [u32; 10] = [0x000000, 0xFFFFFF, 0xE03131, 0xF08C00, 0xFFE100, 0x2F9E44, 0x15AABF, 0x1971C2, 0x9C36B5, 0xF783AC];
const TOOLS: [&str; 3] = ["Pen", "Highlighter", "Eraser"];

// the sliders: the angle, the eight adjustments, the filter's strength, the line's width
const ANGLE: usize = 0;
const STRENGTH: usize = 9;
const WIDTH: usize = 10;

pub struct Editor {
    path: PathBuf,
    mips: Mips,
    pub history: History,
    pub tab: usize,
    ratio: usize,
    pub tool: usize,
    /// Of the pen and of the highlighter.
    color: [usize; 2],
    width: [i32; 2],
    samples: Vec<Pic>,
    /// The edit when a drag began.
    before: Option<Edit>,
    /// The frame when a drag of it began.
    start: Rect,
    /// From the window to the canvas, as it was drawn last.
    view: Matrix,
    drawn: Option<(Edit, usize, (i32, i32), u32, Vec<u32>)>,
    saving: bool,
    saved: Edit,
}

impl Editor {
    fn slider(&self, i: usize) -> (f64, f64, f64) {
        let e = &self.history.now;
        match i {
            ANGLE => (-45.0, 45.0, e.angle),
            STRENGTH => (0.0, 100.0, e.strength as f64),
            WIDTH => (1.0, 100.0, self.width[self.tool.min(1)] as f64),
            _ => (-100.0, 100.0, e.adjust[i - 1] as f64),
        }
    }

    fn set_slider(&mut self, i: usize, v: f64) {
        let (min, max, _) = self.slider(i);
        let v = v.clamp(min, max);
        let e = &mut self.history.now;
        match i {
            ANGLE => e.angle = (v * 10.0).round() / 10.0,
            STRENGTH => e.strength = v.round() as i32,
            WIDTH => self.width[self.tool.min(1)] = v.round() as i32,
            _ => e.adjust[i - 1] = v.round() as i32,
        }
    }

    fn change(&mut self, f: impl FnOnce(&mut Edit)) {
        let before = self.history.now.clone();
        f(&mut self.history.now);
        self.history.done(before);
    }

    /// Width / height that the frame keeps, if any.
    fn ratio(&self) -> Option<f64> {
        let (w, h) = self.history.now.canvas();
        match RATIOS[self.ratio].1 {
            0.0 => None,
            r if r < 0.0 => Some(w / h),
            r => Some(r),
        }
    }

    /// The width of a new line in picture pixels: the slider's 100 is a tenth of the picture.
    fn line_width(&self) -> f64 {
        let (w, h) = self.mips.full;
        self.width[self.tool.min(1)] as f64 / 1000.0 * w.max(h) as f64
    }

    pub fn changed(&self) -> bool {
        self.history.now != self.saved
    }
}

impl Ui {
    pub fn open_editor(&mut self) {
        let Some(item) = self.viewer.item().cloned() else { return };
        let Some(mips) = self.viewer.picture().cloned() else { return };
        if item.video {
            return;
        }
        if mips.full.0 as u64 * mips.full.1 as u64 > EDIT_PIXELS {
            return self.toast(tf!("This picture is too large to edit here: the limit is {0} megapixels.", EDIT_PIXELS / 1_000_000));
        }
        let animated = self.viewer.is_animated();
        self.viewer.stop();
        let mut small = mips.levels.last().unwrap().clone();
        if let Some(l) = mips.levels.iter().rev().find(|l| l.w.min(l.h) >= 160) {
            small = l.clone();
        }
        let square = small.as_ref().clone().square(self.look.sc(76) as u32).unwrap_or_default();
        let e = Edit::new(mips.full);
        self.editor = Some(Editor {
            path: item.path,
            history: History::new(e.clone()),
            tab: 0,
            ratio: 0,
            tool: 0,
            color: [2, 4],
            width: [8, 30],
            samples: (0..FILTERS.len()).map(|i| filter_sample(&square, i)).collect(),
            before: None,
            start: Rect::default(),
            view: Matrix::ONE,
            drawn: None,
            saving: false,
            saved: e,
            mips,
        });
        self.go(Screen::Editor);
        if animated {
            self.toast(tr!("The edited copy will be a still picture."));
        }
    }

    /// Back to the viewer; asks when there are changes. False if the user stays.
    pub(super) fn leave_editor(&mut self) -> bool {
        let Some(e) = &self.editor else { return true };
        if e.saving {
            self.toast(tr!("The picture is still being saved."));
            return false;
        }
        if e.changed() && !shell::ask(self.hwnd, NAME, tr!("Leave without saving your changes?")) {
            return false;
        }
        self.close_editor();
        true
    }

    fn close_editor(&mut self) {
        self.editor = None;
        self.go(Screen::Viewer);
        self.show_current();
    }

    // ---- saving ----

    fn save_copy(&mut self) {
        let Some(e) = self.editor.as_ref().filter(|e| !e.saving) else { return };
        let path = e.path.clone();
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = if Format::of(&path).is_some() { files::extension(&path) } else { "jpg".into() };
        let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
        // a name that isn't taken
        let name = (1..).map(|i| if i == 1 { tf!("{0} (edited).{1}", stem, ext) } else { tf!("{0} (edited {1}).{2}", stem, i, ext) }).find(|n| !dir.join(n).exists()).unwrap();
        if let Some(to) = shell::pick_save(self.hwnd, &dir, &name) {
            self.save_to(to);
        }
    }

    fn overwrite(&mut self) {
        let Some(e) = self.editor.as_ref().filter(|e| !e.saving) else { return };
        let path = e.path.clone();
        if Format::of(&path).is_none() {
            return self.toast(tf!("Windows can't write .{0} files. Save a copy instead.", files::extension(&path)));
        }
        if self.viewer.is_animated() {
            return self.toast(tr!("The animation would be lost. Save a copy instead."));
        }
        let question = tf!("Replace {0} with the edited picture?\n\nThe original can't be brought back.", files::name(&path));
        if shell::ask(self.hwnd, NAME, &question) {
            self.save_to(path);
        }
    }

    pub fn save_to(&mut self, to: PathBuf) {
        let Some(e) = &mut self.editor else { return };
        let Some(format) = Format::of(&to) else {
            return self.toast(tr!("Choose a name that ends in .jpg, .png, .tif or .bmp."));
        };
        e.saving = true;
        let (post, from, edit) = (self.post.clone(), e.path.clone(), e.history.now.clone());
        std::thread::spawn(move || {
            let r = save(&from, &to, format, &edit).map(|kept| (to, kept));
            post.send(Event::Saved(r));
        });
        self.redraw();
    }

    pub(super) fn edit_saved(&mut self, r: Result<(PathBuf, bool), String>) {
        let Some(e) = &mut self.editor else { return };
        e.saving = false;
        match r {
            Err(e) => self.toast(tf!("Not saved. {0}", e)),
            Ok((path, kept)) => {
                e.saved = e.history.now.clone();
                let from = e.path.clone();
                self.file_changed(&path);
                // a copy in the same list goes after the original
                if !self.viewer.list.iter().any(|i| same_path(&i.path, &path)) && path.parent() == from.parent() {
                    if let Some(i) = path.parent().and_then(|d| files::list(d).ok()).and_then(|l| l.0.into_iter().find(|i| same_path(&i.path, &path))) {
                        let at = (self.viewer.at + 1).min(self.viewer.list.len());
                        self.viewer.list.insert(at, i);
                    }
                }
                if let Some(i) = self.viewer.list.iter().position(|i| same_path(&i.path, &path)) {
                    self.viewer.at = i;
                }
                self.close_editor();
                let name = files::name(&path);
                self.toast(if kept { tf!("Saved as {0}", name) } else { tf!("Saved as {0}, but without the camera's information: it couldn't be copied.", name) });
            }
        }
    }

    // ---- painting ----

    pub(super) fn paint_editor(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.look.t;
        fill(dc, &RECT::new(0, 0, w, h), t.bg);
        if self.editor.is_none() {
            return;
        }
        let (bar, side) = (self.look.sc(52), self.look.sc(280));
        self.paint_canvas(dc, RECT::new(0, bar, w - side, h));
        self.paint_edit_bar(dc, w, bar);
        self.paint_panel(dc, RECT::new(w - side, bar, w, h));
    }

    fn paint_edit_bar(&mut self, dc: HDC, w: i32, bar: i32) {
        let t = self.look.t;
        fill(dc, &RECT::new(0, 0, w, bar), t.bg);
        let Some(e) = &self.editor else { return };
        let (name, saving, undo, redo) = (files::name(&e.path), e.saving, e.history.can_undo(), e.history.can_redo());
        let (out_w, out_h) = e.history.now.output();
        let (pad, n) = (self.look.sc(8), self.look.sc(36));
        self.icon(dc, RECT::new(pad, pad, pad + n, pad + n), "\u{E72B}", tr!("Leave the editor (Esc)"), false, Hit::Cancel);
        let mut x = w - pad;
        if saving {
            text(dc, &RECT::new(x - self.look.sc(120), 0, x, bar), "Saving\u{2026}", self.look.font(14, 600), t.text, CENTER);
            x -= self.look.sc(130);
        } else {
            for (s, strong, hit) in [(tr!("Save a copy"), true, Hit::SaveCopy), (tr!("Replace the original"), false, Hit::Overwrite)] {
                let bw = self.button_width(dc, s);
                self.button(dc, RECT::new(x - bw, pad, x, pad + n), s, strong, hit);
                x -= bw + pad;
            }
        }
        for (glyph, tip, on, hit) in [("\u{E7A6}", tr!("Redo (Ctrl+Y)"), redo, Hit::Redo), ("\u{E7A7}", tr!("Undo (Ctrl+Z)"), undo, Hit::Undo)] {
            let r = RECT::new(x - n, pad, x, pad + n);
            if on {
                self.icon(dc, r, glyph, tip, false, hit);
            } else {
                text(dc, &r, glyph, self.look.icons(16), t.press, CENTER);
            }
            x -= n;
        }
        let left = pad * 2 + n;
        text(dc, &RECT::new(left, 0, x, bar), &format!("{name}   {out_w} \u{00D7} {out_h}"), self.look.font(14, 600), t.text, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }

    fn paint_canvas(&mut self, dc: HDC, stage: RECT) {
        let back = stage_color(&self.look.t);
        let margin = self.look.sc(28);
        let handle = self.look.sc(22);
        let accent = DARK.accent;
        let Some(e) = &mut self.editor else { return };
        let edit = &e.history.now;
        let crop = edit.crop();
        // the crop tool shows all of the picture, the others only what is kept
        let cropping = e.tab == 0;
        let (cw, ch) = edit.canvas();
        let seen = if cropping { Rect::new(0.0, 0.0, cw, ch) } else { crop };
        let place = fit(&stage.inset(margin), seen.w(), seen.h(), false);
        let k = seen.w() / place.w() as f64;
        let to_canvas = Matrix([k, 0.0, 0.0, seen.h() / place.h() as f64, seen.l, seen.t]);
        // a view in window coordinates, to find what is under the mouse
        e.view = Matrix::shift(-place.left as f64, -place.top as f64).then(&to_canvas);
        let key = (stage.w(), stage.h());
        if e.drawn.as_ref().is_none_or(|d| d.0 != *edit || d.1 != e.tab || d.2 != key || d.3 != back) {
            let mut px = e.drawn.take().map(|d| d.4).unwrap_or_default();
            px.resize((stage.w() * stage.h()) as usize, 0);
            let m = Matrix::shift((stage.left - place.left) as f64, (stage.top - place.top) as f64).then(&to_canvas);
            Painter::new(&e.mips, edit, m).draw(stage.w() as usize, 0, &mut px);
            let under = pixel(back);
            crate::pic::rows(&mut px, stage.w() as usize, |y, row| {
                let cy = m.apply(0.0, y as f64 + 0.5).1;
                for (x, p) in row.iter_mut().enumerate() {
                    let cx = m.apply(x as f64 + 0.5, 0.0).0;
                    let inside = cx >= crop.l && cx < crop.r && cy >= crop.t && cy < crop.b;
                    *p = if inside {
                        crate::pic::over(*p, under)
                    } else if cropping {
                        crate::pic::lerp(crate::pic::over(*p, under), under, 170)
                    } else {
                        under
                    };
                }
            });
            e.drawn = Some((edit.clone(), e.tab, key, back, px));
        }
        if let Some(d) = &e.drawn {
            blit(dc, stage.left, stage.top, stage.w(), &d.4);
        }
        if !cropping {
            self.hits.push((stage, if e.tab == 3 { Hit::Canvas } else { Hit::Stage }));
            return;
        }
        let back = e.view.inverse();
        let ((l, t), (r, b)) = (back.apply(crop.l, crop.t), back.apply(crop.r, crop.b));
        let f = RECT::new(l.round() as i32, t.round() as i32, r.round() as i32, b.round() as i32);
        let white = rgb(255, 255, 255);
        for i in 1..3 {
            let (x, y) = (f.left + f.w() * i / 3, f.top + f.h() * i / 3);
            fill(dc, &RECT::new(x, f.top, x + 1, f.bottom), rgb(200, 200, 200));
            fill(dc, &RECT::new(f.left, y, f.right, y + 1), rgb(200, 200, 200));
        }
        let line = |r: RECT| fill(dc, &r, white);
        line(RECT::new(f.left - 1, f.top - 1, f.right + 1, f.top + 1));
        line(RECT::new(f.left - 1, f.bottom - 1, f.right + 1, f.bottom + 1));
        line(RECT::new(f.left - 1, f.top - 1, f.left + 1, f.bottom + 1));
        line(RECT::new(f.right - 1, f.top - 1, f.right + 1, f.bottom + 1));
        self.hits.push((f, Hit::Handle(0, 0)));
        let (mx, my) = ((f.left + f.right) / 2, (f.top + f.bottom) / 2);
        let half = handle / 2;
        // the edges along their whole length, then the corners over them
        self.hits.extend([
            (RECT::new(f.left, f.top - half, f.right, f.top + half), Hit::Handle(0, -1)),
            (RECT::new(f.left, f.bottom - half, f.right, f.bottom + half), Hit::Handle(0, 1)),
            (RECT::new(f.left - half, f.top, f.left + half, f.bottom), Hit::Handle(-1, 0)),
            (RECT::new(f.right - half, f.top, f.right + half, f.bottom), Hit::Handle(1, 0)),
        ]);
        let dot = handle / 3;
        for (x, y, hx, hy) in [(f.left, f.top, -1, -1), (mx, f.top, 0, -1), (f.right, f.top, 1, -1), (f.right, my, 1, 0), (f.right, f.bottom, 1, 1), (mx, f.bottom, 0, 1), (f.left, f.bottom, -1, 1), (f.left, my, -1, 0)] {
            let hot = self.hover == Some(Hit::Handle(hx, hy)) || self.drag == Drag::Frame(hx, hy);
            ellipse(dc, &RECT::new(x - dot, y - dot, x + dot, y + dot), if hot { accent } else { white }, rgb(60, 60, 60), 1);
            if hx != 0 && hy != 0 {
                self.hits.push((RECT::new(x - half, y - half, x + half, y + half), Hit::Handle(hx, hy)));
            }
        }
    }

    fn paint_panel(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        fill(dc, &r, t.bg);
        let Some(tab) = self.editor.as_ref().map(|e| e.tab) else { return };
        let pad = self.look.sc(14);
        let inner = RECT::new(r.left + pad, r.top + self.look.sc(4), r.right - pad, r.bottom - pad);
        let n = inner.w() / TABS.len() as i32;
        for (i, (glyph, name)) in TABS.iter().enumerate() {
            let b = RECT::new(inner.left + n * i as i32, inner.top, inner.left + n * (i as i32 + 1), inner.top + self.look.sc(54));
            let hit = Hit::Tab(i);
            if self.hover == Some(hit) {
                round_rect(dc, &b, self.look.sc(5), t.hover);
            }
            let ink = if i == tab { t.accent } else { t.text };
            text(dc, &RECT::new(b.left, b.top + self.look.sc(4), b.right, b.top + self.look.sc(30)), glyph, self.look.icons(16), ink, CENTER);
            text(dc, &RECT::new(b.left, b.top + self.look.sc(28), b.right, b.bottom - self.look.sc(4)), name, self.look.font(12, if i == tab { 600 } else { 400 }), ink, CENTER);
            if i == tab {
                fill(dc, &RECT::new(b.left + self.look.sc(14), b.bottom - self.look.sc(2), b.right - self.look.sc(14), b.bottom), t.accent);
            }
            self.hits.push((b, hit));
        }
        let body = RECT::new(inner.left, inner.top + self.look.sc(70), inner.right, inner.bottom);
        match tab {
            0 => self.paint_crop_panel(dc, body),
            1 => self.paint_adjust_panel(dc, body),
            2 => self.paint_filter_panel(dc, body),
            _ => self.paint_draw_panel(dc, body),
        }
    }

    fn label(&self, dc: HDC, r: &RECT, y: i32, s: &str) -> i32 {
        text(dc, &RECT::new(r.left, y, r.right, y + self.look.sc(20)), s, self.look.font(13, 600), self.look.t.text, DT_SINGLELINE | DT_VCENTER);
        y + self.look.sc(26)
    }

    /// Buttons in lines of `cols`. Returns where the next thing goes.
    fn buttons(&mut self, dc: HDC, r: &RECT, y: i32, cols: usize, items: &[(&str, bool, Hit)]) -> i32 {
        let gap = self.look.sc(6);
        let n = self.look.sc(32);
        let bw = (r.w() - gap * (cols as i32 - 1)) / cols as i32;
        for (i, (s, on, hit)) in items.iter().enumerate() {
            let (x, line) = (r.left + (i % cols) as i32 * (bw + gap), y + (i / cols) as i32 * (n + gap));
            self.button(dc, RECT::new(x, line, x + bw, line + n), s, *on, *hit);
        }
        y + items.len().div_ceil(cols) as i32 * (n + gap)
    }

    fn paint_slider(&mut self, dc: HDC, r: &RECT, y: i32, name: &str, i: usize) -> i32 {
        let t = self.look.t;
        let Some((min, max, v)) = self.editor.as_ref().map(|e| e.slider(i)) else { return y };
        let (line, h) = (self.look.sc(18), self.look.sc(24));
        let label = RECT::new(r.left, y, r.right, y + line);
        text(dc, &label, name, self.look.font(13, 400), t.text, DT_SINGLELINE | DT_VCENTER);
        let value = if i == ANGLE { format!("{v:.1}\u{00B0}") } else { format!("{v:.0}") };
        text(dc, &label, &value, self.look.font(13, 400), t.muted, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
        let track = RECT::new(r.left, y + line, r.right, y + line + h);
        let k = self.look.sc(8);
        let mid = (track.top + track.bottom) / 2;
        let at = |v: f64| track.left + k + ((track.w() - 2 * k) as f64 * (v - min) / (max - min)) as i32;
        let bar = |a: i32, b: i32| RECT::new(a.min(b), mid - self.look.sc(1), a.max(b), mid + self.look.sc(2));
        fill(dc, &bar(track.left + k, track.right - k), t.press);
        fill(dc, &bar(at(0f64.max(min)), at(v)), t.accent);
        let hot = self.hover == Some(Hit::Slider(i)) || self.drag == Drag::Slider(i);
        let k = if hot { k } else { self.look.sc(6) };
        ellipse(dc, &RECT::new(at(v) - k, mid - k, at(v) + k, mid + k), t.accent, t.bg, self.look.sc(2));
        self.hits.push((track, Hit::Slider(i)));
        y + line + h + self.look.sc(4)
    }

    fn paint_crop_panel(&mut self, dc: HDC, r: RECT) {
        let Some(ratio) = self.editor.as_ref().map(|e| e.ratio) else { return };
        let y = self.paint_slider(dc, &r, r.top, tr!("Straighten"), ANGLE);
        let y = self.label(dc, &r, y + self.look.sc(10), tr!("Shape"));
        let items: Vec<(&str, bool, Hit)> = RATIOS.iter().enumerate().map(|(i, x)| (x.0, i == ratio, Hit::Ratio(i))).collect();
        let y = self.buttons(dc, &r, y, 3, &items);
        let y = self.label(dc, &r, y + self.look.sc(10), tr!("Turn and flip"));
        let y = self.buttons(dc, &r, y, 2, &[(tr!("Turn left"), false, Hit::TurnLeft), (tr!("Turn right"), false, Hit::TurnRight), (tr!("Flip across"), false, Hit::FlipAcross), (tr!("Flip down"), false, Hit::FlipDown)]);
        self.buttons(dc, &r, y + self.look.sc(16), 1, &[(tr!("Reset"), false, Hit::Reset)]);
    }

    fn paint_adjust_panel(&mut self, dc: HDC, r: RECT) {
        let mut y = r.top;
        for (i, name) in ADJUSTMENTS.iter().enumerate() {
            y = self.paint_slider(dc, &r, y, name, i + 1);
        }
        self.buttons(dc, &r, y + self.look.sc(8), 1, &[(tr!("Reset"), false, Hit::Reset)]);
    }

    fn paint_filter_panel(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        let Some(e) = &self.editor else { return };
        let now = e.history.now.filter;
        let n = e.samples.first().map_or(1, |s| s.w as i32);
        let gap = (r.w() - 3 * n) / 2;
        let line = n + self.look.sc(28);
        for (i, name) in FILTERS.iter().enumerate() {
            let (x, y) = (r.left + (i as i32 % 3) * (n + gap), r.top + (i as i32 / 3) * line);
            let b = RECT::new(x, y, x + n, y + n);
            if i == now || self.hover == Some(Hit::Filter(i)) {
                round_rect(dc, &b.inset(-self.look.sc(3)), self.look.sc(4), if i == now { t.accent } else { t.muted });
            }
            let back = pixel(t.card);
            if let Some(s) = self.editor.as_ref().and_then(|e| e.samples.get(i)) {
                let px: Vec<u32> = s.px.iter().map(|&c| crate::pic::over(c, back)).collect();
                blit(dc, x, y, n, &px);
            }
            text(dc, &RECT::new(x, y + n + 2, x + n, y + n + self.look.sc(22)), name, self.look.font(12, if i == now { 600 } else { 400 }), t.text, CENTER);
            self.hits.push((RECT::new(x, y, x + n, y + n + self.look.sc(22)), Hit::Filter(i)));
        }
        if now != 0 {
            self.paint_slider(dc, &r, r.top + 3 * line + self.look.sc(8), tr!("Strength"), STRENGTH);
        }
    }

    fn paint_draw_panel(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        let Some((tool, color)) = self.editor.as_ref().map(|e| (e.tool, e.color[e.tool.min(1)])) else { return };
        let items: Vec<(&str, bool, Hit)> = TOOLS.iter().enumerate().map(|(i, s)| (*s, i == tool, Hit::Tool(i))).collect();
        let mut y = self.buttons(dc, &r, r.top, 3, &items) + self.look.sc(10);
        if tool == 2 {
            text(dc, &RECT::new(r.left, y, r.right, y + self.look.sc(60)), tr!("Click or drag over a line to remove it."), self.look.font(13, 400), t.muted, DT_WORDBREAK);
            y += self.look.sc(50);
        } else {
            y = self.paint_slider(dc, &r, y, tr!("Width"), WIDTH) + self.look.sc(10);
            let n = r.w() / 5;
            for (i, c) in COLORS.iter().enumerate() {
                let (x, top) = (r.left + (i as i32 % 5) * n, y + (i as i32 / 5) * n);
                let b = RECT::new(x, top, x + n, top + n);
                let ink = rgb((c >> 16) as u8, (c >> 8) as u8, *c as u8);
                if i == color || self.hover == Some(Hit::Color(i)) {
                    ellipse(dc, &b.inset(self.look.sc(5)), t.bg, if i == color { t.accent } else { t.muted }, self.look.sc(3));
                }
                ellipse(dc, &b.inset(self.look.sc(10)), ink, t.muted, 1);
                self.hits.push((b, Hit::Color(i)));
            }
            y += n * 2 + self.look.sc(10);
        }
        self.buttons(dc, &r, y, 1, &[(tr!("Remove all lines"), false, Hit::Reset)]);
    }

    // ---- input ----

    pub(super) fn editor_click(&mut self, h: Hit) {
        match h {
            Hit::Cancel => {
                self.leave_editor();
                return;
            }
            Hit::SaveCopy => return self.save_copy(),
            Hit::Overwrite => return self.overwrite(),
            _ => {}
        }
        let Some(e) = &mut self.editor else { return };
        match h {
            Hit::Undo => e.history.undo(),
            Hit::Redo => e.history.redo(),
            Hit::Tab(i) => e.tab = i,
            Hit::Ratio(i) => {
                e.ratio = i;
                if let Some(q) = e.ratio() {
                    e.change(|e| e.set_ratio(q));
                }
            }
            Hit::TurnLeft | Hit::TurnRight => {
                e.change(|e| e.rotate(h == Hit::TurnRight));
                // the shape was turned too
                let turned = 1.0 / RATIOS[e.ratio].1;
                if turned > 0.0 {
                    e.ratio = RATIOS.iter().position(|r| (r.1 - turned).abs() < 1e-9).unwrap_or(0);
                }
            }
            Hit::FlipAcross | Hit::FlipDown => e.change(|e| e.flip(h == Hit::FlipAcross)),
            Hit::Filter(i) => e.change(|e| {
                e.filter = i;
                e.strength = 100;
            }),
            Hit::Tool(i) => e.tool = i,
            Hit::Color(i) => e.color[e.tool.min(1)] = i,
            Hit::Reset => {
                let tab = e.tab;
                e.change(|e| match tab {
                    0 => *e = Edit { adjust: e.adjust, filter: e.filter, strength: e.strength, strokes: std::mem::take(&mut e.strokes), ..Edit::new(e.size) },
                    1 => e.adjust = [0; 8],
                    _ => e.strokes.clear(),
                });
                if tab == 0 {
                    e.ratio = 0;
                }
            }
            _ => {}
        }
    }

    pub(super) fn edit_mouse_down(&mut self, h: Hit, double: bool) {
        let mouse = self.mouse;
        let Some(e) = &mut self.editor else { return };
        if e.saving {
            return;
        }
        match h {
            Hit::Slider(i) if double => {
                if i != WIDTH {
                    let zero = if i == STRENGTH { 100.0 } else { 0.0 };
                    let before = e.history.now.clone();
                    e.set_slider(i, zero);
                    e.history.done(before);
                }
            }
            Hit::Slider(i) => {
                e.before = Some(e.history.now.clone());
                self.start_drag(Drag::Slider(i));
                self.edit_mouse_move();
            }
            Hit::Handle(x, y) => {
                e.before = Some(e.history.now.clone());
                e.start = e.history.now.crop();
                self.start_drag(Drag::Frame(x, y));
            }
            Hit::Canvas => {
                e.before = Some(e.history.now.clone());
                if e.tool < 2 {
                    let p = e.to_picture(mouse);
                    let s = Stroke { tool: [Tool::Pen, Tool::Highlighter][e.tool], color: COLORS[e.color[e.tool]], width: e.line_width(), points: vec![p] };
                    e.history.now.strokes.push(Arc::new(s));
                }
                self.start_drag(Drag::Draw);
                self.edit_mouse_move();
            }
            _ => {}
        }
    }

    pub(super) fn edit_mouse_move(&mut self) {
        let (mouse, from) = (self.mouse, self.drag_from);
        let track = match self.drag {
            Drag::Slider(i) => self.hits.iter().find(|h| h.1 == Hit::Slider(i)).map(|h| h.0),
            _ => None,
        };
        let k = self.look.sc(8);
        let Some(e) = &mut self.editor else { return };
        match self.drag {
            Drag::Slider(i) => {
                if let Some(r) = track {
                    let (min, max, _) = e.slider(i);
                    let t = (mouse.0 - r.left - k) as f64 / (r.w() - 2 * k).max(1) as f64;
                    let mut v = min + (max - min) * t.clamp(0.0, 1.0);
                    // the middle holds the slider a little
                    if min < 0.0 && v.abs() < (max - min) * 0.012 {
                        v = 0.0;
                    }
                    e.set_slider(i, v);
                }
            }
            Drag::Frame(x, y) => {
                let ((ax, ay), (bx, by)) = (e.view.apply(from.0 as f64, from.1 as f64), e.view.apply(mouse.0 as f64, mouse.1 as f64));
                let (start, ratio) = (e.start, e.ratio());
                e.history.now.drag_frame(start, (x, y), bx - ax, by - ay, ratio);
            }
            Drag::Draw => {
                let p = e.to_picture(mouse);
                // three pixels of the screen
                let near = 3.0 * e.view.size();
                if e.tool == 2 {
                    if let Some(i) = e.history.now.stroke_at(p.0, p.1, near) {
                        e.history.now.strokes.remove(i);
                    }
                } else if let Some(s) = e.history.now.strokes.last_mut() {
                    let last = s.points[s.points.len() - 1];
                    if (p.0 - last.0).hypot(p.1 - last.1) > near * 0.5 {
                        Arc::make_mut(s).points.push(p);
                    }
                }
            }
            _ => {}
        }
        self.redraw();
    }

    pub(super) fn edit_drag_end(&mut self) {
        if let Some(e) = &mut self.editor {
            if let Some(b) = e.before.take() {
                e.history.done(b);
            }
        }
    }

    pub(super) fn editor_key(&mut self, vk: usize, ctrl: bool, shift: bool) -> bool {
        let focus = self.focus;
        if self.drag != Drag::None {
            return true;
        }
        let Some(e) = &mut self.editor else { return false };
        match (vk, ctrl) {
            (0x25..=0x28, false) if matches!(focus, Some(Hit::Slider(_))) => {
                if let Some(Hit::Slider(i)) = focus {
                    let step = if i == ANGLE { 0.1 } else { 1.0 } * if shift { 10.0 } else { 1.0 };
                    let (_, _, v) = e.slider(i);
                    let before = e.history.now.clone();
                    e.set_slider(i, v + if vk == 0x25 || vk == 0x28 { -step } else { step });
                    e.history.done(before);
                }
            }
            (0x1B, _) => {
                self.leave_editor();
            }
            (0x5A, true) if shift => e.history.redo(),
            (0x5A, true) => e.history.undo(),
            (0x59, true) => e.history.redo(),
            (0x53, true) => self.save_copy(),
            (0x31..=0x34, false) => e.tab = vk - 0x31,
            _ => return false,
        }
        true
    }
}

impl Editor {
    /// A point of the window as a point of the full size picture.
    fn to_picture(&self, (x, y): (i32, i32)) -> (f64, f64) {
        let (cx, cy) = self.view.apply(x as f64, y as f64);
        self.history.now.to_canvas().inverse().apply(cx, cy)
    }
}

/// Decode the original at its full size, and write it with the changes: whole or not at all.
/// Tells whether the camera's information was kept.
pub fn save(from: &Path, to: &Path, format: Format, edit: &Edit) -> Result<bool, String> {
    let w = Wic::new().map_err(|e| e.0)?;
    let d = w.read(from, 0, false, EDIT_PIXELS).map_err(|e| e.0)?;
    if d.full != edit.size || (d.pic.w, d.pic.h) != edit.size {
        return Err(tr!("The original was changed by another program meanwhile.").into());
    }
    let mips = Mips::single(Arc::new(d.pic), d.full);
    files::replace(to, |new| {
        let (painter, ow, oh) = Painter::result(&mips, edit);
        let write = || -> Result<bool, Error> {
            let kept = w.write(new, format, ow, oh, Some(from), |y, band| painter.draw(ow as usize, y, band))?;
            // it takes the place of another file only if it can be read
            let f = w.read(new, 64, false, EDIT_PIXELS)?;
            if f.full != (ow, oh) {
                return Err(Error::new(tr!("The new file isn't right.")));
            }
            Ok(kept)
        };
        write().map_err(|e| e.0)
    })
}
