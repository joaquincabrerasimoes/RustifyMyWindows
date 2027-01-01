//! Links to the user guides. Repository links must stay in the repository that supplied the plugin.

const ROOT: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/guide/";
const OFFICIAL: &[&str] = &[
    "onedrive",
    "onedrive-sync",
    "google-drive",
    "google-calendar",
    "microsoft-calendar",
    "voicemeeter",
    "phone-link",
    "battery-monitor",
    "widgets",
    "spotify",
    "logitech",
    "aula",
    "steelseries",
    "focusrite",
    "rusty-explorer",
    "rusty-shell",
    "rusty-taskmanager",
    "rusty-calculator",
    "rusty-camera",
    "rusty-photos",
    "rusty-paint",
    "rusty-notepad",
];

use crate::sys::*;
use crate::util::{com_init, Com};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

const WIC: GUID = crate::quick::winrt::iid("cacaf262-9370-4615-a13b-9f5539da4c0a");
const IWIC: GUID = crate::quick::winrt::iid("ec5ec8a9-c395-4314-9c77-54d7a935ff70");
const BGRA: GUID = crate::quick::winrt::iid("6fddc324-4e03-4bfe-b185-3d77768dc910");

#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn SHCreateMemStream(data: *const u8, len: u32) -> *mut c_void;
}

struct Picture {
    w: i32,
    h: i32,
    pixels: Vec<u8>,
}
static PICTURES: OnceLock<HashMap<&'static str, Picture>> = OnceLock::new();
static START: OnceLock<()> = OnceLock::new();

fn bytes(id: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match id.split('~').next().unwrap_or(id) {
        "onedrive" => ("onedrive", include_bytes!("../../../../docs/guide/images/onedrive-thumb.png")),
        "onedrive-sync" => ("onedrive-sync", include_bytes!("../../../../docs/guide/images/onedrive-sync-thumb.png")),
        "google-drive" => ("google-drive", include_bytes!("../../../../docs/guide/images/google-drive-thumb.png")),
        "google-calendar" | "microsoft-calendar" => ("calendar", include_bytes!("../../../../docs/guide/images/google-calendar-thumb.png")),
        "voicemeeter" => ("voicemeeter", include_bytes!("../../../../docs/guide/images/voicemeeter-thumb.png")),
        "phone-link" => ("phone-link", include_bytes!("../../../../docs/guide/images/phone-link-thumb.png")),
        "battery-monitor" => (
            "battery-monitor",
            include_bytes!("../../../../docs/guide/images/battery-monitor-thumb.png"),
        ),
        "widgets" => ("widgets", include_bytes!("../../../../docs/guide/images/widgets-thumb.png")),
        "spotify" => ("spotify", include_bytes!("../../../../docs/guide/images/spotify-thumb.png")),
        "logitech" => ("logitech", include_bytes!("../../../../docs/guide/images/logitech-thumb.png")),
        "aula" => ("aula", include_bytes!("../../../../docs/guide/images/aula-thumb.png")),
        "steelseries" => ("steelseries", include_bytes!("../../../../docs/guide/images/steelseries-thumb.png")),
        "focusrite" => ("focusrite", include_bytes!("../../../../docs/guide/images/focusrite-thumb.png")),
        "rusty-explorer" => (
            "rusty-explorer",
            include_bytes!("../../../../docs/guide/images/rusty-explorer-thumb.png"),
        ),
        "rusty-taskmanager" => ("rusty-taskmanager", include_bytes!("../../../../docs/guide/images/rusty-taskmanager-thumb.png")),
        "rusty-shell" | "rusty-calculator" | "rusty-camera" => return None,
        "rusty-photos" => (
            "rusty-photos",
            include_bytes!("../../../../docs/guide/images/rusty-photos-thumb.png"),
        ),
        "rusty-paint" => ("rusty-paint", include_bytes!("../../../../docs/guide/images/rusty-paint-thumb.png")),
        "rusty-notepad" => (
            "rusty-notepad",
            include_bytes!("../../../../docs/guide/images/rusty-notepad-thumb.png"),
        ),
        _ => return None,
    })
}

