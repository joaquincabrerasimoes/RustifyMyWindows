//! Text recognition with Windows' own engine (Windows.Media.Ocr), which reads on this PC. A
//! stripped-down Windows may lack it, or have no language installed for it: that is an error
//! with a text to show, never a crash. Slots and GUIDs: windows.media.ocr.idl,
//! windows.graphics.imaging.idl, windows.security.cryptography.idl (SDK 10.0.26100).
use crate::quick::winrt::{self, factory, get_obj, get_string, iid};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

const IID_OCR_STATICS: GUID = iid("5bffa85a-3384-3540-9940-699120d428a8");
const IID_BITMAP_STATICS: GUID = iid("df0385db-672f-4a9d-806e-c2442f343e86");
const IID_BUFFER_STATICS: GUID = iid("320b7e22-3cb0-4cdf-8663-1d28910065eb");
const BGRA8: i32 = 87;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    /// In pixels of the picture given to `read`.
    pub r: RECT,
    pub text: String,
    pub line: usize,
}

const MISSING: &str = "This Windows has no text recognition.";
const NO_LANGUAGE: &str = "Text recognition has no language to read. Add one in Settings > Time & language > Language & region (its optional feature \"Optical character recognition\").";

/// Read the text of a picture (opaque BGRA). Blocks: call it from a worker thread in a
/// multithreaded apartment.
pub fn read(w: u32, h: u32, px: &[u8]) -> Result<Vec<Word>, String> {
    let statics = factory("Windows.Media.Ocr.OcrEngine", &IID_OCR_STATICS).ok_or(MISSING)?;
    // the languages of the user first, then anything installed
    let engine = get_obj(&statics, 10)
        .or_else(|| items(&get_obj(&statics, 7)?).into_iter().find_map(|l| winrt::get_obj_with(&statics, 9, l.0)))
        .ok_or(NO_LANGUAGE)?;
    let max = winrt::get_i32(&statics, 6).filter(|&m| m > 0).unwrap_or(2600) as u32;
    // too large for the engine: smaller; small text reads better enlarged
    let shrink = w.max(h).div_ceil(max).max(1);
    let grow = if shrink == 1 && w.max(h) * 2 <= max.min(4000) { 2 } else { 1 };
    let (nw, nh, scaled) = if shrink > 1 { smaller(w, h, px, shrink) } else if grow > 1 { larger(w, h, px) } else { (w, h, px.to_vec()) };
    let bitmap = bitmap(nw, nh, &scaled).ok_or(tr!("The picture couldn't be handed to Windows' text recognition."))?;
    let result = winrt::await_obj(winrt::get_obj_with(&engine, 6, bitmap.0), 60_000).ok_or(tr!("Windows' text recognition failed on this picture."))?;
    let mut out = vec![];
    let back = |v: f32| (v * shrink as f32 / grow as f32).round() as i32;
    for (line, l) in get_obj(&result, 6).map(|v| items(&v)).unwrap_or_default().iter().enumerate() {
        for word in get_obj(l, 6).map(|v| items(&v)).unwrap_or_default() {
            let mut r = [0f32; 4]; // Windows.Foundation.Rect: X, Y, Width, Height
            let f: unsafe extern "system" fn(*mut c_void, *mut [f32; 4]) -> HRESULT = unsafe { word.f(6) };
            if unsafe { f(word.0, &mut r) } != 0 {
                continue;
            }
            let text = get_string(&word, 7);
            if !text.is_empty() {
                out.push(Word { r: RECT { left: back(r[0]), top: back(r[1]), right: back(r[0] + r[2]), bottom: back(r[1] + r[3]) }, text, line });
            }
        }
    }
    Ok(out)
}

