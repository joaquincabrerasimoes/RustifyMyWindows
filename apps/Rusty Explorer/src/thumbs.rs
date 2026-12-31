//! Thumbnails for the icon views. Pictures, videos and PDFs are read by us (thumbs/make.rs);
//! other files, and those we can't read, by whatever thumbnail handlers are installed on the
//! system (IShellItemImageFactory: Office handlers, video codec packs...), like Explorer. Both
//! happen in a helper process (thumbs/host.rs), which also keeps finished ones on the disk.
//! A small pool of background threads asks it, visible items first; results live in a bounded
//! LRU cache keyed by path + modification time + size + pixel size, and the window is notified
//! with a posted message so it can repaint just that cell.
//!
//! Large icon images (the 256px "jumbo" system image list, downscaled with a box
//! filter) are also produced here so the big views look sharp for every file.
use crate::gfx;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

pub mod host;
mod make;
#[cfg(test)]
mod check;

// ------------------------------------------------------------------ FFI (not in sys.rs)
#[repr(C)]
#[allow(dead_code)]
struct BITMAP {
    bm_type: i32,
    width: i32,
    height: i32,
    width_bytes: i32,
    planes: u16,
    bits_pixel: u16,
    bits: *mut c_void,
}
#[repr(C)]
#[allow(dead_code)]
struct ICONINFO {
    is_icon: BOOL,
    x_hotspot: u32,
    y_hotspot: u32,
    hbm_mask: HBITMAP,
    hbm_color: HBITMAP,
}
#[link(name = "gdi32")]
extern "system" {
    fn GetObjectW(h: HGDIOBJ, n: i32, out: *mut c_void) -> i32;
    fn GetDIBits(dc: HDC, bmp: HBITMAP, start: u32, lines: u32, bits: *mut c_void, bi: *mut BITMAPINFO, usage: u32) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn GetIconInfo(icon: HICON, info: *mut ICONINFO) -> BOOL;
}
#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

const IID_ISHELLITEMIMAGEFACTORY: GUID = guid(0xBCC18B79, 0xBA16, 0x442F, [0x80, 0xC4, 0x8A, 0x59, 0xC3, 0x0C, 0x46, 0x3B]);
const SIIGBF_BIGGERSIZEOK: u32 = 0x1;
const SIIGBF_THUMBNAILONLY: u32 = 0x8;

/// Cache budget for decoded thumbnails (premultiplied BGRA pixels).
const BUDGET: usize = 192 << 20;
const MAX_ENTRIES: usize = 8000;
/// The helper process ends after this long without requests.
const REST: std::time::Duration = std::time::Duration::from_secs(30);

// ------------------------------------------------------------------ images
/// A decoded image: top-down 32bpp BGRA, premultiplied alpha.
pub struct Thumb {
    pub w: i32,
    pub h: i32,
    px: Vec<u32>,
    alpha: bool,
}
impl Thumb {
    fn bytes(&self) -> usize {
        self.px.len() * 4 + 64
    }
    pub fn pixels(&self) -> &[u32] {
        &self.px
    }
    /// With every pixel's transparency written down, also when it has none.
    pub fn whole(mut self) -> Thumb {
        if !std::mem::replace(&mut self.alpha, true) {
            self.px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
        }
        self
    }
    /// Only the circle in its middle, with a smooth edge.
    pub fn round(mut self) -> Thumb {
        let (cx, cy, r) = (self.w as f32 / 2.0, self.h as f32 / 2.0, self.w.min(self.h) as f32 / 2.0);
        for (i, p) in self.px.iter_mut().enumerate() {
            let (x, y) = ((i as i32 % self.w) as f32 + 0.5, (i as i32 / self.w) as f32 + 0.5);
            let k = ((r - ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() + 0.5).clamp(0.0, 1.0) * 256.0) as u32;
            let v = if self.alpha { *p } else { *p | 0xFF00_0000 };
            // premultiplied: all four parts shrink the same
            *p = ((v >> 8 & 0xFF00FF) * k & 0xFF00FF00) | ((v & 0xFF00FF) * k >> 8 & 0xFF00FF);
        }
        self.alpha = true;
        self
    }
}
/// From premultiplied BGRA.
pub fn from_pixels(w: i32, h: i32, px: &[u8]) -> Thumb {
    Thumb { w, h, px: px.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect(), alpha: true }
}
/// The picture of an icon, which stays the caller's.
pub fn from_icon(icon: HICON) -> Option<Thumb> {
    let (w, h, px) = if icon != 0 { unsafe { icon_pixels(icon) } } else { None }?;
    Some(Thumb { w, h, px, alpha: true })
}

