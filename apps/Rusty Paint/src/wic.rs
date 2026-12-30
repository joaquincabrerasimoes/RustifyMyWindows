//! Reading and writing pictures with the Windows Imaging Component, called through its vtables
//! (indexes, ids and constants from wincodec.h of the Windows SDK 10.0.26100).

use crate::gui::{wz, HRESULT};
use crate::ops::{turn, Turn};
use crate::pix::*;
use crate::win::{Com, ComThread, Guid};
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CreateStreamOnHGlobal(h: isize, delete: i32, out: *mut *mut c_void) -> HRESULT;
    fn PropVariantClear(p: *mut c_void) -> HRESULT;
}

const CLSID_FACTORY: Guid = Guid(0xCACAF262, 0x9370, 0x4615, [0xA1, 0x3B, 0x9F, 0x55, 0x39, 0xDA, 0x4C, 0x0A]);
const IID_FACTORY: Guid = Guid(0xEC5EC8A9, 0xC395, 0x4314, [0x9C, 0x77, 0x54, 0xD7, 0xA9, 0x35, 0xFF, 0x70]);
const IID_PIXEL_FORMAT_INFO: Guid = Guid(0xE8EDA601, 0x3D48, 0x431A, [0xAB, 0x44, 0x69, 0x05, 0x9B, 0xE8, 0x8B, 0xBE]);
const fn pixel(last: u8) -> Guid {
    Guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, last])
}
const INDEXED8: Guid = pixel(0x04);
const BGR24: Guid = pixel(0x0C);
const BGRA32: Guid = pixel(0x0F);

pub const BMP: Guid = Guid(0x0AF1D87E, 0xFCFE, 0x4188, [0xBD, 0xEB, 0xA7, 0x90, 0x64, 0x71, 0xCB, 0xE3]);
pub const PNG: Guid = Guid(0x1B7CFAF4, 0x713F, 0x473C, [0xBB, 0xCD, 0x61, 0x37, 0x42, 0x5F, 0xAE, 0xAF]);
pub const ICO: Guid = Guid(0xA3A860C4, 0x338F, 0x4C17, [0x91, 0x9A, 0xFB, 0xA4, 0xB5, 0x62, 0x8F, 0x21]);
pub const JPEG: Guid = Guid(0x19E4A5AA, 0x5662, 0x4FC5, [0xA0, 0xC0, 0x17, 0x58, 0x02, 0x8E, 0x10, 0x57]);
pub const TIFF: Guid = Guid(0x163BCC30, 0xE2E9, 0x4F0B, [0x96, 0x1D, 0xA3, 0xE9, 0xFD, 0xB7, 0x88, 0xA3]);
pub const GIF: Guid = Guid(0x1F8A5601, 0x7D4D, 0x4CBD, [0x9C, 0x82, 0x1B, 0xC8, 0xD4, 0xEE, 0xB9, 0xA5]);
const HEIF: Guid = Guid(0xE1E62521, 0x6787, 0x405B, [0xA3, 0x39, 0x50, 0x07, 0x15, 0xB5, 0x76, 0x3F]);

type P = *mut c_void;
type Out = *mut *mut c_void;
type Get1 = unsafe extern "system" fn(P, Out) -> HRESULT;
type GetU = unsafe extern "system" fn(P, *mut u32) -> HRESULT;
type GetGuid = unsafe extern "system" fn(P, *mut Guid) -> HRESULT;
type GetSize = unsafe extern "system" fn(P, *mut u32, *mut u32) -> HRESULT;
type GetDpi = unsafe extern "system" fn(P, *mut f64, *mut f64) -> HRESULT;
type CopyPixels = unsafe extern "system" fn(P, *const [i32; 4], u32, u32, *mut u8) -> HRESULT;

const NO_CODEC: HRESULT = 0x8898_2F50u32 as i32;

/// Start of the remark about a file that was cut short.
pub const CUT: &str = "the end of the file is missing";

