//! Pictures in memory: 32-bit premultiplied BGRA, top-down, one u32 (0xAARRGGBB) per pixel, and
//! the drawing of any part of one at any size and angle.

use crate::com::Error;
use std::sync::Arc;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Pic {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

/// A buffer that reports a lack of memory instead of ending the app.
pub fn buffer(n: usize) -> Result<Vec<u32>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).map_err(|_| Error::new(tr!("There isn't enough memory for this picture.")))?;
    v.resize(n, 0);
    Ok(v)
}

pub fn bytes(px: &[u32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(px.as_ptr() as *const u8, px.len() * 4) }
}

pub fn bytes_mut(px: &mut [u32]) -> &mut [u8] {
    unsafe { std::slice::from_raw_parts_mut(px.as_mut_ptr() as *mut u8, px.len() * 4) }
}

impl Pic {
    pub fn new(w: u32, h: u32) -> Result<Pic, Error> {
        Ok(Pic { w, h, px: buffer(w as usize * h as usize)? })
    }

    /// Turn the picture the way its EXIF orientation (1 to 8) says.
    pub fn oriented(self, orientation: u8) -> Result<Pic, Error> {
        let (w, h) = (self.w as usize, self.h as usize);
        if !(2..=8).contains(&orientation) || w == 0 || h == 0 {
            return Ok(self);
        }
        let swap = orientation >= 5;
        let (ow, oh) = if swap { (h, w) } else { (w, h) };
        let mut out = Pic::new(ow as u32, oh as u32)?;
        rows(&mut out.px, ow, |y, row| {
            for (x, d) in row.iter_mut().enumerate() {
                let (sx, sy) = match orientation {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    _ => (w - 1 - y, x),
                };
                *d = self.px[sy * w + sx];
            }
        });
        Ok(out)
    }

    /// Half the size, each pixel the average of four.
    fn half(&self) -> Result<Pic, Error> {
        let (w, h) = (self.w as usize, self.h as usize);
        let (ow, oh) = ((w / 2).max(1), (h / 2).max(1));
        let mut out = Pic::new(ow as u32, oh as u32)?;
        rows(&mut out.px, ow, |y, row| {
            let a = &self.px[(y * 2).min(h - 1) * w..][..w];
            let b = &self.px[(y * 2 + 1).min(h - 1) * w..][..w];
            for (x, d) in row.iter_mut().enumerate() {
                let (l, r) = ((x * 2).min(w - 1), (x * 2 + 1).min(w - 1));
                let (mut rb, mut ag) = (0x0002_0002u32, 0x0002_0002u32);
                for p in [a[l], a[r], b[l], b[r]] {
                    rb += p & 0x00FF_00FF;
                    ag += p >> 8 & 0x00FF_00FF;
                }
                *d = rb >> 2 & 0x00FF_00FF | (ag >> 2 & 0x00FF_00FF) << 8;
            }
        });
        Ok(out)
    }

    /// The middle of the picture as a square of that side (for a picture decoded near that size).
    pub fn square(self, side: u32) -> Result<Pic, Error> {
        let mut out = Pic::new(side, side)?;
        let s = self.w.min(self.h) as f64 / side.max(1) as f64;
        let m = Matrix([s, 0.0, 0.0, s, (self.w as f64 - s * side as f64) / 2.0, (self.h as f64 - s * side as f64) / 2.0]);
        let full = (self.w, self.h);
        let mips = Mips::single(Arc::new(self), full);
        mips.draw(&m, side as usize, 0, &mut out.px, 0);
        Ok(out)
    }
}

/// Run a function over the rows of a buffer, on several threads when it is large.
pub fn rows(px: &mut [u32], w: usize, f: impl Fn(usize, &mut [u32]) + Sync) {
    if w == 0 || px.is_empty() {
        return;
    }
    let h = px.len() / w;
    let threads = if px.len() < 100_000 { 1 } else { std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) };
    let band = h.div_ceil(threads).max(1);
    if threads == 1 {
        for (y, row) in px.chunks_exact_mut(w).enumerate() {
            f(y, row);
        }
        return;
    }
    std::thread::scope(|s| {
        for (i, part) in px.chunks_mut(band * w).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (y, row) in part.chunks_exact_mut(w).enumerate() {
                    f(i * band + y, row);
                }
            });
        }
    });
}

