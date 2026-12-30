//! The language of our apps and plugins. English is written in the code, and is the key of each text:
//!
//! ```ignore
//! tr!("Open with")                                  // &'static str
//! tf!("Copy {0} to {1}", name, place)               // String; a translation can change the order
//! tn!(n, "{0} item", "{0} items", n)                // String, by the number
//! i18n::tr(row.title)                               // a text of a table, which stays in English there
//! i18n::drawn(s)                                    // in the functions that draw
//! ```
//! Only what somebody reads is translated: never what is compared, saved, sent or logged. A `const` table, or a name
//! that is also a key, stays in English and needs nothing: whatever is drawn goes through `drawn`, which translates
//! the texts that are part of our exe. What the user has (names of files...) is never there, so it can't be touched.
//!
//! The translations are `lang/<code>.txt` of each project, inside of its exe, plus `shared/lang` for the texts of the
//! shared sources. A line with the English text, and under it the other language after a tab:
//!
//! ```text
//! Copy {0} to {1}
//! 	Copiar {0} a {1}
//! ```
//! `\n` is a new line. The two texts of `tn!` are one line with `|` between them. What is missing is shown in English.
//! A file `%APPDATA%\RustifyMyWindows\lang\<project>\<code>.txt` comes before ours: for somebody who writes a
//! translation, or wants a language that we don't have. `lang.ps1` finds what is missing in the files.
//!
//! The language is the one of Windows, or the one chosen in Control Panel > Rustify My Windows > Language: the value
//! `Language` in HKCU\Software\RustifyMyWindows, the same for everything.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// Code, and the name in the language itself.
pub const LANGUAGES: [(&str, &str); 7] =
    [("en", "English"), ("es", "Español"), ("pt", "Português (Brasil)"), ("fr", "Français"), ("de", "Deutsch"), ("it", "Italiano"), ("zh", "简体中文")];
pub const KEY: &str = r"Software\RustifyMyWindows";
pub const VALUE: &str = "Language";

type Files = &'static [(&'static str, &'static str)];
const SHARED: Files = &[
    ("es", include_str!("lang/es.txt")),
    ("pt", include_str!("lang/pt.txt")),
    ("fr", include_str!("lang/fr.txt")),
    ("de", include_str!("lang/de.txt")),
    ("it", include_str!("lang/it.txt")),
    ("zh", include_str!("lang/zh.txt")),
];

struct Lang {
    code: String,
    texts: HashMap<String, &'static str>,
}
/// The project and its files.
static MINE: OnceLock<(&'static str, Files)> = OnceLock::new();
/// (Kept for good: the texts are lent for as long as the program runs. A change of language is rare.)
static NOW: RwLock<Option<&'static Lang>> = RwLock::new(None);

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(k: isize, sub: *const u16, name: *const u16, flags: u32, ty: *mut u32, data: *mut std::ffi::c_void, n: *mut u32) -> u32;
}

/// The files of a project: `i18n::init("rusty-paint", lang_files!("lang"))`, first thing in `main`. The folder is
/// from the one of its Cargo.toml.
#[macro_export]
macro_rules! lang_files {
    ($dir:literal) => {
        &[
            ("es", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/es.txt"))),
            ("pt", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/pt.txt"))),
            ("fr", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/fr.txt"))),
            ("de", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/de.txt"))),
            ("it", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/it.txt"))),
            ("zh", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $dir, "/zh.txt"))),
        ]
    };
}
#[macro_export]
macro_rules! tr {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
}
#[macro_export]
macro_rules! tf {
    ($s:literal $(, $a:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($s), &[$(&$a as &dyn std::fmt::Display),*])
    };
}
#[macro_export]
macro_rules! tn {
    ($n:expr, $one:literal, $many:literal $(, $a:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::plural($n as i64, concat!($one, "|", $many)), &[$(&$a as &dyn std::fmt::Display),*])
    };
}

pub fn init(project: &'static str, files: Files) {
    let _ = MINE.set((project, files));
    reload();
}
/// The language was changed in the settings.
pub fn reload() {
    let code = language();
    if code == self::code() {
        return;
    }
    let now = (code != "en").then(|| &*Box::leak(Box::new(load(code))));
    *NOW.write().unwrap_or_else(|e| e.into_inner()) = now;
}
fn now() -> Option<&'static Lang> {
    *NOW.read().unwrap_or_else(|e| e.into_inner())
}
/// The code of the language in use.
pub fn code() -> &'static str {
    now().map_or("en", |l| l.code.as_str())
}

/// What the user chose: a code, or "" to follow Windows.
pub fn chosen() -> String {
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut buf = [0u16; 32];
    let mut n = 64u32;
    // HKEY_CURRENT_USER, RRF_RT_REG_SZ
    let r = unsafe { RegGetValueW(0x8000_0001u32 as i32 as isize, w(KEY).as_ptr(), w(VALUE).as_ptr(), 2, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut n) };
    if r != 0 {
        return String::new();
    }
    // (it becomes the name of a file)
    String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1).min(31)]).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}
