//! Reading and writing picture files with the Windows Imaging Component.

use crate::call;
use crate::com::*;
use crate::gui::wz;
use crate::pic::{buffer, bytes, bytes_mut, Pic};
use std::path::Path;
use std::ptr::{null, null_mut};

const CLSID_FACTORY: Guid = Guid(0xCACAF262, 0x9370, 0x4615, [0xA1, 0x3B, 0x9F, 0x55, 0x39, 0xDA, 0x4C, 0x0A]);
const IID_FACTORY: Guid = Guid(0xEC5EC8A9, 0xC395, 0x4314, [0x9C, 0x77, 0x54, 0xD7, 0xA9, 0x35, 0xFF, 0x70]);
const IID_BLOCK_READER: Guid = Guid(0xFEAA2A8D, 0xB3F3, 0x43E4, [0xB2, 0x5C, 0xD1, 0xDE, 0x99, 0x0A, 0x1A, 0xE1]);
const IID_BLOCK_WRITER: Guid = Guid(0x08FB9676, 0xB444, 0x41E8, [0x8D, 0xBE, 0x6A, 0x53, 0xA5, 0x42, 0xBF, 0xF1]);

const BMP: Guid = Guid(0x0AF1D87E, 0xFCFE, 0x4188, [0xBD, 0xEB, 0xA7, 0x90, 0x64, 0x71, 0xCB, 0xE3]);
const PNG: Guid = Guid(0x1B7CFAF4, 0x713F, 0x473C, [0xBB, 0xCD, 0x61, 0x37, 0x42, 0x5F, 0xAE, 0xAF]);
const JPEG: Guid = Guid(0x19E4A5AA, 0x5662, 0x4FC5, [0xA0, 0xC0, 0x17, 0x58, 0x02, 0x8E, 0x10, 0x57]);
const TIFF: Guid = Guid(0x163BCC30, 0xE2E9, 0x4F0B, [0x96, 0x1D, 0xA3, 0xE9, 0xFD, 0xB7, 0x88, 0xA3]);
const GIF: Guid = Guid(0x1F8A5601, 0x7D4D, 0x4CBD, [0x9C, 0x82, 0x1B, 0xC8, 0xD4, 0xEE, 0xB9, 0xA5]);
const ICO: Guid = Guid(0xA3A860C4, 0x338F, 0x4C17, [0x91, 0x9A, 0xFB, 0xA4, 0xB5, 0x62, 0x8F, 0x21]);
const HEIF: Guid = Guid(0xE1E62521, 0x6787, 0x405B, [0xA3, 0x39, 0x50, 0x07, 0x15, 0xB5, 0x76, 0x3F]);

/// The native pixel formats differ in their last byte only.
const fn format(last: u8) -> Guid {
    Guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, last])
}
const GRAY8: Guid = format(0x08);
const BGR24: Guid = format(0x0C);
const BGRA32: Guid = format(0x0F);
pub const PBGRA32: Guid = format(0x10);

const NOT_FOUND: u32 = 0x8898_2F50; // WINCODEC_ERR_COMPONENTNOTFOUND
const UNKNOWN_FORMAT: u32 = 0x8898_2F07; // WINCODEC_ERR_UNKNOWNIMAGEFORMAT

/// Pictures are shown at up to this many pixels; larger ones are made smaller while they are read.
pub const VIEW_PIXELS: u64 = 64_000_000;
/// And edited up to this size, as an edit has to keep every pixel.
pub const EDIT_PIXELS: u64 = 120_000_000;

pub struct Wic {
    factory: Com,
    // after the factory: released once it is
    _com: Apartment,
}

pub struct Decoded {
    pub pic: Pic,
    /// The picture's size in the file, turned upright.
    pub full: (u32, u32),
    /// Pages, or frames of an animation.
    pub frames: u32,
}

/// An open picture file. It stays open until dropped.
pub struct File {
    pub decoder: Com,
    container: Guid,
    pub frames: u32,
    // what the decoder reads from; released after it
    _memory: Vec<u8>,
}

