//! Media Foundation and WIC, called through their vtables: camera list, source reader, MP4 writer,
//! JPEG files.
#![allow(clippy::missing_safety_doc)]

use crate::gui::{wz, HRESULT};
use std::ffi::c_void;
use std::ptr::null_mut;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Guid(u32, u16, u16, [u8; 8]);

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
}
#[link(name = "mfplat", kind = "raw-dylib")]
extern "system" {
    fn MFStartup(version: u32, flags: u32) -> HRESULT;
    fn MFShutdown() -> HRESULT;
    fn MFCreateAttributes(out: *mut *mut c_void, n: u32) -> HRESULT;
    fn MFCreateMediaType(out: *mut *mut c_void) -> HRESULT;
    fn MFCreateSample(out: *mut *mut c_void) -> HRESULT;
    fn MFCreateMemoryBuffer(len: u32, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "mf", kind = "raw-dylib")]
extern "system" {
    fn MFEnumDeviceSources(attrs: *mut c_void, list: *mut *mut *mut c_void, n: *mut u32) -> HRESULT;
    fn MFCreateDeviceSource(attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "mfreadwrite", kind = "raw-dylib")]
extern "system" {
    fn MFCreateSourceReaderFromMediaSource(src: *mut c_void, attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    fn MFCreateSinkWriterFromURL(url: *const u16, stream: *mut c_void, attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(r: *mut c_void, flags: u32) -> HRESULT;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> HRESULT;
    fn CoTaskMemFree(p: *mut c_void);
}

const fn format(d1: u32) -> Guid {
    Guid(d1, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71])
}
const MT_MAJOR_TYPE: Guid = Guid(0x48eba18e, 0xf8c9, 0x4687, [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f]);
const MT_SUBTYPE: Guid = Guid(0xf7e34c9a, 0x42e8, 0x4714, [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5]);
const MT_AVG_BITRATE: Guid = Guid(0x20332624, 0xfb0d, 0x4d9e, [0xbd, 0x0d, 0xcb, 0xf6, 0x78, 0x6c, 0x10, 0x2e]);
const MT_INTERLACE_MODE: Guid = Guid(0xe2724bb8, 0xe676, 0x4806, [0xb4, 0xb2, 0xa8, 0xd6, 0xef, 0xb4, 0x4c, 0xcd]);
const MT_FRAME_SIZE: Guid = Guid(0x1652c33d, 0xd6b2, 0x4012, [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d]);
const MT_FRAME_RATE: Guid = Guid(0xc459a2e8, 0x3d2c, 0x4e44, [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0]);
const MT_PIXEL_ASPECT_RATIO: Guid = Guid(0xc6376a1e, 0x8d0a, 0x4027, [0xbe, 0x45, 0x6d, 0x9a, 0x0a, 0xd3, 0x9b, 0xb6]);
const MT_DEFAULT_STRIDE: Guid = Guid(0x644b4e48, 0x1e02, 0x4516, [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6]);
const MT_ALL_SAMPLES_INDEPENDENT: Guid = Guid(0xc9173739, 0x5e56, 0x461c, [0xb7, 0x13, 0x46, 0xfb, 0x99, 0x5c, 0xb9, 0x5f]);
const MT_AUDIO_NUM_CHANNELS: Guid = Guid(0x37e48bf5, 0x645e, 0x4c5b, [0x89, 0xde, 0xad, 0xa9, 0xe2, 0x9b, 0x69, 0x6a]);
const MT_AUDIO_SAMPLES_PER_SECOND: Guid = Guid(0x5faeeae7, 0x0290, 0x4c31, [0x9e, 0x8a, 0xc5, 0x34, 0xf6, 0x8d, 0x9d, 0xba]);
const MT_AUDIO_BITS_PER_SAMPLE: Guid = Guid(0xf2deb57f, 0x40fa, 0x4764, [0xaa, 0x33, 0xed, 0x4f, 0x2d, 0x1f, 0xf6, 0x69]);
const MT_AUDIO_AVG_BYTES_PER_SECOND: Guid = Guid(0x1aab75c8, 0xcfef, 0x451c, [0xab, 0x95, 0xac, 0x03, 0x4b, 0x8e, 0x17, 0x31]);
const MT_AUDIO_BLOCK_ALIGNMENT: Guid = Guid(0x322de230, 0x9eeb, 0x43bd, [0xab, 0x7a, 0xff, 0x41, 0x22, 0x51, 0x54, 0x1d]);
const ENABLE_HARDWARE_TRANSFORMS: Guid = Guid(0xa634a91c, 0x822b, 0x41b9, [0xa4, 0x94, 0x4d, 0xe4, 0x64, 0x36, 0x12, 0xb0]);
const DISABLE_THROTTLING: Guid = Guid(0x08b845d8, 0x2b74, 0x4afe, [0x9d, 0x53, 0xbe, 0x16, 0xd2, 0xd5, 0xae, 0x4f]);
const ENABLE_VIDEO_PROCESSING: Guid = Guid(0xfb394f3d, 0xccf1, 0x42ee, [0xbb, 0xb3, 0xf9, 0xb8, 0x45, 0xd5, 0x68, 0x1d]);
const SOURCE_TYPE: Guid = Guid(0xc60ac5fe, 0x252a, 0x478f, [0xa0, 0xef, 0xbc, 0x8f, 0xa5, 0xf7, 0xca, 0xd3]);
const SOURCE_VIDEO: Guid = Guid(0x8ac3587a, 0x4ae7, 0x42d8, [0x99, 0xe0, 0x0a, 0x60, 0x13, 0xee, 0xf9, 0x0f]);
const SOURCE_AUDIO: Guid = Guid(0x14dd9a1c, 0x7cff, 0x41be, [0xb1, 0xb9, 0xba, 0x1a, 0xc6, 0xec, 0xb5, 0x71]);
const SOURCE_AUDIO_ROLE: Guid = Guid(0xbc9d118e, 0x8c67, 0x4a18, [0x85, 0xd4, 0x12, 0xd3, 0x00, 0x40, 0x05, 0x52]);
const FRIENDLY_NAME: Guid = Guid(0x60d0e559, 0x52f8, 0x4fa2, [0xbb, 0xce, 0xac, 0xdb, 0x34, 0xa8, 0xec, 0x01]);
const SYMBOLIC_LINK: Guid = Guid(0x58f0aad8, 0x22bf, 0x4f8a, [0xbb, 0x3d, 0xd2, 0xc4, 0x97, 0x8c, 0x6e, 0x2f]);
const VIDEO: Guid = format(0x73646976);
const AUDIO: Guid = format(0x73647561);
const H264: Guid = format(0x34363248);
const RGB32: Guid = format(0x16);
const PCM: Guid = format(0x1);
const FLOAT: Guid = format(0x3);
const AAC: Guid = format(0x1610);

const FIRST_VIDEO: u32 = 0xFFFF_FFFC;
const FIRST_AUDIO: u32 = 0xFFFF_FFFD;

/// A failed call: what it was, and its HRESULT.
#[derive(Debug, Clone)]
pub struct Error(pub String, pub u32);

pub fn check(hr: HRESULT, what: &str) -> Result<(), Error> {
    if hr < 0 {
        Err(Error(tf!("{0} failed (0x{1})", what, format!("{:08X}", hr as u32)), hr as u32))
    } else {
        Ok(())
    }
}

/// An owned COM pointer.
struct Com(*mut c_void);
impl Com {
    /// The method at a vtable index.
    unsafe fn f<T: Copy>(&self, i: usize) -> T {
        let vtable = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*vtable.add(i))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { self.f::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
        }
    }
}

