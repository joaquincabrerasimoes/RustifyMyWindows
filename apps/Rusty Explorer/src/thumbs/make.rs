//! Making thumbnails ourselves: pictures (Windows' codecs, WIC), the first page of a PDF
//! (Windows.Data.Pdf) and a frame of a video (Media Foundation). Any of the three may be missing
//! on a stripped-down Windows: then there is no thumbnail, never a crash.
//!
//! Each takes the shortest way to a small picture: a preview the camera left in the file, a JPEG
//! decoded at a fraction of its size, a PDF page drawn at thumbnail size, one key frame.
//!
//! Runs in the helper process (host.rs), on threads in the multithreaded apartment.
use super::{fit, resample, Thumb};
use crate::capture::media::{self, set_guid, set_u32, set_u64};
use crate::quick::winrt::{self, factory, get_obj, iid};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{Condvar, Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Picture,
    Video,
    Pdf,
}
/// What we can try to read ourselves, by (lower case) extension.
pub fn kind(ext: &str) -> Option<Kind> {
    Some(match ext {
        "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "gif" | "bmp" | "dib" | "tif" | "tiff" | "webp" | "heic" | "heif" | "hif" | "avif" | "jxl" | "jxr" | "wdp" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "pef" | "srw" => Kind::Picture,
        "mp4" | "m4v" | "mov" | "wmv" | "avi" | "mkv" | "webm" | "mpg" | "mpeg" | "m2ts" | "mts" | "ts" | "3gp" | "3g2" | "asf" => Kind::Video,
        "pdf" => Kind::Pdf,
        _ => return None,
    })
}

/// Blocks: worker threads only.
pub fn make(path: &str, kind: Kind, box_px: i32) -> Option<Thumb> {
    let box_px = box_px.clamp(16, 2048);
    match kind {
        Kind::Picture => picture(path, box_px),
        Kind::Pdf => PDFS.pass(|| pdf(path, box_px)),
        // much faster on the GPU; the processor for what it doesn't know, or where there is none
        Kind::Video => VIDEOS.pass(|| gpu().and_then(|_| video(path, box_px, true)).or_else(|| video(path, box_px, false))),
    }
}

fn opaque(px: &[u32]) -> bool {
    px.iter().all(|p| p >> 24 == 255)
}

// ------------------------------------------------------------------ pictures
/// The native pixel formats differ in their last byte only.
const fn format(last: u8) -> GUID {
    guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, last])
}
const GRAY8: GUID = format(0x08);
const BGR24: GUID = format(0x0C);
const BGRA32: GUID = format(0x0F);
const PBGRA32: GUID = format(0x10);
const HEIF: GUID = guid(0xE1E62521, 0x6787, 0x405B, [0xA3, 0x39, 0x50, 0x07, 0x15, 0xB5, 0x76, 0x3F]);

fn same(a: &GUID, b: &GUID) -> bool {
    unsafe { std::mem::transmute_copy::<GUID, u128>(a) == std::mem::transmute_copy::<GUID, u128>(b) }
}

/// Read a picture file, upright, in sRGB, no larger than `box_px`.
pub fn picture(path: &str, box_px: i32) -> Option<Thumb> {
    type FromFile = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, u32, u32, *mut *mut c_void) -> HRESULT;
    let f = media::wic_factory().ok()?;
    let mut p = null_mut();
    let hr = unsafe { f.f::<FromFile>(3)(f.0, long_path(path).as_ptr(), null(), 0x8000_0000, 0, &mut p) };
    if hr != 0 || p.is_null() {
        return None;
    }
    decoded(&f, &Com(p), box_px)
}

pub fn memory(file: &[u8], box_px: i32) -> Option<Thumb> {
    let f = media::wic_factory().ok()?;
    let p = unsafe { SHCreateMemStream(file.as_ptr(), file.len() as u32) };
    if p.is_null() {
        return None;
    }
    from_stream(&f, &Com(p), box_px)
}