impl File {
    fn new(decoder: Com, memory: Vec<u8>) -> Result<File, Error> {
        let (mut container, mut frames) = (Guid(0, 0, 0, [0; 8]), 0u32);
        unsafe {
            call!(decoder, 5, &mut container => *mut Guid);
            check(call!(decoder, 12, &mut frames => *mut u32), tr!("Reading the picture"))?;
        }
        if frames == 0 {
            return Err(Error::new(tr!("There is no picture in this file.")));
        }
        Ok(File { decoder, container, frames, _memory: memory })
    }

    pub fn is_gif(&self) -> bool {
        self.container == GIF
    }
}

/// What a missing codec is called in the Microsoft Store.
fn codec_help(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "webp" => tr!("Webp Image Extensions"),
        "heic" | "heif" | "hif" => tr!("HEIF Image Extensions and HEVC Video Extensions"),
        "avif" => tr!("HEIF Image Extensions and AV1 Video Extension"),
        "jxl" => tr!("JPEG XL Image Extension"),
        e if crate::files::RAW.contains(&e) => tr!("Raw Image Extension"),
        _ => return None,
    })
}

/// A decoding failure in words.
fn explain(path: &Path, e: Error) -> Error {
    let ext = crate::files::extension(path);
    let text = match e.1 {
        NOT_FOUND | UNKNOWN_FORMAT | 0xC00D_5212 => match codec_help(&ext) {
            Some(c) => tf!("This Windows can't read .{0} pictures. The Microsoft Store has what it needs: {1}.", ext, c),
            None => tr!("This isn't a picture that Windows can read, or the file is damaged.").to_string(),
        },
        // a container that opens, holding pictures whose codec is missing
        code if ["heic", "heif", "hif", "avif"].contains(&ext.as_str()) && code & 0xFFFF_0000 != 0x8007_0000 && code != 0 => {
            tf!("This .{0} picture can't be read. It may be damaged, or Windows may be missing a codec for it: {1}. (0x{2})", ext, codec_help(&ext).unwrap_or(""), format!("{:08X}", code))
        }
        0x8007_0002 | 0x8007_0003 => tr!("The file isn't there any more.").to_string(),
        0x8007_0005 => tr!("You don't have permission to open this file.").to_string(),
        0x8007_0020 => tr!("Another program is using this file.").to_string(),
        0x8007_000E => tr!("There isn't enough memory for this picture.").to_string(),
        0 => return e,
        code => tf!("The picture is damaged or can't be read. (0x{0})", format!("{:08X}", code)),
    };
    Error(text, e.1)
}

/// The largest PNG inside an icon file, with its width: 6 bytes of header, then 16 for each picture, which end
/// with its length and position.
fn icon_png(d: &[u8]) -> Option<(u32, &[u8])> {
    let n = u16::from_le_bytes(d.get(4..6)?.try_into().ok()?) as usize;
    let long = |at: usize| Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize);
    let entry = |i: usize| {
        let at = long(6 + i * 16 + 12)?;
        d.get(at..at.checked_add(long(6 + i * 16 + 8)?)?).filter(|p| p.starts_with(b"\x89PNG"))
    };
    (0..n).filter_map(entry).filter_map(|p| Some((u32::from_be_bytes(p.get(16..20)?.try_into().ok()?), p))).max_by_key(|p| p.0)
}

impl Wic {
    pub fn new() -> Result<Wic, Error> {
        let com = Apartment::multi();
        let factory = instance(tr!("Starting Windows' picture codecs"), &CLSID_FACTORY, &IID_FACTORY)?;
        Ok(Wic { factory, _com: com })
    }

    pub fn open(&self, path: &Path) -> Result<File, Error> {
        let name = wz(&path.to_string_lossy());
        create(tr!("Opening the picture"), |p| unsafe { call!(self.factory, 3, name.as_ptr() => *const u16, null() => *const Guid, 0x8000_0000 => u32, 0 => u32, p => *mut *mut _) })
            .and_then(|d| File::new(d, vec![]))
            .and_then(|f| if f.container == ICO { self.icon(path, Ok(f)) } else { Ok(f) })
            .or_else(|e| if crate::files::extension(path) == "ico" { self.icon(path, Err(e)) } else { Err(e) })
            .map_err(|e| explain(path, e))
    }