pub enum Source<'a> {
    File(&'a Path),
    Memory(&'a [u8]),
}

pub struct Decoded {
    pub px: Bitmap,
    pub dpi: (f64, f64),
    /// What the picture in memory doesn't keep of the file.
    pub lost: Vec<String>,
}

fn factory() -> Result<Com, String> {
    Com::create(&CLSID_FACTORY, &IID_FACTORY).map_err(|e| tf!("This Windows doesn't have its picture component, WIC (0x{0}).", format!("{:08X}", e as u32)))
}

/// Why a picture couldn't be read, from its first bytes and the error.
fn why(src: &Source, hr: HRESULT) -> String {
    use std::io::Read;
    let mut head = [0u8; 16];
    match src {
        Source::File(p) => {
            if let Ok(mut f) = std::fs::File::open(p) {
                let _ = f.read(&mut head);
            }
        }
        Source::Memory(m) => head[..m.len().min(16)].copy_from_slice(&m[..m.len().min(16)]),
    }
    let codec = |name: &str, app: &str| tf!("This is a {0} picture, and this Windows can't read it: its codec is missing. The Microsoft Store has it ({1}).", name, app);
    match (&head[..4], &head[4..12], &head[8..12]) {
        (b"RIFF", _, b"WEBP") if hr == NO_CODEC => return codec("WebP", tr!("Webp Image Extensions")),
        (_, b"ftypavif" | b"ftypavis", _) => return codec("AVIF", tr!("AV1 Video Extension")),
        (_, b"ftypheic" | b"ftypheix" | b"ftypmif1" | b"ftypheim" | b"ftyphevc", _) => return codec("HEIC", tr!("HEIF Image Extensions, and HEVC Video Extensions")),
        ([0xFF, 0x0A, ..], _, _) | ([0, 0, 0, 0x0C], b"JXL \r\n\x87\n", _) if hr == NO_CODEC => return codec(tr!("JPEG XL"), tr!("JPEG XL Image Extension")),
        _ => {}
    }
    match hr as u32 {
        0x8898_2F50 | 0x8898_2F07 => tr!("This isn't a picture Windows can read. The file may be damaged, or its codec missing.").into(),
        0x8007_000E => tr!("There isn't enough memory for this picture.").into(),
        e => tf!("The picture is damaged or incomplete (0x{0}).", format!("{:08X}", e)),
    }
}

/// The frame's colour profile, when it says something other than sRGB: (profile, is it CMYK).
unsafe fn profile(f: &Com, frame: &Com) -> Option<(Com, bool)> {
    let get = frame.f::<unsafe extern "system" fn(P, u32, *mut P, *mut u32) -> HRESULT>(9);
    let mut n = 0;
    if get(frame.0, 0, null_mut(), &mut n) < 0 || n == 0 {
        return None;
    }
    let list: Vec<Com> = (0..n.min(4)).filter_map(|_| Com::from(|p| f.f::<Get1>(15)(f.0, p)).ok()).collect();
    let mut ptrs: Vec<P> = list.iter().map(|c| c.0).collect();
    if get(frame.0, ptrs.len() as u32, ptrs.as_mut_ptr(), &mut n) < 0 {
        return None;
    }
    for c in list {
        let mut ty = 0;
        c.f::<GetU>(6)(c.0, &mut ty);
        if ty == 1 {
            let mut len = 0;
            let bytes = c.f::<unsafe extern "system" fn(P, u32, *mut u8, *mut u32) -> HRESULT>(7);
            bytes(c.0, 0, null_mut(), &mut len);
            if !(128..=16 << 20).contains(&len) {
                return None;
            }
            let mut b = vec![0u8; len as usize];
            if bytes(c.0, len, b.as_mut_ptr(), &mut len) < 0 {
                return None;
            }
            let srgb = b.windows(4).any(|w| w == b"sRGB") || b.windows(8).any(|w| w == b"\0s\0R\0G\0B");
            return match &b[16..20] {
                b"RGB " if !srgb => Some((c, false)),
                b"CMYK" => Some((c, true)),
                _ => None,
            };
        }
        if ty == 2 {
            let mut v = 0;
            c.f::<GetU>(8)(c.0, &mut v);
            // 1 is sRGB, 2 Adobe RGB
            if v == 2 {
                return Some((c, false));
            }
        }
    }
    None
}

/// The EXIF orientation, 1..=8.
unsafe fn orientation(frame: &Com) -> u16 {
    let Ok(q) = Com::from(|p| frame.f::<Get1>(8)(frame.0, p)) else { return 1 };
    let get = q.f::<unsafe extern "system" fn(P, *const u16, *mut u64) -> HRESULT>(5);
    for name in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}", "System.Photo.Orientation"] {
        let mut v = [0u64; 3]; // PROPVARIANT
        let ok = get(q.0, wz(name).as_ptr(), v.as_mut_ptr()) >= 0;
        let (ty, val) = (v[0] as u16, v[1] as u16);
        PropVariantClear(v.as_mut_ptr() as P);
        // VT_UI2
        if ok && ty == 18 && (1..=8).contains(&val) {
            return val;
        }
    }
    1
}
/// Has the file a block of camera information?
unsafe fn has_exif(frame: &Com) -> bool {
    let Ok(q) = Com::from(|p| frame.f::<Get1>(8)(frame.0, p)) else { return false };
    let mut v = [0u64; 3];
    let ok = q.f::<unsafe extern "system" fn(P, *const u16, *mut u64) -> HRESULT>(5)(q.0, wz("/app1").as_ptr(), v.as_mut_ptr()) >= 0;
    PropVariantClear(v.as_mut_ptr() as P);
    ok
}

