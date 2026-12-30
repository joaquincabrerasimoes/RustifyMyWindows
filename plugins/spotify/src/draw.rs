//! The drawings: the player as it is inside the taskbar, and the larger one of the panel and the screen.
use crate::panel::{Area, Canvas, Font};
use crate::session::Track;

pub const WIDGET_W: f32 = 380.0;
/// As wide as the panel of the icon lets it be.
pub const PANEL_W: f32 = 340.0;
/// The buttons that Rusty Explorer shows over a widget, under the mouse, end at 30: ours are below.
const HIGH: f32 = 72.0;
/// As thick as a taskbar.
const STRIP: (f32, f32) = (256.0, 48.0);

pub struct Look {
    /// None: what is behind.
    back: Option<&'static str>,
    text: &'static str,
    dim: &'static str,
    /// Of the line that isn't played yet, and behind a cover that isn't there.
    faint: &'static str,
    /// Over `text`.
    over: &'static str,
}
pub const DARK: Look = Look { back: Some("#121212"), text: "#FFFFFF", dim: "#B3B3B3", faint: "#4D4D4D", over: "#121212" };
pub const THEME: Look = Look { back: None, text: "text", dim: "dim", faint: "text/20", over: "back" };

pub fn strip(t: &Track) -> Canvas {
    let (w, h) = STRIP;
    let mut c = Canvas::new(w, h);
    let l = &THEME;
    cover(&mut c, [6.0, 6.0, 36.0, 36.0], Some(t), l);
    c.place("open", [6.0, 6.0, 36.0, 36.0], true);
    c.text([50.0, 6.0, 116.0, 17.0], &t.title, Font { size: 12.0, weight: 600, align: "left", color: l.text });
    c.text([50.0, 22.0, 116.0, 16.0], &t.artist, Font { size: 11.0, weight: 400, align: "left", color: l.dim });
    buttons(&mut c, t, (212.0, 22.0), 11.0, 28.0, l);
    line(&mut c, t, [50.0, 42.0, w - 56.0, 2.0], l);
    c
}

pub fn player(t: Option<&Track>, w: f32, l: &Look) -> Canvas {
    let mut c = Canvas::new(w, HIGH);
    if let Some(b) = l.back {
        c.fill([0.0, 0.0, w, HIGH], 8.0, b);
    }
    let pic = [8.0, 8.0, 54.0, 54.0];
    cover(&mut c, pic, t, l);
    let x = 74.0;
    let Some(t) = t else {
        let wide = w - x - 12.0;
        c.text([x, 14.0, wide, 22.0], tr!("Nothing is playing"), Font { size: 14.0, weight: 600, align: "left", color: l.text });
        c.text([x, 36.0, wide, 18.0], tr!("Click the picture to open Spotify"), Font { size: 12.0, weight: 400, align: "left", color: l.dim });
        c.place("open", pic, true);
        return c;
    };
    c.place("open", pic, true);
    let play = w - 62.0;
    let wide = play - 56.0 - x;
    c.text([x, 13.0, wide, 21.0], &t.title, Font { size: 14.0, weight: 600, align: "left", color: l.text });
    c.text([x, 34.0, wide, 18.0], &t.artist, Font { size: 12.0, weight: 400, align: "left", color: l.dim });
    buttons(&mut c, t, (play, 45.0), 14.0, 36.0, l);
    line(&mut c, t, [8.0, 66.0, w - 16.0, 3.0], l);
    c
}

fn cover(c: &mut Canvas, at: Area, t: Option<&Track>, l: &Look) {
    match t.and_then(|t| t.cover.as_ref()) {
        Some(p) => c.picture(at, &format!("file:{}", p.path), p.cut),
        None => {
            c.fill(at, 4.0, l.faint);
            c.glyph(at, "E8D6", at[2] * 0.45, l.text);
        }
    }
}

/// Previous, a disc with play or pause, and next. `r`: of the disc; `apart`: from one to the other.
fn buttons(c: &mut Canvas, t: &Track, (x, y): (f32, f32), r: f32, apart: f32, l: &Look) {
    let k = r / 14.0;
    let ink = |can: bool| if can { l.text } else { l.faint };
    // (`way`: 1 is to the right)
    let mut skip = |id: &str, can: bool, way: f32| {
        let m = x + way * apart;
        let p = |dx: f32, dy: f32| (m + way * dx * k, y + dy * k);
        c.poly(&[p(-6.0, -6.0), p(3.5, 0.0), p(-6.0, 6.0)], ink(can));
        c.line(&[p(5.0, -5.2), p(5.0, 5.2)], 1.8 * k, ink(can));
        if can {
            let half = 13.0 * k;
            c.place(id, [m - half, y - half, 2.0 * half, 2.0 * half], true);
        }
    };
    skip("prev", t.can_prev, -1.0);
    skip("next", t.can_next, 1.0);
    c.disc((x, y), r, ink(t.can_toggle));
    if t.playing {
        c.fill([x - 4.6 * k, y - 5.5 * k, 3.2 * k, 11.0 * k], 0.6 * k, l.over);
        c.fill([x + 1.4 * k, y - 5.5 * k, 3.2 * k, 11.0 * k], 0.6 * k, l.over);
    } else {
        c.poly(&[(x - 4.0 * k, y - 6.0 * k), (x + 6.4 * k, y), (x - 4.0 * k, y + 6.0 * k)], l.over);
    }
    if t.can_toggle {
        c.place("toggle", [x - r, y - r, 2.0 * r, 2.0 * r], true);
    }
}

/// How much of it was played, in steps of two pixels: it isn't sent again for less.
fn line(c: &mut Canvas, t: &Track, at: Area, l: &Look) {
    let Some(done) = t.done else { return };
    c.fill(at, at[3] / 2.0, l.faint);
    let w = (at[2] * done / 2.0).floor() * 2.0;
    if w > 0.0 {
        c.fill([at[0], at[1], w, at[3]], at[3] / 2.0, l.text);
    }
}
