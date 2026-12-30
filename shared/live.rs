//! Live notifications of our apps (docs/live-notifications.md): a card that Rusty Explorer keeps on the
//! screen while something is going on. Without Rusty Explorer nothing happens.
//! Source included: #[path = "../../../shared/live.rs"] mod live;
#![allow(dead_code, non_snake_case)]

use std::ffi::c_void;

#[path = "json.rs"]
#[allow(dead_code)]
pub mod json;
use json::Json;

pub const WM_COPYDATA: u32 = 0x4A;
const TAG: usize = 0xB5E4;

#[repr(C)]
struct COPYDATASTRUCT {
    dwData: usize,
    cbData: u32,
    lpData: *const c_void,
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn SendMessageTimeoutW(h: isize, m: u32, w: usize, l: isize, flags: u32, ms: u32, result: *mut usize) -> isize;
}

/// `hwnd`: the window that hears what the user does with it (`event`); the card goes when that window does.
fn send(hwnd: isize, j: Json) -> bool {
    let wz = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let text = wz(&j.to_string());
    let data = COPYDATASTRUCT { dwData: TAG, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *const c_void };
    unsafe {
        let shell = FindWindowW(wz("RustyExplorer_Ipc").as_ptr(), wz("Rusty Explorer Shell").as_ptr());
        let mut r = 0;
        // (2: not if it hangs)
        shell != 0 && SendMessageTimeoutW(shell, WM_COPYDATA, hwnd as usize, &data as *const _ as isize, 2, 500, &mut r) != 0 && r != 0
    }
}
/// Show a card, or change the one with its `id`.
pub fn show(hwnd: isize, card: Vec<(&str, Json)>) -> bool {
    send(hwnd, Json::obj(vec![("show", Json::obj(card))]))
}
pub fn end(hwnd: isize, id: &str) -> bool {
    send(hwnd, Json::obj(vec![("end", id.into())]))
}
pub fn button(id: &str, label: &str) -> Json {
    Json::obj(vec![("id", id.into()), ("label", label.into())])
}

/// What came with WM_COPYDATA: the card, "click", "button" or "dismiss", and the button.
pub fn event(lp: isize) -> Option<(String, String, String)> {
    let text = unsafe {
        let d = (lp as *const COPYDATASTRUCT).as_ref()?;
        if d.dwData != TAG || d.lpData.is_null() || d.cbData > 1 << 16 {
            return None;
        }
        let b = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
        String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    };
    let j = json::parse(text.trim_end_matches('\0')).ok()?;
    Some((j.str("id")?.into(), j.str("event")?.into(), j.str("button").unwrap_or("").into()))
}