fn from_stream(f: &Com, stream: &Com, box_px: i32) -> Option<Thumb> {
    type FromStream = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut *mut c_void) -> HRESULT;
    let mut p = null_mut();
    let hr = unsafe { f.f::<FromStream>(4)(f.0, stream.0, null(), 0, &mut p) };
    if hr != 0 || p.is_null() {
        return None;
    }
    decoded(f, &Com(p), box_px)
}

fn size(src: &Com) -> Option<(i32, i32)> {
    let f: unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT = unsafe { src.f(3) };
    let (mut w, mut h) = (0, 0);
    (unsafe { f(src.0, &mut w, &mut h) } == 0 && w > 0 && h > 0 && w < 1 << 20 && h < 1 << 20).then_some((w as i32, h as i32))
}

/// Whether a small picture stored next to the large one can stand for it: large enough, and of
/// the same shape (cameras may add black bars, and some programs crop without renewing it).
fn stands_for(small: (i32, i32), full: (i32, i32), box_px: i32) -> bool {
    let (a, b) = (small.0 as i64 * full.1 as i64, small.1 as i64 * full.0 as i64);
    small.0.max(small.1) >= box_px && small.0 < full.0 && (a - b).abs() * 50 <= a.max(b)
}

fn decoded(f: &Com, dec: &Com, box_px: i32) -> Option<Thumb> {
    unsafe {
        let mut p = null_mut();
        let frame: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = dec.f(13);
        if frame(dec.0, 0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let frame = Com(p);
        let full = size(&frame)?;
        if full.0 as i64 * full.1 as i64 > 600_000_000 {
            return None;
        }
        let mut container = format(0);
        dec.f::<unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT>(5)(dec.0, &mut container);
        // the HEIF decoder turns the picture itself
        let turn = if same(&container, &HEIF) { 1 } else { orientation(&frame).unwrap_or(1) };
        let mut src = None;
        if full.0.max(full.1) > box_px {
            // the frame's thumbnail, the file's thumbnail, the file's preview: the smallest that will do
            src = [(&frame, 10), (dec, 11), (dec, 9)]
                .into_iter()
                .filter_map(|(o, slot)| get_obj(o, slot))
                .filter_map(|s| Some((size(&s)?, s)))
                .filter(|(s, _)| stands_for(*s, full, box_px))
                .min_by_key(|(s, _)| s.0 as i64 * s.1 as i64)
                .and_then(|(s, small)| pixels(f, &small, &frame, s, fit(s.0, s.1, box_px)));
        }
        let (w, h, px) = match src {
            Some(s) => s,
            None => pixels(f, &frame, &frame, full, fit(full.0, full.1, box_px))?,
        };
        let (w, h, px) = oriented(w, h, px, turn);
        let alpha = !opaque(&px);
        Some(Thumb { w, h, px, alpha })
    }
}

/// How the camera was held (EXIF: 1 upright, 3 upside down, 6 and 8 on a side, the others mirrored).
fn orientation(frame: &Com) -> Option<u32> {
    let q = get_obj(frame, 8)?;
    let mut v = [0u64; 3]; // PROPVARIANT
    let get: unsafe extern "system" fn(*mut c_void, *const u16, *mut [u64; 3]) -> HRESULT = unsafe { q.f(5) };
    if unsafe { get(q.0, wz("System.Photo.Orientation").as_ptr(), &mut v) } != 0 {
        return None;
    }
    let ty = v[0] as u16;
    let n = v[1] as u16 as u32;
    unsafe { PropVariantClear(v.as_mut_ptr() as *mut c_void) };
    (ty == 18 && (1..=8).contains(&n)).then_some(n)
}

pub(super) fn oriented(w: i32, h: i32, px: Vec<u32>, turn: u32) -> (i32, i32, Vec<u32>) {
    if !(2..=8).contains(&turn) {
        return (w, h, px);
    }
    let (ow, oh) = if turn >= 5 { (h, w) } else { (w, h) };
    let mut out = Vec::with_capacity(px.len());
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = match turn {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            out.push(px[(sy * w + sx) as usize]);
        }
    }
    (ow, oh, out)
}

