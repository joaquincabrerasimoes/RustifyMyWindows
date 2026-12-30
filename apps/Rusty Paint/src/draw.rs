//! Painting the window. Everything clickable is noted in `hits` as it is drawn.

use crate::dialog::*;
use crate::doc::Draft;
use crate::gui::*;
use crate::icons;
use crate::pix::*;
use crate::ui::*;
use crate::view::{handles, Canvas};
use crate::win::blit;

const LEFT: u32 = DT_LEFT | DT_VCENTER | DT_SINGLELINE;

/// Two rows of tools, then the shapes.
const TOOL_ROWS: [&[Tool]; 2] = [&[Tool::Select, Tool::Pencil, Tool::Brush, Tool::Eraser, Tool::Hand], &[Tool::Lasso, Tool::Fill, Tool::Picker, Tool::Text]];
const SHAPE_ROWS: [&[Tool]; 2] = [&[Tool::Line, Tool::Arrow, Tool::Curve, Tool::Polygon], &[Tool::Rect, Tool::RoundRect, Tool::Ellipse]];

/// A GDI colour as a pixel, and back.
pub fn px(c: u32) -> Px {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]
}
fn cr(p: Px) -> u32 {
    rgb(p[2], p[1], p[0])
}
fn mix(a: u32, b: u32) -> u32 {
    cr(over(px(a), px(b), 128))
}

impl Ui {
    fn sc(&self, v: i32) -> i32 {
        self.look.sc(v)
    }
    fn dark(&self) -> bool {
        self.look.t.bg == DARK.bg
    }
    fn back(&self, h: Hit, on: bool) -> u32 {
        let t = &self.look.t;
        let hot = self.hover == Some(h);
        let down = matches!(self.drag, Drag::Press(d) if d == h);
        if on {
            mix(t.accent, t.bg)
        } else if down {
            t.press
        } else if hot && matches!(self.drag, Drag::None | Drag::Press(_)) {
            t.hover
        } else {
            t.bg
        }
    }

    /// A text or icon button.
    #[allow(clippy::too_many_arguments)]
    fn button(&mut self, dc: HDC, r: RECT, label: &str, icon: bool, size: i32, h: Hit, on: bool, enabled: bool) {
        let t = self.look.t;
        let bg = if enabled { self.back(h, on) } else { t.bg };
        if bg != t.bg {
            round_rect(dc, &r, self.sc(4), bg);
        }
        let font = if icon { self.look.icons(size) } else { self.look.font(size, 400) };
        text(dc, &r, label, font, if enabled { t.text } else { mix(t.muted, t.bg) }, CENTER);
        if enabled {
            self.hits.push((r, h));
        }
    }
    fn label(&self, dc: HDC, r: RECT, s: &str, color: u32) {
        text(dc, &r, s, self.look.font(12, 400), color, LEFT | DT_END_ELLIPSIS);
    }

    fn slider(&mut self, dc: HDC, r: RECT, k: f32, h: Hit) {
        let t = self.look.t;
        let (pad, cy) = (self.sc(8), (r.top + r.bottom) / 2);
        let x = r.left + pad + ((r.w() - pad * 2) as f32 * k.clamp(0.0, 1.0)) as i32;
        let thick = self.sc(2);
        fill(dc, &RECT::new(r.left + pad, cy - thick / 2, r.right - pad, cy - thick / 2 + thick), mix(t.muted, t.bg));
        fill(dc, &RECT::new(r.left + pad, cy - thick / 2, x, cy - thick / 2 + thick), t.accent);
        let d = self.sc(if self.hover == Some(h) { 7 } else { 6 });
        ellipse(dc, &RECT::new(x - d, cy - d, x + d, cy + d), t.accent, t.card, self.sc(2));
        self.hits.push((r, h));
    }

    /// A tick box with a label; returns where it ends.
    fn tick(&mut self, dc: HDC, x: i32, y: i32, height: i32, label: &str, on: bool, h: Hit) -> i32 {
        let t = self.look.t;
        let (n, gap) = (self.sc(16), self.sc(6));
        let w = n + gap + text_width(dc, label, self.look.font(12, 400)) + gap;
        let r = RECT::new(x, y, x + w, y + height);
        let b = RECT::new(x, y + (height - n) / 2, x + n, y + (height - n) / 2 + n);
        round_rect(dc, &b, self.sc(3), if on { t.accent } else { t.muted });
        if !on {
            round_rect(dc, &b.inset(self.sc(1)), self.sc(3), if self.hover == Some(h) { t.hover } else { t.card });
        } else {
            text(dc, &b, "\u{E73E}", self.look.icons(11), t.on_accent, CENTER);
        }
        self.label(dc, RECT::new(b.right + gap, y, r.right, r.bottom), label, t.text);
        self.hits.push((r, h));
        r.right + gap
    }

    /// A button that opens a list.
    fn drop_button(&mut self, dc: HDC, r: RECT, label: &str, h: Hit) {
        let t = self.look.t;
        round_rect(dc, &r, self.sc(4), if self.hover == Some(h) { t.hover } else { t.card });
        let a = self.sc(22);
        self.label(dc, RECT::new(r.left + self.sc(8), r.top, r.right - a, r.bottom), label, t.text);
        text(dc, &RECT::new(r.right - a, r.top, r.right, r.bottom), "\u{E70D}", self.look.icons(9), t.muted, CENTER);
        self.hits.push((r, h));
    }

    /// A colour with its transparency shown over a checkerboard.
    fn swatch(&self, dc: HDC, r: RECT, c: Px, ring: u32, width: i32) {
        round_rect(dc, &r, self.sc(3), ring);
        let i = r.inset(width);
        let (w, h, n) = (i.w().max(1), i.h().max(1), self.sc(5).max(1));
        let v: Vec<Px> = (0..w * h).map(|k| over(if ((k % w) / n + (k / w) / n) & 1 == 0 { WHITE } else { [200, 200, 200, 255] }, c, 255)).collect();
        blit(dc, i.left, i.top, w, h, &v);
    }

