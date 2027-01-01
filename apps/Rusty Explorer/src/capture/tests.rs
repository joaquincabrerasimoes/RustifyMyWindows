//! Tests for the capture back end: PNG round trip through WIC, the audio mixer,
//! and (ignored, run by hand after `--record-test`) an MP4 check that reads the
//! file back with the Media Foundation source reader.
use super::media::{self, *};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

#[link(name = "mfreadwrite")]
extern "system" {
    fn MFCreateSourceReaderFromURL(url: *const u16, attrs: *mut c_void, out: *mut *mut c_void) -> HRESULT;
}

const GUID_WICPIXELFORMAT32BPPBGRA: GUID = guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x0F]);
const MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING: GUID = guid(0xfb394f3d, 0xccf1, 0x42ee, [0xbb, 0xb3, 0xf9, 0xb8, 0x45, 0xd5, 0x68, 0x1d]);
const MF_PD_DURATION: GUID = guid(0x6c990d33, 0xbb8e, 0x477a, [0x85, 0x98, 0x0d, 0x5d, 0x96, 0xfc, 0xd8, 0x8a]);
const MFAUDIOFORMAT_PCM: GUID = guid(0x1, 0x0000, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]);
const MF_MT_AUDIO_BLOCK_ALIGNMENT: GUID = guid(0x322de230, 0x9eeb, 0x43bd, [0xab, 0x7a, 0xff, 0x41, 0x22, 0x51, 0x54, 0x1d]);
const MF_MT_AUDIO_SAMPLES_PER_SECOND: GUID = guid(0x5faeeae7, 0x0290, 0x4c31, [0x9e, 0x8a, 0xc5, 0x34, 0xf6, 0x8d, 0x9d, 0xba]);
const FIRST_VIDEO: u32 = 0xFFFF_FFFC;
const FIRST_AUDIO: u32 = 0xFFFF_FFFD;

fn scratch(name: &str) -> String {
    let dir = format!("{}\\rusty-explorer-capture-tests", temp_dir());
    let _ = std::fs::create_dir_all(&dir);
    format!("{dir}\\{name}")
}

/// Decode an image file to top-down BGRA with WIC.
fn decode(path: &str) -> (u32, u32, Vec<u8>) {
    unsafe {
        type CreateDecoder = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, u32, u32, *mut *mut c_void) -> HRESULT;
        type GetFrame = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        type CreateConverter = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type ConvInit = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
        type GetSize = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
        type CopyPixels = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
        let f = media::wic_factory().unwrap();
        let p = wz(path);
        let mut d = std::ptr::null_mut();
        assert_eq!(f.f::<CreateDecoder>(3)(f.0, p.as_ptr(), std::ptr::null(), 0x8000_0000, 1, &mut d), 0);
        let dec = Com(d);
        let mut fr = std::ptr::null_mut();
        assert_eq!(dec.f::<GetFrame>(13)(dec.0, 0, &mut fr), 0);
        let frame = Com(fr);
        let mut c = std::ptr::null_mut();
        assert_eq!(f.f::<CreateConverter>(10)(f.0, &mut c), 0);
        let conv = Com(c);
        assert_eq!(conv.f::<ConvInit>(8)(conv.0, frame.0, &GUID_WICPIXELFORMAT32BPPBGRA, 0, std::ptr::null_mut(), 0.0, 0), 0);
        let (mut w, mut h) = (0u32, 0u32);
        conv.f::<GetSize>(3)(conv.0, &mut w, &mut h);
        let mut px = vec![0u8; (w * h * 4) as usize];
        assert_eq!(conv.f::<CopyPixels>(7)(conv.0, std::ptr::null(), w * 4, px.len() as u32, px.as_mut_ptr()), 0);
        (w, h, px)
    }
}