/// Call a function that returns a COM object through its last parameter.
fn create(what: &str, f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, Error> {
    let mut p = null_mut();
    check(f(&mut p), what)?;
    if p.is_null() {
        return Err(Error(tf!("{0} returned nothing", what), 0));
    }
    Ok(Com(p))
}

/// COM (multithreaded) and Media Foundation for the current thread.
pub struct Session;
impl Session {
    pub fn start() -> Result<Session, Error> {
        // these load on first use (build.rs), and calling a missing one would crash
        for dll in ["mfplat.dll", "mf.dll", "mfreadwrite.dll"] {
            if unsafe { LoadLibraryW(wz(dll).as_ptr()) } == 0 {
                return Err(Error(format!("Rusty Camera needs Windows' Media Foundation, and this Windows doesn't have it: {dll}"), 0));
            }
        }
        unsafe {
            CoInitializeEx(null_mut(), 0);
            if let Err(e) = check(MFStartup(0x0002_0070, 0), "MFStartup") {
                CoUninitialize();
                return Err(e);
            }
        }
        Ok(Session)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            MFShutdown();
            CoUninitialize();
        }
    }
}

// ---- IMFAttributes (media types and attribute stores) ----

type SetGuid = unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid) -> HRESULT;
impl Com {
    unsafe fn set_u32(&self, k: &Guid, v: u32) -> Result<(), Error> {
        check(self.f::<unsafe extern "system" fn(*mut c_void, *const Guid, u32) -> HRESULT>(21)(self.0, k, v), "SetUINT32")
    }
    /// Two numbers in one value: frame size, frame rate, aspect ratio.
    unsafe fn set_pair(&self, k: &Guid, a: u32, b: u32) -> Result<(), Error> {
        check(self.f::<unsafe extern "system" fn(*mut c_void, *const Guid, u64) -> HRESULT>(22)(self.0, k, (a as u64) << 32 | b as u64), "SetUINT64")
    }
    unsafe fn set_guid(&self, k: &Guid, v: &Guid) -> Result<(), Error> {
        check(self.f::<SetGuid>(24)(self.0, k, v), "SetGUID")
    }
    unsafe fn set_string(&self, k: &Guid, v: &str) -> Result<(), Error> {
        check(self.f::<unsafe extern "system" fn(*mut c_void, *const Guid, *const u16) -> HRESULT>(25)(self.0, k, wz(v).as_ptr()), "SetString")
    }
    unsafe fn get_u32(&self, k: &Guid) -> Option<u32> {
        let mut v = 0u32;
        (self.f::<unsafe extern "system" fn(*mut c_void, *const Guid, *mut u32) -> HRESULT>(7)(self.0, k, &mut v) >= 0).then_some(v)
    }
    unsafe fn get_pair(&self, k: &Guid) -> Option<(u32, u32)> {
        let mut v = 0u64;
        (self.f::<unsafe extern "system" fn(*mut c_void, *const Guid, *mut u64) -> HRESULT>(8)(self.0, k, &mut v) >= 0).then_some(((v >> 32) as u32, v as u32))
    }
    unsafe fn get_guid(&self, k: &Guid) -> Option<Guid> {
        let mut v = Guid(0, 0, 0, [0; 8]);
        (self.f::<unsafe extern "system" fn(*mut c_void, *const Guid, *mut Guid) -> HRESULT>(10)(self.0, k, &mut v) >= 0).then_some(v)
    }
    unsafe fn get_string(&self, k: &Guid) -> Option<String> {
        let (mut p, mut n) = (null_mut::<u16>(), 0u32);
        if self.f::<unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut u16, *mut u32) -> HRESULT>(13)(self.0, k, &mut p, &mut n) < 0 || p.is_null() {
            return None;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize));
        CoTaskMemFree(p as *mut c_void);
        Some(s)
    }
}