/// x' = a*x + c*y + e, y' = b*x + d*y + f, stored as [a, b, c, d, e, f].
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const ONE: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    pub fn shift(x: f64, y: f64) -> Matrix {
        Matrix([1.0, 0.0, 0.0, 1.0, x, y])
    }
    #[cfg(test)]
    pub fn scale(x: f64, y: f64) -> Matrix {
        Matrix([x, 0.0, 0.0, y, 0.0, 0.0])
    }
    /// Clockwise on the screen (y goes down).
    pub fn turn(degrees: f64) -> Matrix {
        let (s, c) = degrees.to_radians().sin_cos();
        Matrix([c, s, -s, c, 0.0, 0.0])
    }
    /// First self, then `next`.
    pub fn then(&self, next: &Matrix) -> Matrix {
        let ([a, b, c, d, e, f], [a2, b2, c2, d2, e2, f2]) = (self.0, next.0);
        Matrix([a * a2 + b * c2, a * b2 + b * d2, c * a2 + d * c2, c * b2 + d * d2, e * a2 + f * c2 + e2, e * b2 + f * d2 + f2])
    }
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    pub fn inverse(&self) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if det.abs() < 1e-12 {
            return Matrix::ONE;
        }
        Matrix([d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det])
    }
    /// How many lengths of the target one length of the source makes.
    pub fn size(&self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        (a * d - b * c).abs().sqrt()
    }
    /// Turn by quarters a w x h picture, its top left staying at 0,0.
    pub fn quarters(turn: u8, w: f64, h: f64) -> Matrix {
        match turn % 4 {
            0 => Matrix::ONE,
            1 => Matrix([0.0, 1.0, -1.0, 0.0, h, 0.0]),
            2 => Matrix([-1.0, 0.0, 0.0, -1.0, w, h]),
            _ => Matrix([0.0, -1.0, 1.0, 0.0, 0.0, w]),
        }
    }
}

/// A picture with its half, quarter... sizes, to draw it small without flicker.
#[derive(Clone)]
pub struct Mips {
    /// The size of the picture in its file (turned upright); the largest level can be smaller.
    pub full: (u32, u32),
    pub levels: Vec<Arc<Pic>>,
}

impl Mips {
    pub fn new(pic: Pic, full: (u32, u32)) -> Result<Mips, Error> {
        let mut levels = vec![Arc::new(pic)];
        while let Some(last) = levels.last().filter(|p| p.w.max(p.h) > 256) {
            let half = last.half()?;
            levels.push(Arc::new(half));
        }
        Ok(Mips { full, levels })
    }

    /// Without the smaller sizes: for pictures drawn at about their size.
    pub fn single(pic: Arc<Pic>, full: (u32, u32)) -> Mips {
        Mips { full, levels: vec![pic] }
    }

    pub fn top(&self) -> &Arc<Pic> {
        &self.levels[0]
    }

    pub fn reduced(&self) -> bool {
        self.top().w < self.full.0
    }

    /// Fill rows of `out` (w pixels wide, its first row being row y0 of the view) with the picture
    /// over a background color; `m` takes a point of the view to a point of the full size picture.
    pub fn draw(&self, m: &Matrix, w: usize, y0: usize, out: &mut [u32], back: u32) {
        let s = self.sampler(m);
        rows(out, w, |y, row| {
            for (x, d) in row.iter_mut().enumerate() {
                let (sx, sy) = m.apply(x as f64 + 0.5, (y0 + y) as f64 + 0.5);
                *d = over(s.at(sx, sy), back);
            }
        });
    }

    pub fn sampler(&self, m: &Matrix) -> Sampler<'_> {
        let top = self.top();
        // file pixels per pixel of the view, then in pixels of the largest level
        let mut ratio = m.size() * top.w as f64 / self.full.0.max(1) as f64;
        let mut i = 0;
        while ratio >= 1.9 && i + 1 < self.levels.len() {
            ratio /= 2.0;
            i += 1;
        }
        let pic = &self.levels[i];
        Sampler { pic, kx: pic.w as f64 / self.full.0.max(1) as f64, ky: pic.h as f64 / self.full.1.max(1) as f64, nearest: ratio < 0.2 }
    }
}

pub struct Sampler<'a> {
    pic: &'a Pic,
    kx: f64,
    ky: f64,
    /// Zoomed in a lot: show the pixels as squares.
    nearest: bool,
}

impl Sampler<'_> {
    /// The color at a point of the full size picture; 0 (transparent) outside it.
    #[inline]
    pub fn at(&self, x: f64, y: f64) -> u32 {
        let (x, y) = (x * self.kx, y * self.ky);
        let (w, h) = (self.pic.w as i32, self.pic.h as i32);
        if !(x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64) {
            return 0;
        }
        let px = &self.pic.px;
        if self.nearest {
            return px[y as usize * w as usize + x as usize];
        }
        let (fx, fy) = ((x * 256.0) as i64 - 128, (y * 256.0) as i64 - 128);
        let (ix, iy) = ((fx >> 8) as i32, (fy >> 8) as i32);
        let (tx, ty) = ((fx & 255) as u32, (fy & 255) as u32);
        let (x0, x1) = (ix.max(0) as usize, (ix + 1).min(w - 1) as usize);
        let (y0, y1) = (iy.max(0) as usize * w as usize, (iy + 1).min(h - 1) as usize * w as usize);
        if tx | ty == 0 {
            return px[y0 + x0];
        }
        lerp(lerp(px[y0 + x0], px[y0 + x1], tx), lerp(px[y1 + x0], px[y1 + x1], tx), ty)
    }
}