fn language() -> String {
    // for trying one: RMW_LANG=es
    let c = std::env::var("RMW_LANG").unwrap_or_else(|_| chosen());
    if !c.is_empty() {
        return c;
    }
    match unsafe { GetUserDefaultUILanguage() } & 0x3FF {
        0x0A => "es",
        0x16 => "pt",
        0x0C => "fr",
        0x07 => "de",
        0x10 => "it",
        0x04 => "zh",
        _ => "en",
    }
    .to_string()
}

fn load(code: String) -> Lang {
    let mut texts = HashMap::new();
    let of = |f: Files| f.iter().find(|x| x.0 == code).map(|x| x.1);
    let (project, files) = MINE.get().copied().unwrap_or(("", &[]));
    for f in [of(SHARED), of(files)].into_iter().flatten() {
        read(f, &mut texts);
    }
    if let Some(d) = std::env::var_os("APPDATA").filter(|_| !project.is_empty()) {
        let own = std::path::Path::new(&d).join(r"RustifyMyWindows\lang").join(project).join(format!("{code}.txt"));
        if let Ok(f) = std::fs::read_to_string(own) {
            read(Box::leak(f.into_boxed_str()), &mut texts);
        }
    }
    Lang { code, texts }
}
fn read(file: &'static str, to: &mut HashMap<String, &'static str>) {
    let mut key = "";
    for l in file.trim_start_matches('\u{feff}').lines() {
        match l.strip_prefix('\t') {
            Some(t) if !key.is_empty() && !t.is_empty() => {
                let t = if t.contains('\\') { Box::leak(plain(t).into_boxed_str()) } else { t };
                // one that lost or invented a value would show it wrong
                if same_values(key, t) {
                    to.insert(plain(key), t);
                }
            }
            Some(_) => {}
            None => key = if l.starts_with('#') { "" } else { l },
        }
    }
}
/// `\n`, `\t`, `\\`, and `\#` for a text that starts with one.
fn plain(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n') => o.push('\n'),
                Some('t') => o.push('\t'),
                Some(c) => o.push(c),
                None => {}
            },
            c => o.push(c),
        }
    }
    o
}
/// The `{0}`... of a text, each once.
fn values(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = s.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|p| p.0).filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).collect();
    v.sort();
    v.dedup();
    v
}
fn same_values(a: &str, b: &str) -> bool {
    !a.contains('{') && !b.contains('{') || values(a) == values(b)
}

/// The text in the language in use.
pub fn tr(s: &'static str) -> &'static str {
    now().and_then(|l| l.texts.get(s).copied()).unwrap_or(s)
}
/// The same for one that isn't in the code, such as a line of a file of ours.
pub fn of(s: &str) -> String {
    now().and_then(|l| l.texts.get(s).copied()).unwrap_or(s).to_string()
}
/// For the functions that draw or measure: a text of our code is translated, any other one is left as it is.
pub fn drawn(s: &str) -> &str {
    let Some(l) = now() else { return s };
    if !ours(s) {
        return s;
    }
    l.texts.get(s).copied().unwrap_or(s)
}
/// Whether a text is in the image of this exe or DLL: a literal of the code.
fn ours(s: &str) -> bool {
    extern "C" {
        /// Where the linker put the start of this module.
        static __ImageBase: u8;
    }
    static SIZE: OnceLock<usize> = OnceLock::new();
    let base = std::ptr::addr_of!(__ImageBase);
    let size = *SIZE.get_or_init(|| unsafe {
        // IMAGE_DOS_HEADER.e_lfanew, then SizeOfImage of the optional header (at the same place in 32 and 64 bits)
        let pe = base.add(0x3C).cast::<u32>().read_unaligned() as usize;
        base.add(pe + 24 + 56).cast::<u32>().read_unaligned() as usize
    });
    (s.as_ptr() as usize).wrapping_sub(base as usize) < size
}
/// `key` is "one|many".
pub fn plural(n: i64, key: &'static str) -> &'static str {
    let t = tr(key);
    // a language with one form for both has no "|"
    let Some((one, many)) = t.split_once('|') else { return t };
    // French and Portuguese say "0 file"
    if n == 1 || n == 0 && matches!(code(), "fr" | "pt") { one } else { many }
}
/// Puts the values in the places `{0}`, `{1}`...
pub fn fill(s: &str, a: &[&dyn std::fmt::Display]) -> String {
    use std::fmt::Write;
    let mut o = String::with_capacity(s.len() + 16 * a.len());
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        o.push_str(&rest[..i]);
        rest = &rest[i..];
        let value = rest.find('}').and_then(|e| Some((e, a.get(rest[1..e].parse::<usize>().ok()?)?)));
        match value {
            Some((e, v)) => {
                let _ = write!(o, "{v}");
                rest = &rest[e + 1..];
            }
            None => {
                o.push('{');
                rest = &rest[1..];
            }
        }
    }
    o.push_str(rest);
    o
}