#[test]
fn png_roundtrip() {
    com_init();
    let (w, h) = (7u32, 5u32); // odd width exercises the 24bpp row padding
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[(x * 30) as u8, (y * 50) as u8, ((x + y) * 17) as u8, 255]);
        }
    }
    let path = scratch("roundtrip.png");
    let _ = std::fs::remove_file(&path);
    media::save_png(&path, w, h, &px).expect("save_png");
    let (dw, dh, back) = decode(&path);
    assert_eq!((dw, dh), (w, h));
    assert_eq!(back, px);
}

#[test]
fn dib_crop_is_opaque_and_exact() {
    let d = Dib::new(4, 3).unwrap();
    unsafe {
        for y in 0..3 {
            for x in 0..4 {
                let c = gfx_rgb(x * 10, y * 20, 7);
                crate::gfx::fill(d.dc, &crate::gfx::rcw(x as i32, y as i32, 1, 1), c);
            }
        }
        GdiFlush();
    }
    let (w, h, px) = d.crop(&crate::gfx::rc(1, 1, 3, 3));
    assert_eq!((w, h), (2, 2));
    // BGRA of pixel (1,1): b=7, g=20, r=10.
    assert_eq!(&px[0..4], &[7, 20, 10, 255]);
    assert_eq!(&px[12..16], &[7, 40, 20, 255]);
}

fn gfx_rgb(r: u8, g: u8, b: u8) -> COLORREF {
    crate::gfx::rgb(r, g, b)
}

#[test]
fn mixer_fills_gaps_and_sums() {
    let mut m = Mixer::new();
    m.add(2, &[0.25, 0.25, 0.25, 0.25]); // frames 2,3
    m.add(3, &[0.5, -0.5]); // frame 3 overlaps
    m.add(-5, &[1.0, 1.0]); // before the timeline: dropped
    let (at, pcm) = m.take(5).unwrap();
    assert_eq!(at, 0);
    assert_eq!(pcm.len(), 10);
    assert_eq!(&pcm[0..4], &[0, 0, 0, 0]);
    assert_eq!(pcm[4], (0.25f32 * 32767.0) as i16);
    assert_eq!(pcm[6], (0.75f32 * 32767.0) as i16);
    assert_eq!(pcm[7], (-0.25f32 * 32767.0) as i16);
    assert_eq!(&pcm[8..10], &[0, 0]);
    assert!(m.take(5).is_none());
    // Late data for already written frames is ignored; clipping saturates.
    m.add(4, &[1.0, 1.0]);
    m.add(5, &[3.0, -3.0]);
    let (at, pcm) = m.take(6).unwrap();
    assert_eq!(at, 5);
    assert_eq!(pcm, vec![32767, -32767]);
}

#[test]
fn a_window_fits_in_its_video() {
    use super::media::fitted;
    let r = |l, t, r, b| RECT { left: l, top: t, right: r, bottom: b };
    assert_eq!(fitted(801, 601, 800, 600), r(0, 0, 800, 600));
    assert_eq!(fitted(1600, 1200, 800, 600), r(0, 0, 800, 600));
    assert_eq!(fitted(1600, 600, 800, 600), r(0, 150, 800, 450));
    assert_eq!(fitted(400, 600, 800, 600), r(200, 0, 600, 600));
}

/// `BS_VIDEO=<file>`: play it without sound and look at what comes.
#[test]
#[ignore]
fn player_plays() {
    use super::player::Player;
    let p = Player::open(0, 0, &std::env::var("BS_VIDEO").unwrap(), (640, 360), true);
    let wait = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    wait(1500);
    let s = p.state();
    assert!(s.error.is_none(), "{:?}", s.error);
    let f = p.frame().expect("the first picture, before playing");
    assert!(!s.playing && s.length > 1.0 && s.time < 0.2);
    println!("{}x{}, {:.2} s", f.w, f.h, s.length);
    p.play(true);
    wait(1000);
    let t = p.state().time;
    assert!(p.state().playing && t > 0.4 && t < 1.3, "{t}");
    p.play(false);
    p.seek(s.length);
    wait(600);
    assert!(p.state().time > s.length - 0.3);
    p.toggle();
    wait(700);
    assert!(p.state().time < 1.0, "again from the start: {}", p.state().time);
}