/// The words from one to another as text, a line for each line of the picture.
pub fn text(words: &[Word]) -> String {
    let mut s = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            if words[i - 1].line != w.line {
                s.push_str("\r\n");
            } else if !(s.chars().last().is_some_and(unspaced) && w.text.chars().next().is_some_and(unspaced)) {
                s.push(' ');
            }
        }
        s.push_str(&w.text);
    }
    s
}
/// Chinese and Japanese are written without spaces (the engine gives every sign as a word).
fn unspaced(c: char) -> bool {
    matches!(c as u32, 0x3000..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// Every item of an IVectorView (winrt::vector_items stops at 256).
fn items(v: &Com) -> Vec<Com> {
    let n = winrt::get_i32(v, 7).unwrap_or(0).max(0) as u32;
    let at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { v.f(6) };
    (0..n)
        .filter_map(|i| {
            let mut p = std::ptr::null_mut();
            (unsafe { at(v.0, i, &mut p) } == 0 && !p.is_null()).then_some(Com(p))
        })
        .collect()
}

fn bitmap(w: u32, h: u32, px: &[u8]) -> Option<Com> {
    let buffers = factory("Windows.Security.Cryptography.CryptographicBuffer", &IID_BUFFER_STATICS)?;
    let mut p = std::ptr::null_mut();
    // CreateFromByteArray
    let f: unsafe extern "system" fn(*mut c_void, u32, *const u8, *mut *mut c_void) -> HRESULT = unsafe { buffers.f(9) };
    if unsafe { f(buffers.0, px.len() as u32, px.as_ptr(), &mut p) } != 0 || p.is_null() {
        return None;
    }
    let buffer = Com(p);
    let bitmaps = factory("Windows.Graphics.Imaging.SoftwareBitmap", &IID_BITMAP_STATICS)?;
    let mut p = std::ptr::null_mut();
    // CreateCopyFromBuffer
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, i32, i32, i32, *mut *mut c_void) -> HRESULT = unsafe { bitmaps.f(9) };
    (unsafe { f(bitmaps.0, buffer.0, BGRA8, w as i32, h as i32, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}

/// `n` times smaller, each pixel the average of the ones it stands for.
fn smaller(w: u32, h: u32, px: &[u8], n: u32) -> (u32, u32, Vec<u8>) {
    let (nw, nh) = ((w / n).max(1), (h / n).max(1));
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let (mut sum, mut cnt) = ([0u32; 4], 0);
            for sy in y * n..(y * n + n).min(h) {
                for sx in x * n..(x * n + n).min(w) {
                    let i = (sy as usize * w as usize + sx as usize) * 4;
                    (0..4).for_each(|k| sum[k] += px[i + k] as u32);
                    cnt += 1;
                }
            }
            out.extend(sum.map(|s| (s / cnt) as u8));
        }
    }
    (nw, nh, out)
}
/// Twice as large, with the pixels between two averaged.
fn larger(w: u32, h: u32, px: &[u8]) -> (u32, u32, Vec<u8>) {
    let at = |x: u32, y: u32, k: usize| px[(y.min(h - 1) as usize * w as usize + x.min(w - 1) as usize) * 4 + k] as u32;
    let mut out = Vec::with_capacity((w * h * 16) as usize);
    for y in 0..h * 2 {
        for x in 0..w * 2 {
            let (x0, y0, dx, dy) = (x / 2, y / 2, x % 2, y % 2);
            out.extend((0..4).map(|k| ((at(x0, y0, k) + at(x0 + dx, y0, k) + at(x0, y0 + dy, k) + at(x0 + dx, y0 + dy, k)) / 4) as u8));
        }
    }
    (w * 2, h * 2, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_to_text() {
        let w = |t: &str, line| Word { r: RECT::default(), text: t.into(), line };
        assert_eq!(text(&[w("Hello", 0), w("world", 0), w("again", 1)]), "Hello world\r\nagain");
        assert_eq!(text(&[w("日", 0), w("本", 0), w("OK", 0)]), "日本 OK");
        assert_eq!(text(&[]), "");
    }

    #[test]
    fn scaling() {
        let px: Vec<u8> = (0..4 * 4).flat_map(|i| [i as u8 * 10; 4]).collect();
        let (w, h, s) = smaller(4, 4, &px, 2);
        assert_eq!((w, h, s.len(), s[0]), (2, 2, 16, 25));
        let (w, h, l) = larger(4, 4, &px);
        assert_eq!((w, h, l.len()), (8, 8, 256));
        assert_eq!((l[0], l[4], l[8]), (0, 5, 10));
    }

    /// Reads a drawn text back; a Windows without the engine must say so.
    #[test]
    fn reads_text() {
        std::thread::spawn(|| {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
            let d = crate::capture::media::Dib::new(700, 160).unwrap();
            let f = crate::gfx::mkfont(28, 400, "Segoe UI");
            crate::gfx::fill(d.dc, &crate::gfx::rc(0, 0, 700, 160), 0xFFFFFF);
            crate::gfx::text(d.dc, "Rusty Snipping Tool", &crate::gfx::rc(40, 20, 700, 70), 0, f, DT_SINGLELINE);
            crate::gfx::text(d.dc, "reads 12345 words", &crate::gfx::rc(40, 90, 700, 140), 0, f, DT_SINGLELINE);
            unsafe { DeleteObject(f) };
            let (w, h, px) = d.crop(&crate::gfx::rc(0, 0, 700, 160));
            match read(w, h, &px) {
                Ok(words) => {
                    eprintln!("{words:?}");
                    assert_eq!(text(&words), "Rusty Snipping Tool\r\nreads 12345 words");
                    let r = words[0].r;
                    assert!((36..48).contains(&r.left) && r.top >= 20 && r.bottom <= 70 && r.right < 140, "{r:?}");
                }
                Err(e) => {
                    eprintln!("{e}");
                    assert!(e == MISSING || e == NO_LANGUAGE);
                }
            }
        })
        .join()
        .unwrap();
    }
}
