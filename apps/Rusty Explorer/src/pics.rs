//! Pictures other programs give for what we draw (panels of plugins, live notifications): read once,
//! away from the UI threads, and kept at each size and shape they are drawn in.
use crate::gfx;
use crate::sys::*;
use crate::thumbs;
use std::sync::{Arc, Mutex};

/// As text in a message; the picture itself is a few KB.
const MOST: usize = 2 << 20;
/// They are drawn small: no more than this of a side is kept.
const SIDE: i32 = 256;
/// From files, which may fill a panel.
const SIDE_FILE: i32 = 720;
const LARGEST_FILE: u64 = 64 << 20;
/// The files read last: path, size and time, picture.
static FILES: Mutex<Vec<(String, (u64, u64), Pic)>> = Mutex::new(vec![]);

type Made = (i32, i32, bool, Option<COLORREF>, Arc<Vec<u32>>);

struct Inner {
    w: i32,
    h: i32,
    /// Premultiplied.
    px: Vec<u32>,
    made: Mutex<Vec<Made>>,
}
#[derive(Clone)]
pub struct Pic(Arc<Inner>);
impl PartialEq for Pic {
    fn eq(&self, o: &Pic) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}
impl std::fmt::Debug for Pic {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Pic({}x{})", self.0.w, self.0.h)
    }
}