/// A picture file in memory (one of our own or Windows', not a user's: those are for the helper).
pub fn from_memory(file: &[u8], box_px: i32) -> Option<Thumb> {
    make::memory(file, box_px)
}

fn bmi(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
        bmiColors: [0],
    }
}

/// Read any HBITMAP as top-down 32bpp pixels.
unsafe fn read_bitmap(hb: HBITMAP) -> Option<(i32, i32, Vec<u32>)> {
    let mut bm: BITMAP = zeroed();
    if hb == 0 || GetObjectW(hb, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut BITMAP as *mut c_void) == 0 {
        return None;
    }
    let (w, h) = (bm.width, bm.height.abs());
    if w <= 0 || h <= 0 || w > 8192 || h > 8192 {
        return None;
    }
    let mut bi = bmi(w, h);
    let mut px = vec![0u32; (w * h) as usize];
    let dc = CreateCompatibleDC(0);
    let n = GetDIBits(dc, hb, 0, h as u32, px.as_mut_ptr() as *mut c_void, &mut bi, DIB_RGB_COLORS);
    DeleteDC(dc);
    if n == 0 {
        return None;
    }
    Some((w, h, px))
}

/// Make the alpha channel usable for AlphaBlend. Returns whether the image has
/// any transparency at all (opaque images are drawn without blending).
fn normalize_alpha(px: &mut [u32]) -> bool {
    let (mut all0, mut all255, mut straight) = (true, true, false);
    for &p in px.iter() {
        let a = p >> 24;
        if a != 0 {
            all0 = false;
        }
        if a != 255 {
            all255 = false;
        }
        if (p >> 16) & 255 > a || (p >> 8) & 255 > a || p & 255 > a {
            straight = true;
        }
    }
    if all0 || all255 {
        // No alpha information: the image is opaque.
        px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
        return false;
    }
    if straight {
        premultiply(px);
    }
    true
}
fn premultiply(px: &mut [u32]) {
    for p in px.iter_mut() {
        let a = *p >> 24;
        if a == 255 {
            continue;
        }
        let m = |c: u32| (c * a + 127) / 255;
        *p = (a << 24) | (m((*p >> 16) & 255) << 16) | (m((*p >> 8) & 255) << 8) | m(*p & 255);
    }
}

/// Box filter contributions of the source samples for every destination sample.
fn weights(s: usize, d: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = s as f64 / d as f64;
    (0..d)
        .map(|i| {
            let a = i as f64 * scale;
            let b = (a + scale).min(s as f64);
            let mut v = Vec::new();
            let mut j = a.floor() as usize;
            while (j as f64) < b && j < s {
                let wt = ((j + 1) as f64).min(b) - (j as f64).max(a);
                if wt > 1e-9 {
                    v.push((j, (wt / scale) as f32));
                }
                j += 1;
            }
            v
        })
        .collect()
}

/// Area averaging downscale of premultiplied pixels (sharp and alias free).
pub(crate) fn resample(src: &[u32], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u32> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let wx = weights(sw, dw);
    let wy = weights(sh, dh);
    let mut tmp = vec![0f32; sh * dw * 4];
    for y in 0..sh {
        let row = &src[y * sw..(y + 1) * sw];
        for (x, ws) in wx.iter().enumerate() {
            let mut acc = [0f32; 4];
            for &(i, wt) in ws {
                let p = row[i];
                acc[0] += (p & 255) as f32 * wt;
                acc[1] += ((p >> 8) & 255) as f32 * wt;
                acc[2] += ((p >> 16) & 255) as f32 * wt;
                acc[3] += (p >> 24) as f32 * wt;
            }
            let o = (y * dw + x) * 4;
            tmp[o..o + 4].copy_from_slice(&acc);
        }
    }
    let ch = |v: f32| (v + 0.5).clamp(0.0, 255.0) as u32;
    let mut out = vec![0u32; dw * dh];
    for (y, ws) in wy.iter().enumerate() {
        for x in 0..dw {
            let mut acc = [0f32; 4];
            for &(i, wt) in ws {
                let o = (i * dw + x) * 4;
                for c in 0..4 {
                    acc[c] += tmp[o + c] * wt;
                }
            }
            out[y * dw + x] = ch(acc[0]) | ch(acc[1]) << 8 | ch(acc[2]) << 16 | ch(acc[3]) << 24;
        }
    }
    out
}