/// Scale and convert a picture; `tagged` is the one that holds its color profile.
unsafe fn pixels(f: &Com, src: &Com, tagged: &Com, from: (i32, i32), to: (i32, i32)) -> Option<(i32, i32, Vec<u32>)> {
    type Scale = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> HRESULT;
    type Convert = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
    type Copy = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u32) -> HRESULT;
    let scaled = |s: &Com| -> Option<Com> {
        let o = get_obj(f, 11)?;
        // 3 = Fant, which averages all the pixels
        (o.f::<Scale>(8)(o.0, s.0, to.0 as u32, to.1 as u32, 3) == 0).then_some(o)
    };
    let mut fmt = format(0);
    if src.f::<unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT>(4)(src.0, &mut fmt) != 0 {
        return None;
    }
    // formats without transparency or palette scale as they are, and JPEG does it while decoding
    let direct = same(&fmt, &BGR24) || same(&fmt, &GRAY8);
    let mut cur: Option<Com> = None;
    if from != to && direct {
        cur = Some(scaled(src)?);
    }
    if same(&fmt, &BGR24) || same(&fmt, &BGRA32) {
        if let Some(t) = profile(f, tagged).and_then(|c| to_srgb(f, cur.as_ref().unwrap_or(src), &c)) {
            cur = Some(t);
        }
    }
    let conv = get_obj(f, 10)?;
    if conv.f::<Convert>(8)(conv.0, cur.as_ref().unwrap_or(src).0, &PBGRA32, 0, null_mut(), 0.0, 0) != 0 {
        return None;
    }
    let last = if from != to && !direct { scaled(&conv)? } else { Com(std::mem::replace(&mut { conv }.0, null_mut())) };
    let mut px = vec![0u32; to.0 as usize * to.1 as usize];
    (last.f::<Copy>(7)(last.0, null(), to.0 as u32 * 4, px.len() as u32 * 4, px.as_mut_ptr()) == 0).then_some((to.0, to.1, px))
}

/// The color profile of a picture that isn't sRGB.
unsafe fn profile(f: &Com, frame: &Com) -> Option<Com> {
    type Contexts = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
    type Bytes = unsafe extern "system" fn(*mut c_void, u32, *mut u8, *mut u32) -> HRESULT;
    let get = frame.f::<Contexts>(9);
    let mut n = 0;
    get(frame.0, 0, null_mut(), &mut n);
    if n == 0 || n > 16 {
        return None;
    }
    let all: Vec<Com> = (0..n).filter_map(|_| get_obj(f, 15)).collect();
    let mut raw: Vec<*mut c_void> = all.iter().map(|c| c.0).collect();
    if raw.len() != n as usize || get(frame.0, n, raw.as_mut_ptr(), &mut n) < 0 {
        return None;
    }
    all.into_iter().find(|c| {
        let mut data = vec![0u8; 1 << 20];
        let mut len = 0;
        let read = c.f::<Bytes>(7)(c.0, data.len() as u32, data.as_mut_ptr(), &mut len) == 0;
        let data = &data[..(len as usize).min(data.len())];
        // its name, in ASCII or UTF-16
        let says = |t: &[u8]| data.windows(t.len()).any(|w| w == t);
        read && len > 128 && !says(b"sRGB") && !says(b"s\0R\0G\0B")
    })
}
unsafe fn to_srgb(f: &Com, src: &Com, from: &Com) -> Option<Com> {
    type Init = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void, *const GUID) -> HRESULT;
    let to = get_obj(f, 15)?;
    if to.f::<unsafe extern "system" fn(*mut c_void, u32) -> HRESULT>(5)(to.0, 1) != 0 {
        return None;
    }
    let t = get_obj(f, 16)?;
    (t.f::<Init>(8)(t.0, src.0, from.0, to.0, &BGRA32) == 0).then_some(t)
}