fn attributes() -> Result<Com, Error> {
    create("MFCreateAttributes", |p| unsafe { MFCreateAttributes(p, 4) })
}
fn media_type(major: &Guid, sub: &Guid) -> Result<Com, Error> {
    let t = create("MFCreateMediaType", |p| unsafe { MFCreateMediaType(p) })?;
    unsafe {
        t.set_guid(&MT_MAJOR_TYPE, major)?;
        t.set_guid(&MT_SUBTYPE, sub)?;
    }
    Ok(t)
}

// ---- devices ----

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub name: String,
    /// The symbolic link: the camera's stable id.
    pub id: String,
}

pub fn cameras() -> Result<Vec<Device>, Error> {
    unsafe {
        let a = attributes()?;
        a.set_guid(&SOURCE_TYPE, &SOURCE_VIDEO)?;
        let (mut list, mut n) = (null_mut::<*mut c_void>(), 0u32);
        check(MFEnumDeviceSources(a.0, &mut list, &mut n), "MFEnumDeviceSources")?;
        let mut out = vec![];
        for i in 0..n as usize {
            let d = Com(*list.add(i));
            if let Some(id) = d.get_string(&SYMBOLIC_LINK) {
                out.push(Device { name: d.get_string(&FRIENDLY_NAME).unwrap_or_else(|| tr!("Camera").into()), id });
            }
        }
        CoTaskMemFree(list as *mut c_void);
        Ok(out)
    }
}