/// Size of an image fitted inside a `box_px` square, preserving the aspect
/// ratio. Images are never enlarged.
pub(crate) fn fit(w: i32, h: i32, box_px: i32) -> (i32, i32) {
    if w <= box_px && h <= box_px {
        return (w.max(1), h.max(1));
    }
    let s = (box_px as f64 / w as f64).min(box_px as f64 / h as f64);
    (((w as f64 * s).round() as i32).max(1), ((h as f64 * s).round() as i32).max(1))
}

fn make_thumb(w: i32, h: i32, mut px: Vec<u32>, box_px: i32) -> Thumb {
    let alpha = normalize_alpha(&mut px);
    let (dw, dh) = fit(w, h, box_px);
    let px = if (dw, dh) != (w, h) { resample(&px, w as usize, h as usize, dw as usize, dh as usize) } else { px };
    Thumb { w: dw, h: dh, px, alpha }
}

/// Ask the installed thumbnail handlers for a thumbnail (blocking: worker threads only).
fn extract(path: &str, box_px: i32) -> Option<Thumb> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if SHCreateItemFromParsingName(wz(path).as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEMIMAGEFACTORY, &mut p) != 0 || p.is_null() {
            return None;
        }
        let f = Com(p);
        type GetImage = unsafe extern "system" fn(*mut c_void, SIZE, u32, *mut HBITMAP) -> HRESULT;
        let get: GetImage = f.f(3);
        let mut hb: HBITMAP = 0;
        let hr = get(f.0, SIZE { cx: box_px, cy: box_px }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK, &mut hb);
        if hr != 0 || hb == 0 {
            return None;
        }
        let r = read_bitmap(hb);
        DeleteObject(hb);
        let (w, h, px) = r?;
        Some(make_thumb(w, h, px, box_px))
    }
}

// ------------------------------------------------------------------ drawing
struct Scratch {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}
impl Scratch {
    unsafe fn ensure(&mut self, w: i32, h: i32) -> bool {
        if self.dc == 0 {
            self.dc = CreateCompatibleDC(0);
        }
        if self.bmp == 0 || w > self.w || h > self.h {
            if self.bmp != 0 {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                self.bmp = 0;
            }
            let (nw, nh) = (w.max(self.w), h.max(self.h));
            let bi = bmi(nw, nh);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(self.dc, &bi, DIB_RGB_COLORS, &mut bits, 0, 0);
            if bmp == 0 || bits.is_null() {
                self.w = 0;
                self.h = 0;
                return false;
            }
            self.bmp = bmp;
            self.bits = bits as *mut u32;
            self.old = SelectObject(self.dc, bmp);
            self.w = nw;
            self.h = nh;
        }
        true
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        unsafe {
            if self.bmp != 0 {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
            }
            if self.dc != 0 {
                DeleteDC(self.dc);
            }
        }
    }
}
thread_local! {
    static SCRATCH: RefCell<Scratch> = const { RefCell::new(Scratch { dc: 0, bmp: 0, old: 0, bits: std::ptr::null_mut(), w: 0, h: 0 }) };
}

