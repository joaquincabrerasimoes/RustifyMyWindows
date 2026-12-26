//! The watch above the calendar: hands, digits or both, with the seconds.
use crate::gfx::{self, Theme};
use crate::sys::*;
use crate::util::*;

pub const ANALOG: u8 = 0;
pub const DIGITAL: u8 = 1;
pub const BOTH: u8 = 2;
pub const NAMES: [&str; 3] = ["Analog", "Digital", "Both"];

/// How high it is (96-dpi units).
pub fn height(face: u8) -> i32 {
    match face {
        ANALOG => 176,
        DIGITAL => 76,
        _ => 152,
    }
}

/// Where the hands point: hour, minute, second, in turns from 12 o'clock.
fn hands(t: &SYSTEMTIME) -> [f32; 3] {
    let s = t.wSecond as f32 / 60.0;
    let m = (t.wMinute as f32 + s) / 60.0;
    [((t.wHour % 12) as f32 + m) / 12.0, m, s]
}

/// The premultiplied pixels of the dial, `d` wide.
fn dial(d: i32, now: &SYSTEMTIME, t: &Theme) -> Vec<u32> {
    let r = d as f32 / 2.0;
    let rgb = |c: COLORREF| [(c & 0xff) as f32, (c >> 8 & 0xff) as f32, (c >> 16 & 0xff) as f32];
    let dir = |turn: f32| (turn * std::f32::consts::TAU).sin_cos();
    // (from, to: distances from the center, half its thickness, direction, color)
    let mut lines: Vec<(f32, f32, f32, (f32, f32), [f32; 3])> = (0..12)
        .map(|i| {
            let big = i % 3 == 0;
            (r * if big { 0.78 } else { 0.84 }, r * 0.89, r * if big { 0.020 } else { 0.012 }, dir(i as f32 / 12.0), rgb(if big { t.text } else { t.dim }))
        })
        .collect();
    let [h, m, s] = hands(now);
    lines.push((0.0, r * 0.48, r * 0.042, dir(h), rgb(t.text)));
    lines.push((0.0, r * 0.72, r * 0.030, dir(m), rgb(t.text)));
    lines.push((-r * 0.16, r * 0.80, r * 0.013, dir(s), rgb(t.accent)));
    lines.push((0.0, 0.0, r * 0.060, (0.0, 1.0), rgb(t.accent)));
    let face = rgb(if t.dark { gfx::rgb(46, 46, 46) } else { gfx::rgb(255, 255, 255) });
    let rim = rgb(gfx::blend(t.dim, if t.dark { 0 } else { 0xff_ffff }, 0.55));
    let mut px = vec![0u32; (d * d) as usize];
    for (i, out) in px.iter_mut().enumerate() {
        let (x, y) = ((i as i32 % d) as f32 + 0.5 - r, r - (i as i32 / d) as f32 - 0.5);
        let from = (x * x + y * y).sqrt();
        let cover = (r - from).clamp(0.0, 1.0);
        if cover == 0.0 {
            continue;
        }
        let mut c = face;
        let mut over = |k: [f32; 3], a: f32| {
            if a > 0.0 {
                c = std::array::from_fn(|j| c[j] + (k[j] - c[j]) * a.min(1.0));
            }
        };
        over(rim, from - (r - (r * 0.025).max(1.0)) + 0.5);
        for &(a, b, half, (sin, cos), k) in &lines {
            let along = (x * sin + y * cos).clamp(a.min(b), b.max(a));
            let (dx, dy) = (x - along * sin, y - along * cos);
            over(k, half.max(0.5) - (dx * dx + dy * dy).sqrt() + 0.5);
        }
        let ch = |v: f32| (v * cover + 0.5) as u32;
        *out = ch(255.0) << 24 | ch(c[0]) << 16 | ch(c[1]) << 8 | ch(c[2]);
    }
    px
}

/// Draw it in the middle of `r`. The digits are in the format of Windows' long time.
pub fn draw(dc: HDC, r: &RECT, face: u8, now: &SYSTEMTIME, t: &Theme, dpi: u32) {
    let s = |v| gfx::sc(v, dpi);
    let d = if face == DIGITAL { 0 } else { (gfx::height(r) - s(16)).max(16) };
    let gap = if face == BOTH { s(22) } else { 0 };
    let text = if face == ANALOG { String::new() } else { fmt_clock_st(now, true) };
    let room = gfx::width(r) - s(32) - d - gap;
    // as big as fits: "10:48:42 p. m." is much wider than "22:48:42"
    let mut px = if face == BOTH { 34 } else { 46 };
    let mut font = gfx::mkfont(s(px), 300, "Segoe UI");
    while px > 14 && gfx::measure(dc, font, &text) > room {
        unsafe { DeleteObject(font) };
        px -= 2;
        font = gfx::mkfont(s(px), 300, "Segoe UI");
    }
    let w = gfx::measure(dc, font, &text);
    let x = (r.left + r.right - d - gap - w) / 2;
    if d > 0 {
        gfx::blend_pixels(dc, x, (r.top + r.bottom - d) / 2, d, d, &dial(d, now, t));
    }
    if !text.is_empty() {
        gfx::text(dc, &text, &gfx::rc(x + d + gap, r.top, r.right, r.bottom), t.text, font, DT_SINGLELINE | DT_VCENTER);
    }
    unsafe { DeleteObject(font) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_point_at_the_time() {
        let at = |h, m, s| hands(&SYSTEMTIME { wHour: h, wMinute: m, wSecond: s, ..Default::default() });
        assert_eq!(at(0, 0, 0), [0.0, 0.0, 0.0]);
        assert_eq!(at(15, 0, 30), [(3.0 + 0.5 / 60.0) / 12.0, 0.5 / 60.0, 0.5]);
        assert_eq!(at(18, 30, 0), [6.5 / 12.0, 0.5, 0.0]);
        // at a quarter past, the second hand (accent) lies to the right of the center
        let t = gfx::theme();
        let px = dial(101, &SYSTEMTIME { wHour: 6, wMinute: 45, wSecond: 15, ..Default::default() }, &t);
        let c = t.accent;
        let want = 0xff00_0000 | (c & 0xff) << 16 | (c & 0xff00) | (c >> 16 & 0xff);
        assert_eq!(px[50 * 101 + 70], want);
        assert_eq!(px[0], 0);
    }
}