    /// Windows can't read an icon's PNG picture that has no transparency: take it out of the icon.
    fn icon(&self, path: &Path, f: Result<File, Error>) -> Result<File, Error> {
        if std::fs::metadata(path).map_or(true, |m| m.len() > 64 << 20) {
            return f;
        }
        let best = f.as_ref().ok().and_then(|f| self.best_frame(f).ok()).and_then(|x| size(&x).ok()).map_or(0, |s| s.0);
        let data = std::fs::read(path).unwrap_or_default();
        match icon_png(&data) {
            Some((width, png)) if width >= best => self.open_memory(png.to_vec()),
            _ => f,
        }
    }

    /// Open a picture without keeping its file open.
    pub fn open_copy(&self, path: &Path) -> Result<File, Error> {
        let too_long = || Error::new(tr!("The file is too large."));
        if std::fs::metadata(path).map_err(|_| too_long())?.len() > 512 << 20 {
            return Err(too_long());
        }
        let data = std::fs::read(path).map_err(|e| Error::new(tf!("The file can't be read: {0}", e)))?;
        self.open_memory(data).map_err(|e| explain(path, e))
    }

    fn open_memory(&self, data: Vec<u8>) -> Result<File, Error> {
        let decoder = unsafe {
            let stream = create("CreateStream", |p| call!(self.factory, 14, p => *mut *mut _))?;
            check(call!(stream, 16, data.as_ptr() => *const u8, data.len() as u32 => u32), tr!("Opening the picture"))?;
            create(tr!("Opening the picture"), |p| call!(self.factory, 4, stream.0 => *mut _, null() => *const Guid, 0 => u32, p => *mut *mut _))?
        };
        File::new(decoder, data)
    }

    fn frame(&self, f: &File, i: u32) -> Result<Com, Error> {
        create(tr!("Reading the picture"), |p| unsafe { call!(f.decoder, 13, i => u32, p => *mut *mut _) })
    }

    /// The frame to show: the first, or the largest of an icon.
    fn best_frame(&self, f: &File) -> Result<Com, Error> {
        let mut best = self.frame(f, 0)?;
        if f.container == ICO {
            for i in 1..f.frames.min(64) {
                if let Ok(x) = self.frame(f, i) {
                    if size(&x)?.0 > size(&best)?.0 {
                        best = x;
                    }
                }
            }
        }
        Ok(best)
    }

    /// Read a picture upright, in sRGB. `box_side`: small enough for its longer side (0 = any
    /// size), `cover`: or just large enough for its shorter side to have that length.
    pub fn read(&self, path: &Path, box_side: u32, cover: bool, limit: u64) -> Result<Decoded, Error> {
        let f = self.open(path)?;
        self.read_open(&f, box_side, cover, limit).map_err(|e| explain(path, e))
    }

    fn read_open(&self, f: &File, box_side: u32, cover: bool, limit: u64) -> Result<Decoded, Error> {
        let frame = self.best_frame(f)?;
        let (w, h) = size(&frame)?;
        if w == 0 || h == 0 {
            return Err(Error::new(tr!("The picture is empty.")));
        }
        let pixels = w as u64 * h as u64;
        let mut k = 1.0f64;
        if box_side > 0 {
            let side = if cover { w.min(h) } else { w.max(h) };
            k = (box_side as f64 / side as f64).min(1.0);
            if cover {
                // a very long picture is not worth its whole length
                k = k.min(box_side as f64 * 8.0 / w.max(h) as f64);
            }
        }
        if pixels as f64 * k * k > limit as f64 {
            k = (limit as f64 / pixels as f64).sqrt();
        }
        let fit = |v: u32| ((v as f64 * k).round() as u32).clamp(1, v);
        let (tw, th) = (fit(w), fit(h));
        let orientation = self.orientation(&frame, f);
        let mut pic = Pic::new(tw, th)?;
        self.pixels(&frame, tw, th, &mut pic)?;
        let full = if orientation >= 5 { (h, w) } else { (w, h) };
        Ok(Decoded { pic: pic.oriented(orientation)?, full, frames: f.frames })
    }

    fn orientation(&self, frame: &Com, f: &File) -> u8 {
        // the HEIF decoder turns the picture itself
        if f.container == HEIF {
            return 1;
        }
        let Ok(q) = create("", |p| unsafe { call!(frame, 8, p => *mut *mut _) }) else { return 1 };
        get(&q, "System.Photo.Orientation").and_then(|v| v.number()).filter(|n| (1.0..=8.0).contains(n)).unwrap_or(1.0) as u8
    }

