//! Files to text and back: encodings and line endings. The text itself is kept as it is in the file,
//! line endings included, in UTF-16 as Windows' text control wants it.

use std::ptr::{null, null_mut};

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn MultiByteToWideChar(cp: u32, flags: u32, s: *const u8, n: i32, out: *mut u16, m: i32) -> i32;
    fn WideCharToMultiByte(cp: u32, flags: u32, s: *const u16, n: i32, out: *mut u8, m: i32, default: *const u8, used: *mut i32) -> i32;
    fn GetACP() -> u32;
}
const UTF8_PAGE: u32 = 65001;

/// The largest text that is opened, in UTF-16 units (what the text control can hold).
pub const MAX: usize = 0x3FFF_FFFF;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Enc {
    Ansi,
    Utf16Le,
    Utf16Be,
    Utf8,
    Utf8Bom,
}
impl Enc {
    /// In the order of the lists.
    pub const ALL: [Enc; 5] = [Enc::Ansi, Enc::Utf16Le, Enc::Utf16Be, Enc::Utf8, Enc::Utf8Bom];
    pub fn name(self) -> &'static str {
        ["ANSI", "UTF-16 LE", "UTF-16 BE", "UTF-8", tr!("UTF-8 with BOM")][self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Eol {
    Crlf,
    Cr,
    Lf,
}
impl Eol {
    pub fn name(self) -> &'static str {
        [tr!("Windows (CRLF)"), tr!("Macintosh (CR)"), tr!("Unix (LF)")][self as usize]
    }
    pub fn chars(self) -> &'static [u16] {
        match self {
            Eol::Crlf => &[13, 10],
            Eol::Cr => &[13],
            Eol::Lf => &[10],
        }
    }
    /// The one most lines end with.
    pub fn of(t: &[u16]) -> Eol {
        let (mut crlf, mut cr, mut lf) = (0usize, 0usize, 0usize);
        for (i, &c) in t.iter().enumerate() {
            match c {
                13 if t.get(i + 1) == Some(&10) => crlf += 1,
                13 => cr += 1,
                // counted with its CR
                10 if i > 0 && t[i - 1] == 13 => {}
                10 => lf += 1,
                _ => {}
            }
        }
        if crlf >= cr && crlf >= lf {
            Eol::Crlf
        } else if lf >= cr {
            Eol::Lf
        } else {
            Eol::Cr
        }
    }
}
/// Every line ending made the same.
pub fn with_eol(t: &[u16], eol: Eol) -> Vec<u16> {
    let mut out = Vec::with_capacity(t.len() + t.len() / 32);
    let mut i = 0;
    while i < t.len() {
        match t[i] {
            13 | 10 => {
                out.extend_from_slice(eol.chars());
                if t[i] == 13 && t.get(i + 1) == Some(&10) {
                    i += 1;
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

pub struct Decoded {
    pub text: Vec<u16>,
    pub enc: Enc,
    /// Something in the file isn't text: saving would not give the same file back.
    pub lossy: bool,
}

/// `forced`: the encoding chosen in the Open dialog.
pub fn decode(b: &[u8], forced: Option<Enc>) -> Decoded {
    let enc = forced.unwrap_or_else(|| detect(b));
    let skip = |bom: &[u8]| b.strip_prefix(bom).unwrap_or(b);
    let (mut text, mut lossy) = match enc {
        Enc::Utf16Le => wide(skip(&[0xFF, 0xFE]), u16::from_le_bytes),
        Enc::Utf16Be => wide(skip(&[0xFE, 0xFF]), u16::from_be_bytes),
        Enc::Utf8 | Enc::Utf8Bom => utf8(skip(&[0xEF, 0xBB, 0xBF])),
        Enc::Ansi => ansi(b),
    };
    // the text control ends at a zero
    for c in text.iter_mut().filter(|c| **c == 0) {
        *c = 32;
        lossy = true;
    }
    // chosen, but the file starts with the mark: it keeps it
    let enc = if enc == Enc::Utf8 && b.starts_with(&[0xEF, 0xBB, 0xBF]) { Enc::Utf8Bom } else { enc };
    Decoded { text, enc, lossy }
}
fn detect(b: &[u8]) -> Enc {
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Enc::Utf8Bom;
    }
    if b.starts_with(&[0xFF, 0xFE]) {
        return Enc::Utf16Le;
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return Enc::Utf16Be;
    }
    // UTF-16 without a mark: every other byte of western text is zero. Nothing is guessed from less than
    // that (the old Notepad did, and read "Bush hid the facts" as Chinese)
    let head = &b[..b.len().min(4096) & !1];
    if head.len() >= 4 {
        let zeros = |odd: usize| head.iter().skip(odd).step_by(2).filter(|c| **c == 0).count();
        let (even, odd, half) = (zeros(0), zeros(1), head.len() / 2);
        if odd * 10 >= half * 7 && even == 0 {
            return Enc::Utf16Le;
        }
        if even * 10 >= half * 7 && odd == 0 {
            return Enc::Utf16Be;
        }
    }
    if std::str::from_utf8(b).is_ok() {
        Enc::Utf8
    } else {
        Enc::Ansi
    }
}
fn wide(b: &[u8], one: fn([u8; 2]) -> u16) -> (Vec<u16>, bool) {
    (b.chunks_exact(2).map(|c| one([c[0], c[1]])).collect(), b.len() % 2 != 0)
}
fn utf8(b: &[u8]) -> (Vec<u16>, bool) {
    if b.is_ascii() {
        return (b.iter().map(|&c| c as u16).collect(), false);
    }
    match std::str::from_utf8(b) {
        Ok(s) => (s.encode_utf16().collect(), false),
        Err(_) => (String::from_utf8_lossy(b).encode_utf16().collect(), true),
    }
}
fn ansi(b: &[u8]) -> (Vec<u16>, bool) {
    let page = unsafe { GetACP() };
    if page == UTF8_PAGE || b.is_empty() {
        return utf8(b);
    }
    if b.len() > i32::MAX as usize {
        return (vec![], true);
    }
    unsafe {
        let n = MultiByteToWideChar(page, 0, b.as_ptr(), b.len() as i32, null_mut(), 0);
        let mut out = vec![0u16; n.max(0) as usize];
        MultiByteToWideChar(page, 0, b.as_ptr(), b.len() as i32, out.as_mut_ptr(), n);
        (out, false)
    }
}

/// The bytes of the file, and whether characters were lost (this encoding doesn't have them).
pub fn encode(t: &[u16], enc: Enc) -> (Vec<u8>, bool) {
    match enc {
        Enc::Utf16Le => ([0xFF, 0xFE].into_iter().chain(t.iter().flat_map(|c| c.to_le_bytes())).collect(), false),
        Enc::Utf16Be => ([0xFE, 0xFF].into_iter().chain(t.iter().flat_map(|c| c.to_be_bytes())).collect(), false),
        Enc::Utf8 => to_utf8(t, &[]),
        Enc::Utf8Bom => to_utf8(t, &[0xEF, 0xBB, 0xBF]),
        Enc::Ansi => {
            let page = unsafe { GetACP() };
            if page == UTF8_PAGE || t.is_empty() {
                return to_utf8(t, &[]);
            }
            unsafe {
                // WC_NO_BEST_FIT_CHARS: a character it doesn't have is lost, not swapped for a similar one
                let mut lost = 0;
                let n = WideCharToMultiByte(page, 0x400, t.as_ptr(), t.len() as i32, null_mut(), 0, null(), &mut lost);
                let mut out = vec![0u8; n.max(0) as usize];
                WideCharToMultiByte(page, 0x400, t.as_ptr(), t.len() as i32, out.as_mut_ptr(), n, null(), &mut lost);
                (out, lost != 0 || n <= 0)
            }
        }
    }
}
fn to_utf8(t: &[u16], bom: &[u8]) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(bom.len() + t.len() + t.len() / 8);
    out.extend_from_slice(bom);
    let mut lost = false;
    let mut b = [0u8; 4];
    for c in char::decode_utf16(t.iter().copied()) {
        let c = c.unwrap_or_else(|_| {
            lost = true;
            '\u{FFFD}'
        });
        out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
    }
    (out, lost)
}

// ---- lines -------------------------------------------------------------------------------------

/// Does a line end with the character at `i`?
fn breaks(t: &[u16], i: usize) -> bool {
    t[i] == 10 || t[i] == 13 && t.get(i + 1) != Some(&10)
}
/// How many lines end between two places.
pub fn count_breaks(t: &[u16], from: usize, to: usize) -> usize {
    (from..to.min(t.len())).filter(|&i| breaks(t, i)).count()
}
/// Where the line with this place in it starts.
pub fn line_start(t: &[u16], at: usize) -> usize {
    (0..at.min(t.len())).rev().find(|&i| breaks(t, i)).map_or(0, |i| i + 1)
}
/// Where line `n` (from 0) starts; None when there are fewer.
pub fn nth_line(t: &[u16], n: usize) -> Option<usize> {
    if n == 0 {
        return Some(0);
    }
    (0..t.len()).filter(|&i| breaks(t, i)).nth(n - 1).map(|i| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn files_come_back_the_same() {
        let s = w("a\r\nñ €\n\u{1F600}\r");
        for e in [Enc::Utf16Le, Enc::Utf16Be, Enc::Utf8, Enc::Utf8Bom] {
            let (b, lost) = encode(&s, e);
            let d = decode(&b, None);
            assert!(!lost && !d.lossy);
            assert_eq!((d.text, d.enc), (s.clone(), e), "{e:?}");
        }
        assert_eq!(decode(b"Bush hid the facts", None).enc, Enc::Utf8);
        assert_eq!(decode(&encode(&w("plain"), Enc::Utf16Le).0[2..], None).enc, Enc::Utf16Le);
        assert!(decode(b"a\0b", None).lossy);
        assert_eq!(decode(b"caf\xE9", None).enc, Enc::Ansi);
    }

    #[test]
    fn line_endings() {
        assert_eq!(Eol::of(&w("a\nb\nc\r\n")), Eol::Lf);
        assert_eq!(Eol::of(&w("a")), Eol::Crlf);
        assert_eq!(Eol::of(&w("a\rb\r")), Eol::Cr);
        assert_eq!(with_eol(&w("a\r\nb\nc\rd"), Eol::Lf), w("a\nb\nc\nd"));
        let t = w("one\r\ntwo\nthree\rfour");
        assert_eq!(count_breaks(&t, 0, t.len()), 3);
        assert_eq!((nth_line(&t, 1), nth_line(&t, 2), nth_line(&t, 3), nth_line(&t, 4)), (Some(5), Some(9), Some(15), None));
        assert_eq!((line_start(&t, 7), line_start(&t, 5), line_start(&t, 3)), (5, 5, 0));
    }
}
