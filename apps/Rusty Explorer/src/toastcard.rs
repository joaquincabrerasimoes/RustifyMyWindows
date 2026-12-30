//! The card of an app's notification (wpn.rs): its picture, text, progress, fields and buttons. The same one is in the
//! pop-up and, without the fields, in the notification center. The window around it is flyouts.rs.
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::notify::Notification;
use crate::sys::*;
use crate::thumbs;
use crate::util::*;
use crate::wpn::Toast;

/// What can be clicked besides the card itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Button(usize),
    Field(usize),
    /// In the notification center, for one with fields: show it as a pop-up again.
    Answer,
}

struct Layout {
    height: i32,
    title: RECT,
    body: RECT,
    from: RECT,
    progress: RECT,
    picture: RECT,
    /// Its title, and the box.
    fields: Vec<(RECT, RECT)>,
    buttons: Vec<(RECT, Part)>,
}

fn text_height(dc: HDC, font: HFONT, s: &str, width: i32, lines: i32) -> i32 {
    if s.is_empty() || width <= 0 {
        return 0;
    }
    let calc = |s: &str| {
        let (ws, mut r) = (w(s), gfx::rc(0, 0, width, 0));
        unsafe {
            SelectObject(dc, font);
            DrawTextW(dc, ws.as_ptr(), ws.len() as i32, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
        }
        r.bottom
    };
    calc(s).min(calc("X") * lines)
}

/// `full`: the pop-up. The top left corner is at 0, 0.
fn layout(dc: HDC, n: &Notification, toast: &Toast, width: i32, fonts: &Fonts, dpi: u32, full: bool) -> Layout {
    let s = |v| sc(v, dpi);
    let (left, right) = (s(14), width - s(14));
    let mut y = s(36);
    // the text, beside the picture
    let (lw, lh) = toast.logo.as_ref().map_or((0, 0), |l| (l.w + s(12), l.h));
    let (x, tw) = (left + lw, right - left - lw);
    let title = gfx::rcw(x, y, tw, text_height(dc, fonts.bold, &n.title, tw, 2));
    let body = gfx::rcw(x, title.bottom + s(2), tw, text_height(dc, fonts.ui, &n.body, tw, if full { 6 } else { 4 }));
    let from = gfx::rcw(x, body.bottom + s(2), tw, if toast.from.is_empty() { 0 } else { s(18) });
    y = from.bottom.max(y + lh) + s(8);
    let mut progress = RECT::default();
    if toast.progress.is_some() {
        progress = gfx::rcw(left, y, right - left, s(28));
        y = progress.bottom + s(8);
    }
    let mut picture = RECT::default();
    if let Some(p) = &toast.picture {
        picture = gfx::rcw((width - p.w) / 2, y, p.w, p.h);
        y = picture.bottom + s(10);
    }
    let mut fields = vec![];
    if full {
        for f in &toast.fields {
            let t = gfx::rcw(left, y, right - left, if f.title.is_empty() { 0 } else { s(20) });
            let r = gfx::rcw(left, t.bottom, right - left, s(32));
            fields.push((t, r));
            y = r.bottom + s(8);
        }
    }
    // the buttons share the width, three in a row at most
    let parts: Vec<Part> = if !full && !toast.fields.is_empty() { vec![Part::Answer] } else { (0..toast.buttons.len()).map(Part::Button).collect() };
    let mut buttons = vec![];
    let gap = s(6);
    for row in parts.chunks(3) {
        let k = row.len() as i32;
        let bw = (right - left - gap * (k - 1)) / k;
        for (i, &p) in row.iter().enumerate() {
            buttons.push((gfx::rcw(left + i as i32 * (bw + gap), y, bw, s(32)), p));
        }
        y += s(32) + gap;
    }
    Layout { height: y + s(6), title, body, from, progress, picture, fields, buttons }
}
pub fn height(n: &Notification, toast: &Toast, width: i32, fonts: &Fonts, dpi: u32, full: bool) -> i32 {
    unsafe {
        let dc = GetDC(0);
        let h = layout(dc, n, toast, width, fonts, dpi, full).height;
        ReleaseDC(0, dc);
        h
    }
}

/// Where the parts of a pop-up are, with its corner at 0, 0.
pub fn places(n: &Notification, toast: &Toast, width: i32, fonts: &Fonts, dpi: u32) -> Vec<(RECT, Part)> {
    unsafe {
        let dc = GetDC(0);
        let l = layout(dc, n, toast, width, fonts, dpi, true);
        ReleaseDC(0, dc);
        l.fields.iter().enumerate().map(|(i, f)| (f.1, Part::Field(i))).chain(l.buttons).collect()
    }
}

/// The time it came; with its day when that isn't today.
fn when(time: u64) -> String {
    let (st, now) = (filetime_to_local(time), filetime_to_local(now_filetime()));
    let clock = fmt_clock_st(&st, false);
    if (st.wYear, st.wMonth, st.wDay) == (now.wYear, now.wMonth, now.wDay) { clock } else { format!("{}, {clock}", fmt_date_noyear_st(&st)) }
}

/// Returns where the parts are. `values`: what is chosen in each field; the ones for writing are controls over it.
pub fn draw(dc: HDC, r: &RECT, n: &Notification, toast: &Toast, fonts: &Fonts, t: &Theme, dpi: u32, full: bool, hot: Option<Part>, values: &[String]) -> Vec<(RECT, Part)> {
    let s = |v| sc(v, dpi);
    let l = layout(dc, n, toast, gfx::width(r), fonts, dpi, full);
    let at = |x: &RECT| gfx::rc(x.left + r.left, x.top + r.top, x.right + r.left, x.bottom + r.top);
    gfx::label(dc, &format!("{}  \u{b7}  {}", n.source, when(n.time)), &gfx::rc(r.left + s(14), r.top + s(10), r.right - s(44), r.top + s(30)), t.dim, fonts.small);
    if let Some(p) = &toast.logo {
        thumbs::draw(dc, p, r.left + s(14), r.top + s(38));
    }
    let wrap = DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL | DT_NOPREFIX;
    gfx::text(dc, &n.title, &at(&l.title), t.text, fonts.bold, wrap);
    gfx::text(dc, &n.body, &at(&l.body), t.dim, fonts.ui, wrap);
    if !toast.from.is_empty() {
        gfx::text(dc, &toast.from, &at(&l.from), t.dim, fonts.small, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
    }
    if let Some((part, words)) = &toast.progress {
        let p = at(&l.progress);
        gfx::text(dc, words, &gfx::rc(p.left, p.top, p.right, p.top + s(20)), t.dim, fonts.small, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        let color = if part.is_some() { t.accent } else { gfx::blend(t.accent, t.bg, 0.5) };
        gfx::progress_bar(dc, &gfx::rc(p.left, p.bottom - s(4), p.right, p.bottom), part.unwrap_or(1.0) as f64, t, color);
    }
    if let Some(p) = &toast.picture {
        let q = at(&l.picture);
        thumbs::draw(dc, p, q.left, q.top);
    }
    let mut parts = vec![];
    for (i, ((title, field), f)) in l.fields.iter().zip(&toast.fields).enumerate() {
        gfx::text(dc, &f.title, &at(title), t.dim, fonts.small, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        let b = at(field);
        gfx::round_fill(dc, &b, s(4), t.input);
        gfx::round_frame(dc, &b, s(4), if hot == Some(Part::Field(i)) { t.accent } else { t.border });
        if !f.choices.is_empty() {
            let id = values.get(i).unwrap_or(&f.value);
            let text = f.choices.iter().find(|c| c.0 == *id).map_or("", |c| c.1.as_str());
            gfx::text(dc, text, &gfx::rc(b.left + s(10), b.top, b.right - s(32), b.bottom), t.text, fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
            gfx::glyph(dc, fonts.icon_sm, g::CHEVRON_DOWN, &gfx::rc(b.right - s(32), b.top, b.right, b.bottom), t.dim);
        }
        parts.push((b, Part::Field(i)));
    }
    for (rect, p) in &l.buttons {
        let b = at(rect);
        let over = hot == Some(*p);
        gfx::round_fill(dc, &b, s(4), if over { t.press } else { t.hover });
        gfx::round_frame(dc, &b, s(4), t.border);
        let text = match p {
            Part::Button(i) => toast.buttons.get(*i).map_or("", |b| b.text.as_str()),
            _ => tr!("Answer"),
        };
        gfx::text(dc, text, &gfx::rc(b.left + s(6), b.top, b.right - s(6), b.bottom), t.text, fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        parts.push((b, *p));
    }
    parts
}