/// An open device with its source reader. The device is released on drop.
struct Reader {
    reader: Com,
    source: Com,
    stream: u32,
}

impl Drop for Reader {
    fn drop(&mut self) {
        // IMFMediaSource::Shutdown turns the device (and its light) off
        unsafe { self.source.f::<unsafe extern "system" fn(*mut c_void) -> HRESULT>(12)(self.source.0) };
    }
}

impl Reader {
    fn open(device: &Com, stream: u32) -> Result<Reader, Error> {
        unsafe {
            let source = create(tr!("Opening the device"), |p| MFCreateDeviceSource(device.0, p))?;
            let a = attributes()?;
            if stream == FIRST_VIDEO {
                a.set_u32(&ENABLE_VIDEO_PROCESSING, 1)?;
            }
            let reader = create(tr!("Reading from the device"), |p| MFCreateSourceReaderFromMediaSource(source.0, a.0, p))?;
            Ok(Reader { reader, source, stream })
        }
    }
    fn native_type(&self, i: u32) -> Option<Com> {
        type F = unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> HRESULT;
        create("GetNativeMediaType", |p| unsafe { self.reader.f::<F>(5)(self.reader.0, self.stream, i, p) }).ok()
    }
    fn current_type(&self) -> Result<Com, Error> {
        type F = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        create("GetCurrentMediaType", |p| unsafe { self.reader.f::<F>(6)(self.reader.0, self.stream, p) })
    }
    fn set_type(&self, t: &Com) -> Result<(), Error> {
        type F = unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut c_void) -> HRESULT;
        check(unsafe { self.reader.f::<F>(7)(self.reader.0, self.stream, null_mut(), t.0) }, tr!("Setting the format"))
    }
    /// Wait for the next sample and hand its bytes to f. Returns the stream flags.
    fn read(&self, f: impl FnOnce(&[u8])) -> Result<u32, Error> {
        type Read = unsafe extern "system" fn(*mut c_void, u32, u32, *mut u32, *mut u32, *mut i64, *mut *mut c_void) -> HRESULT;
        type Lock = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HRESULT;
        unsafe {
            let (mut index, mut flags, mut time, mut sample) = (0u32, 0u32, 0i64, null_mut());
            let hr = self.reader.f::<Read>(9)(self.reader.0, self.stream, 0, &mut index, &mut flags, &mut time, &mut sample);
            let sample = Com(sample);
            check(hr, tr!("Reading from the device"))?;
            if flags & 3 != 0 {
                return Err(Error(tr!("The device stopped").into(), 0));
            }
            if !sample.0.is_null() {
                let buf = create("ConvertToContiguousBuffer", |p| sample.f::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT>(41)(sample.0, p))?;
                let (mut p, mut max, mut len) = (null_mut::<u8>(), 0u32, 0u32);
                check(buf.f::<Lock>(3)(buf.0, &mut p, &mut max, &mut len), tr!("Lock"))?;
                if !p.is_null() {
                    f(std::slice::from_raw_parts(p, len as usize));
                }
                buf.f::<unsafe extern "system" fn(*mut c_void) -> HRESULT>(4)(buf.0);
            }
            Ok(flags)
        }
    }
}

// ---- camera ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mode {
    pub w: u32,
    pub h: u32,
    /// Frames per second, as a fraction.
    pub num: u32,
    pub den: u32,
    index: u32,
}
impl Mode {
    pub fn fps(&self) -> f64 {
        self.num as f64 / self.den.max(1) as f64
    }
}