// ------------------------------------------------------------------ PDF
const IID_PDF_STATICS: GUID = iid("433a0b5f-c007-4788-90f2-08143d922599");
const IID_PDF_OPTIONS: GUID = iid("3c98056f-b7cf-4c29-9a04-52d90267f425");
const IID_RANDOM_ACCESS_STREAM: GUID = iid("905a0fe1-bc53-11df-8c49-001e4fc686da");
const BMP_ENCODER: GUID = guid(0x69BE8BB4, 0xD66D, 0x47C8, [0x86, 0x5A, 0xED, 0x15, 0x89, 0x43, 0x37, 0x82]);

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateStreamOnFileEx(file: *const u16, mode: u32, attrs: u32, create: BOOL, template: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    fn SHCreateMemStream(init: *const u8, len: u32) -> *mut c_void;
}
#[link(name = "shcore", kind = "raw-dylib")]
extern "system" {
    fn CreateRandomAccessStreamOverStream(stream: *mut c_void, options: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoActivateInstance(class: winrt::HSTRING, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "ole32")]
extern "system" {
    fn PropVariantClear(v: *mut c_void) -> HRESULT;
}

fn random_access(stream: &Com) -> Option<Com> {
    let mut p = null_mut();
    (unsafe { CreateRandomAccessStreamOverStream(stream.0, 0, &IID_RANDOM_ACCESS_STREAM, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}

/// The first page of a PDF, on white.
pub fn pdf(path: &str, box_px: i32) -> Option<Thumb> {
    type PutU32 = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
    let statics = factory("Windows.Data.Pdf.PdfDocument", &IID_PDF_STATICS)?;
    unsafe {
        let mut p = null_mut();
        // read, and let others read, write and delete
        if SHCreateStreamOnFileEx(long_path(path).as_ptr(), 0x40, 0, 0, null_mut(), &mut p) != 0 || p.is_null() {
            return None;
        }
        let file = Com(p);
        let doc = winrt::await_obj(winrt::get_obj_with(&statics, 8, random_access(&file)?.0), 30_000)?;
        let mut p = null_mut();
        let page: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = doc.f(6);
        if page(doc.0, 0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let page = Com(p);
        let mut s = [0f32; 2];
        let get: unsafe extern "system" fn(*mut c_void, *mut [f32; 2]) -> HRESULT = page.f(10);
        if get(page.0, &mut s) != 0 || !(s[0] > 0.0 && s[1] > 0.0 && s[0].is_finite() && s[1].is_finite()) {
            return None;
        }
        // drawn larger and then made smaller: at its final size, thin lines and small text are too heavy
        let large = box_px * 3;
        let k = large as f32 / s[0].max(s[1]);
        let side = |v: f32| ((v * k).round() as u32).clamp(1, large as u32);

        let mut p = null_mut();
        if RoActivateInstance(winrt::HStr::new("Windows.Data.Pdf.PdfPageRenderOptions").0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let options = Com(p).query(&IID_PDF_OPTIONS)?;
        options.f::<PutU32>(9)(options.0, side(s[0]));
        options.f::<PutU32>(11)(options.0, side(s[1]));
        options.f::<unsafe extern "system" fn(*mut c_void, u8) -> HRESULT>(15)(options.0, 1);
        // a BMP costs nothing to write and read
        options.f::<unsafe extern "system" fn(*mut c_void, GUID) -> HRESULT>(17)(options.0, BMP_ENCODER);

        let memory = Com(SHCreateMemStream(null(), 0));
        if memory.is_null() {
            return None;
        }
        let out = random_access(&memory)?;
        let mut p = null_mut();
        let render: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT = page.f(7);
        if render(page.0, out.0, options.0, &mut p) != 0 || p.is_null() || !winrt::wait(&Com(p), 30_000) {
            return None;
        }
        let seek: unsafe extern "system" fn(*mut c_void, i64, u32, *mut u64) -> HRESULT = memory.f(5);
        seek(memory.0, 0, 0, null_mut());
        let mut t = from_stream(&media::wic_factory().ok()?, &memory, box_px)?;
        t.px.iter_mut().for_each(|p| *p |= 0xFF00_0000);
        t.alpha = false;
        Some(t)
    }
}

// ------------------------------------------------------------------ videos
const ADVANCED_VIDEO_PROCESSING: GUID = guid(0x0f81da2c, 0xb537, 0x4672, [0xa8, 0xb2, 0xa6, 0x81, 0xb1, 0x73, 0x07, 0xa3]);
const D3D_MANAGER: GUID = guid(0xec822da2, 0xe1e9, 0x4b29, [0xa0, 0xd8, 0x56, 0x3c, 0x71, 0x9f, 0x52, 0x69]);
const MF_PD_DURATION: GUID = guid(0x6c990d33, 0xbb8e, 0x477a, [0x85, 0x98, 0x0d, 0x5d, 0x96, 0xfc, 0xd8, 0x8a]);
const MF_MT_VIDEO_ROTATION: GUID = guid(0xc380465d, 0x2271, 0x428c, [0x9b, 0x83, 0xec, 0xea, 0x3b, 0x4a, 0x85, 0xc1]);
const MF_LOW_LATENCY: GUID = guid(0x9c27891a, 0xed7a, 0x40e1, [0x88, 0xe8, 0xb2, 0x27, 0x27, 0xa0, 0x24, 0xee]);
const FIRST_VIDEO: u32 = 0xFFFF_FFFC;
const ALL_STREAMS: u32 = 0xFFFF_FFFE;
const MEDIA_SOURCE: u32 = 0xFFFF_FFFF;

#[link(name = "mfreadwrite")]
extern "system" {
    fn MFCreateSourceReaderFromURL(url: *const u16, attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "mfplat")]
extern "system" {
    fn MFCreateDXGIDeviceManager(token: *mut u32, out: *mut *mut c_void) -> HRESULT;
}

/// Readers that slow each other down, or take a lot of memory: only so many at a time.
struct Gate(Mutex<u32>, Condvar);
static VIDEOS: Gate = Gate(Mutex::new(3), Condvar::new());
static PDFS: Gate = Gate(Mutex::new(4), Condvar::new());
impl Gate {
    fn pass<R>(&self, f: impl FnOnce() -> R) -> R {
        struct Out<'a>(&'a Gate);
        impl Drop for Out<'_> {
            fn drop(&mut self) {
                *self.0 .0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
                self.0 .1.notify_one();
            }
        }
        let mut n = self.1.wait_while(self.0.lock().unwrap_or_else(|e| e.into_inner()), |n| *n == 0).unwrap_or_else(|e| e.into_inner());
        *n -= 1;
        drop(n);
        let _out = Out(self);
        f()
    }
}
/// Whether Windows has it: nothing of it may be called before.
fn media_foundation() -> bool {
    static MF: OnceLock<bool> = OnceLock::new();
    // never stopped: this process ends soon enough
    *MF.get_or_init(|| media::MfSession::start().map(std::mem::forget).is_ok())
}

/// The GPU, for Media Foundation's decoders: made once for the life of the process.
fn gpu() -> Option<&'static Com> {
    struct Shared(Option<Com>);
    unsafe impl Send for Shared {}
    unsafe impl Sync for Shared {}
    static G: OnceLock<Shared> = OnceLock::new();
    if !media_foundation() {
        return None;
    }
    G.get_or_init(|| Shared(unsafe { gpu_manager() })).0.as_ref()
}
unsafe fn gpu_manager() -> Option<Com> {
    type Create = unsafe extern "system" fn(*mut c_void, u32, HMODULE, u32, *const u32, u32, u32, *mut *mut c_void, *mut u32, *mut *mut c_void) -> HRESULT;
    const IID_MULTITHREAD: GUID = guid(0x9B7E4E00, 0x342C, 0x4106, [0xA1, 0x9F, 0x4F, 0x27, 0x04, 0xF6, 0x89, 0xF0]);
    let lib = LoadLibraryW(wz("d3d11.dll").as_ptr());
    if lib == 0 {
        return None;
    }
    let f = GetProcAddress(lib, c"D3D11CreateDevice".as_ptr() as *const _);
    if f.is_null() {
        return None;
    }
    let create: Create = std::mem::transmute(f);
    let mut p = null_mut();
    // a hardware device that reads BGRA and decodes videos
    if create(null_mut(), 1, 0, 0x20 | 0x800, null(), 0, 7, &mut p, null_mut(), null_mut()) < 0 || p.is_null() {
        return None;
    }
    let device = Com(p);
    let mt = device.query(&IID_MULTITHREAD)?;
    mt.f::<unsafe extern "system" fn(*mut c_void, BOOL) -> BOOL>(5)(mt.0, 1);
    let (mut token, mut p) = (0, null_mut());
    if MFCreateDXGIDeviceManager(&mut token, &mut p) != 0 || p.is_null() {
        return None;
    }
    let m = Com(p);
    let reset: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> HRESULT = m.f(7);
    (reset(m.0, device.0, token) == 0).then_some(m)
}

unsafe fn get_u32(o: &Com, k: &GUID) -> Option<u32> {
    let mut v = 0;
    (o.f::<unsafe extern "system" fn(*mut c_void, *const GUID, *mut u32) -> HRESULT>(7)(o.0, k, &mut v) == 0).then_some(v)
}
unsafe fn get_pair(o: &Com, k: &GUID) -> Option<(i32, i32)> {
    let mut v = 0u64;
    (o.f::<unsafe extern "system" fn(*mut c_void, *const GUID, *mut u64) -> HRESULT>(8)(o.0, k, &mut v) == 0).then_some(((v >> 32) as i32, v as i32))
}

/// A frame from a little way into a video; from further in while it is all but black.
pub fn video(path: &str, box_px: i32, on_gpu: bool) -> Option<Thumb> {
    if !media_foundation() {
        return None;
    }
    unsafe {
        let attrs = media::attributes(3).ok()?;
        set_u32(&attrs, &ADVANCED_VIDEO_PROCESSING, 1).ok()?;
        // the first frame at once, instead of after a queue of them
        let _ = set_u32(&attrs, &MF_LOW_LATENCY, 1);
        if let Some(m) = on_gpu.then(gpu).flatten() {
            attrs.f::<unsafe extern "system" fn(*mut c_void, *const GUID, *mut c_void) -> HRESULT>(27)(attrs.0, &D3D_MANAGER, m.0);
            set_u32(&attrs, &media::MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).ok()?;
        }
        let mut p = null_mut();
        if MFCreateSourceReaderFromURL(wz(path).as_ptr(), attrs.0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let r = Com(p);
        let select: unsafe extern "system" fn(*mut c_void, u32, BOOL) -> HRESULT = r.f(4);
        select(r.0, ALL_STREAMS, 0);
        if select(r.0, FIRST_VIDEO, 1) != 0 {
            return None;
        }
        let mut p = null_mut();
        let native: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> HRESULT = r.f(5);
        if native(r.0, FIRST_VIDEO, 0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let native = Com(p);
        let (w, h) = get_pair(&native, &media::MF_MT_FRAME_SIZE).filter(|s| s.0 > 0 && s.1 > 0)?;
        let par = get_pair(&native, &media::MF_MT_PIXEL_ASPECT_RATIO).filter(|p| p.0 > 0 && p.1 > 0).unwrap_or((1, 1));
        let shown = (((w as i64 * par.0 as i64 / par.1 as i64).clamp(1, 1 << 16)) as i32, h);
        // the conversion turns the picture of a phone held upright, given room for it
        let shown = if matches!(get_u32(&native, &MF_MT_VIDEO_ROTATION), Some(90 | 270)) { (shown.1, shown.0) } else { shown };
        // the conversion makes it smaller too, but roughly: the last step is ours
        let want = fit(shown.0, shown.1, box_px);
        let half = if want.0 * 2 < shown.0 { (want.0 * 2, want.1 * 2) } else { shown };
        let set = |size: Option<(i32, i32)>| -> bool {
            let set: unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut c_void) -> HRESULT = r.f(7);
            media::media_type().is_ok_and(|t| {
                set_guid(&t, &media::MF_MT_MAJOR_TYPE, &media::MFMEDIATYPE_VIDEO).is_ok()
                    && set_guid(&t, &media::MF_MT_SUBTYPE, &media::MFVIDEOFORMAT_RGB32).is_ok()
                    && size.is_none_or(|s| set_u64(&t, &media::MF_MT_FRAME_SIZE, (s.0 as u64) << 32 | s.1 as u64).is_ok() && set_u64(&t, &media::MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1).is_ok())
                    && set(r.0, FIRST_VIDEO, null_mut(), t.0) == 0
            })
        };
        if !(set(Some(half)) || set(None)) {
            return None;
        }
        let mut v = [0u64; 3]; // PROPVARIANT
        let length: unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut [u64; 3]) -> HRESULT = r.f(12);
        let length = if length(r.0, MEDIA_SOURCE, &MF_PD_DURATION, &mut v) == 0 { v[1] as i64 } else { 0 };

        let mut best: Option<(u64, (i32, i32, Vec<u32>))> = None;
        for part in [10, 35, 60] {
            if length > 0 {
                let to = [20u64 /*VT_I8*/, (length / 100 * part) as u64, 0];
                let seek: unsafe extern "system" fn(*mut c_void, *const GUID, *const [u64; 3]) -> HRESULT = r.f(8);
                seek(r.0, &guid(0, 0, 0, [0; 8]), &to);
            }
            let Some(f) = next_frame(&r) else { break };
            let light = f.2.iter().map(|p| ((p >> 8) & 255) as u64).sum::<u64>() / f.2.len().max(1) as u64;
            if best.as_ref().is_none_or(|b| light > b.0) {
                best = Some((light, f));
            }
            if light >= 20 || length <= 0 {
                break;
            }
        }
        let (fw, fh, px) = best?.1;
        let px = if (fw, fh) != want { resample(&px, fw as usize, fh as usize, want.0 as usize, want.1 as usize) } else { px };
        Some(Thumb { w: want.0, h: want.1, px, alpha: false })
    }
}

/// The next decoded frame: after a seek, the key frame it landed on.
unsafe fn next_frame(r: &Com) -> Option<(i32, i32, Vec<u32>)> {
    type Read = unsafe extern "system" fn(*mut c_void, u32, u32, *mut u32, *mut u32, *mut i64, *mut *mut c_void) -> HRESULT;
    for _ in 0..200 {
        let (mut stream, mut flags, mut time, mut p) = (0, 0, 0, null_mut());
        if r.f::<Read>(9)(r.0, FIRST_VIDEO, 0, &mut stream, &mut flags, &mut time, &mut p) != 0 {
            return None;
        }
        if p.is_null() {
            if flags & 3 != 0 {
                return None; // an error, or the end
            }
            continue;
        }
        let sample = Com(p);
        let mut p = null_mut();
        let current: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = r.f(6);
        if current(r.0, FIRST_VIDEO, &mut p) != 0 || p.is_null() {
            return None;
        }
        let ty = Com(p);
        let (w, h) = get_pair(&ty, &media::MF_MT_FRAME_SIZE)?;
        let stride = get_u32(&ty, &media::MF_MT_DEFAULT_STRIDE).map_or(w * 4, |s| s as i32);
        let buf = get_obj(&sample, 41)?;
        let (mut data, mut max, mut len) = (null_mut::<u8>(), 0u32, 0u32);
        let lock: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HRESULT = buf.f(3);
        if lock(buf.0, &mut data, &mut max, &mut len) != 0 {
            return None;
        }
        let row = stride.unsigned_abs() as usize;
        let ok = w > 0 && h > 0 && row >= w as usize * 4 && len as usize >= row * h as usize;
        let mut px = vec![];
        if ok {
            px.reserve(w as usize * h as usize);
            for y in 0..h as usize {
                let y = if stride < 0 { h as usize - 1 - y } else { y };
                let line = std::slice::from_raw_parts(data.add(y * row), w as usize * 4);
                px.extend(line.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], 255])));
            }
        }
        buf.f::<unsafe extern "system" fn(*mut c_void) -> HRESULT>(4)(buf.0);
        return ok.then_some((w, h, px));
    }
    None
}