    pub fn draw(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.look.t;
        fill(dc, &RECT::new(0, 0, w, h), t.bg);
        self.hits.clear();
        let mut area = RECT::new(0, 0, w, h);
        if self.full.is_none() {
            area.top = self.draw_bar(dc, w);
            area.top = self.draw_ribbon(dc, area.top, w);
            area.bottom = self.draw_status(dc, w, h);
            if self.panel {
                area.right -= self.sc(236);
                self.draw_layers(dc, RECT::new(area.right, area.top, w, area.bottom));
            }
        }
        self.draw_canvas(dc, area);
        self.draw_popup(dc, w, h);
        if let Some(b) = self.busy.filter(|b| *b != "Choosing a file") {
            let s = format!("{b}\u{2026}");
            let bw = text_width(dc, &s, self.look.font(14, 600)) + self.sc(48);
            let r = RECT::new((area.left + area.right - bw) / 2, area.top + self.sc(20), (area.left + area.right + bw) / 2, area.top + self.sc(60));
            round_rect(dc, &r, self.sc(8), t.accent);
            text(dc, &r, &s, self.look.font(14, 600), t.on_accent, CENTER);
        }
        self.draw_dialog(dc, w, h);
    }

    /// Menus, save, undo and redo.
    fn draw_bar(&mut self, dc: HDC, w: i32) -> i32 {
        let (h, pad) = (self.sc(36), self.sc(6));
        let mut x = pad;
        for (i, m) in MENUS.iter().enumerate() {
            let bw = text_width(dc, m.0, self.look.font(13, 400)) + self.sc(20);
            let open = self.popup.as_ref().is_some_and(|p| p.menu == Some(i));
            let r = RECT::new(x, self.sc(4), x + bw, h - self.sc(2));
            if open {
                round_rect(dc, &r, self.sc(4), self.look.t.hover);
            }
            self.button(dc, r, m.0, false, 13, Hit::Menu(i), false, true);
            if open {
                text(dc, &r, m.0, self.look.font(13, 400), self.look.t.text, CENTER);
            }
            x += bw;
        }
        x += self.sc(16);
        for (icon, c) in [("\u{E74E}", Cmd::Save), ("\u{E7A7}", Cmd::Undo), ("\u{E7A6}", Cmd::Redo)] {
            let r = RECT::new(x, self.sc(4), x + self.sc(36), h - self.sc(2));
            let on = self.enabled(c);
            self.button(dc, r, icon, true, 15, Hit::Cmd(c), false, on);
            x += self.sc(38);
        }
        let r = RECT::new(w - self.sc(40), self.sc(4), w - pad, h - self.sc(2));
        self.button(dc, r, "\u{E81E}", true, 15, Hit::Cmd(Cmd::LayerPanel), self.panel, true);
        h
    }

    fn separator(&self, dc: HDC, x: &mut i32, y: i32, h: i32) {
        let g = self.sc(8);
        fill(dc, &RECT::new(*x + g, y, *x + g + 1, y + h), self.look.t.press);
        *x += g * 2 + 1;
    }

