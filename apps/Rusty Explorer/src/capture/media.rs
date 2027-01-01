//! Capture back end: screen grabs into DIB sections, PNG encoding (WIC), the
//! clipboard, and screen recording to MP4 (Media Foundation sink writer with
//! H.264 video and AAC audio mixed from WASAPI microphone + loopback capture).
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

// ------------------------------------------------------------------ FFI
#[link(name = "mfplat")]
extern "system" {
    fn MFStartup(version: u32, flags: u32) -> HRESULT;
    fn MFShutdown() -> HRESULT;
    fn MFCreateAttributes(out: *mut *mut c_void, n: u32) -> HRESULT;
    fn MFCreateMediaType(out: *mut *mut c_void) -> HRESULT;
    fn MFCreateSample(out: *mut *mut c_void) -> HRESULT;
    fn MFCreateMemoryBuffer(len: u32, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "mfreadwrite")]
extern "system" {
    fn MFCreateSinkWriterFromURL(url: *const u16, stream: *mut c_void, attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(v: *mut i64) -> BOOL;
    fn QueryPerformanceFrequency(v: *mut i64) -> BOOL;
}
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(ms: u32) -> u32;
    fn timeEndPeriod(ms: u32) -> u32;
}
#[repr(C)]
struct CURSORINFO {
    cb_size: u32,
    flags: u32,
    h_cursor: HCURSOR,
    pt: POINT,
}
#[repr(C)]
struct ICONINFO {
    f_icon: BOOL,
    x_hotspot: u32,
    y_hotspot: u32,
    hbm_mask: HBITMAP,
    hbm_color: HBITMAP,
}
#[link(name = "user32")]
extern "system" {
    fn GetCursorInfo(ci: *mut CURSORINFO) -> BOOL;
    fn GetIconInfo(icon: HICON, info: *mut ICONINFO) -> BOOL;
}

pub const CAPTUREBLT: u32 = 0x4000_0000;
const CF_DIB: u32 = 8;

// ------------------------------------------------------------------ GUIDs
pub(crate) const CLSID_WICIMAGINGFACTORY: GUID = guid(0xCACAF262, 0x9370, 0x4615, [0xA1, 0x3B, 0x9F, 0x55, 0x39, 0xDA, 0x4C, 0x0A]);
pub(crate) const IID_IWICIMAGINGFACTORY: GUID = guid(0xEC5EC8A9, 0xC395, 0x4314, [0x9C, 0x77, 0x54, 0xD7, 0xA9, 0x35, 0xFF, 0x70]);
const GUID_CONTAINERFORMATPNG: GUID = guid(0x1B7CFAF4, 0x713F, 0x473C, [0xBB, 0xCD, 0x61, 0x37, 0x42, 0x5F, 0xAE, 0xAF]);
const GUID_CONTAINERFORMATJPEG: GUID = guid(0x19E4A5AA, 0x5662, 0x4FC5, [0xA0, 0xC0, 0x17, 0x58, 0x02, 0x8E, 0x10, 0x57]);
const GUID_CONTAINERFORMATBMP: GUID = guid(0x0AF1D87E, 0xFCFE, 0x4188, [0xBD, 0xEB, 0xA7, 0x90, 0x64, 0x71, 0xCB, 0xE3]);
const GUID_WICPIXELFORMAT32BPPBGRA: GUID = guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x0F]);
const GUID_WICPIXELFORMAT24BPPBGR: GUID = guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x0C]);

const fn mfg(d1: u32) -> GUID {
    guid(d1, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71])
}
pub(crate) const MF_MT_MAJOR_TYPE: GUID = guid(0x48eba18e, 0xf8c9, 0x4687, [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f]);
pub(crate) const MF_MT_SUBTYPE: GUID = guid(0xf7e34c9a, 0x42e8, 0x4714, [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5]);
const CODECAPI_AVENC_COMMON_RATE_CONTROL_MODE: GUID = guid(0x1c0608e9, 0x370c, 0x4710, [0x8a, 0x58, 0xcb, 0x61, 0x81, 0xc4, 0x24, 0x23]);
const CODECAPI_AVENC_COMMON_MEAN_BIT_RATE: GUID = guid(0xf7222374, 0x2144, 0x4815, [0xb5, 0x50, 0xa3, 0x7f, 0x8e, 0x12, 0xee, 0x52]);
const CODECAPI_AVENC_COMMON_MAX_BIT_RATE: GUID = guid(0x9651eae4, 0x39b9, 0x4ebf, [0x85, 0xef, 0xd7, 0xf4, 0x44, 0xec, 0x74, 0x65]);
const MF_MT_AVG_BITRATE: GUID = guid(0x20332624, 0xfb0d, 0x4d9e, [0xbd, 0x0d, 0xcb, 0xf6, 0x78, 0x6c, 0x10, 0x2e]);
const MF_MT_INTERLACE_MODE: GUID = guid(0xe2724bb8, 0xe676, 0x4806, [0xb4, 0xb2, 0xa8, 0xd6, 0xef, 0xb4, 0x4c, 0xcd]);
pub(crate) const MF_MT_FRAME_SIZE: GUID = guid(0x1652c33d, 0xd6b2, 0x4012, [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d]);
const MF_MT_FRAME_RATE: GUID = guid(0xc459a2e8, 0x3d2c, 0x4e44, [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0]);
pub(crate) const MF_MT_PIXEL_ASPECT_RATIO: GUID = guid(0xc6376a1e, 0x8d0a, 0x4027, [0xbe, 0x45, 0x6d, 0x9a, 0x0a, 0xd3, 0x9b, 0xb6]);
pub(crate) const MF_MT_DEFAULT_STRIDE: GUID = guid(0x644b4e48, 0x1e02, 0x4516, [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6]);
const MF_MT_ALL_SAMPLES_INDEPENDENT: GUID = guid(0xc9173739, 0x5e56, 0x461c, [0xb7, 0x13, 0x46, 0xfb, 0x99, 0x5c, 0xb9, 0x5f]);
const MF_MT_AUDIO_NUM_CHANNELS: GUID = guid(0x37e48bf5, 0x645e, 0x4c5b, [0x89, 0xde, 0xad, 0xa9, 0xe2, 0x9b, 0x69, 0x6a]);
const MF_MT_AUDIO_SAMPLES_PER_SECOND: GUID = guid(0x5faeeae7, 0x0290, 0x4c31, [0x9e, 0x8a, 0xc5, 0x34, 0xf6, 0x8d, 0x9d, 0xba]);
const MF_MT_AUDIO_BITS_PER_SAMPLE: GUID = guid(0xf2deb57f, 0x40fa, 0x4764, [0xaa, 0x33, 0xed, 0x4f, 0x2d, 0x1f, 0xf6, 0x69]);
const MF_MT_AUDIO_AVG_BYTES_PER_SECOND: GUID = guid(0x1aab75c8, 0xcfef, 0x451c, [0xab, 0x95, 0xac, 0x03, 0x4b, 0x8e, 0x17, 0x31]);
const MF_MT_AUDIO_BLOCK_ALIGNMENT: GUID = guid(0x322de230, 0x9eeb, 0x43bd, [0xab, 0x7a, 0xff, 0x41, 0x22, 0x51, 0x54, 0x1d]);
const MF_MT_AAC_PAYLOAD_TYPE: GUID = guid(0xbfbabe79, 0x7434, 0x4d1c, [0x94, 0xf0, 0x72, 0xa3, 0xb9, 0xe1, 0x71, 0x88]);
const MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION: GUID = guid(0x7632f0e6, 0x9538, 0x4d61, [0xac, 0xda, 0xea, 0x29, 0xc8, 0xc1, 0x44, 0x56]);
pub(crate) const MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS: GUID = guid(0xa634a91c, 0x822b, 0x41b9, [0xa4, 0x94, 0x4d, 0xe4, 0x64, 0x36, 0x12, 0xb0]);
const MF_TRANSCODE_CONTAINERTYPE: GUID = guid(0x150ff23f, 0x4abc, 0x478b, [0xac, 0x4f, 0xe1, 0x91, 0x6f, 0xba, 0x1c, 0xca]);
const MFTRANSCODECONTAINERTYPE_MPEG4: GUID = guid(0xdc6cd05d, 0xb9d0, 0x40ef, [0xbd, 0x35, 0xfa, 0x62, 0x2c, 0x1a, 0xb2, 0x8a]);
pub(crate) const MFMEDIATYPE_VIDEO: GUID = mfg(0x73646976);
pub(crate) const MFMEDIATYPE_AUDIO: GUID = mfg(0x73647561);
const MFVIDEOFORMAT_H264: GUID = mfg(0x34363248);
pub(crate) const MFVIDEOFORMAT_RGB32: GUID = mfg(0x16);
const MFAUDIOFORMAT_PCM: GUID = mfg(0x1);
const MFAUDIOFORMAT_AAC: GUID = mfg(0x1610);