/// Draw an image 1:1 with its top-left corner at (x, y).
pub fn draw(dc: HDC, t: &Thumb, x: i32, y: i32) {
    unsafe {
        if !t.alpha {
            let bi = bmi(t.w, t.h);
            StretchDIBits(dc, x, y, t.w, t.h, 0, 0, t.w, t.h, t.px.as_ptr() as *const c_void, &bi, DIB_RGB_COLORS, SRCCOPY);
            return;
        }
        if crate::gpu::on(dc) && crate::gpu::picture(dc, &[x, y, x + t.w, y + t.h], t.w, t.h, &t.px, false) {
            return;
        }
        SCRATCH.with(|s| {
            let mut s = s.borrow_mut();
            if !s.ensure(t.w, t.h) {
                return;
            }
            GdiFlush();
            let stride = s.w as usize;
            for row in 0..t.h as usize {
                let src = &t.px[row * t.w as usize..(row + 1) * t.w as usize];
                std::ptr::copy_nonoverlapping(src.as_ptr(), s.bits.add(row * stride), src.len());
            }
            AlphaBlend(dc, x, y, t.w, t.h, s.dc, 0, 0, t.w, t.h, BLENDFUNCTION { BlendOp: AC_SRC_OVER, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA });
        });
    }
}
/// Draw an image centred horizontally in `r` and aligned to its bottom edge.
pub fn draw_in(dc: HDC, t: &Thumb, r: &RECT, bottom: bool) {
    let x = r.left + (r.right - r.left - t.w) / 2;
    let y = if bottom { r.bottom - t.h } else { r.top + (r.bottom - r.top - t.h) / 2 };
    draw(dc, t, x, y);
}

// ------------------------------------------------------------------ big icons
fn jumbo() -> HIMAGELIST {
    static J: OnceLock<isize> = OnceLock::new();
    *J.get_or_init(|| unsafe {
        let mut p = std::ptr::null_mut();
        if SHGetImageList(SHIL_JUMBO, &crate::icons::IID_IIMAGELIST, &mut p) == 0 {
            p as isize
        } else {
            0
        }
    })
}

/// The pixels of an icon, premultiplied.
unsafe fn icon_pixels(hicon: HICON) -> Option<(i32, i32, Vec<u32>)> {
    let mut ii: ICONINFO = zeroed();
    let ok = GetIconInfo(hicon, &mut ii) != 0;
    if !ok {
        return None;
    }
    let color = read_bitmap(ii.hbm_color);
    let mask = if ii.hbm_mask != 0 { read_bitmap(ii.hbm_mask) } else { None };
    if ii.hbm_color != 0 {
        DeleteObject(ii.hbm_color);
    }
    if ii.hbm_mask != 0 {
        DeleteObject(ii.hbm_mask);
    }
    let (w, h, mut px) = color?;
    if px.iter().all(|p| p >> 24 == 0) {
        // Old style icon: transparency comes from the AND mask.
        let (mw, mh, m) = mask?;
        if mw != w || mh < h {
            return None;
        }
        for (p, &mp) in px.iter_mut().zip(m.iter()) {
            *p = if mp & 0xFF_FFFF != 0 { 0 } else { *p | 0xFF00_0000 };
        }
    } else {
        premultiply(&mut px);
    }
    Some((w, h, px))
}
/// Draw an icon at `px` pixels with smooth scaling: DrawIconEx skips pixels when it resizes.
pub fn draw_hicon(dc: HDC, icon: HICON, x: i32, y: i32, px: i32) {
    if icon == 0 || px <= 0 {
        return;
    }
    unsafe {
        let img = icon_pixels(icon).filter(|i| (i.0, i.1) != (px, px));
        let Some((w, h, src)) = img else {
            // already the right size, or black and white
            DrawIconEx(dc, x, y, icon, px, px, 0, 0, DI_NORMAL);
            return;
        };
        let (dw, dh) = if w == h { (px, px) } else { fit(w, h, px) };
        let out = resample(&src, w as usize, h as usize, dw as usize, dh as usize);
        gfx::blend_pixels(dc, x + (px - dw) / 2, y + (px - dh) / 2, dw, dh, &out);
    }
}

/// Only the shape of an icon, in one color.
pub fn draw_hicon_in(dc: HDC, icon: HICON, x: i32, y: i32, px: i32, c: COLORREF) {
    let Some((w, h, mut src)) = (unsafe { icon_pixels(icon) }).filter(|_| px > 0) else { return };
    let c = c as u32;
    for p in &mut src {
        let a = *p >> 24;
        let ch = |v: u32| ((v & 0xff) * a + 127) / 255;
        *p = a << 24 | ch(c) << 16 | ch(c >> 8) << 8 | ch(c >> 16);
    }
    let (dw, dh) = if w == h { (px, px) } else { fit(w, h, px) };
    if (dw, dh) != (w, h) {
        src = resample(&src, w as usize, h as usize, dw as usize, dh as usize);
    }
    gfx::blend_pixels(dc, x + (px - dw) / 2, y + (px - dh) / 2, dw, dh, &src);
}