/// Between two colors, t from 0 to 256.
#[inline]
pub fn lerp(a: u32, b: u32, t: u32) -> u32 {
    let u = 256 - t;
    let rb = ((a & 0x00FF_00FF) * u + (b & 0x00FF_00FF) * t + 0x0080_0080) >> 8 & 0x00FF_00FF;
    let ag = ((a >> 8 & 0x00FF_00FF) * u + (b >> 8 & 0x00FF_00FF) * t + 0x0080_0080) & 0xFF00_FF00;
    rb | ag
}

/// A premultiplied color over an opaque one.
#[inline]
pub fn over(p: u32, back: u32) -> u32 {
    let a = p >> 24;
    if a == 255 {
        return p;
    }
    if a == 0 {
        return back;
    }
    let k = 255 - a;
    let part = |s: u32| ((p >> s & 255) + ((back >> s & 255) * k + 127) / 255).min(255) << s;
    0xFF00_0000 | part(0) | part(8) | part(16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(w: u32, h: u32) -> Pic {
        Pic { w, h, px: (0..w * h).map(|i| 0xFF00_0000 | i).collect() }
    }

    #[test]
    fn exif_orientations() {
        // 0 1 2
        // 3 4 5
        let at = |o: u8| {
            let p = numbered(3, 2).oriented(o).unwrap();
            (p.w, p.h, p.px.iter().map(|c| c & 0xFFFFFF).collect::<Vec<_>>())
        };
        assert_eq!(at(1), (3, 2, vec![0, 1, 2, 3, 4, 5]));
        assert_eq!(at(2), (3, 2, vec![2, 1, 0, 5, 4, 3]));
        assert_eq!(at(3), (3, 2, vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(at(4), (3, 2, vec![3, 4, 5, 0, 1, 2]));
        assert_eq!(at(5), (2, 3, vec![0, 3, 1, 4, 2, 5]));
        // 6: the camera was held so that the picture has to be turned clockwise
        assert_eq!(at(6), (2, 3, vec![3, 0, 4, 1, 5, 2]));
        assert_eq!(at(7), (2, 3, vec![5, 2, 4, 1, 3, 0]));
        assert_eq!(at(8), (2, 3, vec![2, 5, 1, 4, 0, 3]));
    }

    #[test]
    fn quarter_turns_match_orientations() {
        let src = numbered(3, 2);
        for (turn, o) in [(0u8, 1u8), (1, 6), (2, 3), (3, 8)] {
            let want = src.clone().oriented(o).unwrap();
            let m = Matrix::quarters(turn, 3.0, 2.0).inverse();
            let mut out = vec![0; 6];
            Mips::new(src.clone(), (3, 2)).unwrap().draw(&m, want.w as usize, 0, &mut out, 0);
            assert_eq!(out, want.px, "turn {turn}");
        }
    }

    #[test]
    fn matrices() {
        let m = Matrix::shift(-5.0, 3.0).then(&Matrix::turn(30.0)).then(&Matrix::scale(2.0, 2.0));
        let (x, y) = m.apply(7.0, 9.0);
        let (x, y) = m.inverse().apply(x, y);
        assert!((x - 7.0).abs() < 1e-9 && (y - 9.0).abs() < 1e-9);
        assert!((m.size() - 2.0).abs() < 1e-9);
        let (x, y) = Matrix::turn(90.0).apply(1.0, 0.0);
        assert!(x.abs() < 1e-9 && (y - 1.0).abs() < 1e-9);
    }

    #[test]
    fn colors() {
        assert_eq!(over(0, 0xFF123456), 0xFF123456);
        assert_eq!(over(0xFF010203, 0xFF123456), 0xFF010203);
        assert_eq!(over(0x80800000, 0xFFFFFFFF), 0xFFFF7F7F);
        assert_eq!(lerp(0xFF000000, 0xFFFFFFFF, 128), 0xFF808080);
        assert_eq!(lerp(0xFFFFFFFF, 0xFFFFFFFF, 77), 0xFFFFFFFF);
    }

    #[test]
    fn small_and_odd_sizes() {
        for (w, h) in [(1, 1), (1, 3000), (3000, 1), (257, 3), (1023, 511)] {
            let m = Mips::new(Pic { w, h, px: vec![0xFFFFFFFF; (w * h) as usize] }, (w, h)).unwrap();
            assert!(m.levels.iter().all(|l| l.px.iter().all(|&p| p == 0xFFFFFFFF)));
            let mut out = vec![0; 100];
            m.draw(&Matrix::scale(w as f64 / 10.0, h as f64 / 10.0), 10, 0, &mut out, 0);
            assert!(out.iter().all(|&p| p == 0xFFFFFFFF), "{w}x{h}");
            assert_eq!(m.top().as_ref().clone().square(16).unwrap().px.len(), 256);
        }
    }
}