const CLSID_MMDEVICEENUMERATOR: GUID = guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_IMMDEVICEENUMERATOR: GUID = guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_IAUDIOCLIENT: GUID = guid(0x1CB9AD4C, 0xDBFA, 0x4C32, [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2]);
const IID_IAUDIOCAPTURECLIENT: GUID = guid(0xC8ADBD64, 0xE71E, 0x48A0, [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17]);

pub(crate) const MF_VERSION: u32 = 0x0002_0070;

// ------------------------------------------------------------------ helpers
pub(crate) fn check(hr: HRESULT, what: &str) -> Result<(), String> {
    if hr < 0 {
        Err(tf!("{0} failed (0x{1})", what, format!("{:08X}", hr as u32)))
    } else {
        Ok(())
    }
}

type SetU32 = unsafe extern "system" fn(*mut c_void, *const GUID, u32) -> HRESULT;
type SetU64 = unsafe extern "system" fn(*mut c_void, *const GUID, u64) -> HRESULT;
type SetGuid = unsafe extern "system" fn(*mut c_void, *const GUID, *const GUID) -> HRESULT;

/// IMFAttributes setters (shared by media types and attribute stores).
pub(crate) unsafe fn set_u32(o: &Com, k: &GUID, v: u32) -> Result<(), String> {
    check(o.f::<SetU32>(21)(o.0, k, v), "SetUINT32")
}
pub(crate) unsafe fn set_u64(o: &Com, k: &GUID, v: u64) -> Result<(), String> {
    check(o.f::<SetU64>(22)(o.0, k, v), "SetUINT64")
}
pub(crate) unsafe fn set_guid(o: &Com, k: &GUID, v: &GUID) -> Result<(), String> {
    check(o.f::<SetGuid>(24)(o.0, k, v), "SetGUID")
}
pub(crate) unsafe fn media_type() -> Result<Com, String> {
    let mut p = std::ptr::null_mut();
    check(MFCreateMediaType(&mut p), "MFCreateMediaType")?;
    Ok(Com(p))
}
pub(crate) unsafe fn attributes(n: u32) -> Result<Com, String> {
    let mut p = std::ptr::null_mut();
    check(MFCreateAttributes(&mut p, n), "MFCreateAttributes")?;
    Ok(Com(p))
}

/// Media Foundation started for the lifetime of the value.
pub(crate) struct MfSession;
impl MfSession {
    pub(crate) fn start() -> Result<MfSession, String> {
        // these load on first use (build.rs), and calling a missing one would crash
        for dll in ["mfplat.dll", "mfreadwrite.dll"] {
            if unsafe { LoadLibraryW(wz(dll).as_ptr()) } == 0 {
                return Err(tf!("Screen recording needs Windows' Media Foundation, and this Windows doesn't have it ({0} is missing).", dll));
            }
        }
        check(unsafe { MFStartup(MF_VERSION, 0) }, "MFStartup")?;
        Ok(MfSession)
    }
}
impl Drop for MfSession {
    fn drop(&mut self) {
        unsafe { MFShutdown() };
    }
}

/// 100-ns ticks from the performance counter (the clock WASAPI timestamps use).
pub fn now_hns() -> i64 {
    unsafe {
        let (mut c, mut f) = (0i64, 0i64);
        QueryPerformanceCounter(&mut c);
        QueryPerformanceFrequency(&mut f);
        if f <= 0 {
            return 0;
        }
        ((c as i128 * 10_000_000) / f as i128) as i64
    }
}