unsafe fn render_icon(index: i32, box_px: i32) -> Option<Thumb> {
    if crate::appicons::is_packaged(index) {
        return from_icon(crate::appicons::packaged_icon(index, box_px));
    }
    let il = jumbo();
    if il == 0 || index < 0 {
        return None;
    }
    let hicon = ImageList_GetIcon(il, index, ILD_TRANSPARENT);
    if hicon == 0 {
        return None;
    }
    let px = icon_pixels(hicon);
    DestroyIcon(hicon);
    let (w, h, mut px) = px?;
    // Icons without a 256px image show up small in the top-left corner of the
    // jumbo list: crop them to their real size so they get centred.
    let (mut bw, mut bh) = (0usize, 0usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            if px[y * w as usize + x] >> 24 != 0 {
                bw = bw.max(x + 1);
                bh = bh.max(y + 1);
            }
        }
    }
    let (mut w, mut h) = (w, h);
    let used = bw.max(bh) as i32;
    if w >= 256 && used > 0 && used <= 128 {
        let side = [16, 20, 24, 32, 40, 48, 64, 96, 128].into_iter().find(|&s| s >= used).unwrap_or(128);
        let mut c = vec![0u32; (side * side) as usize];
        for y in 0..side as usize {
            c[y * side as usize..(y + 1) * side as usize].copy_from_slice(&px[y * w as usize..y * w as usize + side as usize]);
        }
        px = c;
        w = side;
        h = side;
    }
    let (dw, dh) = fit(w, h, box_px);
    let px = resample(&px, w as usize, h as usize, dw as usize, dh as usize);
    Some(Thumb { w: dw, h: dh, px, alpha: true })
}

/// A system image list icon rendered at up to `box_px` pixels (cached).
pub fn icon_image(index: i32, box_px: i32) -> Option<Arc<Thumb>> {
    static ICONS: OnceLock<Mutex<HashMap<(i32, i32), Option<Arc<Thumb>>>>> = OnceLock::new();
    let map = ICONS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(e) = map.lock().unwrap().get(&(index, box_px)) {
        return e.clone();
    }
    let t = unsafe { render_icon(index, box_px) }.map(Arc::new);
    let mut m = map.lock().unwrap();
    if m.len() > 2000 {
        m.clear();
    }
    m.insert((index, box_px), t.clone());
    t
}

// ------------------------------------------------------------------ which files
fn key_exists(root: HKEY, path: &str) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(path).as_ptr(), 0, KEY_READ, &mut k) == 0 {
            RegCloseKey(k);
            true
        } else {
            false
        }
    }
}
fn probe_ext(ext: &str) -> bool {
    if ext.is_empty() {
        return false;
    }
    if matches!(
        ext,
        "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "gif" | "bmp" | "dib" | "tif" | "tiff" | "ico" | "webp" | "heic" | "heif" | "avif" | "jxr" | "wdp" | "dng" | "mp4" | "m4v" | "mov" | "wmv" | "avi" | "mkv" | "webm" | "mpg" | "mpeg" | "m2ts" | "ts" | "3gp" | "jxl" | "pdf"
    ) {
        return true;
    }
    if matches!(ext, "exe" | "dll" | "lnk" | "url" | "sys" | "ini" | "txt" | "log" | "cpl" | "msc" | "bat" | "cmd") {
        return false;
    }
    const PROVIDERS: [&str; 2] = ["{E357FCCD-A995-4576-B01F-234630154E96}", "{BB2E617C-0920-11D1-9A0B-00C04FC2D6C1}"];
    let dot = format!(".{ext}");
    let mut classes = vec![dot.clone(), format!("SystemFileAssociations\\{dot}")];
    if let Some(p) = reg_get_string(HKEY_CLASSES_ROOT, &dot, "") {
        classes.push(p);
    }
    if let Some(p) = reg_get_string(HKEY_CURRENT_USER, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{dot}\\UserChoice"), "ProgId") {
        classes.push(p);
    }
    if let Some(p) = reg_get_string(HKEY_CLASSES_ROOT, &dot, "PerceivedType") {
        classes.push(format!("SystemFileAssociations\\{p}"));
    }
    classes.iter().filter(|c| !c.is_empty()).any(|c| PROVIDERS.iter().any(|id| key_exists(HKEY_CLASSES_ROOT, &format!("{c}\\ShellEx\\{id}"))))
}
/// Whether files with this (lower case) extension have a thumbnail handler.
pub fn ext_supported(ext: &str) -> bool {
    static EXTS: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let map = EXTS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&b) = map.lock().unwrap().get(ext) {
        return b;
    }
    let b = probe_ext(ext);
    map.lock().unwrap().insert(ext.to_string(), b);
    b
}
/// Whether a file is worth asking for a thumbnail.
pub fn eligible(path: &str, ext: &str, attrs: u32) -> bool {
    !crate::cloudfiles::online_only(attrs) && path.len() < 260 && ext_supported(ext)
}