pub struct Camera {
    reader: Reader,
    /// One per resolution (its fastest), largest first.
    pub modes: Vec<Mode>,
    pub mode: Mode,
    stride: i32,
}

/// Top-down 32-bit BGRX.
#[derive(Default, Clone)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Camera {
    /// Open a camera at a resolution, or at the best one up to 1080p. `rate`: about so many pictures a second at the
    /// wanted resolution; 0: as many as there are.
    pub fn open(id: &str, want: Option<(u32, u32)>, rate: u32) -> Result<Camera, Error> {
        unsafe {
            let a = attributes()?;
            a.set_guid(&SOURCE_TYPE, &SOURCE_VIDEO)?;
            a.set_string(&SYMBOLIC_LINK, id)?;
            let reader = Reader::open(&a, FIRST_VIDEO)?;
            let mut modes: Vec<Mode> = vec![];
            for index in 0.. {
                let Some(t) = reader.native_type(index) else { break };
                let (Some((w, h)), Some((num, den))) = (t.get_pair(&MT_FRAME_SIZE), t.get_pair(&MT_FRAME_RATE)) else { continue };
                let m = Mode { w, h, num, den, index };
                match modes.iter_mut().find(|o| (o.w, o.h) == (w, h)) {
                    Some(o) if rate > 0 && want == Some((w, h)) => {
                        let far = |m: &Mode| (m.fps() - rate as f64).abs();
                        if far(&m) + 0.01 < far(&*o) {
                            *o = m;
                        }
                    }
                    Some(o) if m.fps() > o.fps() + 0.01 => *o = m,
                    Some(_) => {}
                    None => modes.push(m),
                }
            }
            modes.sort_by_key(|m| std::cmp::Reverse(m.w as u64 * m.h as u64));
            let mode = want
                .and_then(|s| modes.iter().find(|m| (m.w, m.h) == s))
                .or_else(|| modes.iter().find(|m| m.w <= 1920 && m.h <= 1080 && m.fps() > 23.0))
                .or(modes.first())
                .copied()
                .ok_or_else(|| Error(tr!("The camera reports no video formats").into(), 0))?;
            if let Some(t) = reader.native_type(mode.index) {
                reader.set_type(&t)?;
            }
            // the reader decodes and converts to RGB
            let out = media_type(&VIDEO, &RGB32)?;
            out.set_pair(&MT_FRAME_SIZE, mode.w, mode.h)?;
            out.set_pair(&MT_FRAME_RATE, mode.num, mode.den)?;
            if reader.set_type(&out).is_err() {
                reader.set_type(&media_type(&VIDEO, &RGB32)?)?;
            }
            let mut c = Camera { reader, modes, mode, stride: 0 };
            c.update_format()?;
            Ok(c)
        }
    }

    fn update_format(&mut self) -> Result<(), Error> {
        let t = self.reader.current_type()?;
        unsafe {
            if let Some((w, h)) = t.get_pair(&MT_FRAME_SIZE) {
                (self.mode.w, self.mode.h) = (w, h);
            }
            self.stride = t.get_u32(&MT_DEFAULT_STRIDE).map_or(self.mode.w as i32 * 4, |s| s as i32);
        }
        Ok(())
    }

    /// Wait for the next frame. false: nothing new came with this call.
    pub fn read(&mut self, out: &mut Frame) -> Result<bool, Error> {
        let (w, h, stride) = (self.mode.w as usize, self.mode.h as usize, self.stride);
        let pitch = stride.unsigned_abs() as usize;
        let mut got = false;
        let flags = self.reader.read(|data| {
            if w == 0 || h == 0 || pitch < w * 4 || data.len() < pitch * (h - 1) + w * 4 {
                return;
            }
            out.px.resize(w * h * 4, 0);
            for (y, row) in out.px.chunks_exact_mut(w * 4).enumerate() {
                // a negative stride is a bottom-up picture
                let line = if stride < 0 { h - 1 - y } else { y };
                row.copy_from_slice(&data[line * pitch..line * pitch + w * 4]);
            }
            (out.w, out.h) = (w as u32, h as u32);
            got = true;
        })?;
        if flags & 0x20 != 0 {
            self.update_format()?;
            // that frame was in the new format, read with the old one
            got = false;
        }
        Ok(got)
    }
}