    /// Scale and convert a frame into `out`.
    fn pixels(&self, frame: &Com, w: u32, h: u32, out: &mut Pic) -> Result<(), Error> {
        let mut fmt = GRAY8;
        check(unsafe { call!(frame, 4, &mut fmt => *mut Guid) }, tr!("Reading the picture"))?;
        let small = size(frame)? != (w, h);
        let mut src = frame.clone();
        // formats without transparency or palette scale as they are, and JPEG does it while decoding
        let direct = fmt == BGR24 || fmt == GRAY8;
        if small && direct {
            src = self.scaled(&src, w, h)?;
        }
        if let Some(c) = self.profile(frame) {
            if let Ok(t) = self.to_srgb(&src, &c) {
                src = t;
            }
        }
        src = self.converted(&src, &PBGRA32)?;
        if small && !direct {
            src = self.scaled(&src, w, h)?;
        }
        // in bands: a buffer's size is given in 32 bits
        let row = w as usize;
        for (i, band) in out.px.chunks_mut(row * 512).enumerate() {
            let rect = [0i32, (i * 512) as i32, w as i32, (band.len() / row) as i32];
            let len = band.len() * 4;
            check(unsafe { call!(src, 7, rect.as_ptr() => *const i32, w * 4 => u32, len as u32 => u32, bytes_mut(band).as_mut_ptr() => *mut u8) }, tr!("Decoding the picture"))?;
        }
        Ok(())
    }

    fn scaled(&self, src: &Com, w: u32, h: u32) -> Result<Com, Error> {
        unsafe {
            let s = create("CreateBitmapScaler", |p| call!(self.factory, 11, p => *mut *mut _))?;
            // 3 = Fant, which averages all the pixels
            check(call!(s, 8, src.0 => *mut _, w => u32, h => u32, 3 => u32), tr!("Scaling the picture"))?;
            Ok(s)
        }
    }

    fn converted(&self, src: &Com, to: &Guid) -> Result<Com, Error> {
        unsafe {
            let c = create("CreateFormatConverter", |p| call!(self.factory, 10, p => *mut *mut _))?;
            check(call!(c, 8, src.0 => *mut _, to => *const Guid, 0 => u32, null_mut() => *mut std::ffi::c_void, 0.0 => f64, 0 => u32), tr!("Converting the picture"))?;
            Ok(c)
        }
    }

    /// The color profile of a picture that isn't sRGB.
    fn profile(&self, frame: &Com) -> Option<Com> {
        unsafe {
            let mut n = 0u32;
            call!(frame, 9, 0 => u32, null_mut() => *mut *mut std::ffi::c_void, &mut n => *mut u32);
            if n == 0 || n > 16 {
                return None;
            }
            let all: Vec<Com> = (0..n).filter_map(|_| self.context()).collect();
            let mut raw: Vec<*mut std::ffi::c_void> = all.iter().map(|c| c.0).collect();
            if raw.len() != n as usize || call!(frame, 9, n => u32, raw.as_mut_ptr() => *mut *mut _, &mut n => *mut u32) < 0 {
                return None;
            }
            let kind = |c: &Com| {
                let mut t = 0u32;
                call!(c, 6, &mut t => *mut u32);
                t
            };
            if let Some(c) = all.iter().find(|c| kind(c) == 1) {
                let mut len = 0u32;
                call!(c, 7, 0 => u32, null_mut() => *mut u8, &mut len => *mut u32);
                if len == 0 || len > 16 << 20 {
                    return None;
                }
                let mut data = vec![0u8; len as usize];
                check(call!(c, 7, len => u32, data.as_mut_ptr() => *mut u8, &mut len => *mut u32), "").ok()?;
                return (!says_srgb(&data)).then(|| c.clone());
            }
            all.iter().find(|c| kind(c) == 2).filter(|c| {
                let mut v = 0u32;
                call!(c, 8, &mut v => *mut u32);
                v == 2 // Adobe RGB
            }).cloned()
        }
    }