// ------------------------------------------------------------------ cache + pool
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Key {
    path: String,
    mtime: u64,
    size: u64,
    px: i32,
}
impl Key {
    pub fn new(path: &str, mtime: u64, size: u64, px: i32) -> Key {
        Key { path: path.to_lowercase(), mtime, size, px }
    }
}
pub enum Look {
    Ready(Arc<Thumb>),
    Failed,
    Missing,
}
/// Posted (boxed) to the window when a requested thumbnail was produced.
pub struct Done {
    /// Lower case path of the file.
    pub path: String,
    pub ok: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Waiter {
    hwnd: HWND,
    msg: u32,
    tag: usize,
}
struct Job {
    key: Key,
    path: String,
    w: Waiter,
}
struct Entry {
    thumb: Option<Arc<Thumb>>,
    tick: u64,
}
#[derive(Default)]
struct State {
    cache: HashMap<Key, Entry>,
    bytes: usize,
    tick: u64,
    jobs: VecDeque<Job>,
    inflight: HashMap<Key, Vec<Waiter>>,
    started: bool,
}
struct Pool {
    st: Mutex<State>,
    cv: Condvar,
}
fn pool() -> &'static Pool {
    static P: OnceLock<Pool> = OnceLock::new();
    P.get_or_init(|| Pool { st: Mutex::new(State::default()), cv: Condvar::new() })
}
fn lock() -> std::sync::MutexGuard<'static, State> {
    pool().st.lock().unwrap_or_else(|e| e.into_inner())
}

/// Cached thumbnail state for a key (also marks it as recently used).
pub fn lookup(key: &Key) -> Look {
    let mut s = lock();
    s.tick += 1;
    let tick = s.tick;
    match s.cache.get_mut(key) {
        Some(e) => {
            e.tick = tick;
            match &e.thumb {
                Some(t) => Look::Ready(t.clone()),
                None => Look::Failed,
            }
        }
        None => Look::Missing,
    }
}

/// Replace the pending requests of `hwnd` with `list` (most important first).
/// Items no longer listed (scrolled away, other folder) are dropped; work in
/// flight is never duplicated.
pub fn want(hwnd: HWND, msg: u32, tag: usize, list: Vec<(Key, String)>) {
    let w = Waiter { hwnd, msg, tag };
    let mut s = lock();
    s.jobs.retain(|j| j.w.hwnd != hwnd);
    let mut added = 0;
    for (key, path) in list {
        if s.cache.contains_key(&key) {
            continue;
        }
        if let Some(ws) = s.inflight.get_mut(&key) {
            if !ws.contains(&w) {
                ws.push(w);
            }
            continue;
        }
        s.jobs.push_back(Job { key, path, w });
        added += 1;
    }
    if added > 0 && !s.started {
        s.started = true;
        for _ in 0..host::threads() {
            std::thread::Builder::new().name("thumbnails".into()).spawn(worker).ok();
        }
    }
    drop(s);
    if added > 0 {
        pool().cv.notify_all();
    }
}
/// Forget the pending requests of a window (navigation, close).
pub fn cancel(hwnd: HWND) {
    let mut s = lock();
    s.jobs.retain(|j| j.w.hwnd != hwnd);
}
/// Requests of a window still queued or being generated.
pub fn pending(hwnd: HWND) -> usize {
    let s = lock();
    s.jobs.iter().filter(|j| j.w.hwnd == hwnd).count() + s.inflight.values().filter(|ws| ws.iter().any(|w| w.hwnd == hwnd)).count()
}

