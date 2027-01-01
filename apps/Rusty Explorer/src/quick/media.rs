//! Media controls for Quick Settings: the current media session of
//! Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager
//! (title, artist, playback state, album art) and previous / play-pause / next.
//! Runs on the Quick Settings worker thread (MTA).
use super::winrt::{self, iid};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::Arc;

const CLASS_MANAGER: &str = "Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager";
const IID_MANAGER_STATICS: GUID = iid("2050c4ee-11a0-57de-aed7-c97c70338245");
const IID_STREAM: GUID = iid("0000000c-0000-0000-c000-000000000046");
const CLSID_WIC: GUID = iid("cacaf262-9370-4615-a13b-9f5539da4c0a");
const IID_WIC: GUID = iid("ec5ec8a9-c395-4314-9c77-54d7a935ff70");
const WIC_PBGRA: GUID = iid("6fddc324-4e03-4bfe-b185-3d77768dc910");

#[link(name = "shcore", kind = "raw-dylib")]
extern "system" {
    fn CreateStreamOverRandomAccessStream(ras: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

/// Square album art, top-down premultiplied BGRA.
pub struct Thumb {
    pub size: i32,
    pub px: Vec<u8>,
}

#[derive(Clone, Default)]
pub struct MediaInfo {
    /// SourceAppUserModelId of the session ("Spotify.exe", a package AUMID...).
    pub app_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_toggle: bool,
    pub thumb: Option<Arc<Thumb>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MediaCmd {
    Prev,
    PlayPause,
    Next,
    Stop,
    Play,
    Pause,
    FastForward,
    Rewind,
}

pub const THUMB_PX: i32 = 128;

/// Worker-side state: the session manager is requested once.
#[derive(Default)]
pub struct Ctx {
    mgr: Option<Com>,
    tried: bool,
    last_app: String,
    thumb_key: String,
    thumb: Option<Arc<Thumb>>,
}

impl Ctx {
    fn manager(&mut self) -> Option<&Com> {
        if self.mgr.is_none() && !self.tried {
            self.tried = true;
            let st = winrt::factory(CLASS_MANAGER, &IID_MANAGER_STATICS)?;
            // RequestAsync
            self.mgr = winrt::await_obj(winrt::get_obj(&st, 6), 3000);
            if self.mgr.is_none() {
                // Allow a retry later (the media service may have been starting).
                self.tried = false;
            }
        }
        self.mgr.as_ref()
    }

    fn session(&mut self) -> Option<Com> {
        let m = self.manager()?;
        // GetCurrentSession
        winrt::get_obj(m, 6)
    }

    /// Read the current session (None when nothing is playing / no session).
    pub fn query(&mut self) -> Option<MediaInfo> {
        let s = self.session()?;
        let mut info = MediaInfo { app_id: winrt::get_string(&s, 6), ..Default::default() };
        if let Some(pb) = winrt::get_obj(&s, 9) {
            // PlaybackStatus: 4 = Playing
            info.playing = winrt::get_i32(&pb, 7) == Some(4);
            if let Some(c) = winrt::get_obj(&pb, 6) {
                info.can_next = winrt::get_bool(&c, 12).unwrap_or(false);
                info.can_prev = winrt::get_bool(&c, 13).unwrap_or(false);
                info.can_toggle = winrt::get_bool(&c, 16).unwrap_or(false);
            }
        }
        // TryGetMediaPropertiesAsync
        if let Some(props) = winrt::await_obj(winrt::get_obj(&s, 7), 1500) {
            info.title = winrt::get_string(&props, 6);
            info.artist = winrt::get_string(&props, 9);
            if info.artist.is_empty() {
                info.artist = winrt::get_string(&props, 8);
            }
            info.album = winrt::get_string(&props, 10);
            let key = format!("{}\u{1f}{}\u{1f}{}\u{1f}{}", info.app_id, info.title, info.artist, info.album);
            if key != self.thumb_key {
                self.thumb_key = key;
                self.thumb = winrt::get_obj(&props, 15).and_then(|r| load_thumb(&r)).map(Arc::new);
            }
            info.thumb = self.thumb.clone();
        }
        Some(info)
    }

    pub fn command(&mut self, cmd: MediaCmd) {
        let Some(mgr) = self.manager() else { return };
        let current = winrt::get_obj(mgr, 6);
        let sessions = winrt::get_obj(mgr, 7).map(|v| winrt::vector_items(&v)).unwrap_or_default();
        let current_id = current.as_ref().map(|s| winrt::get_string(s, 6)).unwrap_or_default();
        let mut candidates = Vec::new();
        if let Some(s) = current { candidates.push(s); }
        let mut playing = Vec::new();
        let mut remembered = Vec::new();
        for s in sessions {
            let id = winrt::get_string(&s, 6);
            if id == current_id { continue; }
            if id == self.last_app { remembered.push(s); }
            else if winrt::get_obj(&s, 9).is_some_and(|p| winrt::get_i32(&p, 7) == Some(4)) { playing.push(s); }
            // An idle unrelated session should not take a headset key.
        }
        // Current wins; after that, another playing session, then the last successful one.
        candidates.splice(candidates.len().., playing);
        candidates.extend(remembered);
        for s in candidates {
            if !enabled(&s, cmd) { continue; }
            if winrt::await_bool(winrt::get_obj(&s, command_slot(cmd)), 2000) == Some(true) {
                self.last_app = winrt::get_string(&s, 6);
                break;
            }
        }
    }
}

fn command_slot(cmd: MediaCmd) -> usize {
    match cmd {
        MediaCmd::Play => 10,
        MediaCmd::Pause => 11,
        MediaCmd::Stop => 12,
        MediaCmd::FastForward => 14,
        MediaCmd::Rewind => 15,
        MediaCmd::Next => 16,
        MediaCmd::Prev => 17,
        MediaCmd::PlayPause => 20,
    }
}

fn enabled(s: &Com, cmd: MediaCmd) -> bool {
    let Some(c) = winrt::get_obj(s, 9).and_then(|p| winrt::get_obj(&p, 6)) else { return false };
    let slot = match cmd {
        MediaCmd::Play => 6,
        MediaCmd::Pause => 7,
        MediaCmd::Stop => 8,
        MediaCmd::FastForward => 10,
        MediaCmd::Rewind => 11,
        MediaCmd::Next => 12,
        MediaCmd::Prev => 13,
        MediaCmd::PlayPause => 16,
    };
    winrt::get_bool(&c, slot).unwrap_or(false)
}

/// Open the thumbnail stream reference and decode it into a square image.
fn load_thumb(r: &Com) -> Option<Thumb> {
    // IRandomAccessStreamReference::OpenReadAsync
    let ras = winrt::await_obj(winrt::get_obj(r, 6), 2000)?;
    let mut st: *mut c_void = std::ptr::null_mut();
    if unsafe { CreateStreamOverRandomAccessStream(ras.0, &IID_STREAM, &mut st) } != 0 || st.is_null() {
        return None;
    }
    let stream = Com(st);
    decode_square(&stream, THUMB_PX)
}

/// Decode an image stream, scaled to cover a `side` x `side` square and centre-cropped.
fn decode_square(stream: &Com, side: i32) -> Option<Thumb> {
    unsafe {
        type FromStream = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut *mut c_void) -> HRESULT;
        type GetFrame = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        type Create = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type ConvInit = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
        type ScalerInit = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> HRESULT;
        type GetSize = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
        type CopyPixels = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
        let mut fp: *mut c_void = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_WIC, std::ptr::null_mut(), CLSCTX_ALL, &IID_WIC, &mut fp) != 0 || fp.is_null() {
            return None;
        }
        let f = Com(fp);
        let mut dec: *mut c_void = std::ptr::null_mut();
        // WICDecodeMetadataCacheOnLoad = 1
        if f.f::<FromStream>(4)(f.0, stream.0, std::ptr::null(), 1, &mut dec) != 0 || dec.is_null() {
            return None;
        }
        let dec = Com(dec);
        let mut frame: *mut c_void = std::ptr::null_mut();
        if dec.f::<GetFrame>(13)(dec.0, 0, &mut frame) != 0 || frame.is_null() {
            return None;
        }
        let frame = Com(frame);
        let mut conv: *mut c_void = std::ptr::null_mut();
        if f.f::<Create>(10)(f.0, &mut conv) != 0 || conv.is_null() {
            return None;
        }
        let conv = Com(conv);
        if conv.f::<ConvInit>(8)(conv.0, frame.0, &WIC_PBGRA, 0, std::ptr::null_mut(), 0.0, 0) != 0 {
            return None;
        }
        let (mut w, mut h) = (0u32, 0u32);
        conv.f::<GetSize>(3)(conv.0, &mut w, &mut h);
        if w == 0 || h == 0 {
            return None;
        }
        let (sw, sh) = cover_size(w as i32, h as i32, side);
        let mut sp: *mut c_void = std::ptr::null_mut();
        if f.f::<Create>(11)(f.0, &mut sp) != 0 || sp.is_null() {
            return None;
        }
        let scaler = Com(sp);
        // WICBitmapInterpolationModeFant = 3
        if scaler.f::<ScalerInit>(8)(scaler.0, conv.0, sw as u32, sh as u32, 3) != 0 {
            return None;
        }
        let stride = sw as u32 * 4;
        let mut px = vec![0u8; (stride * sh as u32) as usize];
        if scaler.f::<CopyPixels>(7)(scaler.0, std::ptr::null(), stride, px.len() as u32, px.as_mut_ptr()) != 0 {
            return None;
        }
        Some(Thumb { size: side, px: crop_center(&px, sw, sh, side) })
    }
}

/// Size that covers a `side` square while keeping the aspect ratio.
pub fn cover_size(w: i32, h: i32, side: i32) -> (i32, i32) {
    if w <= 0 || h <= 0 {
        return (side, side);
    }
    if w >= h {
        ((w as i64 * side as i64 / h as i64).max(side as i64) as i32, side)
    } else {
        (side, (h as i64 * side as i64 / w as i64).max(side as i64) as i32)
    }
}

/// Centre `side` x `side` crop of a BGRA image.
pub fn crop_center(px: &[u8], w: i32, h: i32, side: i32) -> Vec<u8> {
    let x0 = ((w - side) / 2).max(0) as usize;
    let y0 = ((h - side) / 2).max(0) as usize;
    let mut out = vec![0u8; (side * side * 4) as usize];
    for y in 0..side.min(h) as usize {
        let src = ((y0 + y) * w as usize + x0) * 4;
        let n = side.min(w) as usize * 4;
        out[y * side as usize * 4..y * side as usize * 4 + n].copy_from_slice(&px[src..src + n]);
    }
    out
}

/// A display name for a session's app id: "Spotify.exe" -> "Spotify",
/// "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic" -> "ZuneMusic".
pub fn friendly_app_name(app_id: &str) -> String {
    let base = app_id.rsplit(['\\', '/']).next().unwrap_or(app_id);
    if let Some((pkg, app)) = base.split_once('!') {
        let a = if app.is_empty() || app.eq_ignore_ascii_case("App") { pkg.split('_').next().unwrap_or(pkg) } else { app };
        return a.rsplit('.').next().unwrap_or(a).to_string();
    }
    let stem = base.strip_suffix(".exe").or_else(|| base.strip_suffix(".EXE")).unwrap_or(base);
    let mut c = stem.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_and_crop() {
        assert_eq!(cover_size(200, 100, 64), (128, 64));
        assert_eq!(cover_size(100, 300, 64), (64, 192));
        assert_eq!(cover_size(64, 64, 64), (64, 64));
        // 4x2 image, crop the middle 2x2
        let mut px = vec![];
        for y in 0..2u8 {
            for x in 0..4u8 {
                px.extend_from_slice(&[x, y, 0, 255]);
            }
        }
        let c = crop_center(&px, 4, 2, 2);
        assert_eq!(c.len(), 16);
        assert_eq!(&c[0..4], &[1, 0, 0, 255]);
        assert_eq!(&c[4..8], &[2, 0, 0, 255]);
        assert_eq!(&c[8..12], &[1, 1, 0, 255]);
    }

    #[test]
    fn app_names() {
        assert_eq!(friendly_app_name("Spotify.exe"), "Spotify");
        assert_eq!(friendly_app_name("chrome"), "Chrome");
        assert_eq!(friendly_app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "ZuneMusic");
        assert_eq!(friendly_app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(friendly_app_name("Contoso.Player_abc!App"), "Player");
        assert_eq!(friendly_app_name("C:\\Apps\\vlc.exe"), "Vlc");
    }
}