// ------------------------------------------------------------------ DIB sections
/// A top-down 32bpp DIB section selected into its own memory DC.
pub struct Dib {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}
unsafe impl Send for Dib {}
impl Dib {
    pub fn new(w: i32, h: i32) -> Option<Dib> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let sdc = GetDC(0);
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, 0, 0);
            let dc = CreateCompatibleDC(sdc);
            ReleaseDC(0, sdc);
            if bmp == 0 || bits.is_null() || dc == 0 {
                if bmp != 0 {
                    DeleteObject(bmp);
                }
                if dc != 0 {
                    DeleteDC(dc);
                }
                return None;
            }
            let old = SelectObject(dc, bmp);
            Some(Dib { dc, bmp, old, bits: bits as *mut u8, w, h })
        }
    }
    pub fn pixels(&self) -> &[u8] {
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize)
        }
    }
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.w as usize * self.h as usize * 4)
        }
    }
    /// Copy a sub-rectangle (in DIB coordinates) as tightly packed BGRA with opaque alpha.
    pub fn crop(&self, r: &RECT) -> (u32, u32, Vec<u8>) {
        let l = r.left.clamp(0, self.w);
        let t = r.top.clamp(0, self.h);
        let rr = r.right.clamp(l, self.w);
        let b = r.bottom.clamp(t, self.h);
        let (cw, ch) = ((rr - l) as usize, (b - t) as usize);
        let px = self.pixels();
        let mut out = Vec::with_capacity(cw * ch * 4);
        for y in t as usize..b as usize {
            let row = &px[(y * self.w as usize + l as usize) * 4..(y * self.w as usize + rr as usize) * 4];
            out.extend_from_slice(row);
        }
        for a in out.iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
        (cw as u32, ch as u32, out)
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// Grab a rectangle of the screen (virtual screen coordinates).
pub fn grab(r: &RECT) -> Option<Dib> {
    let d = Dib::new(r.right - r.left, r.bottom - r.top)?;
    unsafe {
        let sdc = GetDC(0);
        BitBlt(d.dc, 0, 0, d.w, d.h, sdc, r.left, r.top, SRCCOPY | CAPTUREBLT);
        ReleaseDC(0, sdc);
    }
    Some(d)
}

pub fn virtual_screen() -> RECT {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
    }
}

// ------------------------------------------------------------------ PNG + clipboard
pub(crate) fn wic_factory() -> Result<Com, String> {
    let mut fp: *mut c_void = std::ptr::null_mut();
    check(unsafe { CoCreateInstance(&CLSID_WICIMAGINGFACTORY, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_IWICIMAGINGFACTORY, &mut fp) }, tr!("WIC factory"))?;
    Ok(Com(fp))
}

/// Encode top-down BGRA pixels (stride w*4) as a 24-bit PNG file.
pub fn save_png(path: &str, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    encode(path, &GUID_CONTAINERFORMATPNG, w, h, bgra, false)
}

/// Write a picture in the format its name asks for (PNG, JPEG or BMP), whole or not at all: into
/// a file next to it first, which then takes its place. PNG keeps transparency.
pub fn save_picture(path: &str, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    let kind = match ext_of(file_name(path)).as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => &GUID_CONTAINERFORMATJPEG,
        "bmp" | "dib" => &GUID_CONTAINERFORMATBMP,
        _ => &GUID_CONTAINERFORMATPNG,
    };
    let alpha = super::ink::has_alpha(bgra);
    write_whole(path, |tmp| {
        if alpha && *kind != GUID_CONTAINERFORMATPNG {
            let mut px = bgra.to_vec();
            super::ink::on_white(&mut px);
            return encode(tmp, kind, w, h, &px, false);
        }
        encode(tmp, kind, w, h, bgra, alpha)
    })
}

/// Let `write` make a file next to `path`, then put it in its place in one step.
pub fn write_whole(path: &str, write: impl FnOnce(&str) -> Result<(), String>) -> Result<(), String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(replaced: *const u16, with: *const u16, backup: *const u16, flags: u32, a: *mut c_void, b: *mut c_void) -> BOOL;
    }
    let tmp = format!("{path}.{}.tmp", unsafe { GetCurrentProcessId() });
    let res = write(&tmp).and_then(|_| unsafe {
        let (to, from) = (long_path(path), long_path(&tmp));
        // ReplaceFile keeps the old file's rights and attributes; not every file system has it
        if (path_exists(path) && ReplaceFileW(to.as_ptr(), from.as_ptr(), std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut()) != 0) || MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_REPLACE_EXISTING) != 0 {
            Ok(())
        } else {
            Err(last_error())
        }
    });
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Read a picture file (its first frame) as top-down BGRA.
pub fn load_picture(path: &str) -> Result<(u32, u32, Vec<u8>), String> {
    unsafe {
        type CreateDecoder = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, u32, u32, *mut *mut c_void) -> HRESULT;
        type GetFrame = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        type CreateConverter = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type ConvInit = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
        type GetSize = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
        type CopyPixels = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
        let f = wic_factory()?;
        let name = long_path(path);
        let mut p = std::ptr::null_mut();
        let hr = f.f::<CreateDecoder>(3)(f.0, name.as_ptr(), std::ptr::null(), GENERIC_READ, 0, &mut p);
        if hr < 0 {
            return Err(if path_exists(path) { tr!("This file isn't a picture that can be opened.").into() } else { tr!("The file isn't there any more.").into() });
        }
        let dec = Com(p);
        let mut p = std::ptr::null_mut();
        check(dec.f::<GetFrame>(13)(dec.0, 0, &mut p), tr!("Reading the picture"))?;
        let frame = Com(p);
        let mut p = std::ptr::null_mut();
        check(f.f::<CreateConverter>(10)(f.0, &mut p), tr!("Reading the picture"))?;
        let conv = Com(p);
        check(conv.f::<ConvInit>(8)(conv.0, frame.0, &GUID_WICPIXELFORMAT32BPPBGRA, 0, std::ptr::null_mut(), 0.0, 0), tr!("Reading the picture"))?;
        let (mut w, mut h) = (0u32, 0u32);
        check(conv.f::<GetSize>(3)(conv.0, &mut w, &mut h), tr!("Reading the picture"))?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 200_000_000 {
            return Err(tf!("The picture is too large to edit ({0} x {1}).", w, h));
        }
        let mut px = vec![0u8; w as usize * h as usize * 4];
        check(conv.f::<CopyPixels>(7)(conv.0, std::ptr::null(), w * 4, px.len() as u32, px.as_mut_ptr()), tr!("Reading the picture"))?;
        Ok((w, h, px))
    }
}