    fn draw_ribbon(&mut self, dc: HDC, top: i32, w: i32) -> i32 {
        let t = self.look.t;
        let (n, pad) = (self.sc(36), self.sc(8));
        let y = top + self.sc(4);
        let rows = [y, y + n + self.sc(2)];
        let height = n * 2 + self.sc(2);
        let mut x = pad;
        for group in [TOOL_ROWS, SHAPE_ROWS] {
            for (row, tools) in group.iter().enumerate() {
                for (i, tool) in tools.iter().enumerate() {
                    let r = RECT::new(x + i as i32 * n, rows[row], x + (i as i32 + 1) * n, rows[row] + n).inset(self.sc(1));
                    let (h, on) = (Hit::Tool(*tool), self.tool == *tool);
                    let bg = self.back(h, on);
                    if bg != t.bg {
                        round_rect(dc, &r, self.sc(4), bg);
                    }
                    let size = self.sc(20);
                    icons::draw(dc, r.left + (r.w() - size) / 2, r.top + (r.h() - size) / 2, size, *tool, px(t.text), px(bg));
                    self.hits.push((r, h));
                }
            }
            x += group[0].len() as i32 * n;
            self.separator(dc, &mut x, y, height);
        }

        // options of the tool
        let left = x;
        let width = self.sc(236);
        if let Some(slot) = self.tool.size_slot() {
            let v = self.sizes[slot];
            let r = RECT::new(x, rows[0], x + width, rows[0] + n);
            self.label(dc, r, tr!("Size"), t.text);
            let s = RECT::new(r.left + self.sc(34), r.top, r.right - self.sc(44), r.bottom);
            self.slider(dc, s, ((v - 1) as f32 / (MAX_SIZE - 1) as f32).sqrt(), Hit::Size);
            self.label(dc, RECT::new(s.right + self.sc(4), r.top, r.right, r.bottom), &format!("{v} px"), t.muted);
        }
        let y1 = rows[1];
        match self.tool {
            Tool::Select | Tool::Lasso => {
                let on = self.transparent;
                self.tick(dc, x, rows[0], n, tr!("Transparent selection"), on, Hit::Check(Opt::Transparent));
                self.label(dc, RECT::new(x, y1, x + width, y1 + n), tr!("Color 2 isn't pasted or moved"), t.muted);
            }
            Tool::Fill => {
                let r = RECT::new(x, rows[0], x + width, rows[0] + n);
                self.label(dc, r, tr!("Tolerance"), t.text);
                let s = RECT::new(r.left + self.sc(60), r.top, r.right - self.sc(40), r.bottom);
                let v = self.tolerance;
                self.slider(dc, s, v as f32 / 100.0, Hit::Tolerance);
                self.label(dc, RECT::new(s.right + self.sc(4), r.top, r.right, r.bottom), &format!("{v}%"), t.muted);
            }
            Tool::Text => {
                let face = self.text.face.clone();
                let r = RECT::new(x, y1 + self.sc(4), x + self.sc(126), y1 + n - self.sc(4));
                self.drop_button(dc, r, &face, Hit::Font);
                let mut bx = r.right + self.sc(4);
                for (icon, o, on) in [("\u{E8DD}", Opt::Bold, self.text.bold), ("\u{E8DB}", Opt::Italic, self.text.italic)] {
                    self.button(dc, RECT::new(bx, r.top, bx + self.sc(28), r.bottom), icon, true, 13, Hit::Check(o), on, true);
                    bx += self.sc(30);
                }
                let on = self.text.back;
                self.tick(dc, bx + self.sc(2), y1, n, tr!("Fill"), on, Hit::Check(Opt::TextBack));
            }
            t if t.shape().is_some() && !matches!(t, Tool::Line | Tool::Arrow | Tool::Curve) => {
                let (o, f) = (self.outline || !self.fill, self.fill);
                x = self.tick(dc, x, y1, n, tr!("Outline"), o, Hit::Check(Opt::Outline));
                self.tick(dc, x + self.sc(6), y1, n, tr!("Fill with color 2"), f, Hit::Check(Opt::Fill));
            }
            _ => {}
        }
        x = left + width;
        self.separator(dc, &mut x, y, height);

        // colours
        let s = self.sc(34);
        for (i, name) in ["Color 1", "Color 2"].iter().enumerate() {
            let cx = x + i as i32 * self.sc(58);
            let r = RECT::new(cx, y, cx + self.sc(56), y + height);
            let bg = self.back(Hit::Slot(i), false);
            let bg = if self.slot == i { mix(t.accent, t.bg) } else { bg };
            if bg != t.bg {
                round_rect(dc, &r, self.sc(4), bg);
            }
            let q = RECT::new(cx + (r.w() - s) / 2, y + self.sc(8), cx + (r.w() + s) / 2, y + self.sc(8) + s);
            self.swatch(dc, q, self.colors[i], t.muted, 1);
            text(dc, &RECT::new(cx, q.bottom, r.right, r.bottom), name, self.look.font(11, 400), t.text, CENTER);
            self.hits.push((r, Hit::Slot(i)));
        }
        x += self.sc(58) * 2 + self.sc(6);
        let c = self.sc(24);
        // a narrow window shows fewer colours
        let edit = self.sc(68);
        let cols = ((w - x - edit - pad) / c).clamp(0, 10);
        for i in 0..cols {
            for row in 0..3 {
                let r = RECT::new(x + i * c, y + row * c, x + (i + 1) * c, y + (row + 1) * c).inset(self.sc(2));
                let k = (row * 10 + i) as usize;
                let (h, color) = if row < 2 { (Hit::Palette(k), Some(PALETTE[k])) } else { (Hit::Recent(i as usize), self.recent.get(i as usize).copied()) };
                match color {
                    Some(c) => {
                        let hot = self.hover == Some(h);
                        self.swatch(dc, r, c, if hot { t.accent } else { t.muted }, if hot { self.sc(2) } else { 1 });
                        self.hits.push((r, h));
                    }
                    None => {
                        round_rect(dc, &r, self.sc(3), t.press);
                        fill(dc, &r.inset(1), t.bg);
                    }
                }
            }
        }
        x += cols * c + self.sc(6);
        let r = RECT::new(x, y, x + edit - self.sc(6), y + height);
        let bg = self.back(Hit::EditColor, false);
        if bg != t.bg {
            round_rect(dc, &r, self.sc(4), bg);
        }
        text(dc, &RECT::new(r.left, r.top, r.right, r.top + self.sc(42)), "\u{E790}", self.look.icons(20), t.text, CENTER);
        text(dc, &RECT::new(r.left, r.top + self.sc(40), r.right, r.bottom), "Edit\ncolor", self.look.font(11, 400), t.text, DT_CENTER | DT_WORDBREAK);
        self.hits.push((r, Hit::EditColor));
        y + height + self.sc(6)
    }