    fn context(&self) -> Option<Com> {
        create("", |p| unsafe { call!(self.factory, 15, p => *mut *mut _) }).ok()
    }

    fn to_srgb(&self, src: &Com, from: &Com) -> Result<Com, Error> {
        unsafe {
            let to = self.context().ok_or_else(|| Error::new(tr!("no color context")))?;
            check(call!(to, 5, 1 => u32), "sRGB")?;
            let t = create("CreateColorTransformer", |p| call!(self.factory, 16, p => *mut *mut _))?;
            check(call!(t, 8, src.0 => *mut _, from.0 => *mut _, to.0 => *mut _, &BGRA32 => *const Guid), tr!("Converting the colors"))?;
            Ok(t)
        }
    }

    /// An empty bitmap in Windows' memory, for the video player to draw on.
    pub fn bitmap(&self, w: u32, h: u32) -> Result<Com, Error> {
        // 2 = WICBitmapCacheOnLoad
        create("CreateBitmap", |p| unsafe { call!(self.factory, 17, w => u32, h => u32, &format(0x0E) => *const Guid, 2 => u32, p => *mut *mut _) })
    }

    /// One frame of a GIF, and where it goes on the canvas.
    pub fn gif_frame(&self, f: &File, i: u32) -> Result<GifFrame, Error> {
        let frame = self.frame(f, i)?;
        let (w, h) = size(&frame)?;
        if w as u64 * h as u64 > VIEW_PIXELS {
            return Err(Error::new(tr!("The picture is too large.")));
        }
        let mut pic = Pic::new(w, h)?;
        self.pixels(&frame, w, h, &mut pic)?;
        let q = create("", |p| unsafe { call!(frame, 8, p => *mut *mut _) }).ok();
        let n = |name: &str| q.as_ref().and_then(|q| get(q, name)).and_then(|v| v.number()).unwrap_or(0.0) as u32;
        Ok(GifFrame { pic, x: n("/imgdesc/Left"), y: n("/imgdesc/Top"), delay: n("/grctlext/Delay") * 10, disposal: n("/grctlext/Disposal") as u8 })
    }

    pub fn gif_size(&self, f: &File) -> Result<(u32, u32), Error> {
        let q = create(tr!("Reading the picture"), |p| unsafe { call!(f.decoder, 8, p => *mut *mut _) })?;
        let n = |name: &str| get(&q, name).and_then(|v| v.number()).unwrap_or(0.0) as u32;
        Ok((n("/logscrdesc/Width"), n("/logscrdesc/Height")))
    }

    // ---- information ----

    pub fn info(&self, path: &Path) -> Result<Info, Error> {
        let f = self.open(path)?;
        let inner = || {
            let frame = self.best_frame(&f)?;
            let (w, h) = size(&frame)?;
            let o = self.orientation(&frame, &f);
            let mut out = Info { size: if o >= 5 { (h, w) } else { (w, h) }, frames: f.frames, animated: f.is_gif() && f.frames > 1, ..Info::default() };
            if let Ok(q) = create("", |p| unsafe { call!(frame, 8, p => *mut *mut _) }) {
                let text = |n: &str| get(&q, n).and_then(|v| v.text());
                let number = |n: &str| get(&q, n).and_then(|v| v.number()).filter(|v| v.is_finite() && *v > 0.0);
                out.maker = text("System.Photo.CameraManufacturer");
                out.model = text("System.Photo.CameraModel");
                out.lens = text("System.Photo.LensModel").or_else(|| text("/app1/ifd/exif/{ushort=42036}"));
                // Windows takes the camera's clock for this PC's and gives UTC: the file itself is exact
                out.taken = crate::library::photo_date(path).or_else(|| get(&q, "System.Photo.DateTaken").and_then(|v| v.filetime()).map(crate::files::local_seconds));
                out.exposure = number("System.Photo.ExposureTime");
                out.aperture = number("System.Photo.FNumber");
                out.iso = number("System.Photo.ISOSpeed");
                out.focal = number("System.Photo.FocalLength");
            }
            Ok(out)
        };
        inner().map_err(|e| explain(path, e))
    }

    // ---- writing ----