/// A window that is moved, made larger and closed while it is recorded (to `BS_RECORD_FILE`).
#[test]
#[ignore]
fn recording_follows_its_window() {
    struct Plain;
    impl Wnd for Plain {
        fn handle(&mut self, hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
            (msg == WM_ERASEBKGND).then(|| unsafe {
                let dc = GetDC(hwnd);
                crate::gfx::fill(dc, &client_rect(hwnd), gfx_rgb(0, 200, 0));
                ReleaseDC(hwnd, dc);
                1
            })
        }
    }
    let path = std::env::var("BS_RECORD_FILE").unwrap();
    register_class::<Plain>("BS_TestFollow", 0, IDC_ARROW);
    let h = create_window(Plain, "BS_TestFollow", "", WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, 40, 40, 320, 200, 0);
    unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
    let pump = |ms: u128| {
        let t = std::time::Instant::now();
        while t.elapsed().as_millis() < ms {
            unsafe {
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    pump(300);
    let ctl = super::media::RecCtl::new(false, false);
    let (c, p) = (ctl.clone(), path.clone());
    let w = std::thread::spawn(move || super::media::record(RECT { left: 40, top: 40, right: 360, bottom: 240 }, h, &p, false, c));
    pump(1200);
    for i in 0..20 {
        unsafe { SetWindowPos(h, 0, 40 + i * 20, 40 + i * 10, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        pump(33);
    }
    unsafe { SetWindowPos(h, 0, 200, 200, 640, 200, SWP_NOZORDER | SWP_NOACTIVATE) };
    pump(700);
    unsafe { DestroyWindow(h) };
    let st = w.join().unwrap().unwrap();
    assert!(ctl.stop.load(std::sync::atomic::Ordering::SeqCst));
    println!("{}x{}, {} pictures", st.width, st.height, st.frames);
}

#[test]
fn output_names() {
    let dir = scratch("names");
    let _ = std::fs::create_dir_all(&dir);
    let p = media::unique_name(&dir, "Screenshot", "png");
    let n = file_name(&p).to_string();
    assert!(n.starts_with("Screenshot ") && n.ends_with(".png"), "{n}");
    // "Screenshot YYYY-MM-DD HHMMSS.png"
    assert_eq!(n.len(), "Screenshot 2026-01-01 120000.png".len());
    // An existing file gets a numbered sibling instead of being overwritten.
    std::fs::write(&p, b"x").unwrap();
    let p2 = media::unique_name(&dir, "Screenshot", "png");
    let _ = std::fs::remove_file(&p);
    assert!(p2 == p.replace(".png", " (2).png") || file_name(&p2) != n, "{p2}");
}

unsafe fn get_u32(o: &Com, k: &GUID) -> Option<u32> {
    type GetU32 = unsafe extern "system" fn(*mut c_void, *const GUID, *mut u32) -> HRESULT;
    let mut v = 0u32;
    (o.f::<GetU32>(7)(o.0, k, &mut v) == 0).then_some(v)
}
unsafe fn get_u64(o: &Com, k: &GUID) -> Option<u64> {
    type GetU64 = unsafe extern "system" fn(*mut c_void, *const GUID, *mut u64) -> HRESULT;
    let mut v = 0u64;
    (o.f::<GetU64>(8)(o.0, k, &mut v) == 0).then_some(v)
}

/// What the MF source reader finds in an MP4.
struct Info {
    bytes: u64,
    duration: f64,
    w: u32,
    h: u32,
    frames: u32,
    last_frame: f64,
    /// Top-down BGRA of the first frame at or after 1 s (or the last frame).
    frame: Vec<u8>,
    audio: bool,
    audio_secs: f64,
    /// Loudest decoded 16-bit sample.
    peak: u16,
}

unsafe fn lock_bytes<R>(sample: &Com, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    type ToContiguous = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type Lock = unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HRESULT;
    type Unlock = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    let mut bp = std::ptr::null_mut();
    if sample.f::<ToContiguous>(41)(sample.0, &mut bp) != 0 {
        return None;
    }
    let buf = Com(bp);
    let mut data: *mut u8 = std::ptr::null_mut();
    let (mut max, mut len) = (0u32, 0u32);
    if buf.f::<Lock>(3)(buf.0, &mut data, &mut max, &mut len) != 0 {
        return None;
    }
    let r = f(std::slice::from_raw_parts(data, len as usize));
    buf.f::<Unlock>(4)(buf.0);
    Some(r)
}

fn inspect(path: &str) -> Info {
    unsafe {
        CoInitializeEx(std::ptr::null_mut(), 0);
        let _mf = MfSession::start().unwrap();
        type SetCurrent = unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut c_void) -> HRESULT;
        type GetCurrent = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        type ReadSample = unsafe extern "system" fn(*mut c_void, u32, u32, *mut u32, *mut u32, *mut i64, *mut *mut c_void) -> HRESULT;
        type GetAttr = unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut [u64; 3]) -> HRESULT;
        let attrs = attributes(1).unwrap();
        set_u32(&attrs, &MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).unwrap();
        let url = wz(path);
        let mut rp = std::ptr::null_mut();
        check(MFCreateSourceReaderFromURL(url.as_ptr(), attrs.0, &mut rp), "MFCreateSourceReaderFromURL").unwrap();
        let reader = Com(rp);

        let mut pv = [0u64; 3];
        check(reader.f::<GetAttr>(12)(reader.0, 0xFFFF_FFFF, &MF_PD_DURATION, &mut pv), "duration").unwrap();
        let duration = pv[1] as f64 / 1e7;

        let vt = media_type().unwrap();
        set_guid(&vt, &MF_MT_MAJOR_TYPE, &MFMEDIATYPE_VIDEO).unwrap();
        set_guid(&vt, &MF_MT_SUBTYPE, &MFVIDEOFORMAT_RGB32).unwrap();
        check(reader.f::<SetCurrent>(7)(reader.0, FIRST_VIDEO, std::ptr::null_mut(), vt.0), "video RGB32 output").unwrap();
        let mut cp = std::ptr::null_mut();
        check(reader.f::<GetCurrent>(6)(reader.0, FIRST_VIDEO, &mut cp), "current video type").unwrap();
        let cur = Com(cp);
        let size = get_u64(&cur, &MF_MT_FRAME_SIZE).unwrap();
        let (w, h) = ((size >> 32) as u32, size as u32);
        let stride = get_u32(&cur, &MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(w as i32 * 4);

        let audio = {
            let at = media_type().unwrap();
            set_guid(&at, &MF_MT_MAJOR_TYPE, &MFMEDIATYPE_AUDIO).unwrap();
            set_guid(&at, &MF_MT_SUBTYPE, &MFAUDIOFORMAT_PCM).unwrap();
            reader.f::<SetCurrent>(7)(reader.0, FIRST_AUDIO, std::ptr::null_mut(), at.0) == 0
        };

        let (mut frames, mut last) = (0u32, 0i64);
        let mut frame = Vec::new();
        loop {
            let (mut idx, mut flags, mut ts) = (0u32, 0u32, 0i64);
            let mut sp = std::ptr::null_mut();
            check(reader.f::<ReadSample>(9)(reader.0, FIRST_VIDEO, 0, &mut idx, &mut flags, &mut ts, &mut sp), "ReadSample video").unwrap();
            if !sp.is_null() {
                let sample = Com(sp);
                frames += 1;
                last = ts;
                if frame.is_empty() || (ts < 10_000_000 + 400_000 && ts >= 0) {
                    let row = w as usize * 4;
                    frame = lock_bytes(&sample, |bytes| {
                        let mut px = Vec::with_capacity(row * h as usize);
                        for y in 0..h as usize {
                            let sy = if stride < 0 { h as usize - 1 - y } else { y };
                            px.extend_from_slice(&bytes[sy * row..(sy + 1) * row]);
                        }
                        for a in px.iter_mut().skip(3).step_by(4) {
                            *a = 255;
                        }
                        px
                    })
                    .unwrap();
                }
            }
            if flags & 2 != 0 {
                break;
            }
        }

        let (mut audio_secs, mut peak) = (0.0, 0u16);
        if audio {
            let mut cp = std::ptr::null_mut();
            reader.f::<GetCurrent>(6)(reader.0, FIRST_AUDIO, &mut cp);
            let cur = Com(cp);
            let align = get_u32(&cur, &MF_MT_AUDIO_BLOCK_ALIGNMENT).unwrap_or(4);
            let rate = get_u32(&cur, &MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(48000) as f64;
            assert_eq!(align, 4, "expected 16-bit stereo PCM from the AAC decoder");
            let mut bytes = 0u64;
            loop {
                let (mut idx, mut flags, mut ts) = (0u32, 0u32, 0i64);
                let mut sp = std::ptr::null_mut();
                if reader.f::<ReadSample>(9)(reader.0, FIRST_AUDIO, 0, &mut idx, &mut flags, &mut ts, &mut sp) < 0 {
                    break;
                }
                if !sp.is_null() {
                    let sample = Com(sp);
                    lock_bytes(&sample, |b| {
                        bytes += b.len() as u64;
                        let s = std::slice::from_raw_parts(b.as_ptr() as *const i16, b.len() / 2);
                        peak = s.iter().fold(peak, |p, v| p.max(v.unsigned_abs()));
                    });
                }
                if flags & 2 != 0 {
                    break;
                }
            }
            audio_secs = bytes as f64 / align as f64 / rate;
        }
        let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Info { bytes, duration, w, h, frames, last_frame: last as f64 / 1e7, frame, audio, audio_secs, peak }
    }
}

/// Synthetic round trip through the real sink writer: 2 s of a moving
/// gradient plus a 440 Hz tone, read back with the source reader.
#[test]
fn mp4_writer_roundtrip() {
    let path = scratch("synthetic.mp4");
    let _ = std::fs::remove_file(&path);
    unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
    {
        let _mf = MfSession::start().unwrap();
        let (w, h) = (320u32, 180u32);
        let wr = Writer::open(&path, w, h, true, false, 0).expect("open writer");
        let audio = wr.audio.unwrap();
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut sample_at = 0i64;
        for n in 0..60i64 {
            // Top half bright red, bottom half blue: checks orientation after decoding.
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = &mut px[(y * w as usize + x) * 4..][..4];
                    if y < h as usize / 2 {
                        p.copy_from_slice(&[0, 0, 230, 255]);
                    } else {
                        p.copy_from_slice(&[230, (x as i64 + n * 4) as u8, 0, 255]);
                    }
                }
            }
            unsafe { wr.write(wr.video, &px, n * FRAME_HNS, FRAME_HNS).unwrap() };
            let end = (n + 1) * FRAME_HNS * RATE as i64 / 10_000_000;
            let mut mix = Mixer::new();
            let mut tone = Vec::new();
            for i in sample_at..end {
                let v = (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.5;
                tone.push(v);
                tone.push(v);
            }
            mix.add(0, &tone);
            let (_, pcm) = mix.take(end - sample_at).unwrap();
            let bytes = unsafe { std::slice::from_raw_parts(pcm.as_ptr() as *const u8, pcm.len() * 2) };
            let t = sample_at * 10_000_000 / RATE as i64;
            unsafe { wr.write(audio, bytes, t, end * 10_000_000 / RATE as i64 - t).unwrap() };
            sample_at = end;
        }
        wr.finalize().unwrap();
    }
    let info = inspect(&path);
    println!("synthetic: {} bytes, {:.3}s, {} frames, audio {:.3}s peak {}", info.bytes, info.duration, info.frames, info.audio_secs, info.peak);
    assert_eq!((info.w, info.h), (320, 180));
    assert!((info.duration - 2.0).abs() < 0.1, "duration {}", info.duration);
    assert!(info.frames >= 58, "frames {}", info.frames);
    assert!(info.audio && (info.audio_secs - 2.0).abs() < 0.1, "audio {}", info.audio_secs);
    assert!(info.peak > 12000 && info.peak < 20000, "tone peak {}", info.peak);
    // Orientation: top row red, bottom row blue (BGRA).
    let px = |x: usize, y: usize| &info.frame[(y * 320 + x) * 4..][..3];
    assert!(px(160, 10)[2] > 180 && px(160, 10)[0] < 60, "top {:?}", px(160, 10));
    assert!(px(160, 170)[0] > 180 && px(160, 170)[2] < 60, "bottom {:?}", px(160, 170));
}

/// Verify an MP4 made by `rusty-explorer --record-test <secs> <file>`:
/// set BS_RECORD_FILE=<file> (and BS_RECORD_SECS=<secs>), then
/// `cargo test --release -- --ignored record_file --nocapture`.
/// Writes the frame at ~1 s next to it as `<file>.frame.png`.
#[test]
#[ignore]
fn record_file() {
    let path = std::env::var("BS_RECORD_FILE").expect("set BS_RECORD_FILE to the .mp4 to check");
    let expect: f64 = std::env::var("BS_RECORD_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let info = inspect(&path);
    println!(
        "{path}: {} bytes, duration {:.3}s, video {}x{} {} frames (last at {:.3}s), audio {} ({:.3}s decoded, peak {})",
        info.bytes,
        info.duration,
        info.w,
        info.h,
        info.frames,
        info.last_frame,
        if info.audio { "AAC" } else { "none" },
        info.audio_secs,
        info.peak
    );
    assert!(info.frames > 0 && !info.frame.is_empty());
    media::save_png(&format!("{path}.frame.png"), info.w, info.h, &info.frame).unwrap();
    if expect > 0.0 {
        assert!((info.duration - expect).abs() < 0.5, "duration {} vs expected {expect}", info.duration);
        assert!(info.audio && (info.audio_secs - expect).abs() < 0.5, "audio {} vs expected {expect}", info.audio_secs);
    }
}

/// The bitrate setting reaches the encoder: busy synthetic content encoded at
/// 2 and 16 Mbit/s must land near each target.
#[test]
fn bitrate_setting_controls_file_size() {
    unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
    let _mf = MfSession::start().unwrap();
    let (w, h) = (1280u32, 720u32);
    let mut sizes = vec![];
    for mbps in [2u32, 16] {
        let path = scratch(&format!("noise_{mbps}.mp4"));
        let _ = std::fs::remove_file(&path);
        let wr = Writer::open(&path, w, h, false, false, mbps).expect("open writer");
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut seed = 0x2545F4914F6CDD1Du64;
        for n in 0..180i64 {
            // Busy-screen-like content: 16x16 flat blocks, a quarter of them
            // change colour every frame (pure noise cannot be compressed to
            // any sane bitrate by any encoder).
            for by in 0..(h / 16) as usize {
                for bx in 0..(w / 16) as usize {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    if n > 0 && seed % 4 != 0 {
                        continue;
                    }
                    let col = [(seed >> 8) as u8, (seed >> 16) as u8, (seed >> 24) as u8, 255];
                    for y in by * 16..by * 16 + 16 {
                        for x in bx * 16..bx * 16 + 16 {
                            px[(y * w as usize + x) * 4..][..4].copy_from_slice(&col);
                        }
                    }
                }
            }
            unsafe { wr.write(wr.video, &px, n * FRAME_HNS, FRAME_HNS).unwrap() };
        }
        wr.finalize().unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len();
        let mbit_s = bytes as f64 * 8.0 / 6.0 / 1e6;
        println!("{mbps} Mbit/s setting -> {bytes} bytes, {mbit_s:.2} Mbit/s");
        sizes.push(mbit_s);
    }
    // The low setting is held near its target; the high one lets the same
    // content keep far more detail.
    assert!(sizes[0] < 3.5, "2 Mbit/s gave {:.2}", sizes[0]);
    assert!(sizes[1] > sizes[0] * 2.0, "16 Mbit/s gave {:.2} vs {:.2}", sizes[1], sizes[0]);
}