/// Has a JPEG its end mark? The decoder shows what there is without complaining.
fn jpeg_ends(p: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let tail = || {
        let mut f = std::fs::File::open(p)?;
        let n = f.metadata()?.len();
        f.seek(SeekFrom::Start(n.saturating_sub(1 << 16)))?;
        let mut v = Vec::new();
        f.read_to_end(&mut v).map(|_| v)
    };
    tail().map_or(true, |v| v.windows(2).any(|w| w == [0xFF, 0xD9]))
}

pub fn decode(src: &Source) -> Result<Decoded, String> {
    let _com = ComThread::multi();
    let f = factory()?;
    let e = |hr: HRESULT| why(src, hr);
    unsafe {
        // read on demand; the memory outlives the decoder
        let mut _stream = None;
        let dec = match src {
            Source::File(p) => {
                let name: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).chain([0]).collect();
                Com::from(|o| f.f::<unsafe extern "system" fn(P, *const u16, *const Guid, u32, u32, Out) -> HRESULT>(3)(f.0, name.as_ptr(), null(), 0x8000_0000, 0, o)).map_err(e)?
            }
            Source::Memory(m) => {
                let s = Com::from(|o| f.f::<Get1>(14)(f.0, o)).map_err(e)?;
                let hr = s.f::<unsafe extern "system" fn(P, *const u8, u32) -> HRESULT>(16)(s.0, m.as_ptr(), u32::try_from(m.len()).map_err(|_| tr!("The file is too large."))?);
                if hr < 0 {
                    return Err(e(hr));
                }
                let d = Com::from(|o| f.f::<unsafe extern "system" fn(P, P, *const Guid, u32, Out) -> HRESULT>(4)(f.0, s.0, null(), 0, o)).map_err(e)?;
                _stream = Some(s);
                d
            }
        };
        let mut container = Guid(0, 0, 0, [0; 8]);
        dec.f::<GetGuid>(5)(dec.0, &mut container);
        let mut n = 0;
        dec.f::<GetU>(12)(dec.0, &mut n);
        let frame = |i: u32| Com::from(|o| dec.f::<unsafe extern "system" fn(P, u32, Out) -> HRESULT>(13)(dec.0, i, o));
        let size = |c: &Com| {
            let (mut w, mut h) = (0, 0);
            c.f::<GetSize>(3)(c.0, &mut w, &mut h);
            (w, h)
        };
        let mut fr = frame(0).map_err(e)?;
        let mut lost = Vec::new();
        if n > 1 {
            if container == ICO {
                // the largest picture of the icon
                for i in 1..n.min(256) {
                    if let Ok(o) = frame(i) {
                        // equal sizes: the later one has more colours
                        if size(&o).0 >= size(&fr).0 {
                            fr = o;
                        }
                    }
                }
                lost.push(tf!("only the largest of the icon's {0} pictures is open", n));
            } else {
                lost.push(if container == GIF { tf!("only the first of its {0} frames is open", n) } else { tf!("only the first of its {0} pages is open", n) });
            }
        }
        let (w, h) = size(&fr);
        crate::files::check_size(w as i64, h as i64)?;
        let mut fmt = BGRA32;
        fr.f::<GetGuid>(4)(fr.0, &mut fmt);
        if deep(&f, &fmt) {
            lost.push(tr!("its colors are read with 8 bits per channel").into());
        }
        let conv = Com::from(|o| f.f::<Get1>(10)(f.0, o)).map_err(e)?;
        let hr = conv.f::<unsafe extern "system" fn(P, P, *const Guid, u32, P, f64, u32) -> HRESULT>(8)(conv.0, fr.0, &BGRA32, 0, null_mut(), 0.0, 0);
        if hr < 0 {
            return Err(e(hr));
        }
        // colours to sRGB, when the file has another profile
        let mut color = profile(&f, &fr).and_then(|(from, cmyk)| {
            let to = Com::from(|o| f.f::<Get1>(15)(f.0, o)).ok()?;
            to.f::<unsafe extern "system" fn(P, u32) -> HRESULT>(5)(to.0, 1);
            let t = Com::from(|o| f.f::<Get1>(16)(f.0, o)).ok()?;
            let input = if cmyk { fr.0 } else { conv.0 };
            let hr = t.f::<unsafe extern "system" fn(P, P, P, P, *const Guid) -> HRESULT>(8)(t.0, input, from.0, to.0, &BGRA32);
            (hr >= 0).then_some((t, from, to, cmyk))
        });

        // a band of tiles at a time: nothing holds the whole picture twice
        let mut px = Bitmap::new(w as i32, h as i32, CLEAR);
        let mut tiles = Vec::with_capacity(px.tiles.len());
        let mut band = vec![CLEAR; w as usize * TILE as usize];
        let mut tinted = if color.is_some() { band.clone() } else { Vec::new() };
        for y in (0..h as i32).step_by(TILE as usize) {
            let rows = TILE.min(h as i32 - y);
            let rc = [0, y, w as i32, rows];
            let len = w as usize * rows as usize * 4;
            let hr = conv.f::<CopyPixels>(7)(conv.0, &rc, w * 4, len as u32, band.as_mut_ptr() as *mut u8);
            if hr < 0 {
                return Err(e(hr));
            }
            if let Some((t, .., cmyk)) = &color {
                if t.f::<CopyPixels>(7)(t.0, &rc, w * 4, len as u32, tinted.as_mut_ptr() as *mut u8) >= 0 {
                    for (p, c) in band.iter_mut().zip(&tinted) {
                        *p = [c[0], c[1], c[2], if *cmyk { 255 } else { p[3] }];
                    }
                } else if y == 0 {
                    color = None;
                }
            }
            let cols = px.cols as usize;
            tiles.extend(parallel(cols, |i| {
                let mut t = Box::new([CLEAR; (TILE * TILE) as usize]);
                let x = i * TILE as usize;
                let n = (w as usize - x).min(TILE as usize);
                for r in 0..rows as usize {
                    t[r * TILE as usize..][..n].copy_from_slice(&band[r * w as usize + x..][..n]);
                }
                if t.iter().all(|p| *p == CLEAR) { blank().clone() } else { std::sync::Arc::from(t) }
            }));
        }
        px.tiles = std::sync::Arc::new(tiles);

        let mut dpi = (96.0, 96.0);
        fr.f::<GetDpi>(5)(fr.0, &mut dpi.0, &mut dpi.1);
        if !(1.0..=100_000.0).contains(&dpi.0) || !(1.0..=100_000.0).contains(&dpi.1) {
            dpi = (96.0, 96.0);
        }
        if container == JPEG && has_exif(&fr) {
            lost.push(tr!("the photo's camera information (date, place, camera) isn't kept").into());
        }
        if let (true, Source::File(p)) = (container == JPEG, src) {
            if !jpeg_ends(p) {
                lost.push(tf!("{0}, so part of the photo may be grey", CUT));
            }
        }
        // the HEIF codec turns the picture itself
        let o = if container == HEIF { 1 } else { orientation(&fr) };
        let steps: &[Turn] = match o {
            2 => &[Turn::FlipH],
            3 => &[Turn::Half],
            4 => &[Turn::FlipV],
            5 => &[Turn::Right, Turn::FlipH],
            6 => &[Turn::Right],
            7 => &[Turn::Left, Turn::FlipH],
            8 => &[Turn::Left],
            _ => &[],
        };
        for t in steps {
            px = turn(&px, *t);
        }
        if o >= 5 {
            dpi = (dpi.1, dpi.0);
        }
        Ok(Decoded { px, dpi, lost })
    }
}