fn encode(path: &str, container: &GUID, w: u32, h: u32, bgra: &[u8], alpha: bool) -> Result<(), String> {
    if w == 0 || h == 0 || bgra.len() < w as usize * h as usize * 4 {
        return Err(tr!("empty image").into());
    }
    let format = if alpha { GUID_WICPIXELFORMAT32BPPBGRA } else { GUID_WICPIXELFORMAT24BPPBGR };
    let (stride, rgb) = if alpha {
        (w * 4, std::borrow::Cow::Borrowed(&bgra[..w as usize * h as usize * 4]))
    } else {
        let stride = (w * 3 + 3) & !3;
        let mut rgb = vec![0u8; stride as usize * h as usize];
        for y in 0..h as usize {
            let src = &bgra[y * w as usize * 4..(y + 1) * w as usize * 4];
            let dst = &mut rgb[y * stride as usize..y * stride as usize + w as usize * 3];
            for (d, s) in dst.chunks_exact_mut(3).zip(src.chunks_exact(4)) {
                d.copy_from_slice(&s[..3]);
            }
        }
        (stride, rgb.into())
    };
    unsafe {
        type CreateStream = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type InitFromFile = unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT;
        type CreateEncoder = unsafe extern "system" fn(*mut c_void, *const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
        type EncInit = unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> HRESULT;
        type NewFrame = unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut *mut c_void) -> HRESULT;
        type FrameInit = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
        type SetSize = unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT;
        type SetPixFmt = unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT;
        type WritePixels = unsafe extern "system" fn(*mut c_void, u32, u32, u32, *const u8) -> HRESULT;
        type Commit = unsafe extern "system" fn(*mut c_void) -> HRESULT;
        let factory = wic_factory()?;
        let mut sp = std::ptr::null_mut();
        check(factory.f::<CreateStream>(14)(factory.0, &mut sp), "CreateStream")?;
        let stream = Com(sp);
        let wpath = long_path(path);
        check(stream.f::<InitFromFile>(15)(stream.0, wpath.as_ptr(), GENERIC_WRITE), tr!("open output file"))?;
        let mut ep = std::ptr::null_mut();
        check(factory.f::<CreateEncoder>(8)(factory.0, container, std::ptr::null(), &mut ep), "CreateEncoder")?;
        let enc = Com(ep);
        check(enc.f::<EncInit>(3)(enc.0, stream.0, 2 /*WICBitmapEncoderNoCache*/), tr!("encoder Initialize"))?;
        let (mut fp, mut opts) = (std::ptr::null_mut(), std::ptr::null_mut());
        check(enc.f::<NewFrame>(10)(enc.0, &mut fp, &mut opts), "CreateNewFrame")?;
        let frame = Com(fp);
        let opts = Com(opts);
        check(frame.f::<FrameInit>(3)(frame.0, opts.0), tr!("frame Initialize"))?;
        check(frame.f::<SetSize>(4)(frame.0, w, h), "SetSize")?;
        let mut fmt = format;
        check(frame.f::<SetPixFmt>(6)(frame.0, &mut fmt), "SetPixelFormat")?;
        if fmt != format {
            return Err(tr!("the encoder refused the pixel format").into());
        }
        check(frame.f::<WritePixels>(10)(frame.0, h, stride, rgb.len() as u32, rgb.as_ptr()), "WritePixels")?;
        check(frame.f::<Commit>(12)(frame.0), tr!("frame Commit"))?;
        check(enc.f::<Commit>(11)(enc.0), tr!("encoder Commit"))?;
    }
    Ok(())
}

/// A picture on the clipboard; what is transparent becomes white there.
pub fn copy_picture(w: u32, h: u32, bgra: &[u8]) -> bool {
    if super::ink::has_alpha(bgra) {
        let mut px = bgra.to_vec();
        super::ink::on_white(&mut px);
        return copy_to_clipboard(0, w, h, &px);
    }
    copy_to_clipboard(0, w, h, bgra)
}

/// Put top-down BGRA pixels on the clipboard as CF_DIB (32bpp, bottom-up).
pub fn copy_to_clipboard(hwnd: HWND, w: u32, h: u32, bgra: &[u8]) -> bool {
    let row = w as usize * 4;
    let hdr = std::mem::size_of::<BITMAPINFOHEADER>();
    let size = hdr + row * h as usize;
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, size);
        if g == 0 {
            return false;
        }
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            GlobalFree(g);
            return false;
        }
        let bih = BITMAPINFOHEADER {
            biSize: hdr as u32,
            biWidth: w as i32,
            biHeight: h as i32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            biSizeImage: (row * h as usize) as u32,
            ..Default::default()
        };
        std::ptr::copy_nonoverlapping(&bih as *const _ as *const u8, p, hdr);
        for y in 0..h as usize {
            let src = &bgra[y * row..(y + 1) * row];
            let dst = p.add(hdr + (h as usize - 1 - y) * row);
            std::ptr::copy_nonoverlapping(src.as_ptr(), dst, row);
        }
        GlobalUnlock(g);
        let mut ok = false;
        for _ in 0..10 {
            if OpenClipboard(hwnd) != 0 {
                EmptyClipboard();
                ok = SetClipboardData(CF_DIB, g) != 0;
                CloseClipboard();
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if !ok {
            GlobalFree(g);
        }
        ok
    }
}

// ------------------------------------------------------------------ output names
/// `<known folder>\<sub>\<prefix> YYYY-MM-DD HHMMSS.<ext>`, creating the folder.
pub fn output_path(folder: &GUID, fallback: &str, sub: &str, prefix: &str, ext: &str) -> String {
    let base = known_folder(folder).unwrap_or_else(|| expand_env(fallback));
    let dir = join_path(&base, sub);
    let _ = std::fs::create_dir_all(&dir);
    unique_name(&dir, prefix, ext)
}