    /// Write a w x h picture; `fill` gives its rows band by band (premultiplied BGRA). With
    /// `source`, its camera information is copied when both are the same format. Returns false
    /// when that information was there and couldn't be kept.
    pub fn write(&self, path: &Path, kind: Format, w: u32, h: u32, source: Option<&Path>, mut fill: impl FnMut(usize, &mut [u32])) -> Result<bool, Error> {
        let name = wz(&path.to_string_lossy());
        let source = source.and_then(|s| self.open(s).ok()).filter(|f| f.container == kind.container());
        let mut kept = true;
        unsafe {
            let stream = create("CreateStream", |p| call!(self.factory, 14, p => *mut *mut _))?;
            check(call!(stream, 15, name.as_ptr() => *const u16, 0x4000_0000 => u32), tr!("Creating the file"))?;
            let enc = create(tr!("Starting the encoder"), |p| call!(self.factory, 8, &kind.container() => *const Guid, null() => *const Guid, p => *mut *mut _))?;
            // 2 = WICBitmapEncoderNoCache
            check(call!(enc, 3, stream.0 => *mut _, 2 => u32), tr!("Starting the encoder"))?;
            let mut options = null_mut();
            let frame = create(tr!("Starting the encoder"), |p| call!(enc, 10, p => *mut *mut _, &mut options => *mut *mut _))?;
            let options = Com(options);
            if kind == Format::Jpeg && !options.0.is_null() {
                set_quality(&options, 0.94);
            }
            check(call!(frame, 3, options.0 => *mut _), tr!("Starting the encoder"))?;
            check(call!(frame, 4, w => u32, h => u32), tr!("Setting the size"))?;
            check(call!(frame, 5, 96.0 => f64, 96.0 => f64), tr!("Setting the resolution"))?;
            let alpha = matches!(kind, Format::Png | Format::Tiff);
            let want = if alpha { BGRA32 } else { BGR24 };
            let mut fmt = want;
            check(call!(frame, 6, &mut fmt => *mut Guid), tr!("Setting the pixel format"))?;
            if fmt != want {
                return Err(Error::new(tr!("The encoder refused the picture's format.")));
            }
            if let Some(s) = &source {
                kept = self.copy_metadata(s, &frame, w, h);
            }
            let row = w as usize;
            let mut band = buffer(row * 64.min(h as usize))?;
            let stride = if alpha { row * 4 } else { (row * 3 + 3) & !3 };
            let mut raw = if alpha { vec![] } else { vec![0u8; stride * 64.min(h as usize)] };
            let mut y = 0;
            while y < h as usize {
                let n = 64.min(h as usize - y);
                let part = &mut band[..n * row];
                fill(y, part);
                let data: &[u8] = if alpha {
                    part.iter_mut().for_each(|p| *p = straight(*p));
                    bytes(part)
                } else {
                    for (d, s) in raw.chunks_exact_mut(stride).zip(part.chunks_exact(row)) {
                        for (d, s) in d.chunks_exact_mut(3).zip(s) {
                            d.copy_from_slice(&crate::pic::over(*s, 0xFFFF_FFFF).to_le_bytes()[..3]);
                        }
                    }
                    &raw[..stride * n]
                };
                check(call!(frame, 10, n as u32 => u32, stride as u32 => u32, data.len() as u32 => u32, data.as_ptr() => *const u8), tr!("Writing the picture"))?;
                y += n;
            }
            check(call!(frame, 12), tr!("Finishing the picture"))?;
            check(call!(enc, 11), tr!("Finishing the file"))?;
        }
        Ok(kept)
    }