impl Pic {
    /// From a "data:image/png;base64," address, or "file:" with the path of a file. PNG or JPEG. Not on a UI thread.
    pub fn read(src: &str) -> Option<Pic> {
        if let Some(path) = src.strip_prefix("file:") {
            return Pic::file(path);
        }
        if src.is_empty() || src.len() > MOST {
            return None;
        }
        Pic::decode(&crate::richtext::data_uri(src)?, SIDE)
    }
    /// The same picture as before while the file doesn't change.
    fn file(path: &str) -> Option<Pic> {
        use std::os::windows::fs::MetadataExt;
        // (one that is only online would be downloaded)
        if !std::path::Path::new(path).is_absolute() || crate::cloudfiles::online_only(crate::cloudfiles::attributes(path)) {
            return None;
        }
        let m = std::fs::metadata(path).ok().filter(|m| m.is_file() && m.len() <= LARGEST_FILE)?;
        let stamp = (m.len(), m.last_write_time());
        let known = |l: &[(String, (u64, u64), Pic)]| l.iter().find(|f| f.0 == path && f.1 == stamp).map(|f| f.2.clone());
        if let Some(p) = known(&FILES.lock().unwrap_or_else(|e| e.into_inner())) {
            return Some(p);
        }
        let p = Pic::decode(&std::fs::read(path).ok()?, SIDE_FILE)?;
        let mut l = FILES.lock().unwrap_or_else(|e| e.into_inner());
        l.retain(|f| f.0 != path);
        if l.len() >= 12 {
            l.remove(0);
        }
        l.push((path.to_string(), stamp, p.clone()));
        Some(p)
    }
    fn decode(b: &[u8], side: i32) -> Option<Pic> {
        // (only the types Windows itself reads: other codecs may crash)
        if ![&b"\x89PNG"[..], b"\xFF\xD8\xFF"].iter().any(|m| b.starts_with(m)) {
            return None;
        }
        thread_local! {
            static COM: () = crate::util::com_init();
        }
        COM.with(|_| ());
        let t = thumbs::from_memory(b, side)?.whole();
        Some(Pic(Arc::new(Inner { w: t.w, h: t.h, px: t.pixels().to_vec(), made: Mutex::new(vec![]) })))
    }
    /// This picture behind another one that is a frame (the edge of a phone): it fills what the frame
    /// goes around, and nothing outside of it.
    pub fn framed(&self, frame: &Pic) -> Pic {
        let (p, f) = (&self.0, &frame.0);
        let (w, h) = (f.w as usize, f.h as usize);
        if w == 0 || h == 0 || p.w <= 0 || p.h <= 0 {
            return self.clone();
        }
        // as large as covers it, from the middle
        let k = (f.w as f32 / p.w as f32).max(f.h as f32 / p.h as f32);
        let (bw, bh) = (((p.w as f32 * k).ceil() as usize).max(w), ((p.h as f32 * k).ceil() as usize).max(h));
        let back = thumbs::resample(&p.px, p.w as usize, p.h as usize, bw, bh);
        let (x0, y0) = ((bw - w) / 2, (bh - h) / 2);
        // outside: what can be reached from the border without crossing the frame
        let mut outside = vec![false; w * h];
        let mut next: Vec<usize> = (0..w * h).filter(|i| i % w == 0 || i % w == w - 1 || *i < w || *i >= w * (h - 1)).collect();
        while let Some(i) = next.pop() {
            if outside[i] || f.px[i] >> 24 >= 250 {
                continue;
            }
            outside[i] = true;
            let (x, y) = (i % w, i / w);
            next.extend([(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)].into_iter().flatten());
        }
        let px = (0..w * h)
            .map(|i| {
                let over = f.px[i];
                if outside[i] {
                    return over;
                }
                let under = back[(y0 + i / w) * bw + x0 + i % w];
                let rest = 255 - (over >> 24);
                (0..4).fold(0, |v, n| v | ((over >> (n * 8) & 0xFF) + ((under >> (n * 8) & 0xFF) * rest + 127) / 255).min(255) << (n * 8))
            })
            .collect();
        Pic(Arc::new(Inner { w: f.w, h: f.h, px, made: Mutex::new(vec![]) }))
    }
    /// Draw it in the middle of `r`, as large as fits. `round`: a circle, for people. `tint`: what is gray
    /// in it gets this color, as a glyph has; what is colored stays.
    pub fn draw(&self, dc: HDC, r: &RECT, round: bool, tint: Option<COLORREF>) {
        let p = &self.0;
        let (rw, rh) = (gfx::width(r), gfx::height(r));
        if rw <= 0 || rh <= 0 || p.w <= 0 || p.h <= 0 {
            return;
        }
        let (w, h) = if round {
            (rw.min(rh), rw.min(rh))
        } else {
            let k = (rw as f32 / p.w as f32).min(rh as f32 / p.h as f32);
            (((p.w as f32 * k).round() as i32).clamp(1, rw), ((p.h as f32 * k).round() as i32).clamp(1, rh))
        };
        let mut made = p.made.lock().unwrap_or_else(|e| e.into_inner());
        let px = match made.iter().find(|m| (m.0, m.1, m.2, m.3) == (w, h, round, tint)) {
            Some(m) => m.4.clone(),
            None => {
                let px = Arc::new(self.make(w, h, round, tint));
                if made.len() >= 4 {
                    made.remove(0);
                }
                made.push((w, h, round, tint, px.clone()));
                px
            }
        };
        drop(made);
        gfx::blend_pixels(dc, r.left + (rw - w) / 2, r.top + (rh - h) / 2, w, h, &px);
    }
    /// A part of it filling `r`, from `at` (0..1 across and down). `whole`: the size all of it would have; what
    /// is left over at two of its sides, because it has another shape, isn't shown.
    pub fn draw_part(&self, dc: HDC, r: &RECT, whole: (i32, i32), at: (f32, f32)) {
        let p = &self.0;
        let (rw, rh) = (gfx::width(r), gfx::height(r));
        if rw <= 0 || rh <= 0 || p.w <= 0 || p.h <= 0 {
            return;
        }
        let (w, h) = (whole.0.max(rw), whole.1.max(rh));
        if w > 4096 || h > 4096 {
            return;
        }
        let mut made = p.made.lock().unwrap_or_else(|e| e.into_inner());
        let px = match made.iter().find(|m| (m.0, m.1, m.2, m.3) == (w, h, false, None)) {
            Some(m) => m.4.clone(),
            None => {
                let k = (w as f32 / p.w as f32).max(h as f32 / p.h as f32);
                let (sw, sh) = (((w as f32 / k) as i32).clamp(1, p.w), ((h as f32 / k) as i32).clamp(1, p.h));
                let (x0, y0) = ((p.w - sw) / 2, (p.h - sh) / 2);
                let src: Vec<u32> = (y0..y0 + sh).flat_map(|y| p.px[(y * p.w + x0) as usize..(y * p.w + x0 + sw) as usize].iter().copied()).collect();
                let px = Arc::new(thumbs::resample(&src, sw as usize, sh as usize, w as usize, h as usize));
                if made.len() >= 4 {
                    made.remove(0);
                }
                made.push((w, h, false, None, px.clone()));
                px
            }
        };
        drop(made);
        let (x, y) = (((at.0 * w as f32).round() as i32).clamp(0, (w - rw).max(0)), ((at.1 * h as f32).round() as i32).clamp(0, (h - rh).max(0)));
        let part: Vec<u32> = (y..y + rh).flat_map(|n| px[(n * w + x) as usize..(n * w + x + rw) as usize].iter().copied()).collect();
        gfx::blend_pixels(dc, r.left, r.top, rw, rh, &part);
    }
    fn make(&self, w: i32, h: i32, round: bool, tint: Option<COLORREF>) -> Vec<u32> {
        let p = &self.0;
        let mut px = if round && p.w != p.h {
            // the square in its middle
            let side = p.w.min(p.h);
            let (x0, y0) = ((p.w - side) / 2, (p.h - side) / 2);
            let cut: Vec<u32> = (0..side).flat_map(|y| (0..side).map(move |x| ((y0 + y) * p.w + x0 + x) as usize)).map(|i| p.px[i]).collect();
            thumbs::resample(&cut, side as usize, side as usize, w as usize, h as usize)
        } else {
            thumbs::resample(&p.px, p.w as usize, p.h as usize, w as usize, h as usize)
        };
        if let Some(c) = tint {
            // COLORREF is 0x00BBGGRR
            let c = [(c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF];
            for v in px.iter_mut() {
                let a = *v >> 24;
                let part = [*v & 0xFF, *v >> 8 & 0xFF, *v >> 16 & 0xFF];
                let (most, least) = (part.iter().max().unwrap_or(&0), part.iter().min().unwrap_or(&0));
                if (most - least) * 8 <= a {
                    *v = a << 24 | (c[2] * a / 255) << 16 | (c[1] * a / 255) << 8 | (c[0] * a / 255);
                }
            }
        }
        if round {
            let c = w as f32 / 2.0;
            for (i, v) in px.iter_mut().enumerate() {
                let (x, y) = ((i as i32 % w) as f32 + 0.5 - c, (i as i32 / w) as f32 + 0.5 - c);
                let k = ((c - x.hypot(y) + 0.5).clamp(0.0, 1.0) * 256.0) as u32;
                *v = ((*v >> 8 & 0xFF00FF) * k & 0xFF00FF00) | ((*v & 0xFF00FF) * k >> 8 & 0xFF00FF);
            }
        }
        px
    }
}