/// `<dir>\<prefix> YYYY-MM-DD HHMMSS.<ext>`, with " (n)" added if it exists.
pub(crate) fn unique_name(dir: &str, prefix: &str, ext: &str) -> String {
    let mut st = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut st) };
    let stem = format!("{prefix} {:04}-{:02}-{:02} {:02}{:02}{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
    let mut p = join_path(&dir, &format!("{stem}.{ext}"));
    let mut n = 2;
    while path_exists(&p) {
        p = join_path(&dir, &format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    p
}

// ------------------------------------------------------------------ MP4 writer
pub const FPS: u32 = 30;
pub const FRAME_HNS: i64 = 10_000_000 / FPS as i64;
pub const RATE: u32 = 48_000;

pub(crate) struct Writer {
    sw: Com,
    pub(crate) video: u32,
    pub(crate) audio: Option<u32>,
}

type WriteSample = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT;

impl Writer {
    /// `mbps`: video bitrate in Mbit/s, 0 = automatic (see video_bitrate).
    pub(crate) fn open(path: &str, w: u32, h: u32, audio: bool, hardware: bool, mbps: u32) -> Result<Writer, String> {
        unsafe {
            type AddStream = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> HRESULT;
            type SetInput = unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> HRESULT;
            type Begin = unsafe extern "system" fn(*mut c_void) -> HRESULT;
            let attrs = attributes(2)?;
            set_u32(&attrs, &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hardware as u32)?;
            set_guid(&attrs, &MF_TRANSCODE_CONTAINERTYPE, &MFTRANSCODECONTAINERTYPE_MPEG4)?;
            let url = wz(path);
            let mut p = std::ptr::null_mut();
            check(MFCreateSinkWriterFromURL(url.as_ptr(), std::ptr::null_mut(), attrs.0, &mut p), "MFCreateSinkWriterFromURL")?;
            let sw = Com(p);

            let size = ((w as u64) << 32) | h as u64;
            let rate = ((FPS as u64) << 32) | 1;
            let bitrate = video_bitrate(w as u32, h as u32, mbps);
            let out = media_type()?;
            set_guid(&out, &MF_MT_MAJOR_TYPE, &MFMEDIATYPE_VIDEO)?;
            set_guid(&out, &MF_MT_SUBTYPE, &MFVIDEOFORMAT_H264)?;
            set_u32(&out, &MF_MT_AVG_BITRATE, bitrate)?;
            set_u32(&out, &MF_MT_INTERLACE_MODE, 2)?;
            set_u64(&out, &MF_MT_FRAME_SIZE, size)?;
            set_u64(&out, &MF_MT_FRAME_RATE, rate)?;
            set_u64(&out, &MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            let mut video = 0u32;
            check(sw.f::<AddStream>(3)(sw.0, out.0, &mut video), tr!("AddStream (H.264)"))?;
            let inp = media_type()?;
            set_guid(&inp, &MF_MT_MAJOR_TYPE, &MFMEDIATYPE_VIDEO)?;
            set_guid(&inp, &MF_MT_SUBTYPE, &MFVIDEOFORMAT_RGB32)?;
            set_u32(&inp, &MF_MT_INTERLACE_MODE, 2)?;
            set_u64(&inp, &MF_MT_FRAME_SIZE, size)?;
            set_u64(&inp, &MF_MT_FRAME_RATE, rate)?;
            set_u64(&inp, &MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            set_u32(&inp, &MF_MT_DEFAULT_STRIDE, w * 4)?;
            set_u32(&inp, &MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            // Encoder rate control, passed to the encoder's ICodecAPI by the
            // sink writer: CBR at the chosen mean bitrate (the Microsoft
            // encoder does not pad: a static screen still takes little space),
            // with a 1.5x peak for encoders that honour it.
            let enc = attributes(3)?;
            set_u32(&enc, &CODECAPI_AVENC_COMMON_RATE_CONTROL_MODE, 0)?; // eAVEncCommonRateControlMode_CBR
            set_u32(&enc, &CODECAPI_AVENC_COMMON_MEAN_BIT_RATE, bitrate)?;
            set_u32(&enc, &CODECAPI_AVENC_COMMON_MAX_BIT_RATE, bitrate.saturating_add(bitrate / 2))?;
            if sw.f::<SetInput>(4)(sw.0, video, inp.0, enc.0) < 0 {
                // An encoder that rejects these settings: use its defaults.
                check(sw.f::<SetInput>(4)(sw.0, video, inp.0, std::ptr::null_mut()), tr!("SetInputMediaType (RGB32)"))?;
            }

            let mut audio_idx = None;
            if audio {
                let out = media_type()?;
                set_guid(&out, &MF_MT_MAJOR_TYPE, &MFMEDIATYPE_AUDIO)?;
                set_guid(&out, &MF_MT_SUBTYPE, &MFAUDIOFORMAT_AAC)?;
                set_u32(&out, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                set_u32(&out, &MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                set_u32(&out, &MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                set_u32(&out, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
                set_u32(&out, &MF_MT_AAC_PAYLOAD_TYPE, 0)?;
                set_u32(&out, &MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
                let mut a = 0u32;
                check(sw.f::<AddStream>(3)(sw.0, out.0, &mut a), tr!("AddStream (AAC)"))?;
                let inp = media_type()?;
                set_guid(&inp, &MF_MT_MAJOR_TYPE, &MFMEDIATYPE_AUDIO)?;
                set_guid(&inp, &MF_MT_SUBTYPE, &MFAUDIOFORMAT_PCM)?;
                set_u32(&inp, &MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                set_u32(&inp, &MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                set_u32(&inp, &MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                set_u32(&inp, &MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                set_u32(&inp, &MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
                check(sw.f::<SetInput>(4)(sw.0, a, inp.0, std::ptr::null_mut()), tr!("SetInputMediaType (PCM)"))?;
                audio_idx = Some(a);
            }
            check(sw.f::<Begin>(5)(sw.0), "BeginWriting")?;
            Ok(Writer { sw, video, audio: audio_idx })
        }
    }

    pub(crate) unsafe fn write(&self, stream: u32, data: &[u8], t: i64, d: i64) -> Result<(), String> {
        type Lock = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HRESULT;
        type Unlock = unsafe extern "system" fn(*mut c_void) -> HRESULT;
        type SetLen = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
        type AddBuffer = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
        type SetTime = unsafe extern "system" fn(*mut c_void, i64) -> HRESULT;
        let mut bp = std::ptr::null_mut();
        check(MFCreateMemoryBuffer(data.len() as u32, &mut bp), "MFCreateMemoryBuffer")?;
        let buf = Com(bp);
        let mut dst: *mut u8 = std::ptr::null_mut();
        let (mut max, mut cur) = (0u32, 0u32);
        check(buf.f::<Lock>(3)(buf.0, &mut dst, &mut max, &mut cur), tr!("buffer Lock"))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len().min(max as usize));
        buf.f::<Unlock>(4)(buf.0);
        check(buf.f::<SetLen>(6)(buf.0, data.len() as u32), "SetCurrentLength")?;
        let mut sp = std::ptr::null_mut();
        check(MFCreateSample(&mut sp), "MFCreateSample")?;
        let sample = Com(sp);
        check(sample.f::<AddBuffer>(42)(sample.0, buf.0), "AddBuffer")?;
        check(sample.f::<SetTime>(36)(sample.0, t), "SetSampleTime")?;
        check(sample.f::<SetTime>(38)(sample.0, d), "SetSampleDuration")?;
        check(self.sw.f::<WriteSample>(6)(self.sw.0, stream, sample.0), "WriteSample")
    }

    pub(crate) fn finalize(self) -> Result<(), String> {
        type Finalize = unsafe extern "system" fn(*mut c_void) -> HRESULT;
        unsafe { check(self.sw.f::<Finalize>(11)(self.sw.0), tr!("Finalize")) }
    }
}

// ------------------------------------------------------------------ audio capture
#[repr(C)]
struct WAVEFORMATEX {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

/// One WASAPI capture stream (microphone or system loopback), 48 kHz stereo float.
struct Source {
    client: Com,
    cap: Com,
    next: Option<i64>,
    /// Diagnostics: frames delivered, frames mixed, loudest sample.
    got: u64,
    mixed: u64,
    peak: f32,
}

impl Source {
    /// `loopback`: capture what the default render device plays; otherwise the default microphone.
    fn open(loopback: bool) -> Result<Source, String> {
        unsafe {
            let mut en: *mut c_void = std::ptr::null_mut();
            check(CoCreateInstance(&CLSID_MMDEVICEENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMMDEVICEENUMERATOR, &mut en), "MMDeviceEnumerator")?;
            let en = Com(en);
            type GetDef = unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT;
            let mut dev: *mut c_void = std::ptr::null_mut();
            check(en.f::<GetDef>(4)(en.0, if loopback { 0 } else { 1 }, 0, &mut dev), "GetDefaultAudioEndpoint")?;
            let dev = Com(dev);
            type Activate = unsafe extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> HRESULT;
            let mut cp: *mut c_void = std::ptr::null_mut();
            check(dev.f::<Activate>(3)(dev.0, &IID_IAUDIOCLIENT, CLSCTX_ALL, std::ptr::null_mut(), &mut cp), tr!("Activate IAudioClient"))?;
            let client = Com(cp);
            let wfx = WAVEFORMATEX { w_format_tag: 3, n_channels: 2, n_samples_per_sec: RATE, n_avg_bytes_per_sec: RATE * 8, n_block_align: 8, w_bits_per_sample: 32, cb_size: 0 };
            let mut flags = 0x8000_0000u32 | 0x0800_0000; // AUTOCONVERTPCM | SRC_DEFAULT_QUALITY
            if loopback {
                flags |= 0x0002_0000; // LOOPBACK
            }
            type Init = unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const WAVEFORMATEX, *const GUID) -> HRESULT;
            check(client.f::<Init>(3)(client.0, 0, flags, 10_000_000, 0, &wfx, std::ptr::null()), "IAudioClient::Initialize")?;
            type GetService = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
            let mut cc: *mut c_void = std::ptr::null_mut();
            check(client.f::<GetService>(14)(client.0, &IID_IAUDIOCAPTURECLIENT, &mut cc), "GetService(IAudioCaptureClient)")?;
            let cap = Com(cc);
            type Start = unsafe extern "system" fn(*mut c_void) -> HRESULT;
            check(client.f::<Start>(10)(client.0), "IAudioClient::Start")?;
            Ok(Source { client, cap, next: None, got: 0, mixed: 0, peak: 0.0 })
        }
    }

    /// Drain every pending packet into the mixer (or drop it when `on` is false).
    /// Returns false when the device went away.
    fn poll(&mut self, start: i64, mix: &mut Mixer, on: bool) -> bool {
        type NextSize = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
        type GetBuffer = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> HRESULT;
        type Release = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
        unsafe {
            for _ in 0..1000 {
                let mut n = 0u32;
                if self.cap.f::<NextSize>(5)(self.cap.0, &mut n) < 0 {
                    return false;
                }
                if n == 0 {
                    return true;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let (mut frames, mut flags, mut devpos, mut qpc) = (0u32, 0u32, 0u64, 0u64);
                if self.cap.f::<GetBuffer>(3)(self.cap.0, &mut data, &mut frames, &mut flags, &mut devpos, &mut qpc) < 0 {
                    return false;
                }
                let when = if qpc != 0 { qpc as i64 } else { now_hns() - frames as i64 * 10_000_000 / RATE as i64 };
                let at = (when - start) * RATE as i64 / 10_000_000;
                let resync = match self.next {
                    Some(nx) => flags & 1 != 0 || (at - nx).abs() > (RATE / 50) as i64,
                    None => true,
                };
                if resync {
                    self.next = Some(at);
                }
                let pos = self.next.unwrap_or(at);
                if on && flags & 2 == 0 && !data.is_null() && frames > 0 {
                    let s = std::slice::from_raw_parts(data as *const f32, frames as usize * 2);
                    self.peak = s.iter().fold(self.peak, |p, v| p.max(v.abs()));
                    self.mixed += frames as u64;
                    mix.add(pos, s);
                }
                self.got += frames as u64;
                self.next = Some(pos + frames as i64);
                self.cap.f::<Release>(4)(self.cap.0, frames);
            }
        }
        true
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        type Stop = unsafe extern "system" fn(*mut c_void) -> HRESULT;
        unsafe { self.client.f::<Stop>(11)(self.client.0) };
    }
}

/// Mixes sources on a timeline of absolute frame indexes (48 kHz since the
/// start clock). Frames nobody delivered stay silent.
pub(crate) struct Mixer {
    base: i64,
    buf: Vec<f32>,
}
impl Mixer {
    pub(crate) fn new() -> Mixer {
        Mixer { base: 0, buf: Vec::new() }
    }
    pub(crate) fn add(&mut self, at: i64, interleaved: &[f32]) {
        let frames = interleaved.len() / 2;
        for i in 0..frames {
            let rel = at + i as i64 - self.base;
            if rel < 0 {
                continue;
            }
            if rel > RATE as i64 * 10 {
                break; // nonsense timestamp; never buffer more than 10 s ahead
            }
            let k = rel as usize * 2;
            if k + 2 > self.buf.len() {
                self.buf.resize(k + 2, 0.0);
            }
            self.buf[k] += interleaved[i * 2];
            self.buf[k + 1] += interleaved[i * 2 + 1];
        }
    }
    /// Take the finished frames [base, upto) as 16-bit PCM; returns the start frame.
    pub(crate) fn take(&mut self, upto: i64) -> Option<(i64, Vec<i16>)> {
        let n = upto - self.base;
        if n <= 0 {
            return None;
        }
        let n = n as usize;
        if self.buf.len() < n * 2 {
            self.buf.resize(n * 2, 0.0);
        }
        let pcm: Vec<i16> = self.buf.drain(..n * 2).map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
        let at = self.base;
        self.base = upto;
        Some((at, pcm))
    }
}

// ------------------------------------------------------------------ recorder
/// Shared between the recording thread and the UI.
pub struct RecCtl {
    pub stop: AtomicBool,
    pub mic: AtomicBool,
    pub sys: AtomicBool,
    /// GetTickCount64() when the first frame was written (0 = not yet).
    pub started: AtomicU64,
}
impl RecCtl {
    pub fn new(mic: bool, sys: bool) -> Arc<RecCtl> {
        Arc::new(RecCtl { stop: AtomicBool::new(false), mic: AtomicBool::new(mic), sys: AtomicBool::new(sys), started: AtomicU64::new(0) })
    }
}

pub struct RecStats {
    pub seconds: f64,
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    pub audio: bool,
    pub notes: Vec<String>,
}

/// Biggest frame the H.264 encoder accepts; larger areas are scaled down.
fn output_size(w: i32, h: i32) -> (u32, u32) {
    let (mut w, mut h) = (w.max(2) as f64, h.max(2) as f64);
    let s = (4096.0 / w).min(2304.0 / h).min(1.0);
    w *= s;
    h *= s;
    ((w as u32) & !1, (h as u32) & !1)
}

/// Where a window that is being recorded is.
pub enum Place {
    At(RECT),
    /// Minimized, hidden or on another desktop.
    Hidden,
    Closed,
}
pub fn place_of(h: HWND) -> Place {
    unsafe {
        if IsWindow(h) == 0 {
            return Place::Closed;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
        if IsWindowVisible(h) == 0 || IsIconic(h) != 0 || cloaked != 0 {
            return Place::Hidden;
        }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(h, 9 /*DWMWA_EXTENDED_FRAME_BOUNDS*/, &mut r as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32) != 0 {
            GetWindowRect(h, &mut r);
        }
        if r.right - r.left < 2 || r.bottom - r.top < 2 {
            return Place::Hidden;
        }
        Place::At(r)
    }
}

/// Where a `w` x `h` area goes in the video, whose size stays the same while a window changes its own.
pub fn fitted(w: i32, h: i32, ow: i32, oh: i32) -> RECT {
    // (an odd size lost a pixel: cut it, scaling would blur everything)
    if (0..=1).contains(&(w - ow)) && (0..=1).contains(&(h - oh)) {
        return RECT { left: 0, top: 0, right: ow, bottom: oh };
    }
    let k = (ow as f64 / w.max(1) as f64).min(oh as f64 / h.max(1) as f64);
    let (fw, fh) = (((w as f64 * k).round() as i32).clamp(1, ow), ((h as f64 * k).round() as i32).clamp(1, oh));
    let (x, y) = ((ow - fw) / 2, (oh - fh) / 2);
    RECT { left: x, top: y, right: x + fw, bottom: y + fh }
}

/// Record `area` (virtual screen coordinates) into `path` until `ctl.stop` is set. With a window (`win`, else 0) the
/// area goes where it goes, and the recording ends when it is closed.
pub fn record(area: RECT, win: HWND, path: &str, audio: bool, ctl: Arc<RecCtl>) -> Result<RecStats, String> {
    unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
    let _mf = MfSession::start()?;
    let (ow, oh) = output_size(area.right - area.left, area.bottom - area.top);
    if ow < 2 || oh < 2 {
        return Err(tr!("The area is too small to record.").into());
    }
    let mbps = crate::config::get().rec_bitrate_mbps;
    let writer = match Writer::open(path, ow, oh, audio, true, mbps) {
        Ok(w) => w,
        Err(e) => {
            warn!("capture: hardware encoder setup failed ({e}); using software");
            let _ = std::fs::remove_file(path);
            Writer::open(path, ow, oh, audio, false, mbps)?
        }
    };
    let mut notes = Vec::new();
    let mut sources: [Option<Source>; 2] = [None, None]; // [mic, system]
    if audio {
        for (i, lb) in [(0usize, false), (1usize, true)] {
            match Source::open(lb) {
                Ok(s) => sources[i] = Some(s),
                Err(e) => {
                    let what = if lb { tr!("System audio") } else { tr!("Microphone") };
                    warn!("capture: {what} unavailable: {e}");
                    notes.push(tf!("{0} unavailable", what));
                }
            }
        }
    }
    let frame = Dib::new(ow as i32, oh as i32).ok_or(tr!("Couldn't allocate the frame buffer"))?;
    let mut area = area;
    let mut mix = Mixer::new();
    unsafe { timeBeginPeriod(1) };
    let sdc = unsafe { GetDC(0) };
    unsafe { SetStretchBltMode(frame.dc, HALFTONE) };
    let start = now_hns();
    let mut last_frame: i64 = -1;
    let mut frames = 0u64;
    let mut err: Option<String> = None;
    const LATENCY: i64 = RATE as i64 / 4; // keep 250 ms open for late audio packets
    loop {
        let stopping = ctl.stop.load(Ordering::SeqCst);
        if stopping && writer.audio.is_some() {
            // Give the last audio packets a moment to arrive before the final flush.
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        let now = now_hns() - start;
        let n = now / FRAME_HNS;
        if n != last_frame && !stopping {
            let seen = match if win != 0 { place_of(win) } else { Place::At(area) } {
                Place::At(r) => {
                    area = r;
                    true
                }
                // the last picture stays
                Place::Hidden => frames == 0,
                Place::Closed => {
                    ctl.stop.store(true, Ordering::SeqCst);
                    continue;
                }
            };
            unsafe {
                if seen {
                    let (aw, ah) = (area.right - area.left, area.bottom - area.top);
                    let (ow, oh) = (ow as i32, oh as i32);
                    let to = fitted(aw, ah, ow, oh);
                    let (tw, th) = (to.right - to.left, to.bottom - to.top);
                    let vs = virtual_screen();
                    if (tw, th) != (ow, oh) || area.left < vs.left || area.top < vs.top || area.right > vs.right || area.bottom > vs.bottom {
                        // beside it, and where there is no screen
                        BitBlt(frame.dc, 0, 0, ow, oh, 0, 0, 0, 0x42 /*BLACKNESS*/);
                    }
                    if aw - tw <= 1 && ah - th <= 1 && aw >= tw && ah >= th {
                        BitBlt(frame.dc, to.left, to.top, tw, th, sdc, area.left, area.top, SRCCOPY);
                    } else {
                        StretchBlt(frame.dc, to.left, to.top, tw, th, sdc, area.left, area.top, aw, ah, SRCCOPY);
                    }
                    draw_cursor(frame.dc, &area, &to);
                    GdiFlush();
                }
                if let Err(e) = writer.write(writer.video, frame.pixels(), n * FRAME_HNS, FRAME_HNS) {
                    err = Some(e);
                    break;
                }
            }
            last_frame = n;
            frames += 1;
            if frames == 1 {
                ctl.started.store(unsafe { GetTickCount64() }.max(1), Ordering::SeqCst);
            }
        }
        if let Some(a) = writer.audio {
            for (i, flag) in [(0usize, &ctl.mic), (1usize, &ctl.sys)] {
                if let Some(s) = sources[i].as_mut() {
                    if !s.poll(start, &mut mix, flag.load(Ordering::SeqCst)) {
                        sources[i] = None;
                    }
                }
            }
            let end = if stopping { (last_frame + 1) * FRAME_HNS * RATE as i64 / 10_000_000 } else { now * RATE as i64 / 10_000_000 - LATENCY };
            // Write in chunks of at least 20 ms (or everything when stopping).
            if end - mix.base >= (RATE / 50) as i64 || (stopping && end > mix.base) {
                if let Some((at, pcm)) = mix.take(end) {
                    let bytes = unsafe { std::slice::from_raw_parts(pcm.as_ptr() as *const u8, pcm.len() * 2) };
                    let t = at * 10_000_000 / RATE as i64;
                    let d = (at + (pcm.len() / 2) as i64) * 10_000_000 / RATE as i64 - t;
                    if let Err(e) = unsafe { writer.write(a, bytes, t, d) } {
                        err = Some(e);
                        break;
                    }
                }
            }
        }
        if stopping {
            break;
        }
        let next = (n + 1) * FRAME_HNS;
        let wait = (next - (now_hns() - start)) / 10_000;
        let wait = wait.clamp(1, 10); // poll audio at least every 10 ms
        std::thread::sleep(std::time::Duration::from_millis(wait as u64));
    }
    unsafe {
        ReleaseDC(0, sdc);
        timeEndPeriod(1);
    }
    for (name, s) in [("mic", &sources[0]), ("system", &sources[1])] {
        if let Some(s) = s {
            debug!("capture: {name} audio: {} frames captured, {} mixed, peak {:.3}", s.got, s.mixed, s.peak);
        }
    }
    drop(sources);
    let has_audio = writer.audio.is_some();
    let fin = writer.finalize();
    if let Some(e) = err {
        return Err(e);
    }
    fin?;
    Ok(RecStats { seconds: (last_frame + 1).max(0) as f64 * FRAME_HNS as f64 / 1e7, frames, width: ow, height: oh, audio: has_audio, notes })
}

/// Paint the mouse pointer into a captured frame.
unsafe fn draw_cursor(dc: HDC, area: &RECT, to: &RECT) {
    let scale = (to.right - to.left) as f64 / (area.right - area.left).max(1) as f64;
    let mut ci = CURSORINFO { cb_size: std::mem::size_of::<CURSORINFO>() as u32, flags: 0, h_cursor: 0, pt: POINT::default() };
    if GetCursorInfo(&mut ci) == 0 || ci.flags & 1 == 0 || ci.h_cursor == 0 {
        return;
    }
    let mut ii = ICONINFO { f_icon: 0, x_hotspot: 0, y_hotspot: 0, hbm_mask: 0, hbm_color: 0 };
    let (mut hx, mut hy) = (0, 0);
    if GetIconInfo(ci.h_cursor, &mut ii) != 0 {
        hx = ii.x_hotspot as i32;
        hy = ii.y_hotspot as i32;
        if ii.hbm_mask != 0 {
            DeleteObject(ii.hbm_mask);
        }
        if ii.hbm_color != 0 {
            DeleteObject(ii.hbm_color);
        }
    }
    let x = to.left + ((ci.pt.x - area.left) as f64 * scale) as i32 - hx;
    let y = to.top + ((ci.pt.y - area.top) as f64 * scale) as i32 - hy;
    DrawIconEx(dc, x, y, ci.h_cursor, 0, 0, 0, 0, DI_NORMAL);
}

/// H.264 bitrate in bit/s: the user's choice in Mbit/s, or automatic
/// (about 4 bits per pixel per second, 1..24 Mbit/s) when `mbps` is 0.
pub fn video_bitrate(w: u32, h: u32, mbps: u32) -> u32 {
    if mbps == 0 {
        (w as u64 * h as u64 * 4).clamp(1_000_000, 24_000_000) as u32
    } else {
        mbps.clamp(1, 100) * 1_000_000
    }
}