    /// Copy the metadata of a picture being saved again, which is now upright.
    unsafe fn copy_metadata(&self, source: &File, frame: &Com, w: u32, h: u32) -> bool {
        let Ok(from) = self.best_frame(source) else { return false };
        let Some(reader) = from.query(&IID_BLOCK_READER) else { return true };
        let mut n = 0u32;
        if call!(reader, 4, &mut n => *mut u32) < 0 || n == 0 {
            return true;
        }
        let Some(writer) = frame.query(&IID_BLOCK_WRITER) else { return false };
        if call!(writer, 7, reader.0 => *mut _) < 0 {
            return false;
        }
        let Ok(q) = create("", |p| call!(frame, 13, p => *mut *mut _)) else { return false };
        let set = |name: &str, v: PropVariant| call!(q, 7, wz(name).as_ptr() => *const u16, &v => *const PropVariant) >= 0;
        let ifd = if source.container == JPEG { "/app1/ifd" } else { "/ifd" };
        // an old orientation left behind would turn the saved picture again
        if get(&q, &format!("{ifd}/{{ushort=274}}")).is_some() && !set(&format!("{ifd}/{{ushort=274}}"), PropVariant::new(18, 1)) {
            return false;
        }
        for (tag, v) in [(40962, w), (40963, h)] {
            let name = format!("{ifd}/exif/{{ushort={tag}}}");
            if get(&q, &name).is_some() {
                set(&name, PropVariant::new(19, v as u64));
            }
        }
        // the small preview inside the file shows the picture before the edit
        call!(q, 8, wz("/app1/thumb").as_ptr() => *const u16);
        true
    }
}

pub struct GifFrame {
    pub pic: Pic,
    pub x: u32,
    pub y: u32,
    /// Milliseconds.
    pub delay: u32,
    pub disposal: u8,
}

#[derive(Default, Clone, Debug)]
pub struct Info {
    pub size: (u32, u32),
    pub frames: u32,
    pub animated: bool,
    pub maker: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    /// FILETIME
    pub taken: Option<i64>,
    pub exposure: Option<f64>,
    pub aperture: Option<f64>,
    pub iso: Option<f64>,
    pub focal: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Jpeg,
    Png,
    Bmp,
    Tiff,
}

impl Format {
    fn container(self) -> Guid {
        match self {
            Format::Jpeg => JPEG,
            Format::Png => PNG,
            Format::Bmp => BMP,
            Format::Tiff => TIFF,
        }
    }
    /// The format to write for a file name.
    pub fn of(path: &Path) -> Option<Format> {
        Some(match crate::files::extension(path).as_str() {
            "jpg" | "jpeg" | "jpe" | "jfif" => Format::Jpeg,
            "png" => Format::Png,
            "bmp" | "dib" => Format::Bmp,
            "tif" | "tiff" => Format::Tiff,
            _ => return None,
        })
    }
}

/// The size of any bitmap source.
pub fn size(src: &Com) -> Result<(u32, u32), Error> {
    let (mut w, mut h) = (0u32, 0u32);
    check(unsafe { call!(src, 3, &mut w => *mut u32, &mut h => *mut u32) }, tr!("Reading the picture's size"))?;
    Ok((w, h))
}

/// A metadata value, by query path or photo policy name.
fn get(q: &Com, name: &str) -> Option<PropVariant> {
    let mut v = PropVariant::empty();
    let hr = unsafe { call!(q, 5, wz(name).as_ptr() => *const u16, &mut v => *mut PropVariant) };
    (hr >= 0 && v.vt != 0).then_some(v)
}

/// Whether a color profile's text says it is sRGB (plain or UTF-16 text, by profile version).
fn says_srgb(profile: &[u8]) -> bool {
    let wide: Vec<u8> = b"sRGB".iter().flat_map(|&b| [0, b]).collect();
    profile.windows(4).any(|w| w == b"sRGB") || profile.windows(8).any(|w| w == wide)
}

/// Undo premultiplication.
fn straight(p: u32) -> u32 {
    let a = p >> 24;
    if a == 255 || a == 0 {
        return p;
    }
    let part = |s: u32| (((p >> s & 255) * 255 + a / 2) / a).min(255) << s;
    a << 24 | part(0) | part(8) | part(16)
}

/// PROPBAG2
#[repr(C)]
struct Bag {
    kind: u32,
    vt: u16,
    clip: u16,
    hint: u32,
    name: *const u16,
    clsid: Guid,
}

unsafe fn set_quality(options: &Com, q: f32) {
    let name = wz("ImageQuality");
    let bag = Bag { kind: 0, vt: 0, clip: 0, hint: 0, name: name.as_ptr(), clsid: Guid(0, 0, 0, [0; 8]) };
    // a VARIANT with a VT_R4 has the layout of the PROPVARIANT
    let v = PropVariant::new(4, q.to_bits() as u64);
    call!(options, 4, 1 => u32, &bag => *const Bag, &v => *const PropVariant);
}