// ---- microphone ----

pub const AUDIO_RATE: u32 = 48000;

/// The default microphone, delivered as 48 kHz 16-bit stereo.
pub struct Microphone {
    reader: Reader,
    rate: u32,
    channels: usize,
    bits: u32,
    float: bool,
    /// Resampler: position between the previous frame and the next one.
    pos: f64,
    prev: [f32; 2],
}

impl Microphone {
    pub fn open() -> Result<Microphone, Error> {
        unsafe {
            let a = attributes()?;
            a.set_guid(&SOURCE_TYPE, &SOURCE_AUDIO)?;
            a.set_u32(&SOURCE_AUDIO_ROLE, 0)?;
            let reader = Reader::open(&a, FIRST_AUDIO)?;
            let t = reader.current_type()?;
            let float = t.get_guid(&MT_SUBTYPE) == Some(FLOAT);
            let bits = t.get_u32(&MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(0);
            let channels = t.get_u32(&MT_AUDIO_NUM_CHANNELS).unwrap_or(0) as usize;
            let rate = t.get_u32(&MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(0);
            if channels == 0 || rate == 0 || !(float && bits == 32 || !float && matches!(bits, 16 | 24 | 32)) {
                return Err(Error(tr!("The microphone's format isn't supported").into(), 0));
            }
            Ok(Microphone { reader, rate, channels, bits, float, pos: 0.0, prev: [0.0; 2] })
        }
    }

    pub fn read(&mut self) -> Result<Vec<i16>, Error> {
        let (bytes, channels, float) = (self.bits as usize / 8, self.channels, self.float);
        let step = self.rate as f64 / AUDIO_RATE as f64;
        let (mut pos, mut prev) = (self.pos, self.prev);
        let mut out = vec![];
        self.reader.read(|data| {
            let sample = |b: &[u8]| match (float, bytes) {
                (true, _) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                (_, 2) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
                (_, 3) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) as f64 / 2147483648.0) as f32,
                _ => (i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 / 2147483648.0) as f32,
            };
            for frame in data.chunks_exact(bytes * channels) {
                let l = sample(frame);
                let r = if channels > 1 { sample(&frame[bytes..]) } else { l };
                while pos < 1.0 {
                    for (a, b) in prev.iter().zip([l, r]) {
                        let v = a + (b - a) * pos as f32;
                        out.push((v * 32767.0).clamp(-32768.0, 32767.0) as i16);
                    }
                    pos += step;
                }
                pos -= 1.0;
                prev = [l, r];
            }
        })?;
        (self.pos, self.prev) = (pos, prev);
        Ok(out)
    }
}

// ---- MP4 writer ----

pub struct Writer {
    writer: Com,
    video: u32,
    audio: Option<u32>,
    /// Size of the encoded picture (even numbers, as H.264 needs).
    pub w: u32,
    pub h: u32,
}