    fn draw_status(&mut self, dc: HDC, w: i32, h: i32) -> i32 {
        let t = self.look.t;
        let top = h - self.sc(28);
        let pad = self.sc(10);
        let s = &self.ed.cur;
        // zoom on the right
        let zoom = format!("{}%", if self.view.zoom < 0.1 { format!("{:.1}", self.view.zoom * 100.0) } else { format!("{:.0}", self.view.zoom * 100.0) });
        let size = format!("{} \u{d7} {} px", s.w, s.h);
        let sel = s.sel.as_ref().map(|s| format!("Selected {} \u{d7} {}", s.r.w, s.r.h)).unwrap_or_default();
        let at = Some(self.at(self.mouse.0, self.mouse.1)).filter(|_| self.hover == Some(Hit::Canvas) && self.mouse.0 >= 0).map(|p| (p.0.floor() as i32, p.1.floor() as i32)).filter(|p| s.rect().contains(p.0, p.1)).map(|p| format!("{}, {}", p.0, p.1)).unwrap_or_default();
        let mut x = w - pad;
        let r = RECT::new(x - self.sc(44), top, x, h);
        text(dc, &r, &zoom, self.look.font(12, 400), t.text, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        x = r.left - self.sc(4);
        let b = self.sc(26);
        self.button(dc, RECT::new(x - b, top + 1, x, h - 1), "\u{E710}", true, 11, Hit::Cmd(Cmd::ZoomIn), false, true);
        let (a, z) = (crate::view::MIN_ZOOM.ln(), crate::view::MAX_ZOOM.ln());
        let k = ((self.view.zoom.ln() - a) / (z - a)) as f32;
        self.slider(dc, RECT::new(x - b - self.sc(130), top, x - b, h), k, Hit::Zoom);
        x -= b * 2 + self.sc(130);
        self.button(dc, RECT::new(x, top + 1, x + b, h - 1), "\u{E738}", true, 11, Hit::Cmd(Cmd::ZoomOut), false, true);
        x -= self.sc(8);
        for (v, width) in [(size, 118), (sel, 140), (at, 84)] {
            let r = RECT::new(x - self.sc(width), top, x, h);
            text(dc, &r, &v, self.look.font(12, 400), t.muted, LEFT);
            x = r.left;
        }
        // what the thing under the mouse is
        let tip = |keys: &str, s: &str| if keys.is_empty() { s.trim_end_matches('.').to_string() } else { format!("{} ({keys})", s.trim_end_matches('.')) };
        let tool = |t: Tool| TOOLS.iter().find(|x| x.0 == t).map(|x| format!("{}: {}", x.1, x.2)).unwrap_or_default();
        let hint = match self.hover {
            Some(Hit::Cmd(c)) => {
                let label = MENUS.iter().flat_map(|m| m.1.iter().flatten()).find(|r| r.0 == c).map(|r| tip(r.2, r.1)).unwrap_or_default();
                let what = match c {
                    Cmd::Undo => self.ed.can_undo(),
                    Cmd::Redo => self.ed.can_redo(),
                    _ => None,
                };
                what.map_or(label.clone(), |w| format!("{label}: {}", w.to_lowercase()))
            }
            Some(Hit::Tool(t)) => tool(t),
            Some(Hit::Palette(_) | Hit::Recent(_)) => tr!("Click to use the color, right click for color 2").into(),
            Some(Hit::Slot(i)) => tf!("Color {0}: {1}", i + 1, if i == 0 { tr!("the left button's") } else { tr!("the right button's, and the background") }),
            Some(Hit::Eye(_)) => tr!("Show or hide this layer").into(),
            Some(Hit::Layer(_)) => tr!("Drag to change the order, double-click to rename, right click for more").into(),
            _ => tool(self.tool),
        };
        let note = !self.note.is_empty();
        self.label(dc, RECT::new(pad, top, x - pad, h), if note { self.note } else { &hint }, if note { t.accent } else { t.muted });
        top
    }

    fn draw_layers(&mut self, dc: HDC, r: RECT) {
        let t = self.look.t;
        let (pad, n) = (self.sc(8), self.sc(30));
        let (l, right) = (r.left + pad, r.right - pad);
        let mut y = r.top + self.sc(2);
        text(dc, &RECT::new(l, y, right, y + n), tr!("Layers"), self.look.font(13, 600), t.text, LEFT);
        let mut x = right;
        for (icon, c) in [("\u{E74D}", Cmd::DeleteLayer), ("\u{E70D}", Cmd::LayerDown), ("\u{E70E}", Cmd::LayerUp), ("\u{E8C8}", Cmd::Duplicate), ("\u{E710}", Cmd::AddLayer)] {
            let on = self.enabled(c);
            self.button(dc, RECT::new(x - n, y, x, y + n), icon, true, 12, Hit::Cmd(c), false, on);
            x -= n;
        }
        y += n + self.sc(4);
        let active = self.ed.cur.active;
        let (blend, opacity) = (self.ed.cur.layers[active].blend, self.ed.cur.layers[active].opacity);
        self.drop_button(dc, RECT::new(l, y, right, y + self.sc(28)), blend.info().1, Hit::BlendMode);
        y += self.sc(32);
        let row = RECT::new(l, y, right, y + n);
        self.label(dc, row, tr!("Opacity"), t.text);
        self.slider(dc, RECT::new(l + self.sc(48), y, right - self.sc(38), y + n), opacity as f32 / 255.0, Hit::Opacity);
        self.label(dc, RECT::new(right - self.sc(34), y, right, y + n), &format!("{}%", (opacity as i32 * 100 + 127) / 255), t.muted);
        y += n + self.sc(6);

        self.hits.push((RECT::new(r.left, y, r.right, r.bottom), Hit::LayerList));
        let h = self.sc(48);
        let count = self.ed.cur.layers.len();
        let fits = ((r.bottom - y) / h).max(1) as usize;
        self.layer_scroll = self.layer_scroll.min(count.saturating_sub(fits));
        let moving = if let Drag::Layer { from, to, .. } = self.drag { Some((from, to)) } else { None };
        for i in (0..count).rev().skip(self.layer_scroll) {
            let rr = RECT::new(l, y, right, y + h - self.sc(3));
            if rr.bottom > r.bottom {
                break;
            }
            let hot = matches!(self.hover, Some(Hit::Layer(j) | Hit::Eye(j)) if j == i);
            let bg = if i == active { mix(t.accent, t.bg) } else if hot { t.hover } else { t.card };
            round_rect(dc, &rr, self.sc(4), bg);
            let layer = self.ed.cur.layers[i].clone();
            let eye = RECT::new(rr.left, rr.top, rr.left + self.sc(30), rr.bottom);
            text(dc, &eye, if layer.visible { "\u{E7B3}" } else { "\u{ED1A}" }, self.look.icons(14), if layer.visible { t.text } else { t.muted }, CENTER);
            // the layer, small
            let (tw, th) = (self.sc(50), self.sc(36));
            let k = (tw as f32 / layer.px.w as f32).min(th as f32 / layer.px.h as f32);
            let (iw, ih) = (((layer.px.w as f32 * k) as i32).clamp(1, tw), ((layer.px.h as f32 * k) as i32).clamp(1, th));
            let c = self.sc(4).max(1);
            let small: Vec<Px> = (0..iw * ih)
                .map(|j| {
                    let (x, y) = (j % iw, j / iw);
                    let mut acc = [0f32; 4];
                    for s in 0..36 {
                        let at = |v: i32, s: i32, n: i32, of: i32| (((v as f32 + (s as f32 + 0.5) / 6.0) * of as f32 / n as f32) as i32).min(of - 1);
                        add(&mut acc, layer.px.get(at(x, s % 6, iw, layer.px.w), at(y, s / 6, ih, layer.px.h)), 1.0 / 36.0);
                    }
                    over(if (x / c + y / c) & 1 == 0 { WHITE } else { [205, 205, 205, 255] }, done(acc), 255)
                })
                .collect();
            let (tx, ty) = (eye.right + (tw - iw) / 2, rr.top + (rr.h() - ih) / 2);
            fill(dc, &RECT::new(tx - 1, ty - 1, tx + iw + 1, ty + ih + 1), t.muted);
            blit(dc, tx, ty, iw, ih, &small);
            let tr = RECT::new(eye.right + tw + pad, rr.top, rr.right - self.sc(4), rr.bottom);
            let mut more = Vec::new();
            if layer.opacity < 255 {
                more.push(format!("{}%", (layer.opacity as i32 * 100 + 127) / 255));
            }
            if layer.blend != Blend::Normal {
                more.push(layer.blend.info().1.to_string());
            }
            let color = if layer.visible { t.text } else { t.muted };
            if more.is_empty() {
                self.label(dc, tr, &layer.name, color);
            } else {
                let mid = tr.top + tr.h() / 2;
                self.label(dc, RECT::new(tr.left, tr.top + self.sc(4), tr.right, mid + self.sc(2)), &layer.name, color);
                self.label(dc, RECT::new(tr.left, mid, tr.right, tr.bottom - self.sc(4)), &more.join(", "), t.muted);
            }
            self.hits.push((rr, Hit::Layer(i)));
            self.hits.push((eye, Hit::Eye(i)));
            if let Some((from, to)) = moving.filter(|m| m.0 != m.1 && m.1 == i) {
                let ly = if to > from { rr.top - self.sc(3) } else { rr.bottom + 1 };
                fill(dc, &RECT::new(rr.left, ly, rr.right, ly + self.sc(2)), t.accent);
            }
            y += h;
        }
    }

    fn draw_canvas(&mut self, dc: HDC, mut a: RECT) {
        let t = self.look.t;
        let ruler = if self.rulers { self.sc(20) } else { 0 };
        let bar = self.sc(12);
        let outer = a;
        a.left += ruler;
        a.top += ruler;
        a.right -= bar;
        a.bottom -= bar;
        if a.w() < 8 || a.h() < 8 {
            return;
        }
        let area = Rect::new(a.left, a.top, a.w(), a.h());
        // the first picture is fitted once the size of the window is known
        let first = self.view.area.w == 0;
        self.view.area = area;
        self.view.margin = self.sc(16);
        self.view.check = self.sc(8).max(1);
        self.view.back = if self.dark() { [24, 24, 24, 255] } else { [214, 214, 214, 255] };
        if first {
            self.view.fit(&self.ed.cur);
        }
        let mut out = self.view.pixels(&self.ed.cur).to_vec();
        let mut c = Canvas { px: &mut out, area };
        let s = &self.ed.cur;
        let half = self.look.sc(4);
        self.hits.push((a, Hit::Canvas));
        let pic = self.view.window_rect(s, s.rect());
        if s.sel.is_none() && s.draft.is_none() {
            // handles that change the canvas size
            let mut edges = vec![(1, (pic.x + pic.w / 2, pic.bottom() + half)), (0, (pic.right() + half, pic.y + pic.h / 2)), (2, (pic.right() + half, pic.bottom() + half))];
            if let Drag::Edge(_, (w, h), _) = self.drag {
                c.frame(self.view.window_rect(s, Rect::new(0, 0, w, h)));
                edges.clear();
            }
            for (i, p) in edges {
                c.handle(p, self.look.sc(3));
                let n = self.look.sc(6);
                if area.contains(p.0, p.1) {
                    self.hits.push((RECT::new(p.0 - self.look.sc(3), p.1 - self.look.sc(3), p.0 + n, p.1 + n), Hit::Edge(i)));
                }
            }
        }
        if let Some(sel) = &s.sel {
            let r = self.view.window_rect(s, sel.r);
            match &sel.mask {
                Some(m) => {
                    let (sr, view) = (sel.r, &self.view);
                    c.outline(r, |x, y| {
                        let p = view.to_picture(s, x, y);
                        let (x, y) = (p.0.floor() as i32, p.1.floor() as i32);
                        sr.contains(x, y) && m[((y - sr.y) * sr.w + x - sr.x) as usize] > 0
                    });
                }
                None => c.frame(r),
            }
            if !matches!(self.drag, Drag::Marquee(_)) {
                handles(r).into_iter().for_each(|h| c.handle(h, half));
            }
        }
        if let Drag::Lasso(p) = &self.drag {
            for w in p.windows(2) {
                let q = |p: (f32, f32)| self.view.to_window(s, p.0 as f64, p.1 as f64);
                c.line(q(w[0]), q(w[1]));
            }
        }
        match &s.draft {
            Some(Draft::Shape(_, pts, _)) => {
                for p in pts {
                    c.handle(self.view.to_window(s, p.0 as f64, p.1 as f64), self.look.sc(3));
                }
            }
            Some(Draft::Text(d)) => {
                let f = d.frame();
                let g = (self.look.sc(4) as f64 / self.view.zoom).ceil() as i32;
                c.frame(self.view.window_rect(s, Rect::new(f.x - g, f.y - g / 2, f.w + g * 2, f.h + g)));
                let lh = d.line_height();
                let (from, to) = d.edit.range();
                if from != to {
                    // selected text, line by line
                    let mut i = from;
                    while i < to {
                        let end = d.edit.text[i..to].iter().position(|c| *c == '\n').map_or(to, |k| i + k);
                        let (p, q) = (d.caret_at(i), d.caret_at(end));
                        let r = self.view.window_rect(s, Rect::new(p.0, p.1, (q.0 - p.0).max(2), lh)).and(&area);
                        for y in r.y..r.bottom() {
                            for x in r.x..r.right() {
                                let k = (y - area.y) as usize * area.w as usize + (x - area.x) as usize;
                                c.px[k] = over(c.px[k], [255, 140, 40, 255], 90);
                            }
                        }
                        i = end + 1;
                    }
                }
                let p = d.caret_at(d.edit.caret);
                let (p, q) = (self.view.to_window(s, p.0 as f64, p.1 as f64), self.view.to_window(s, p.0 as f64, (p.1 + lh) as f64));
                for x in 0..self.look.sc(1).max(1) {
                    c.line((p.0 + x, p.1), (q.0 + x, q.1));
                }
            }
            None => {}
        }
        // the size of the brush around the mouse
        let over_canvas = self.hover == Some(Hit::Canvas) && self.popup.is_none() && self.dialog.is_none();
        if over_canvas && matches!(self.tool, Tool::Pencil | Tool::Brush | Tool::Eraser) {
            let r = self.size() as f64 * self.view.zoom / 2.0;
            if r > 3.0 {
                if self.tool == Tool::Eraser {
                    c.frame(Rect::new(self.mouse.0 - r as i32, self.mouse.1 - r as i32, (r * 2.0) as i32, (r * 2.0) as i32));
                } else {
                    c.circle(self.mouse, r);
                }
            }
        }
        blit(dc, area.x, area.y, area.w, area.h, &out);

        if ruler > 0 {
            self.draw_rulers(dc, outer, ruler, pic);
        }
        // scroll bars
        let m = self.view.max_scroll(&self.ed.cur);
        for (v, max) in [(true, m.1), (false, m.0)] {
            if max == 0 {
                continue;
            }
            let (len, pos) = if v { (area.h, self.view.scroll.1) } else { (area.w, self.view.scroll.0) };
            let size = ((len as i64 * len as i64 / (len + max) as i64) as i32).max(self.sc(24));
            let at = ((len - size) as i64 * pos as i64 / max as i64) as i32;
            let r = if v { RECT::new(a.right, a.top + at, a.right + bar, a.top + at + size) } else { RECT::new(a.left + at, a.bottom, a.left + at + size, a.bottom + bar) };
            let h = if v { Hit::ScrollV } else { Hit::ScrollH };
            let hot = self.hover == Some(h) || matches!(self.drag, Drag::Bar { vertical, .. } if vertical == v);
            round_rect(dc, &r.inset(self.sc(if hot { 2 } else { 3 })), self.sc(4), if hot { t.muted } else { mix(t.muted, t.bg) });
            self.hits.push((r, h));
        }
    }

    fn draw_rulers(&mut self, dc: HDC, a: RECT, n: i32, pic: Rect) {
        let t = self.look.t;
        fill(dc, &RECT::new(a.left, a.top, a.right, a.top + n), t.card);
        fill(dc, &RECT::new(a.left, a.top, a.left + n, a.bottom), t.card);
        // numbers at least 50 pixels apart, at 1, 2 or 5 times a power of ten
        let want = self.sc(50) as f64 / self.view.zoom;
        let p = 10f64.powf(want.log10().floor()).max(1.0);
        let step = [1.0, 2.0, 5.0, 10.0].into_iter().map(|k| k * p).find(|s| *s >= want).unwrap_or(p * 10.0);
        let font = self.look.font(9, 400);
        for (across, from, len, end) in [(true, pic.x, self.ed.cur.w, a.right), (false, pic.y, self.ed.cur.h, a.bottom)] {
            let start = if across { a.left + n } else { a.top + n };
            let first = ((start - from) as f64 / self.view.zoom / step).floor().max(0.0) as i32;
            for i in first.. {
                let v = i as f64 * step;
                let at = from + (v * self.view.zoom) as i32;
                if v > len as f64 || at > end {
                    break;
                }
                for k in 0..5 {
                    let x = at + (k as f64 * step * self.view.zoom / 5.0) as i32;
                    let l = if k == 0 { n } else { n / 4 };
                    if x < start || x >= end || v + k as f64 * step / 5.0 > len as f64 {
                        continue;
                    }
                    fill(dc, &if across { RECT::new(x, a.top + n - l, x + 1, a.top + n) } else { RECT::new(a.left + n - l, x, a.left + n, x + 1) }, t.muted);
                }
                if at >= start - self.sc(2) && at + self.sc(30) < end {
                    let r = if across { RECT::new(at + 3, a.top, at + self.sc(50), a.top + n * 2 / 3) } else { RECT::new(a.left + 1, at + 1, a.left + n + self.sc(10), at + self.sc(13)) };
                    text(dc, &r, &format!("{v}"), font, t.muted, LEFT);
                }
            }
        }
        fill(dc, &RECT::new(a.left, a.top, a.left + n, a.top + n), t.card);
    }

    fn draw_popup(&mut self, dc: HDC, w: i32, h: i32) {
        let Some(p) = self.popup.take() else { return };
        let t = self.look.t;
        let (row, pad) = (self.sc(28), self.sc(4));
        let font = self.look.font(13, 400);
        let iw = p.items.iter().map(|i| text_width(dc, &i.label, font) + if i.keys.is_empty() { 0 } else { text_width(dc, i.keys, font) + self.sc(30) }).max().unwrap_or(0) + self.sc(56);
        let line = self.sc(9);
        let height = |i: &Item| if i.pick.is_none() { line } else { row };
        let total: i32 = p.items.iter().map(height).sum::<i32>() + pad * 2;
        let ph = total.min(h - self.sc(16)).min(self.sc(520));
        let x = p.x.min(w - iw - pad).max(pad);
        let y = p.y.min(h - ph - pad).max(pad);
        let r = RECT::new(x, y, x + iw, y + ph);
        round_rect(dc, &r, self.sc(6), t.muted);
        round_rect(dc, &r.inset(1), self.sc(6), t.card);
        self.hits.push((r, Hit::PopBack));
        // a long list scrolls, but not past its end
        let fits = ((ph - pad * 2) / row) as usize;
        let scroll = if total > ph { p.scroll.min(p.items.len().saturating_sub(fits)) } else { 0 };
        let mut iy = y + pad;
        for (i, it) in p.items.iter().enumerate().skip(scroll) {
            let ih = height(it);
            if iy + ih > r.bottom - pad + 1 {
                break;
            }
            let ir = RECT::new(x + pad, iy, r.right - pad, iy + ih);
            if it.pick.is_none() {
                fill(dc, &RECT::new(ir.left, iy + ih / 2, ir.right, iy + ih / 2 + 1), t.press);
            } else {
                if it.on && self.hover == Some(Hit::PopItem(i)) {
                    round_rect(dc, &ir, self.sc(4), t.hover);
                }
                let c = if it.on { t.text } else { mix(t.muted, t.card) };
                if it.checked {
                    text(dc, &RECT::new(ir.left, iy, ir.left + self.sc(26), iy + ih), "\u{E73E}", self.look.icons(12), t.accent, CENTER);
                }
                let lr = RECT::new(ir.left + self.sc(28), iy, ir.right - self.sc(10), iy + ih);
                text(dc, &lr, &it.label, font, c, LEFT);
                text(dc, &lr, it.keys, font, if it.on { t.muted } else { c }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                self.hits.push((ir, Hit::PopItem(i)));
            }
            iy += ih;
        }
        self.popup = Some(Popup { scroll, ..p });
    }

    fn draw_dialog(&mut self, dc: HDC, w: i32, h: i32) {
        let Some(d) = self.dialog.take() else { return };
        let t = self.look.t;
        let pad = self.sc(20);
        let font = self.look.font(13, 400);
        let color = matches!(d.kind, Kind::Color(_));
        // buttons: as wide as their text needs
        let widths: Vec<i32> = d.buttons.iter().map(|b| (text_width(dc, &b.0, font) + self.sc(28)).max(self.sc(84))).collect();
        let buttons: i32 = widths.iter().sum::<i32>() + self.sc(8) * (widths.len() as i32 - 1);
        let dw = self.sc(if color { 420 } else { 440 }).max(buttons + pad * 2).min(w);
        // text wrapped to the width
        let lines = wrap(dc, &d.text, font, dw - pad * 2);
        let error = wrap(dc, &d.error, font, dw - pad * 2);
        let (lh, fh) = (self.sc(20), self.sc(34));
        let pick = if color { self.sc(216) } else { 0 };
        let space = self.sc(12);
        let gap = |n: i32| if n > 0 { space } else { 0 };
        let field_rows = if color { 0 } else { d.fields.len() as i32 };
        let dh = pad + self.sc(30) + lines.len() as i32 * lh + gap(lines.len() as i32) + pick + field_rows * fh + gap(field_rows) + d.checks.len() as i32 * self.sc(28) + error.len() as i32 * lh + gap(1) + self.sc(32) + pad;
        // everything behind it waits
        self.hits.clear();
        self.hits.push((RECT::new(0, 0, w, h), Hit::DlgBack));
        let r = RECT::new((w - dw) / 2, ((h - dh) / 2).max(0), (w + dw) / 2, ((h - dh) / 2).max(0) + dh);
        round_rect(dc, &r, self.sc(8), t.muted);
        round_rect(dc, &r.inset(1), self.sc(8), t.bg);
        let (l, right) = (r.left + pad, r.right - pad);
        let mut y = r.top + pad;
        text(dc, &RECT::new(l, y - self.sc(4), right, y + self.sc(24)), &d.title, self.look.font(17, 600), t.text, LEFT | DT_END_ELLIPSIS);
        y += self.sc(30);
        for s in &lines {
            text(dc, &RECT::new(l, y, right, y + lh), s, font, t.text, LEFT);
            y += lh;
        }
        y += gap(lines.len() as i32);
        if color {
            self.draw_color(dc, &d, l, y, right);
            y += pick;
        } else {
            for (i, f) in d.fields.iter().enumerate() {
                let wide = f.number.is_none();
                self.label(dc, RECT::new(l, y, l + self.sc(190), y + fh), f.label, t.text);
                let fr = RECT::new(l + self.sc(if wide { 80 } else { 190 }), y + self.sc(3), if wide { right } else { l + self.sc(290) }, y + fh - self.sc(3));
                self.draw_field(dc, fr, f, d.focus == i, Hit::Field(i));
                y += fh;
            }
            y += gap(field_rows);
        }
        for (i, c) in d.checks.iter().enumerate() {
            if d.focus == d.fields.len() + i {
                fill(dc, &RECT::new(l - self.sc(6), y + self.sc(4), l - self.sc(4), y + self.sc(24)), t.accent);
            }
            self.tick(dc, l, y, self.sc(28), c.0, c.1, Hit::DlgCheck(i));
            y += self.sc(28);
        }
        for s in &error {
            text(dc, &RECT::new(l, y, right, y + lh), s, font, t.accent, LEFT);
            y += lh;
        }
        y += gap(1);
        let mut x = right - buttons;
        for (i, b) in d.buttons.iter().enumerate() {
            let br = RECT::new(x, y, x + widths[i], y + self.sc(32));
            let hot = self.hover == Some(Hit::Button(i));
            let focus = d.focus == d.fields.len() + d.checks.len() + i;
            if focus {
                round_rect(dc, &RECT::new(br.left - self.sc(2), br.top - self.sc(2), br.right + self.sc(2), br.bottom + self.sc(2)), self.sc(6), t.text);
            }
            let (bg, fg) = if i == 0 { (if hot { t.accent_hover } else { t.accent }, t.on_accent) } else { (if hot { t.hover } else { t.card }, t.text) };
            round_rect(dc, &br, self.sc(5), bg);
            text(dc, &br, &b.0, font, fg, CENTER);
            self.hits.push((br, Hit::Button(i)));
            x += widths[i] + self.sc(8);
        }
        self.dialog = Some(d);
    }

    fn draw_field(&mut self, dc: HDC, r: RECT, f: &Field, focus: bool, h: Hit) {
        let t = self.look.t;
        round_rect(dc, &r, self.sc(4), if focus { t.accent } else { t.muted });
        round_rect(dc, &r.inset(self.sc(if focus { 2 } else { 1 })), self.sc(3), t.card);
        let font = self.look.font(13, 400);
        let inner = RECT::new(r.left + self.sc(8), r.top, r.right - self.sc(6), r.bottom);
        // the end of a long text, where the caret usually is
        let mut start = 0;
        let part = |a: usize, b: usize| f.edit.text[a..b].iter().collect::<String>();
        while start < f.edit.caret && text_width(dc, &part(start, f.edit.caret), font) > inner.w() {
            start += 1;
        }
        let x = |i: usize| inner.left + text_width(dc, &part(start, i.max(start)), font);
        let (a, b) = f.edit.range();
        if focus && a != b {
            fill(dc, &RECT::new(x(a), r.top + self.sc(5), x(b).min(inner.right), r.bottom - self.sc(5)), mix(t.accent, t.card));
        }
        self.look_text(dc, &inner, &part(start, f.edit.text.len()), font);
        if focus && a == b {
            fill(dc, &RECT::new(x(f.edit.caret), r.top + self.sc(6), x(f.edit.caret) + self.sc(1).max(1), r.bottom - self.sc(6)), t.text);
        }
        self.hits.push((r, h));
    }
    fn look_text(&self, dc: HDC, r: &RECT, s: &str, font: HGDIOBJ) {
        // trailing blanks would move the end; the ellipsis keeps the text inside its box
        text(dc, r, s, font, self.look.t.text, LEFT | DT_END_ELLIPSIS);
    }

    /// Shades of the hue, the hues, the opacity, and the numbers.
    fn draw_color(&mut self, dc: HDC, d: &Dialog, l: i32, top: i32, right: i32) {
        let t = self.look.t;
        let n = self.sc(150);
        let ring = |this: &Ui, x: i32, y: i32, c: Px| {
            let k = this.sc(6);
            ellipse(dc, &RECT::new(x - k, y - k, x + k, y + k), cr(c), if c[1] as u32 * 2 + c[2] as u32 > 380 { 0 } else { 0xFFFFFF }, this.sc(2));
        };
        let solid = |h: f32, s: f32, v: f32| from_hsv([h, s, v, 1.0]);
        let shade: Vec<Px> = (0..n * n).map(|i| solid(d.hsv[0], (i % n) as f32 / (n - 1) as f32, 1.0 - (i / n) as f32 / (n - 1) as f32)).collect();
        blit(dc, l, top, n, n, &shade);
        self.hits.push((RECT::new(l, top, l + n, top + n), Hit::Shade));
        let c = d.color();
        ring(self, l + (d.hsv[1] * n as f32) as i32, top + ((1.0 - d.hsv[2]) * n as f32) as i32, [c[0], c[1], c[2], 255]);
        let bh = self.sc(16);
        let y = top + n + self.sc(8);
        let hues: Vec<Px> = (0..n * bh).map(|i| solid((i % n) as f32 * 359.99 / n as f32, 1.0, 1.0)).collect();
        blit(dc, l, y, n, bh, &hues);
        self.hits.push((RECT::new(l, y, l + n, y + bh), Hit::Hue));
        ring(self, l + (d.hsv[0] / 360.0 * n as f32) as i32, y + bh / 2, solid(d.hsv[0], 1.0, 1.0));
        let y = y + bh + self.sc(6);
        let k = self.sc(5).max(1);
        let alpha: Vec<Px> = (0..n * bh).map(|i| over(if ((i % n) / k + (i / n) / k) & 1 == 0 { WHITE } else { [200, 200, 200, 255] }, [c[0], c[1], c[2], ((i % n) * 255 / (n - 1)) as u8], 255)).collect();
        blit(dc, l, y, n, bh, &alpha);
        self.hits.push((RECT::new(l, y, l + n, y + bh), Hit::Alpha));
        ring(self, l + (d.hsv[3] * n as f32) as i32, y + bh / 2, [c[0], c[1], c[2], 255]);

        let x = l + n + self.sc(20);
        let fh = self.sc(30);
        for (i, f) in d.fields.iter().enumerate() {
            let y = top + i as i32 * fh;
            self.label(dc, RECT::new(x, y, x + self.sc(80), y + fh), f.label, t.text);
            self.draw_field(dc, RECT::new(x + self.sc(80), y + self.sc(2), right, y + fh - self.sc(2)), f, d.focus == i, Hit::Field(i));
        }
        let y = top + d.fields.len() as i32 * fh + self.sc(6);
        if let Kind::Color(slot) = d.kind {
            // before and after
            let mid = (x + right) / 2;
            self.swatch(dc, RECT::new(x, y, mid - self.sc(2), y + self.sc(34)), self.colors[slot], t.muted, 1);
            self.swatch(dc, RECT::new(mid + self.sc(2), y, right, y + self.sc(34)), c, t.muted, 1);
        }
    }
}

/// Break a text into lines that fit.
fn wrap(dc: HDC, s: &str, font: HGDIOBJ, width: i32) -> Vec<String> {
    let mut out = Vec::new();
    if s.is_empty() {
        return out;
    }
    for p in s.split('\n') {
        let mut line = String::new();
        for word in p.split(' ') {
            let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if text_width(dc, &next, font) <= width || line.is_empty() {
                line = next;
            } else {
                out.push(std::mem::replace(&mut line, word.to_string()));
            }
        }
        out.push(line);
    }
    out
}