fn evict(s: &mut State) {
    if s.bytes <= BUDGET && s.cache.len() <= MAX_ENTRIES {
        return;
    }
    let mut order: Vec<(u64, Key)> = s.cache.iter().map(|(k, e)| (e.tick, k.clone())).collect();
    order.sort_unstable_by_key(|(t, _)| *t);
    for (_, k) in order {
        if s.bytes <= BUDGET * 4 / 5 && s.cache.len() <= MAX_ENTRIES * 4 / 5 {
            break;
        }
        if let Some(e) = s.cache.remove(&k) {
            s.bytes -= e.thumb.as_ref().map_or(16, |t| t.bytes());
        }
    }
}

fn worker() {
    // for the thumbnails made here when the helper doesn't start
    unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let p = pool();
    loop {
        let job = {
            let mut s = lock();
            loop {
                if let Some(j) = s.jobs.pop_front() {
                    if s.cache.contains_key(&j.key) {
                        post_box(j.w.hwnd, j.w.msg, j.w.tag, Done { path: j.key.path.clone(), ok: true });
                        continue;
                    }
                    if let Some(ws) = s.inflight.get_mut(&j.key) {
                        if !ws.contains(&j.w) {
                            ws.push(j.w);
                        }
                        continue;
                    }
                    s.inflight.insert(j.key.clone(), vec![j.w]);
                    break j;
                }
                let (guard, t) = p.cv.wait_timeout(s, REST).unwrap_or_else(|e| e.into_inner());
                s = guard;
                if t.timed_out() && s.jobs.is_empty() && s.inflight.is_empty() {
                    host::rest();
                    s = p.cv.wait(s).unwrap_or_else(|e| e.into_inner());
                }
            }
        };
        let thumb = std::panic::catch_unwind(|| {
            // the desktop asks without knowing the attributes
            let online = crate::cloudfiles::online_only(crate::cloudfiles::attributes(&job.path));
            if online { None } else { host::get(&job.key, &job.path) }
        }).ok().flatten().map(Arc::new);
        let ok = thumb.is_some();
        let waiters = {
            let mut s = lock();
            let waiters = s.inflight.remove(&job.key).unwrap_or_default();
            s.bytes += thumb.as_ref().map_or(16, |t| t.bytes());
            s.tick += 1;
            let tick = s.tick;
            if let Some(old) = s.cache.insert(job.key.clone(), Entry { thumb, tick }) {
                s.bytes -= old.thumb.as_ref().map_or(16, |t| t.bytes());
            }
            evict(&mut s);
            waiters
        };
        for w in waiters {
            post_box(w.hwnd, w.msg, w.tag, Done { path: job.key.path.clone(), ok });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_aspect_and_never_enlarges() {
        assert_eq!(fit(1600, 1000, 96), (96, 60));
        assert_eq!(fit(1000, 1600, 96), (60, 96));
        assert_eq!(fit(40, 30, 96), (40, 30));
        assert_eq!(fit(5000, 10, 256), (256, 1));
    }

    #[test]
    fn resample_averages_areas() {
        // 4x2 -> 2x1: each output pixel averages a 2x2 block.
        let w = 0xFFFF_FFFFu32;
        let b = 0xFF00_0000u32;
        let src = [w, w, b, b, w, w, b, b];
        assert_eq!(resample(&src, 4, 2, 2, 1), vec![w, b]);
        // Half covered block averages to mid grey, alpha stays opaque.
        let src = [w, b, w, b];
        let out = resample(&src, 2, 2, 1, 1);
        assert_eq!(out[0] >> 24, 255);
        assert!(((out[0] & 255) as i32 - 128).abs() <= 1);
    }

    #[test]
    fn alpha_normalization() {
        // No alpha at all: opaque.
        let mut px = vec![0x0012_3456u32; 4];
        assert!(!normalize_alpha(&mut px));
        assert!(px.iter().all(|p| p >> 24 == 255));
        // Straight alpha gets premultiplied.
        let mut px = vec![0x80FF_FFFFu32, 0xFF00_0000];
        assert!(normalize_alpha(&mut px));
        assert_eq!(px[0], 0x8080_8080);
        // Already premultiplied stays as is.
        let mut px = vec![0x8040_4040u32, 0x0000_0000];
        assert!(normalize_alpha(&mut px));
        assert_eq!(px[0], 0x8040_4040);
    }
}