impl Writer {
    pub fn new(path: &str, w: u32, h: u32, num: u32, den: u32, with_audio: bool) -> Result<Writer, Error> {
        type AddStream = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> HRESULT;
        type SetInput = unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> HRESULT;
        let (w, h) = (w & !1, h & !1);
        unsafe {
            let a = attributes()?;
            a.set_u32(&ENABLE_HARDWARE_TRANSFORMS, 1)?;
            // a silent microphone must not hold the video back
            a.set_u32(&DISABLE_THROTTLING, 1)?;
            let writer = create(tr!("Creating the video file"), |p| MFCreateSinkWriterFromURL(wz(path).as_ptr(), null_mut(), a.0, p))?;
            let add = |out: &Com, input: &Com| -> Result<u32, Error> {
                let mut i = 0u32;
                check(writer.f::<AddStream>(3)(writer.0, out.0, &mut i), "AddStream")?;
                check(writer.f::<SetInput>(4)(writer.0, i, input.0, null_mut()), "SetInputMediaType")?;
                Ok(i)
            };
            let size = |t: &Com| -> Result<(), Error> {
                t.set_u32(&MT_INTERLACE_MODE, 2)?;
                t.set_pair(&MT_FRAME_SIZE, w, h)?;
                t.set_pair(&MT_FRAME_RATE, num, den)?;
                t.set_pair(&MT_PIXEL_ASPECT_RATIO, 1, 1)
            };
            let out = media_type(&VIDEO, &H264)?;
            out.set_u32(&MT_AVG_BITRATE, (w as u64 * h as u64 * 5).clamp(2_000_000, 40_000_000) as u32)?;
            size(&out)?;
            let input = media_type(&VIDEO, &RGB32)?;
            size(&input)?;
            input.set_u32(&MT_DEFAULT_STRIDE, w * 4)?;
            input.set_u32(&MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            let video = add(&out, &input)?;
            let mut audio = None;
            if with_audio {
                let sound = |t: &Com| -> Result<(), Error> {
                    t.set_u32(&MT_AUDIO_NUM_CHANNELS, 2)?;
                    t.set_u32(&MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE)?;
                    t.set_u32(&MT_AUDIO_BITS_PER_SAMPLE, 16)
                };
                let out = media_type(&AUDIO, &AAC)?;
                sound(&out)?;
                out.set_u32(&MT_AUDIO_AVG_BYTES_PER_SECOND, 24000)?;
                let input = media_type(&AUDIO, &PCM)?;
                sound(&input)?;
                input.set_u32(&MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                input.set_u32(&MT_AUDIO_AVG_BYTES_PER_SECOND, AUDIO_RATE * 4)?;
                audio = Some(add(&out, &input)?);
            }
            check(writer.f::<unsafe extern "system" fn(*mut c_void) -> HRESULT>(5)(writer.0), "BeginWriting")?;
            Ok(Writer { writer, video, audio, w, h })
        }
    }

    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    /// Times are in 100 ns units.
    pub fn frame(&self, f: &Frame, time: i64, duration: i64) -> Result<(), Error> {
        let row = self.w as usize * 4;
        self.write(self.video, row * self.h as usize, time, duration, |dst| {
            for (d, s) in dst.chunks_exact_mut(row).zip(f.px.chunks_exact(f.w as usize * 4)) {
                d.copy_from_slice(&s[..row]);
            }
        })
    }

    pub fn sound(&self, pcm: &[i16], time: i64, duration: i64) -> Result<(), Error> {
        let Some(stream) = self.audio else { return Ok(()) };
        self.write(stream, pcm.len() * 2, time, duration, |dst| {
            for (d, s) in dst.chunks_exact_mut(2).zip(pcm) {
                d.copy_from_slice(&s.to_le_bytes());
            }
        })
    }

    fn write(&self, stream: u32, len: usize, time: i64, duration: i64, fill: impl FnOnce(&mut [u8])) -> Result<(), Error> {
        type Lock = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HRESULT;
        type SetTime = unsafe extern "system" fn(*mut c_void, i64) -> HRESULT;
        if len == 0 {
            return Ok(());
        }
        unsafe {
            let buf = create("MFCreateMemoryBuffer", |p| MFCreateMemoryBuffer(len as u32, p))?;
            let mut p = null_mut::<u8>();
            check(buf.f::<Lock>(3)(buf.0, &mut p, null_mut(), null_mut()), tr!("Lock"))?;
            fill(std::slice::from_raw_parts_mut(p, len));
            buf.f::<unsafe extern "system" fn(*mut c_void) -> HRESULT>(4)(buf.0);
            check(buf.f::<unsafe extern "system" fn(*mut c_void, u32) -> HRESULT>(6)(buf.0, len as u32), "SetCurrentLength")?;
            let sample = create("MFCreateSample", |p| MFCreateSample(p))?;
            check(sample.f::<unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT>(42)(sample.0, buf.0), "AddBuffer")?;
            check(sample.f::<SetTime>(36)(sample.0, time), "SetSampleTime")?;
            check(sample.f::<SetTime>(38)(sample.0, duration), "SetSampleDuration")?;
            check(self.writer.f::<unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT>(6)(self.writer.0, stream, sample.0), "WriteSample")
        }
    }

    /// Finish the file; without this it can't be played.
    pub fn finish(self) -> Result<(), Error> {
        check(unsafe { self.writer.f::<unsafe extern "system" fn(*mut c_void) -> HRESULT>(11)(self.writer.0) }, tr!("Finishing the video file"))
    }
}

// ---- photos ----

pub fn save_jpeg(path: &str, f: &Frame) -> Result<(), Error> {
    const CLSID_WIC: Guid = Guid(0xCACAF262, 0x9370, 0x4615, [0xA1, 0x3B, 0x9F, 0x55, 0x39, 0xDA, 0x4C, 0x0A]);
    const IID_WIC: Guid = Guid(0xEC5EC8A9, 0xC395, 0x4314, [0x9C, 0x77, 0x54, 0xD7, 0xA9, 0x35, 0xFF, 0x70]);
    const JPEG: Guid = Guid(0x19E4A5AA, 0x5662, 0x4FC5, [0xA0, 0xC0, 0x17, 0x58, 0x02, 0x8E, 0x10, 0x57]);
    const BGR24: Guid = Guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x0C]);
    type New = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type FromFile = unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT;
    type NewEncoder = unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid, *mut *mut c_void) -> HRESULT;
    type Init = unsafe extern "system" fn(*mut c_void, *mut c_void, u32) -> HRESULT;
    type NewFrame = unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut *mut c_void) -> HRESULT;
    type FrameInit = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
    type SetSize = unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT;
    type SetFormat = unsafe extern "system" fn(*mut c_void, *mut Guid) -> HRESULT;
    type WritePixels = unsafe extern "system" fn(*mut c_void, u32, u32, u32, *const u8) -> HRESULT;
    type Commit = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    let (w, h) = (f.w as usize, f.h as usize);
    if w == 0 || h == 0 || f.px.len() < w * h * 4 {
        return Err(Error(tr!("There is no picture to save").into(), 0));
    }
    let stride = (w * 3 + 3) & !3;
    let mut bgr = vec![0u8; stride * h];
    for (d, s) in bgr.chunks_exact_mut(stride).zip(f.px.chunks_exact(w * 4)) {
        for (d, s) in d.chunks_exact_mut(3).zip(s.chunks_exact(4)) {
            d.copy_from_slice(&s[..3]);
        }
    }
    unsafe {
        let factory = create("WIC", |p| CoCreateInstance(&CLSID_WIC, null_mut(), 1, &IID_WIC, p))?;
        let stream = create("CreateStream", |p| factory.f::<New>(14)(factory.0, p))?;
        check(stream.f::<FromFile>(15)(stream.0, wz(path).as_ptr(), 0x4000_0000), tr!("Creating the photo file"))?;
        let enc = create("CreateEncoder", |p| factory.f::<NewEncoder>(8)(factory.0, &JPEG, std::ptr::null(), p))?;
        check(enc.f::<Init>(3)(enc.0, stream.0, 2), tr!("Initialize"))?;
        let mut options = null_mut();
        let frame = create("CreateNewFrame", |p| enc.f::<NewFrame>(10)(enc.0, p, &mut options))?;
        let options = Com(options);
        check(frame.f::<FrameInit>(3)(frame.0, options.0), tr!("Initialize"))?;
        check(frame.f::<SetSize>(4)(frame.0, f.w, f.h), "SetSize")?;
        let mut fmt = BGR24;
        check(frame.f::<SetFormat>(6)(frame.0, &mut fmt), "SetPixelFormat")?;
        if fmt != BGR24 {
            return Err(Error(tr!("The JPEG encoder refused the picture's format").into(), 0));
        }
        check(frame.f::<WritePixels>(10)(frame.0, f.h, stride as u32, bgr.len() as u32, bgr.as_ptr()), "WritePixels")?;
        check(frame.f::<Commit>(12)(frame.0), "Commit")?;
        check(enc.f::<Commit>(11)(enc.0), "Commit")
    }
}