/// More than 8 bits per channel?
unsafe fn deep(f: &Com, fmt: &Guid) -> bool {
    let Ok(info) = Com::from(|o| f.f::<unsafe extern "system" fn(P, *const Guid, Out) -> HRESULT>(6)(f.0, fmt, o)) else { return false };
    // IUnknown::QueryInterface
    let Ok(info) = Com::from(|o| info.f::<unsafe extern "system" fn(P, *const Guid, Out) -> HRESULT>(0)(info.0, &IID_PIXEL_FORMAT_INFO, o)) else { return false };
    let (mut bits, mut n) = (0, 0);
    info.f::<GetU>(13)(info.0, &mut bits);
    info.f::<GetU>(14)(info.0, &mut n);
    n > 0 && bits / n > 8
}

#[repr(C)]
struct PropBag {
    ty: u32,
    vt: u16,
    cf: u16,
    hint: u32,
    name: *const u16,
    clsid: Guid,
}

/// Write a picture. With `alpha` false it must have no transparent pixels.
pub fn encode(px: &Bitmap, dpi: (f64, f64), format: &Guid, quality: f32, alpha: bool, to: Option<&Path>) -> Result<Vec<u8>, String> {
    let _com = ComThread::multi();
    let f = factory()?;
    let check = |hr: HRESULT| match hr as u32 {
        0x8007_0070 => Err(tr!("The disk is full.").to_string()),
        0x8007_000E => Err(tr!("There isn't enough memory to write the picture.").to_string()),
        e if hr < 0 => Err(tf!("Windows couldn't write the picture (0x{0}).", format!("{:08X}", e))),
        _ => Ok(()),
    };
    let make = |r: Result<Com, HRESULT>| r.map_err(|e| check(e).err().unwrap_or_default());
    unsafe {
        let stream = match to {
            Some(p) => {
                let s = make(Com::from(|o| f.f::<Get1>(14)(f.0, o)))?;
                let name: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(p.as_os_str()).chain([0]).collect();
                check(s.f::<unsafe extern "system" fn(P, *const u16, u32) -> HRESULT>(15)(s.0, name.as_ptr(), 0x4000_0000))?;
                s
            }
            None => make(Com::from(|o| CreateStreamOnHGlobal(0, 1, o)))?,
        };
        let enc = make(Com::from(|o| f.f::<unsafe extern "system" fn(P, *const Guid, *const Guid, Out) -> HRESULT>(8)(f.0, format, null(), o)))?;
        check(enc.f::<unsafe extern "system" fn(P, P, u32) -> HRESULT>(3)(enc.0, stream.0, 2))?;
        let mut bag = null_mut();
        let frame = make(Com::from(|o| enc.f::<unsafe extern "system" fn(P, Out, Out) -> HRESULT>(10)(enc.0, o, &mut bag)))?;
        let bag = (!bag.is_null()).then(|| Com(bag));
        if let Some(b) = bag.as_ref().filter(|_| *format == JPEG) {
            let write = b.f::<unsafe extern "system" fn(P, u32, *const PropBag, *const [u64; 3]) -> HRESULT>(4);
            let set = |name: &str, vt: u16, v: u64| {
                let name = wz(name);
                let p = PropBag { ty: 0, vt, cf: 0, hint: 0, name: name.as_ptr(), clsid: Guid(0, 0, 0, [0; 8]) };
                write(b.0, 1, &p, &[vt as u64, v, 0])
            };
            check(set("ImageQuality", 4, quality.to_bits() as u64))?; // VT_R4
            check(set("JpegYCrCbSubsampling", 17, 3))?; // VT_UI1, full colour resolution
        }
        check(frame.f::<unsafe extern "system" fn(P, P) -> HRESULT>(3)(frame.0, bag.as_ref().map_or(null_mut(), |b| b.0)))?;
        check(frame.f::<unsafe extern "system" fn(P, u32, u32) -> HRESULT>(4)(frame.0, px.w as u32, px.h as u32))?;
        check(frame.f::<unsafe extern "system" fn(P, f64, f64) -> HRESULT>(5)(frame.0, dpi.0, dpi.1))?;
        let want = if *format == GIF { INDEXED8 } else if alpha { BGRA32 } else { BGR24 };
        let mut got = want;
        check(frame.f::<GetGuid>(6)(frame.0, &mut got))?;
        if got != want {
            return Err(tr!("Windows can't write this kind of picture in that format.").into());
        }
        let w = px.w as usize;
        if *format == GIF {
            // needs the whole picture, to choose the 256 colours
            let mut all = vec![CLEAR; w * px.h as usize];
            for (y, r) in all.chunks_exact_mut(w).enumerate() {
                px.row(y as i32, r);
                // a pixel is either there or not
                r.iter_mut().for_each(|p| *p = if p[3] < 128 { CLEAR } else { [p[0], p[1], p[2], 255] });
            }
            let len = u32::try_from(all.len() * 4).map_err(|_| tr!("The picture is too large for a GIF."))?;
            let bmp = make(Com::from(|o| f.f::<unsafe extern "system" fn(P, u32, u32, *const Guid, u32, u32, *const Px, Out) -> HRESULT>(20)(f.0, px.w as u32, px.h as u32, &BGRA32, w as u32 * 4, len, all.as_ptr(), o)))?;
            drop(all); // copied
            let pal = make(Com::from(|o| f.f::<Get1>(9)(f.0, o)))?;
            check(pal.f::<unsafe extern "system" fn(P, P, u32, i32) -> HRESULT>(5)(pal.0, bmp.0, 256, alpha as i32))?;
            let conv = make(Com::from(|o| f.f::<Get1>(10)(f.0, o)))?;
            check(conv.f::<unsafe extern "system" fn(P, P, *const Guid, u32, P, f64, u32) -> HRESULT>(8)(conv.0, bmp.0, &INDEXED8, 8, pal.0, 50.0, 0))?;
            check(frame.f::<unsafe extern "system" fn(P, P) -> HRESULT>(8)(frame.0, pal.0))?;
            check(frame.f::<unsafe extern "system" fn(P, P, *const [i32; 4]) -> HRESULT>(11)(frame.0, conv.0, null()))?;
        } else {
            let bpp = if alpha { 4 } else { 3 };
            let stride = (w * bpp).next_multiple_of(4);
            let write = frame.f::<unsafe extern "system" fn(P, u32, u32, u32, *const u8) -> HRESULT>(10);
            let mut line = vec![CLEAR; w];
            let mut band = vec![0u8; stride * TILE as usize];
            for y0 in (0..px.h).step_by(TILE as usize) {
                let rows = TILE.min(px.h - y0) as usize;
                for (r, out) in band.chunks_exact_mut(stride).take(rows).enumerate() {
                    px.row(y0 + r as i32, &mut line);
                    for (o, p) in out.chunks_exact_mut(bpp).zip(&line) {
                        o.copy_from_slice(&p[..bpp]);
                    }
                }
                check(write(frame.0, rows as u32, stride as u32, (stride * rows) as u32, band.as_ptr()))?;
            }
        }
        check(frame.f::<unsafe extern "system" fn(P) -> HRESULT>(12)(frame.0))?;
        check(enc.f::<unsafe extern "system" fn(P) -> HRESULT>(11)(enc.0))?;
        if to.is_some() {
            return Ok(Vec::new());
        }
        // STATSTG: the size is at byte 16 of 80
        let mut st = [0u64; 10];
        check(stream.f::<unsafe extern "system" fn(P, *mut u64, u32) -> HRESULT>(12)(stream.0, st.as_mut_ptr(), 1))?;
        check(stream.f::<unsafe extern "system" fn(P, i64, u32, *mut u64) -> HRESULT>(5)(stream.0, 0, 0, null_mut()))?;
        let mut out = vec![0u8; st[2] as usize];
        let mut done = 0usize;
        while done < out.len() {
            let n = (out.len() - done).min(1 << 30) as u32;
            let mut got = 0;
            check(stream.f::<unsafe extern "system" fn(P, *mut u8, u32, *mut u32) -> HRESULT>(3)(stream.0, out.as_mut_ptr().add(done), n, &mut got))?;
            if got == 0 {
                return Err(tr!("The picture couldn't be written.").into());
            }
            done += got as usize;
        }
        Ok(out)
    }
}