fn decode(data: &[u8]) -> Option<Picture> {
    unsafe {
        type FromStream = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut *mut c_void) -> HRESULT;
        type GetFrame = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        type Create = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type Init = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
        type Size = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
        type Copy = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
        let stream = Com(SHCreateMemStream(data.as_ptr(), data.len() as u32));
        if stream.is_null() {
            return None;
        }
        let mut ptr = std::ptr::null_mut();
        if CoCreateInstance(&WIC, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IWIC, &mut ptr) != 0 || ptr.is_null() {
            return None;
        }
        let factory = Com(ptr);
        let mut ptr = std::ptr::null_mut();
        if factory.f::<FromStream>(4)(factory.0, stream.0, std::ptr::null(), 1, &mut ptr) != 0 || ptr.is_null() {
            return None;
        }
        let decoder = Com(ptr);
        let mut ptr = std::ptr::null_mut();
        if decoder.f::<GetFrame>(13)(decoder.0, 0, &mut ptr) != 0 || ptr.is_null() {
            return None;
        }
        let frame = Com(ptr);
        let mut ptr = std::ptr::null_mut();
        if factory.f::<Create>(10)(factory.0, &mut ptr) != 0 || ptr.is_null() {
            return None;
        }
        let conv = Com(ptr);
        if conv.f::<Init>(8)(conv.0, frame.0, &BGRA, 0, std::ptr::null_mut(), 0.0, 0) != 0 {
            return None;
        }
        let (mut w, mut h) = (0u32, 0u32);
        if conv.f::<Size>(3)(conv.0, &mut w, &mut h) != 0 || w == 0 || h == 0 || w > 320 || h > 180 {
            return None;
        }
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        if conv.f::<Copy>(7)(conv.0, std::ptr::null(), w * 4, pixels.len() as u32, pixels.as_mut_ptr()) != 0 {
            return None;
        }
        Some(Picture {
            w: w as i32,
            h: h as i32,
            pixels,
        })
    }
}

pub(super) fn draw_thumb(dc: HDC, id: &str, r: RECT) -> bool {
    let Some((key, _)) = bytes(id) else {
        return false;
    };
    START.get_or_init(|| {
        std::thread::spawn(|| {
            com_init();
            let mut pictures = HashMap::new();
            for id in OFFICIAL {
                if let Some((key, data)) = bytes(id) {
                    if let Some(p) = decode(data) {
                        pictures.insert(key, p);
                    }
                }
            }
            let _ = PICTURES.set(pictures);
            unsafe { OleUninitialize() };
            crate::app::broadcast(crate::plugins::WM_APP_PLUGINS, crate::plugins::what::LIST, 0);
        });
    });
    let Some(p) = PICTURES.get().and_then(|m| m.get(key)) else {
        return false;
    };
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: p.w,
            biHeight: -p.h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        bmiColors: [0],
    };
    unsafe {
        // (HALFTONE: it is hardly ever shown in its own size)
        SetStretchBltMode(dc, 4);
        StretchDIBits(
            dc,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            0,
            0,
            p.w,
            p.h,
            p.pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    true
}

pub(super) fn official(id: &str) -> Option<String> {
    if !OFFICIAL.contains(&id) {
        return None;
    }
    let lang = if crate::i18n::code() == "es" { "es/" } else { "" };
    Some(format!("{ROOT}{lang}{id}.md"))
}

pub(super) fn repository(url: &str, repo: &str) -> Option<String> {
    let prefix = format!("https://github.com/{repo}");
    let tail = url.strip_prefix(&prefix)?;
    if !tail.starts_with('/') || tail.starts_with("//") || tail.contains(['?', '#', '\\']) || tail.chars().any(char::is_whitespace) {
        return None;
    }
    let parts: Vec<_> = tail[1..].split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == ".." || !p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    {
        return None;
    }
    Some(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repository_guide_stays_in_source() {
        assert!(repository("https://github.com/a/b/blob/main/guide.md", "a/b").is_some());
        for url in [
            "http://github.com/a/b/guide.md",
            "https://github.com/a/bad/guide.md",
            "https://github.com/a/b/../c",
            "https://github.com/a/b//c",
            "https://github.com/a/b/%2e%2e/c",
        ] {
            assert!(repository(url, "a/b").is_none());
        }
    }
}
