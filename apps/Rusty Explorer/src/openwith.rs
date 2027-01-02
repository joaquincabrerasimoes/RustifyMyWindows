//! "How do you want to open this file?": the programs of this PC to open a file with, in place of
//! Windows' window. On top the ones that make sense for its type, below all of them from A to Z, with a
//! search that forgives, and a button to look for an .exe.
//!
//! It comes up when a type has no default, and when it has one but a new program for it was installed
//! (`new_ones`, `Config::openwith_new`): then the default is on top, and the new ones first of the recommended.
//!
//! "Always" is Rusty Explorer's own choice, kept by defaults.rs where other programs can't change it. It holds for
//! what is opened from Rusty Explorer, and everywhere for the types Windows gives to us. The default apps of Windows
//! stay the user's to change in Settings: Windows signs that choice, and nothing here goes around it.
//! Before 0.11.7 it was in `Config::openwith`, where any program could write: one from there is only offered first.
use crate::config;
use crate::dialogs;
use crate::fileops;
use crate::gfx::{self, g, sc, Fonts};
use crate::icons;
use crate::startmenu;
use crate::sys::*;
use crate::util::*;
use std::ffi::c_void;
use std::sync::atomic::Ordering;

const CLASS: &str = "BS_OpenWith";
const ID_SEARCH: usize = 10;
const WM_FOUND: u32 = WM_APP + 950;
const WM_KEYCMD: u32 = WM_APP + 951;
/// What is kept for the type may have changed.
const WM_KEPT: u32 = WM_APP + 952;
/// Most programs recommended.
const RECOMMENDED: usize = 6;

#[link(name = "shell32")]
extern "system" {
    fn SHAssocEnumHandlers(ext: *const u16, filter: u32, out: *mut *mut c_void) -> HRESULT;
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    fn SHCreateShellItemArrayFromIDLists(n: u32, pidls: *const *const c_void, out: *mut *mut c_void) -> HRESULT;
}

// ------------------------------------------------------------------ programs
/// How a program is started with a file.
#[derive(Clone, Debug, PartialEq)]
enum How {
    Exe { exe: String, args: String },
    /// A packaged app, by its id.
    Packaged(String),
}
impl How {
    /// As it is kept in the config.
    fn text(&self) -> String {
        match self {
            How::Exe { exe, args } => format!("\"{exe}\" {args}").trim_end().to_string(),
            How::Packaged(id) => format!("shell:AppsFolder\\{id}"),
        }
    }
    fn parse(s: &str) -> How {
        match packaged_app_id(s) {
            Some(id) => How::Packaged(id.to_string()),
            None => {
                let (exe, args) = split_command(s);
                How::Exe { exe, args }
            }
        }
    }
    /// The same program, whatever it is started with.
    fn is(&self, other: &How) -> bool {
        match (self, other) {
            (How::Exe { exe: a, .. }, How::Exe { exe: b, .. }) | (How::Packaged(a), How::Packaged(b)) => a.eq_ignore_ascii_case(b),
            _ => false,
        }
    }
    /// What `KNOWN` calls it: the exe without ".exe", or the last part of the package's name.
    fn stem(&self) -> String {
        match self {
            How::Exe { exe, .. } => split_ext(file_name(exe)).0.to_lowercase(),
            How::Packaged(id) => id.split(['_', '!']).next().unwrap_or("").rsplit('.').next().unwrap_or("").to_lowercase(),
        }
    }
}
#[derive(Clone, Debug)]
struct Program {
    name: String,
    icon: i32,
    how: How,
}

/// Programs that open files, and what: t text and code, i pictures, v videos, a sound, p PDF, d documents,
/// s sheets, l slides, z archives, w web pages. The first ones are recommended first.
const KNOWN: &[(&str, &str)] = &[
    ("code", "t"),
    ("cursor", "t"),
    ("windsurf", "t"),
    ("antigravity", "t"),
    ("zed", "t"),
    ("notepad++", "t"),
    ("sublime_text", "t"),
    ("rusty-notepad", "t"),
    ("windowsnotepad", "t"),
    ("notepad", "t"),
    ("gvim", "t"),
    ("devenv", "t"),
    ("idea64", "t"),
    ("pycharm64", "t"),
    ("webstorm64", "t"),
    ("rider64", "t"),
    ("wordpad", "dt"),
    ("rusty-photos", "i"),
    ("rusty-paint", "i"),
    ("photos", "iv"),
    ("paint", "i"),
    ("mspaint", "i"),
    ("photoshop", "i"),
    ("paintdotnet", "i"),
    ("gimp", "i"),
    ("krita", "i"),
    ("inkscape", "i"),
    ("i_view64", "i"),
    ("screensketch", "i"),
    ("vlc", "va"),
    ("mpc-hc64", "va"),
    ("mpc-hc", "va"),
    ("mpc-be64", "va"),
    ("mpv", "va"),
    ("potplayermini64", "va"),
    ("zunemusic", "va"),
    ("wmplayer", "va"),
    ("clipchamp", "v"),
    ("audacity", "a"),
    ("acrobat", "p"),
    ("acrord32", "p"),
    ("sumatrapdf", "p"),
    ("foxitpdfreader", "p"),
    ("okular", "p"),
    ("winword", "d"),
    ("swriter", "d"),
    ("excel", "s"),
    ("scalc", "s"),
    ("powerpnt", "l"),
    ("simpress", "l"),
    ("soffice", "dsl"),
    ("7zfm", "z"),
    ("winrar", "z"),
    ("nanazip", "z"),
    ("peazip", "z"),
    ("bandizip", "z"),
    ("msedge", "wp"),
    ("chrome", "wp"),
    ("firefox", "wp"),
    ("brave", "wp"),
    ("vivaldi", "wp"),
    ("opera", "wp"),
];
/// Its place in `KNOWN` and what it opens.
fn known(stem: &str) -> Option<(usize, &'static str)> {
    KNOWN.iter().position(|k| k.0 == stem).or_else(|| KNOWN.iter().position(|k| k.0 == "gimp" && stem.starts_with("gimp"))).map(|i| (i, KNOWN[i].1))
}

/// What an extension is, in the letters of `KNOWN`, the main one first. Empty when it isn't known.
fn kind_of(ext: &str) -> &'static str {
    const KINDS: &[(&str, &str)] = &[
        ("t", "txt log md markdown json jsonc json5 jsonl ini cfg conf config yaml yml toml env properties rs py js mjs cjs ts tsx jsx c h cpp hpp cc cxx cs java kt go rb php swift lua pl r dart scala sql sh bash zsh fish ps1 psm1 psd1 bat cmd vbs css scss sass less vue svelte graphql proto cmake make mk gradle diff patch srt vtt sub nfo gitignore gitattributes editorconfig lock tex bib rst adoc asm s zig nim hs ex exs clj reg inf sln csproj vcxproj props targets"),
        ("tw", "xml xsd xsl xaml"),
        ("wt", "html htm xhtml mht mhtml"),
        ("iwt", "svg"),
        ("i", "png jpg jpeg jfif bmp dib gif tif tiff webp heic heif avif ico jxl dds tga psd ora raw cr2 cr3 nef arw dng orf rw2"),
        ("v", "mp4 mkv avi mov wmv webm m4v mpg mpeg flv 3gp ts m2ts mts ogv vob"),
        ("a", "mp3 wav flac ogg oga opus m4a aac wma aif aiff mid midi"),
        ("p", "pdf xps oxps"),
        ("d", "doc docx docm dot dotx odt rtf pages"),
        ("st", "csv tsv"),
        ("s", "xls xlsx xlsm xlsb ods numbers"),
        ("l", "ppt pptx pptm pps ppsx odp key"),
        ("z", "zip 7z rar tar gz tgz bz2 xz zst cab iso jar"),
    ];
    KINDS.iter().find(|k| k.1.split(' ').any(|e| e == ext)).map_or("", |k| k.0)
}
/// The same from how a file starts, for one whose extension says nothing.
fn kind_in(path: &str) -> &'static str {
    use std::io::Read;
    // reading an online-only file would download it
    if crate::cloudfiles::online_only(crate::cloudfiles::attributes(path)) {
        return "";
    }
    let mut b = vec![0u8; 4096];
    let Ok(n) = std::fs::File::open(path).and_then(|mut f| f.read(&mut b)) else { return "" };
    b.truncate(n);
    let starts = |s: &[u8]| b.starts_with(s);
    if starts(b"%PDF") {
        "p"
    } else if starts(b"PK\x03\x04") || starts(b"7z\xBC\xAF") || starts(b"Rar!") || starts(&[0x1F, 0x8B]) {
        "z"
    } else if starts(b"\x89PNG") || starts(&[0xFF, 0xD8, 0xFF]) || starts(b"GIF8") {
        "i"
    } else if starts(b"ID3") || starts(b"OggS") || starts(b"fLaC") {
        "a"
    } else if starts(&[0xFF, 0xFE]) || starts(&[0xFE, 0xFF]) {
        "t"
    } else if n > 0 && !b.contains(&0) && b.iter().filter(|c| **c < 32 && !matches!(**c, 9 | 10 | 12 | 13 | 27)).count() * 50 < n {
        "t"
    } else {
        ""
    }
}

/// Windows' list of the programs for an extension: each one's object, its exe (or id) and its name, until
/// `f` returns false. `filter`: 0 all, 1 the recommended ones.
fn each_handler(ext: &str, filter: u32, mut f: impl FnMut(&Com, &str, &str) -> bool) {
    if ext.is_empty() {
        return;
    }
    unsafe {
        let mut p = std::ptr::null_mut();
        if SHAssocEnumHandlers(wz(&format!(".{ext}")).as_ptr(), filter, &mut p) != 0 || p.is_null() {
            return;
        }
        let en = Com(p);
        let next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT = en.f(3);
        loop {
            let (mut h, mut got) = (std::ptr::null_mut(), 0u32);
            if next(en.0, 1, &mut h, &mut got) != 0 || got == 0 || h.is_null() {
                return;
            }
            let h = Com(h);
            // IAssocHandler: GetName, GetUIName
            let text = |slot: usize| {
                let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = h.f(slot);
                let mut s = std::ptr::null_mut();
                if get(h.0, &mut s) == 0 && !s.is_null() { take_cotask_str(s) } else { String::new() }
            };
            let (path, name) = (text(3), text(4));
            if !name.is_empty() && !f(&h, &path, &name) {
                return;
            }
        }
    }
}

/// What a shortcut in the apps folder starts: the exe and its arguments.
pub fn link_of(target: &str) -> Option<(String, String)> {
    const IID_ISHELLITEM2: GUID = guid(0x7E9FB0D3, 0x919F, 0x4307, [0xAB, 0x2E, 0x9B, 0x18, 0x60, 0x31, 0x0C, 0x93]);
    #[repr(C)]
    struct Key(GUID, u32);
    // System.Link.TargetParsingPath, System.Link.Arguments
    const TARGET: Key = Key(guid(0xB9B4B3FC, 0x2B51, 0x4A42, [0xB5, 0xD8, 0x32, 0x41, 0x46, 0xAF, 0xCF, 0x25]), 2);
    const ARGS: Key = Key(guid(0x436F2667, 0x14E2, 0x4FEB, [0xB3, 0x0A, 0x14, 0x6C, 0x53, 0xB5, 0xB6, 0x74]), 100);
    unsafe {
        let mut p = std::ptr::null_mut();
        if SHCreateItemFromParsingName(wz(target).as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEM2, &mut p) != 0 || p.is_null() {
            return None;
        }
        let item = Com(p);
        let get: unsafe extern "system" fn(*mut c_void, *const Key, *mut *mut u16) -> HRESULT = item.f(17);
        let text = |k: &Key| {
            let mut s = std::ptr::null_mut();
            if get(item.0, k, &mut s) == 0 && !s.is_null() { take_cotask_str(s) } else { String::new() }
        };
        Some((text(&TARGET), text(&ARGS))).filter(|t| !t.0.is_empty())
    }
}
/// A program that takes files: not a document or a web page of the Start menu, nor Windows' own helpers.
fn takes_files(exe: &str) -> bool {
    let low = file_name(exe).to_lowercase();
    let (stem, ext) = split_ext(&low);
    matches!(ext.trim_start_matches('.'), "exe" | "com" | "bat" | "cmd") && !stem.starts_with("unins") && !matches!(stem, "rundll32" | "control" | "explorer" | "mmc" | "msiexec" | "openwith")
}

/// A web page installed as an app by Edge ("example.com-1A2B3C4D_...!App") or from the Store.
fn is_packaged_site(id: &str) -> bool {
    let package = id.split('_').next().unwrap_or("");
    id.ends_with("!PWA") || package.rsplit_once('-').is_some_and(|(site, n)| site.contains('.') && n.len() == 8 && n.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Every program installed that can be given a file, by name.
fn programs() -> Vec<Program> {
    let mut v: Vec<Program> = vec![];
    for a in startmenu::installed() {
        let target = startmenu::launch_target(&a.parsing);
        let how = if let Some(id) = packaged_app_id(&target) {
            if crate::taskbar::opens_settings(&target) || is_packaged_site(id) {
                continue;
            }
            How::Packaged(id.to_string())
        } else {
            if crate::applink::is_web_app(&a.parsing) {
                continue;
            }
            let found = match startmenu::app_path(&a.parsing) {
                Some(p) if ext_of(&p) == "lnk" => {
                    if crate::applink::is_web_app(&crate::applink::id_of(&p)) {
                        continue;
                    }
                    fileops::resolve_lnk(&p).map(|t| (expand_env(&t), String::new()))
                }
                Some(p) => Some((p, String::new())),
                None => link_of(&target),
            };
            match found {
                Some((exe, args)) if takes_files(&exe) => How::Exe { exe, args },
                _ => continue,
            }
        };
        v.push(Program { name: a.name, icon: a.icon, how });
    }
    // ours opens files with other programs; only its snipping tool is one itself
    let ours = |exe: &str| file_name(exe).eq_ignore_ascii_case("rusty-explorer.exe");
    v.retain(|p| !matches!(&p.how, How::Exe { exe, args } if ours(exe) && !args.contains("--snip-editor")));
    // shortcuts to a part of a program (its options, its help) when the program itself is there too
    let plain: Vec<String> = v.iter().filter_map(|p| match &p.how {
        How::Exe { exe, args } if args.is_empty() => Some(exe.to_lowercase()),
        _ => None,
    }).collect();
    v.retain(|p| !matches!(&p.how, How::Exe { exe, args } if !args.is_empty() && plain.contains(&exe.to_lowercase())));
    for p in &mut v {
        if let How::Exe { exe, args } = &mut p.how {
            if !ours(exe) {
                args.clear();
            }
        }
    }
    v
}

struct Found {
    programs: Vec<Program>,
    /// The recommended ones, the best first; the new ones before all others.
    best: Vec<usize>,
    /// What opens this type now, and its kind of file when that is Windows' choice.
    default: Option<usize>,
    class: Option<String>,
    /// The ones installed since, and their kinds of file.
    new: Vec<usize>,
    kinds: Vec<String>,
}
/// Everything the window shows for a file. Slow the first time: on a thread.
fn find(file: &str) -> Found {
    let ext = ext_of(file_name(file));
    let mut kind = kind_of(&ext);
    if kind.is_empty() {
        kind = kind_in(file);
    }
    let mut v = programs();
    let same = |p: &Program, path: &str, name: &str| match &p.how {
        How::Exe { exe, .. } => exe.eq_ignore_ascii_case(path),
        How::Packaged(id) => id.eq_ignore_ascii_case(path) || p.name.eq_ignore_ascii_case(name),
    };
    // what Windows says opens this type, also programs without a shortcut
    let mut said: Vec<(String, String)> = vec![];
    each_handler(&ext, 1, |_, path, name| {
        said.push((path.to_string(), name.to_string()));
        said.len() < 40
    });
    for (path, name) in &said {
        if !v.iter().any(|p| same(p, path, name)) && path.contains(":\\") && takes_files(path) && path_exists(path) && !file_name(path).eq_ignore_ascii_case("rusty-explorer.exe") {
            v.push(Program { name: name.clone(), icon: icons::path_icon_sync(path), how: How::Exe { exe: path.clone(), args: String::new() } });
        }
    }
    let default = default_of(&ext);
    let new = new_ones(&ext);
    for (kind, how) in default.iter().map(|d| (d.1.as_deref(), &d.0)).chain(new.iter().map(|n| (Some(n.0.as_str()), &n.1))) {
        if v.iter().any(|p| p.how.is(how)) {
            continue;
        }
        let (name, icon) = match how {
            How::Exe { exe, .. } => (split_ext(file_name(exe)).0.to_string(), icons::path_icon_sync(exe)),
            How::Packaged(id) => (id.split('_').next().unwrap_or(id).to_string(), -1),
        };
        let name = kind.and_then(|k| query(k, ASSOCSTR_FRIENDLYAPPNAME)).unwrap_or(name);
        v.push(Program { name, icon, how: how.clone() });
    }
    v.sort_by_key(|p| p.name.to_lowercase());
    v.dedup_by(|a, b| a.name == b.name && a.how == b.how);
    let mut best: Vec<((usize, usize), usize)> = vec![];
    for (i, p) in v.iter().enumerate() {
        let listed = said.iter().any(|(path, name)| same(p, path, name));
        match known(&p.how.stem()) {
            // Windows lists programs for types they don't open (a picture viewer for a .json)
            Some((place, opens)) if !kind.is_empty() => {
                if let Some(k) = kind.chars().position(|c| opens.contains(c)) {
                    best.push(((k, place), i));
                }
            }
            _ if listed => best.push(((0, KNOWN.len()), i)),
            _ => {}
        }
    }
    best.sort();
    let at = |how: &How| v.iter().position(|p| p.how.is(how));
    let now = default.as_ref().and_then(|d| at(&d.0));
    let mut fresh: Vec<usize> = vec![];
    for i in new.iter().filter_map(|n| at(&n.1)) {
        if !fresh.contains(&i) {
            fresh.push(i);
        }
    }
    let rest: Vec<usize> = best.into_iter().map(|b| b.1).filter(|i| !fresh.contains(i) && Some(*i) != now).collect();
    let mut best = fresh.clone();
    best.extend(rest);
    // what an older version kept, first
    if let Some(i) = old_choice(&ext).and_then(|o| at(&o.1)).filter(|i| Some(*i) != now) {
        best.retain(|b| *b != i);
        best.insert(0, i);
    }
    best.truncate(RECOMMENDED.max(fresh.len()));
    Found { programs: v, best, default: now, class: default.and_then(|d| d.1), new: fresh, kinds: new.into_iter().map(|n| n.0).collect() }
}

// ------------------------------------------------------------------ search
fn fold(s: &str) -> Vec<char> {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}
/// How well a name answers to what was typed (more is better), None when it doesn't: the start of it, of a
/// word, the words in any order, initials, letters left out, one letter wrong.
fn fuzzy(query: &str, name: &str) -> Option<i32> {
    let (q, n) = (fold(query.trim()), fold(name));
    if q.is_empty() || n.is_empty() {
        return None;
    }
    let short = -(n.len().min(90) as i32);
    if n.starts_with(&q) {
        return Some(1000 + short);
    }
    let words: Vec<&[char]> = n.split(|c| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.iter().any(|w| w.starts_with(&q)) {
        return Some(900 + short);
    }
    if q.split(|c| *c == ' ').filter(|p| !p.is_empty()).all(|p| words.iter().any(|w| w.starts_with(p))) {
        return Some(800 + short);
    }
    if n.windows(q.len()).any(|w| w == &q[..]) {
        return Some(700 + short);
    }
    if q.len() < 2 {
        return None;
    }
    let initials: Vec<char> = words.iter().map(|w| w[0]).collect();
    if initials.starts_with(&q) {
        return Some(600 + short);
    }
    let q: Vec<char> = q.into_iter().filter(|c| c.is_alphanumeric()).collect();
    // letters left out ("ntpd", "vscode"): in order, from the start of a word
    let starts = (0..n.len()).filter(|&i| n[i].is_alphanumeric() && (i == 0 || !n[i - 1].is_alphanumeric()));
    let mut best: Option<i32> = None;
    for from in starts {
        let (mut k, mut skipped) = (0, 0);
        for i in from..n.len() {
            if k == q.len() {
                break;
            }
            if n[i] == q[k] {
                k += 1;
            } else if i > 0 && k > 0 {
                skipped += 1;
            }
        }
        if !q.is_empty() && k == q.len() && n.get(from) == Some(&q[0]) && skipped <= 2 * q.len() + 6 {
            best = best.max(Some(500 - 8 * skipped as i32 + short / 4));
        }
    }
    if best.is_some() || q.len() < 4 {
        return best;
    }
    // letters wrong: against the start of each word, or of the whole name
    let whole: Vec<char> = n.iter().copied().filter(|c| c.is_alphanumeric()).collect();
    let allowed = if q.len() >= 7 { 2 } else { 1 };
    words.iter().copied().chain([&whole[..]]).map(|w| mistakes(&q, w)).min().filter(|d| *d <= allowed).map(|d| 200 - 50 * d as i32 + short / 4)
}
/// Letters to change, add, take out or swap to make `q` the start of `w`.
fn mistakes(q: &[char], w: &[char]) -> usize {
    let w = &w[..w.len().min(q.len() + 2)];
    let mut rows: Vec<Vec<usize>> = vec![(0..=w.len()).collect()];
    for i in 1..=q.len() {
        let mut row = vec![i; w.len() + 1];
        for j in 1..=w.len() {
            let mut d = (rows[i - 1][j] + 1).min(row[j - 1] + 1).min(rows[i - 1][j - 1] + usize::from(q[i - 1] != w[j - 1]));
            if i > 1 && j > 1 && q[i - 1] == w[j - 2] && q[i - 2] == w[j - 1] {
                d = d.min(rows[i - 2][j - 2] + 1);
            }
            row[j] = d;
        }
        rows.push(row);
    }
    rows[q.len()].iter().copied().min().unwrap_or(q.len())
}

// ------------------------------------------------------------------ opening
/// Extensions that are programs themselves, or shortcuts: never given to another one for good.
fn never_always(ext: &str) -> bool {
    matches!(ext, "" | "exe" | "com" | "bat" | "cmd" | "lnk" | "url" | "msi" | "scr" | "pif")
}
/// The program chosen with "Always" for an extension.
fn choice(ext: &str) -> Option<(String, How)> {
    if never_always(ext) {
        return None;
    }
    parse_kept(&crate::defaults::get(ext)?)
}
/// A choice of an older version, not protected: it isn't followed, only offered.
fn old_choice(ext: &str) -> Option<(String, How)> {
    let kept = config::get().openwith.iter().find(|o| o.0 == ext).map(|o| o.1.clone())?;
    parse_kept(&kept)
}
fn forget_old(ext: &str) {
    let there = config::get().openwith.iter().any(|o| o.0 == ext);
    if there {
        config::update(|c| c.openwith.retain(|o| o.0 != ext));
    }
}
/// The program chosen here for a type, for the Control Panel.
pub fn chosen(ext: &str) -> Option<String> {
    choice(ext).map(|c| c.0)
}
pub fn can_choose(ext: &str) -> bool {
    !never_always(ext) && crate::defaults::can_keep(ext)
}
/// The program in a kept command (its exe or package), when it is one that can be kept.
pub fn program_in(how: &str) -> Option<String> {
    match How::parse(how) {
        How::Packaged(id) => id.contains('!').then_some(id),
        how @ How::Exe { .. } if is_us(&how) => None,
        How::Exe { exe, .. } => (exe.get(1..3) == Some(":\\") && takes_files(&exe) && path_exists(&exe)).then_some(exe),
    }
}
/// Windows gives this type to us: it is asked what opens it, and answers with Rusty Explorer.
pub fn leads_to_us(ext: &str) -> bool {
    query(&format!(".{ext}"), ASSOCSTR_PROGID).is_some_and(|c| crate::defaults::is_class(&c))
}
/// What Windows calls files of a type, and their icon ("file,number").
pub fn look_of(ext: &str) -> (Option<String>, Option<String>) {
    const FRIENDLYDOCNAME: i32 = 3;
    const DEFAULTICON: i32 = 15;
    let dotted = format!(".{ext}");
    (query(&dotted, FRIENDLYDOCNAME), query(&dotted, DEFAULTICON).filter(|i| i.contains(":\\") && !i.starts_with('@')))
}
fn parse_kept(kept: &str) -> Option<(String, How)> {
    let (name, how) = kept.split_once('\t')?;
    let how = How::parse(how);
    // uninstalled since: ask again
    let gone = matches!(&how, How::Exe { exe, .. } if !path_exists(exe));
    (!gone).then(|| (name.to_string(), how))
}
/// The kind of file (ProgId) Windows opens an extension as: what the user chose there, or its own default. Asked,
/// not read from the registry, where an old choice may still be. "Unknown": none, it would ask.
fn windows_says(ext: &str) -> Option<String> {
    // (when that is Rusty Explorer, Windows has nothing else to say: asking it again would go round in circles)
    query(&format!(".{ext}"), ASSOCSTR_PROGID).map(|c| if crate::defaults::is_class(&c) { "Unknown".into() } else { c })
}
#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn AssocQueryStringW(flags: u32, what: i32, assoc: *const u16, extra: *const u16, out: *mut u16, n: *mut u32) -> HRESULT;
}
const ASSOCSTR_EXECUTABLE: i32 = 2;
const ASSOCSTR_FRIENDLYAPPNAME: i32 = 4;
const ASSOCSTR_PROGID: i32 = 20;
const ASSOCSTR_APPID: i32 = 21;
/// What Windows knows of an extension or a kind of file.
fn query(of: &str, what: i32) -> Option<String> {
    let (mut b, mut n) = ([0u16; 1024], 1024u32);
    let r = unsafe { AssocQueryStringW(0, what, wz(of).as_ptr(), std::ptr::null(), b.as_mut_ptr(), &mut n) };
    (r == 0).then(|| from_wz(&b)).filter(|c| !c.is_empty())
}
/// The program that opens a kind of file.
fn program_of(class: &str) -> Option<How> {
    if class.starts_with("AppX") {
        return query(class, ASSOCSTR_APPID).filter(|id| id.contains('!')).map(How::Packaged);
    }
    let exe = query(class, ASSOCSTR_EXECUTABLE).filter(|e| takes_files(e) && path_exists(e))?;
    Some(How::Exe { exe, args: String::new() })
}
/// What opens a type now, and its kind when that is Windows' choice (None: chosen here with "Always").
fn default_of(ext: &str) -> Option<(How, Option<String>)> {
    if let Some((_, how)) = choice(ext) {
        return Some((how, None));
    }
    let class = windows_class(ext)?;
    Some((program_of(&class)?, Some(class)))
}
/// The programs installed since for a type that has a default: their kinds of file, and what they are. Windows
/// keeps which ones it has shown (`ApplicationAssociationToasts`), and we the ones shown here. Nothing while the
/// user doesn't want to be asked.
fn new_ones(ext: &str) -> Vec<(String, How)> {
    if never_always(ext) || !config::get().openwith_new {
        return vec![];
    }
    let Some((now, _)) = default_of(ext) else { return vec![] };
    let seen: Vec<String> = config::get().openwith_seen.iter().filter(|s| s.0 == ext).map(|s| s.1.clone()).collect();
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase() + "\\";
    let mut v: Vec<(String, How)> = vec![];
    for class in reg_value_names(HKEY_CLASSES_ROOT, &format!(r".{ext}\OpenWithProgids")) {
        let told = || reg_get_dword(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\ApplicationAssociationToasts", &format!("{class}_.{ext}")).is_some();
        if class.is_empty() || seen.contains(&class) || told() {
            continue;
        }
        let Some(how) = program_of(&class) else { continue };
        // parts of Windows itself were always there
        let old = matches!(&how, How::Exe { exe, .. } if exe.to_lowercase().starts_with(&windows) || matches!(how.stem().as_str(), "iexplore" | "rusty-explorer"));
        if !old && !how.is(&now) {
            v.push((class, how));
        }
    }
    v
}
/// For a file that has a default in Windows: its kind, to open it as that. Otherwise Windows asks again each time
/// a program that also opens the type was installed, although there is a default.
pub fn default_class(file: &str) -> Option<String> {
    let ext = ext_of(file_name(file));
    if never_always(&ext) || is_dir(file) {
        return None;
    }
    windows_class(&ext).filter(|c| crate::ctxmenu::reg_key_exists(HKEY_CLASSES_ROOT, c))
}
/// A .zip that Windows Explorer would show as a folder: ours does (archive.rs). Not when another program is
/// chosen for them, here or in Windows.
pub fn zip_is_ours(file: &str) -> bool {
    if ext_of(file_name(file)) != "zip" || choice("zip").is_some() || is_dir(file) || !path_exists(file) {
        return false;
    }
    windows_class("zip").is_none_or(|c| c.eq_ignore_ascii_case("CompressedFolder"))
}
/// Only take image types when Windows would open them in Explorer, or has no default.
pub fn image_is_ours(file: &str) -> bool {
    let ext = ext_of(file_name(file));
    if !matches!(ext.as_str(), "iso" | "img" | "vhd" | "vhdx") || choice(&ext).is_some() || is_dir(file) || !path_exists(file) { return false }
    windows_class(&ext).is_none_or(|c| c.eq_ignore_ascii_case(if matches!(ext.as_str(), "iso" | "img") { "Windows.IsoFile" } else { "Windows.VhdFile" }))
}
fn windows_class(ext: &str) -> Option<String> {
    windows_says(ext).filter(|c| !c.eq_ignore_ascii_case("Unknown"))
}
/// An archive (.7z, .rar, .tar..) that only Windows Explorer would open, in a window of its own.
fn explorers_archive(ext: &str) -> bool {
    windows_class(ext).is_some_and(|c| c.eq_ignore_ascii_case("ArchiveFolder"))
}
/// Windows has no program of its own accord for this extension, and would ask.
fn no_default(ext: &str) -> bool {
    let class = |k: &str| crate::ctxmenu::reg_key_exists(HKEY_CLASSES_ROOT, k);
    if let Some(c) = windows_says(ext) {
        return c.eq_ignore_ascii_case("Unknown") || !class(&c);
    }
    let own = |name: &str| reg_get_string(HKEY_CLASSES_ROOT, &format!(".{ext}"), name).filter(|v| !v.is_empty());
    if own("").is_some_and(|c| class(&c)) || class(&format!(r".{ext}\shell\open")) || class(&format!(r"SystemFileAssociations\.{ext}\shell\open")) {
        return false;
    }
    !own("PerceivedType").is_some_and(|p| class(&format!(r"SystemFileAssociations\{p}\shell\open")))
}
/// Open a file that Windows shouldn't be asked to: one with a program chosen here, or one it would show its
/// own window for. False: open it the usual way.
pub fn take(file: &str) -> bool {
    if is_dir(file) || !path_exists(file) {
        return false;
    }
    let ext = ext_of(file_name(file));
    // it has a default, but there is something new to choose from
    if !new_ones(&ext).is_empty() {
        open(file);
        return true;
    }
    if let Some((name, how)) = choice(&ext) {
        launch(name, how, file.to_string());
        return true;
    }
    if !never_always(&ext) && (old_choice(&ext).is_some() || leads_to_us(&ext)) {
        open(file);
        return true;
    }
    if !ext.is_empty() && !explorers_archive(&ext) {
        if !no_default(&ext) {
            return false;
        }
        // with a single program for it Windows doesn't ask
        let mut n = 0;
        each_handler(&ext, 1, |_, _, _| {
            n += 1;
            n < 2
        });
        if n == 1 {
            return false;
        }
    }
    open(file);
    true
}

/// Open a file in a certain program: its exe, or the id of a packaged one.
pub fn open_in(program: &str, file: &str) {
    let packaged = program.contains('!') && !program.contains('\\');
    let how = if packaged { How::Packaged(program.to_string()) } else { How::Exe { exe: program.to_string(), args: String::new() } };
    launch(split_ext(file_name(program)).0.to_string(), how, file.to_string());
}
/// Start a program with a file, on a thread: some of Windows' apps take long to answer.
fn launch(name: String, how: How, file: String) {
    crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        com_init();
        info!("opening {file} with {name}");
        if let Err(e) = start(&name, &how, &file) {
            warn!("{file} with {name}: {e}");
            dialogs::error(0, &format!("{name} couldn't open \"{}\".\n{e}", file_name(&file)));
        }
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    });
}
/// The same with Windows' default, the way Windows starts it.
fn launch_default(name: String, how: How, class: String, file: String) {
    crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        com_init();
        let done = shell_exec_as(0, &file, &class, parent_path(&file).as_deref()) || unsafe { GetLastError() } == ERROR_CANCELLED;
        if !done {
            launch(name, how, file);
        }
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    });
}
fn start(name: &str, how: &How, file: &str) -> Result<(), String> {
    let id = match how {
        How::Exe { exe, args } => {
            let dir = parent_path(file);
            if shell_exec(0, exe, format!("{args} \"{file}\"").trim(), None, dir.as_deref()) || unsafe { GetLastError() } == ERROR_CANCELLED {
                return Ok(());
            }
            return Err(last_error());
        }
        How::Packaged(id) => id,
    };
    unsafe { AllowSetForegroundWindow(u32::MAX) };
    // the way Windows' own list starts it, when it's there
    let done = start_listed(file, |path, ui| path.eq_ignore_ascii_case(id) || ui.eq_ignore_ascii_case(name));
    if done {
        return Ok(());
    }
    // IApplicationActivationManager::ActivateForFile
    const CLSID: GUID = guid(0x45BA127D, 0x10A8, 0x46EA, [0x8A, 0xB7, 0x56, 0xEA, 0x90, 0x78, 0x94, 0x3C]);
    const IID: GUID = guid(0x2E941141, 0x7F97, 0x4756, [0xBA, 0x1D, 0x9D, 0xEC, 0xDE, 0x89, 0x4A, 0x3D]);
    let pidls = fileops::parse_pidls(&[file.to_string()]);
    let Some(&pidl) = pidls.0.first() else { return Err(tr!("The file isn't there any more.").into()) };
    unsafe {
        let mut p = std::ptr::null_mut();
        let hr = SHCreateShellItemArrayFromIDLists(1, &(pidl as *const c_void), &mut p);
        if hr < 0 || p.is_null() {
            return Err(error_text(hr as u32));
        }
        let items = Com(p);
        let mut p = std::ptr::null_mut();
        let hr = CoCreateInstance(&CLSID, std::ptr::null_mut(), 4 /*CLSCTX_LOCAL_SERVER*/, &IID, &mut p);
        if hr < 0 || p.is_null() {
            return Err(error_text(hr as u32));
        }
        let manager = Com(p);
        let open: unsafe extern "system" fn(*mut c_void, *const u16, *mut c_void, *const u16, *mut u32) -> HRESULT = manager.f(4);
        let mut pid = 0;
        let hr = open(manager.0, wz(id).as_ptr(), items.0, wz("open").as_ptr(), &mut pid);
        if hr < 0 {
            return Err(tf!("It doesn't open this type of file. {0}", error_text(hr as u32)));
        }
    }
    Ok(())
}

/// Start a program of Windows' list for the type of a file (`wanted`: its exe or id, and its name). False: it isn't there.
fn start_listed(file: &str, wanted: impl Fn(&str, &str) -> bool) -> bool {
    let pidls = fileops::parse_pidls(&[file.to_string()]);
    let mut done = false;
    each_handler(&ext_of(file_name(file)), 0, |h, path, ui| {
        if !wanted(path, ui) {
            return true;
        }
        unsafe {
            if let Some(data) = fileops::ui_object(0, &pidls, &fileops::IID_IDATAOBJECT) {
                // IAssocHandler::Invoke
                let invoke: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = h.f(8);
                done = invoke(h.0, data.0) >= 0;
                if done {
                    // it may still ask this thread for the file
                    let t0 = std::time::Instant::now();
                    while t0.elapsed().as_millis() < 2000 {
                        let mut m: MSG = zeroed();
                        while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                            TranslateMessage(&m);
                            DispatchMessageW(&m);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
            }
        }
        false
    });
    done
}

// ------------------------------------------------------------------ the right-click menu
/// Most programs in the menu "Open with".
const IN_MENU: usize = 5;
/// Programs remembered for each type.
const KEPT: usize = 10;

/// A program in the menu "Open with".
#[derive(Clone)]
pub struct Entry {
    pub name: String,
    how: How,
    /// The kind of file it is Windows' default for.
    class: Option<String>,
}
/// Rusty Explorer itself, which shows a .zip as a folder (not its snipping tool).
fn is_us(how: &How) -> bool {
    matches!(how, How::Exe { exe, args } if file_name(exe).eq_ignore_ascii_case("rusty-explorer.exe") && !args.contains("--snip-editor"))
}
impl Entry {
    pub fn icon(&self, px: i32) -> crate::popmenu::Icon {
        use crate::popmenu::Icon;
        match &self.how {
            how if is_us(how) => Icon::Sys(icons::ext_info("", true).0),
            How::Exe { exe, .. } => crate::ctxmenu::path_icon(exe, px),
            How::Packaged(id) => startmenu::app_icon(id).map_or(Icon::None, Icon::HIcon),
        }
    }
    /// Open a file with it. Returns at once.
    pub fn open(self, file: &str) {
        remember(&ext_of(file_name(file)), &self.name, &self.how);
        if is_us(&self.how) {
            crate::fm::open_window(crate::vfs::Loc::Archive(file.to_string(), String::new()), None);
            return;
        }
        let file = file.to_string();
        if let Some(class) = self.class {
            return launch_default(self.name, self.how, class, file);
        }
        crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            com_init();
            // as Windows' list does when it is there: it knows what else the program wants to be told
            let listed = matches!(&self.how, How::Exe { exe, .. } if start_listed(&file, |path, _| path.eq_ignore_ascii_case(exe)));
            if !listed {
                launch(self.name, self.how, file);
            }
            crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
        });
    }
}
/// A type of file was opened with this program, chosen by hand.
fn remember(ext: &str, name: &str, how: &How) {
    if never_always(ext) {
        return;
    }
    let kept = format!("{}\t{}", name.replace('\t', " "), how.text());
    config::update(|c| {
        c.openwith_used.retain(|u| u.0 != ext || !u.1.split_once('\t').is_some_and(|x| How::parse(x.1).is(how)));
        c.openwith_used.insert(0, (ext.to_string(), kept));
        let mut n = 0;
        c.openwith_used.retain(|u| {
            n += usize::from(u.0 == ext);
            u.0 != ext || n <= KEPT
        });
    });
}
/// The programs in the menu of a file: what opens its type now, then the ones it was opened with last, and
/// in what room is left others that make sense for it. Doesn't read the file.
pub fn for_menu(file: &str) -> Vec<Entry> {
    fn add(v: &mut Vec<Entry>, name: String, how: How, class: Option<String>) {
        if v.len() < IN_MENU && !v.iter().any(|e| e.how.is(&how)) {
            v.push(Entry { name, how, class });
        }
    }
    let ext = ext_of(file_name(file));
    let mut v: Vec<Entry> = vec![];
    let us = || How::Exe { exe: exe_path(), args: String::new() };
    let zip = ext == "zip";
    if zip_is_ours(file) {
        add(&mut v, "Rusty Explorer".into(), us(), None);
    } else if let Some((name, how)) = choice(&ext) {
        add(&mut v, name, how, None);
    } else if let Some((how, class)) = default_of(&ext) {
        let name = class.as_deref().and_then(|c| query(c, ASSOCSTR_FRIENDLYAPPNAME)).unwrap_or_else(|| how.stem());
        add(&mut v, name, how, class);
    }
    let used: Vec<String> = config::get().openwith_used.iter().filter(|u| u.0 == ext).map(|u| u.1.clone()).collect();
    for u in used {
        let Some((name, how)) = u.split_once('\t') else { continue };
        let how = How::parse(how);
        // uninstalled since
        let gone = matches!(&how, How::Exe { exe, .. } if !path_exists(exe));
        if !gone && (zip || !is_us(&how)) {
            add(&mut v, name.to_string(), how, None);
        }
    }
    if zip {
        add(&mut v, "Rusty Explorer".into(), us(), None);
    }
    let kind = kind_of(&ext);
    each_handler(&ext, 1, |_, path, name| {
        let how = if path.contains('!') && !path.contains('\\') { How::Packaged(path.to_string()) } else { How::Exe { exe: path.to_string(), args: String::new() } };
        // Windows lists programs for types they don't open (a video player for a .zip)
        let fits = known(&how.stem()).is_none_or(|(_, opens)| kind.is_empty() || kind.chars().any(|c| opens.contains(c)));
        // (its folder view of a .zip is ours)
        let folder = zip && how.stem() == "explorer";
        if fits && !folder && !is_us(&how) {
            add(&mut v, name.to_string(), how, None);
        }
        v.len() < IN_MENU
    });
    v
}

// ------------------------------------------------------------------ the window
/// Ask which program opens a file. Returns at once: the window has a thread of its own.
pub fn open(file: &str) {
    show(file, false);
}
/// Choose the program of a type, without a file.
pub fn open_type(ext: &str) {
    let ext = ext.trim_start_matches('.').to_lowercase();
    if can_choose(&ext) {
        show(&format!("file.{ext}"), true);
    }
}
fn show(file: &str, only: bool) {
    // a process that ends with its own window (a snip, another app's Open dialog) would take this one along
    let role = window_text(crate::app::IPC_HWND.load(Ordering::SeqCst));
    if !["Shell", "ShellTest", "Files", "Standalone"].iter().any(|r| role.ends_with(&format!(" {r}"))) {
        let what = if only { format!("--open-type \"{}\"", ext_of(file)) } else { format!("--open-with \"{file}\"") };
        shell_exec(0, &exe_path(), &what, None, None);
        return;
    }
    let file = file.to_string();
    crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    let r = std::thread::Builder::new().name("open-with".into()).spawn(move || {
        com_init();
        static REG: std::sync::Once = std::sync::Once::new();
        REG.call_once(|| register_class::<Ask>(CLASS, CS_DBLCLKS, IDC_ARROW));
        let wa = monitor_info_at(cursor_pos()).rcWork;
        let dpi = unsafe { GetDpiForSystem() };
        let w = sc(500, dpi).min(wa.right - wa.left - 40);
        let h = sc(680, dpi).min(wa.bottom - wa.top - 40);
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN;
        let mut ask = Ask::new(&file, dpi);
        ask.only = only;
        let hwnd = create_window(ask, CLASS, tr!("Open with"), style, 0, x, y, w, h, 0);
        if hwnd != 0 {
            unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
            force_foreground(hwnd);
            std::thread::spawn(move || {
                com_init();
                let t0 = std::time::Instant::now();
                let found = find(&file);
                debug!("open with: {} programs, {} recommended, in {:?}", found.programs.len(), found.best.len(), t0.elapsed());
                post_box(hwnd, WM_FOUND, 0, found);
            });
            message_loop();
        }
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    });
    if r.is_err() {
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Development: the window as pictures, with this PC's programs.
pub fn screenshot(dir: &str) {
    let dpi = unsafe { GetDpiForSystem() };
    for (name, file, query) in [("open-with", "settings.json", ""), ("open-with-search", "settings.json", "ntpd"), ("open-with-new", "notes.md", ""), ("open-with-unknown", "data.zzz", "")] {
        let mut a = Ask::new(&format!("C:\\Example\\{file}"), dpi);
        a.found = Some(find(&a.file));
        a.query = query.into();
        a.list();
        gfx::draw_to_png(&format!("{dir}\\{name}.png"), sc(484, dpi), sc(640, dpi), |dc, rc| a.draw(dc, &rc));
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    None,
    Row(usize),
    Browse,
    Forget,
    Always,
    Once,
}
enum Row {
    Head(&'static str),
    /// A program (index in `Found::programs`).
    App(usize),
}

struct Ask {
    file: String,
    /// Only the program of the type is chosen: there is no such file.
    only: bool,
    ext: String,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    edit: HWND,
    brush: HBRUSH,
    /// None while it looks.
    found: Option<Found>,
    query: String,
    rows: Vec<Row>,
    /// The row selected.
    sel: Option<usize>,
    /// The name of the program that opens this type always.
    always: Option<String>,
    hot: Hot,
    rects: Vec<(RECT, Hot)>,
    scroll: gfx::VScroll,
    r_list: RECT,
}

const ROW: i32 = 44;
const HEAD: i32 = 34;

unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, parent: usize) -> LRESULT {
    match msg {
        WM_KEYDOWN if matches!(wp as u32, VK_UP | VK_DOWN | VK_RETURN | VK_ESCAPE | VK_PRIOR | VK_NEXT) => {
            PostMessageW(parent as HWND, WM_KEYCMD, wp, 0);
            return 0;
        }
        // they would beep
        WM_CHAR if wp == 13 || wp == 27 => return 0,
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

impl Ask {
    fn new(file: &str, dpi: u32) -> Ask {
        let ext = ext_of(file_name(file));
        Ask {
            file: file.to_string(),
            only: false,
            always: choice(&ext).map(|c| c.0),
            ext,
            dpi,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            edit: 0,
            brush: 0,
            found: None,
            query: String::new(),
            rows: vec![],
            sel: None,
            hot: Hot::None,
            rects: vec![],
            scroll: Default::default(),
            r_list: RECT::default(),
        }
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    /// The rows for what is typed. The first program is selected, when it's one that fits.
    fn list(&mut self) {
        self.rows.clear();
        self.scroll.pos = 0;
        let Some(f) = &self.found else { return };
        if self.query.is_empty() {
            if let Some(i) = f.default {
                self.rows.push(Row::Head(tr!("Current default app")));
                self.rows.push(Row::App(i));
            }
            if !f.best.is_empty() {
                self.rows.push(Row::Head(tr!("Recommended")));
                self.rows.extend(f.best.iter().map(|&i| Row::App(i)));
            }
            if !f.programs.is_empty() {
                self.rows.push(Row::Head(tr!("All apps")));
                self.rows.extend((0..f.programs.len()).map(Row::App));
            }
        } else {
            let mut v: Vec<(i32, usize)> = f
                .programs
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    // by its exe or package too: "winword", and "notepad" where Windows calls it otherwise
                    let stem = p.how.stem();
                    let exe = fuzzy(&self.query, stem.strip_prefix("windows").filter(|s| !s.is_empty()).unwrap_or(&stem)).map(|s| s - 60);
                    let score = fuzzy(&self.query, &p.name).max(exe)?;
                    Some((-score - if f.best.contains(&i) { 40 } else { 0 }, i))
                })
                .collect();
            v.sort();
            self.rows.extend(v.into_iter().map(|x| Row::App(x.1)));
        }
        // not one that just happens to be the first of all: Enter would open the file with it
        let fits = !self.query.is_empty() || !f.best.is_empty() || f.default.is_some();
        self.sel = self.rows.iter().position(|r| matches!(r, Row::App(_))).filter(|_| fits);
    }
    fn selected(&self) -> Option<&Program> {
        match self.rows.get(self.sel?)? {
            Row::App(i) => self.found.as_ref()?.programs.get(*i),
            Row::Head(_) => None,
        }
    }
    fn height(&self, r: &Row) -> i32 {
        self.s(if matches!(r, Row::Head(_)) { HEAD } else { ROW })
    }
    /// Select another row, over the headings.
    fn go(&mut self, by: i32) {
        let apps: Vec<usize> = (0..self.rows.len()).filter(|&i| matches!(self.rows[i], Row::App(_))).collect();
        if apps.is_empty() {
            return;
        }
        let now = self.sel.and_then(|s| apps.iter().position(|&a| a == s)).map_or(-1, |i| i as i32);
        let to = apps[(now + by).clamp(0, apps.len() as i32 - 1) as usize];
        self.sel = Some(to);
        let top: i32 = self.rows[..to].iter().map(|r| self.height(r)).sum();
        // the first one brings its heading along
        let from = if to == apps[0] { 0 } else { top };
        self.scroll.ensure_visible(from, top + self.s(ROW));
    }

    fn button(&mut self, dc: HDC, r: RECT, hot: Hot, text: &str, on: bool, main: bool) {
        let t = gfx::theme();
        let lit = self.hot == hot && on;
        let back = match (main && on, lit) {
            (true, false) => t.accent,
            (true, true) => gfx::blend(t.accent, t.text, 0.85),
            (false, true) => t.press,
            (false, false) => t.hover,
        };
        gfx::round_fill(dc, &r, self.s(4), back);
        let c = if !on { t.dim } else if main { t.accent_text } else { t.text };
        gfx::text(dc, text, &r, c, self.fonts.bold, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        if on {
            self.rects.push((r, hot));
        }
    }
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        self.rects.clear();
        gfx::fill(dc, r, t.surface);
        let (l, right) = (s(20), r.right - s(20));
        let title = match self.found.as_ref().map_or(0, |f| f.new.len()) {
            _ if self.only => tf!("Which app do you want for .{0} files?", self.ext),
            _ if self.ext.is_empty() => tr!("How do you want to open this file?").to_string(),
            0 => tf!("How do you want to open this .{0} file?", self.ext),
            1 => tf!("There is a new app for .{0} files", self.ext),
            _ => tf!("There are new apps for .{0} files", self.ext),
        };
        gfx::label(dc, &title, &gfx::rc(l, s(14), right, s(42)), t.text, self.fonts.title);
        gfx::label(dc, if self.only { tr!("Windows asks for administrator rights, so that no program can change this by itself.") } else { file_name(&self.file) }, &gfx::rc(l, s(40), right, s(62)), t.dim, self.fonts.ui);
        let box_ = gfx::rc(l, s(72), right, s(106));
        gfx::round_fill(dc, &box_, s(17), t.input);
        gfx::round_frame(dc, &box_, s(17), t.accent);
        gfx::glyph(dc, self.fonts.icon, g::SEARCH, &gfx::rcw(box_.left + s(6), box_.top, s(30), gfx::height(&box_)), t.dim);

        // from the bottom: the two buttons, the choice made before, the search for a program
        let foot = r.bottom - s(60);
        gfx::fill(dc, &gfx::rc(0, foot, r.right, r.bottom), t.bg);
        gfx::hline(dc, 0, r.right, foot, t.border);
        let on = self.selected().is_some();
        let half = (right - l - s(10)) / 2;
        let (bt, bh) = (foot + s(14), s(32));
        if self.only {
            self.button(dc, gfx::rcw(right - half, bt, half, bh), Hot::Always, tr!("Always"), on, true);
        } else {
            self.button(dc, gfx::rcw(l, bt, half, bh), Hot::Always, tr!("Always"), on && can_choose(&self.ext), false);
            self.button(dc, gfx::rcw(right - half, bt, half, bh), Hot::Once, tr!("Just once"), on, true);
        }
        let mut y = foot;
        if let Some(name) = &self.always {
            y -= s(30);
            let w = gfx::measure(dc, self.fonts.ui, tr!("Stop")) + s(16);
            gfx::label(dc, &tf!("{0} opens these files always.", name), &gfx::rc(l, y, right - w, y + s(30)), t.dim, self.fonts.ui);
            let b = gfx::rc(right - w, y + s(3), right, y + s(27));
            if self.hot == Hot::Forget {
                gfx::round_fill(dc, &b, s(4), t.hover);
            }
            gfx::text(dc, tr!("Stop"), &b, t.accent, self.fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            self.rects.push((b, Hot::Forget));
        }
        y -= s(40);
        let b = gfx::rc(s(12), y + s(2), r.right - s(12), y + s(38));
        if self.hot == Hot::Browse {
            gfx::round_fill(dc, &b, s(4), t.hover);
        }
        gfx::glyph(dc, self.fonts.icon, g::FOLDER, &gfx::rcw(b.left + s(8), b.top, s(32), gfx::height(&b)), t.accent);
        gfx::label(dc, tr!("Search this PC for a program (.exe)..."), &gfx::rc(b.left + s(50), b.top, b.right, b.bottom), t.accent, self.fonts.ui);
        self.rects.push((b, Hot::Browse));
        gfx::hline(dc, l, right, y, t.border);

        // the programs
        let area = gfx::rc(s(12), s(114), r.right - s(4), y);
        self.r_list = area;
        let content: i32 = self.rows.iter().map(|x| self.height(x)).sum();
        self.scroll.set(content, gfx::height(&area));
        if self.rows.is_empty() {
            let text = if self.found.is_none() { tr!("Looking for your apps...") } else if self.query.is_empty() { tr!("No apps found.") } else { tr!("No app is called like that. Search this PC for it below.") };
            gfx::label(dc, text, &gfx::rc(l, area.top, right, area.top + s(40)), t.dim, self.fonts.ui);
            return;
        }
        let saved = unsafe { SaveDC(dc) };
        unsafe { IntersectClipRect(dc, area.left, area.top, area.right, area.bottom) };
        let mut top = area.top - self.scroll.pos;
        for (i, row) in self.rows.iter().enumerate() {
            let h = self.height(row);
            let rr = gfx::rc(area.left, top, r.right - s(16), top + h);
            top += h;
            if rr.bottom <= area.top || rr.top >= area.bottom {
                continue;
            }
            match row {
                Row::Head(name) => gfx::label(dc, name, &gfx::rc(l, rr.top + s(6), rr.right, rr.bottom), t.dim, self.fonts.bold),
                Row::App(p) => {
                    let new = self.found.as_ref().is_some_and(|f| f.new.contains(p));
                    let Some(p) = self.found.as_ref().and_then(|f| f.programs.get(*p)) else { continue };
                    let back = gfx::rc(rr.left, rr.top + s(1), rr.right, rr.bottom - s(1));
                    let lit = self.hot == Hot::Row(i);
                    if self.sel == Some(i) {
                        gfx::round_fill(dc, &back, s(4), if lit { t.sel_hover } else { t.sel });
                    } else if lit {
                        gfx::round_fill(dc, &back, s(4), t.hover);
                    }
                    let ir = gfx::rcw(back.left + s(8), back.top, s(36), gfx::height(&back));
                    if p.icon >= 0 {
                        icons::draw_centered(dc, p.icon, &ir, icons::Size::Large);
                    } else {
                        gfx::glyph(dc, self.fonts.icon_lg, g::APPS, &ir, t.accent);
                    }
                    let mut end = back.right - s(8);
                    if new {
                        let w = gfx::measure(dc, self.fonts.bold, tr!("New app")) + s(4);
                        gfx::text(dc, tr!("New app"), &gfx::rc(end - w, back.top, end, back.bottom), t.accent, self.fonts.bold, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                        end -= w + s(8);
                    }
                    gfx::label(dc, &p.name, &gfx::rc(ir.right + s(12), back.top, end, back.bottom), t.text, self.fonts.ui);
                    // only what is seen can be clicked
                    self.rects.push((gfx::rc(back.left, back.top.max(area.top), back.right, back.bottom.min(area.bottom)), Hot::Row(i)));
                }
            }
        }
        unsafe { RestoreDC(dc, saved) };
        self.scroll.draw(dc, &self.track(), &t, dpi);
    }
    fn track(&self) -> RECT {
        gfx::rc(self.r_list.right - self.s(10), self.r_list.top, self.r_list.right, self.r_list.bottom)
    }
    fn at(&self, x: i32, y: i32) -> Hot {
        self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x, y)).map_or(Hot::None, |x| x.1)
    }

    /// Open the file with the selected program and close.
    fn done(&mut self, hwnd: HWND, always: bool) {
        let Some(p) = self.selected().cloned() else { return };
        let always = always || self.only;
        let (mut kinds, mut class) = (vec![], None);
        if let Some(f) = &self.found {
            kinds = f.kinds.clone();
            // (what Windows opens it with already)
            class = f.class.clone().filter(|_| f.default.and_then(|i| f.programs.get(i)).is_some_and(|d| d.how == p.how));
        }
        // they aren't new any more, whatever was chosen
        if !kinds.is_empty() {
            let ext = self.ext.clone();
            config::update(|c| {
                for k in kinds {
                    if !c.openwith_seen.iter().any(|s| s.0 == ext && s.1 == k) {
                        c.openwith_seen.push((ext.clone(), k));
                    }
                }
            });
        }
        remember(&self.ext, &p.name, &p.how);
        // (it has been asked again)
        forget_old(&self.ext);
        if always && can_choose(&self.ext) {
            let (ext, file, only) = (self.ext.clone(), self.file.clone(), self.only);
            let kept = format!("{}\t{}", p.name.replace(['\t', '\r', '\n'], " "), p.how.text());
            crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                com_init();
                // without it (the user said no to Windows) the file still opens this time
                if !crate::defaults::set(&ext, &kept) {
                    info!("the program for .{ext} wasn't kept");
                }
                if !only {
                    launch(p.name, p.how, file);
                }
                crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
            });
            unsafe { DestroyWindow(hwnd) };
            return;
        }
        if let Some(class) = class {
            // Windows' default stays what it is, and a change of it in Windows still counts here
            launch_default(p.name, p.how, class, self.file.clone());
            unsafe { DestroyWindow(hwnd) };
            return;
        }
        launch(p.name, p.how, self.file.clone());
        unsafe { DestroyWindow(hwnd) };
    }
    /// Look for an .exe with the Open dialog; it goes on top, selected.
    fn browse(&mut self, hwnd: HWND) {
        let Some(exe) = crate::cpanel::pick_files(hwnd, tr!("Choose the program to open it with"), Some((tr!("Programs"), "*.exe")), false).pop() else { return };
        let icon = icons::path_icon_sync(&exe);
        let how = How::Exe { exe: exe.clone(), args: String::new() };
        let f = self.found.get_or_insert_with(|| Found { programs: vec![], best: vec![], default: None, class: None, new: vec![], kinds: vec![] });
        let i = match f.programs.iter().position(|p| matches!(&p.how, How::Exe { exe: e, .. } if e.eq_ignore_ascii_case(&exe))) {
            Some(i) => i,
            None => {
                f.programs.push(Program { name: split_ext(file_name(&exe)).0.to_string(), icon, how });
                f.programs.len() - 1
            }
        };
        f.best.retain(|b| *b != i);
        f.best.insert(0, i);
        self.query.clear();
        set_text(self.edit, "");
        self.list();
        self.sel = self.rows.iter().position(|r| matches!(r, Row::App(a) if *a == i)).or(self.sel);
    }
    fn click(&mut self, hwnd: HWND, h: Hot) {
        match h {
            Hot::Row(i) => self.sel = Some(i),
            Hot::Browse => self.browse(hwnd),
            Hot::Forget => {
                let ext = self.ext.clone();
                crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    com_init();
                    crate::defaults::remove(&ext);
                    unsafe { PostMessageW(hwnd, WM_KEPT, 0, 0) };
                    crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Hot::Always => return self.done(hwnd, true),
            Hot::Once => return self.done(hwnd, false),
            Hot::None => return,
        }
        self.hot = Hot::None;
        invalidate(hwnd);
    }
    fn look(&mut self, hwnd: HWND) {
        set_dark_titlebar(hwnd, gfx::theme().dark);
        unsafe {
            if self.brush != 0 {
                DeleteObject(self.brush);
            }
            self.brush = CreateSolidBrush(gfx::theme().input);
            SendMessageW(self.edit, WM_SETFONT, self.fonts.ui as usize, 1);
        }
        self.place(hwnd);
        invalidate(hwnd);
    }
    fn place(&self, hwnd: HWND) {
        let r = client_rect(hwnd);
        let h = self.s(22);
        unsafe { MoveWindow(self.edit, self.s(58), self.s(72) + (self.s(34) - h) / 2, (r.right - self.s(58) - self.s(36)).max(10), h, 1) };
    }
}
impl Drop for Ask {
    fn drop(&mut self) {
        if self.brush != 0 {
            unsafe { DeleteObject(self.brush) };
        }
    }
}

impl Wnd for Ask {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                unsafe {
                    self.edit = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, ID_SEARCH as isize, hinst(), std::ptr::null_mut());
                    gfx::center_edit(self.edit);
                    SetWindowSubclass(self.edit, edit_proc, ID_SEARCH, hwnd as usize);
                    SendMessageW(self.edit, EM_SETCUEBANNER, 1, wz(tr!("Search your apps")).as_ptr() as isize);
                }
                let dpi = dpi_of(hwnd);
                if dpi != self.dpi {
                    self.dpi = dpi;
                    self.fonts = Fonts::new(dpi);
                }
                crate::app::register(hwnd);
                self.look(hwnd);
                Some(0)
            }
            WM_SETFOCUS => {
                unsafe { SetFocus(self.edit) };
                Some(0)
            }
            WM_FOUND => {
                self.found = Some(*unsafe { take_box::<Found>(lp) });
                self.list();
                invalidate(hwnd);
                Some(0)
            }
            WM_KEPT => {
                self.always = choice(&self.ext).map(|c| c.0);
                invalidate(hwnd);
                Some(0)
            }
            WM_SIZE => {
                self.place(hwnd);
                invalidate(hwnd);
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let mm = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mm.ptMinTrackSize = POINT { x: self.s(380), y: self.s(440) };
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, rc| self.draw(dc, &rc));
                self.bb = bb;
                Some(0)
            }
            WM_CTLCOLOREDIT => {
                let t = gfx::theme();
                unsafe {
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                }
                Some(self.brush)
            }
            WM_COMMAND => {
                if loword(wp) as usize == ID_SEARCH && hiword(wp) == EN_CHANGE {
                    self.query = get_text(self.edit).trim().to_string();
                    self.list();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_KEYCMD => {
                let page = (gfx::height(&self.r_list) / self.s(ROW) - 1).max(1);
                match wp as u32 {
                    VK_ESCAPE if self.query.is_empty() => {
                        unsafe { DestroyWindow(hwnd) };
                        return Some(0);
                    }
                    VK_ESCAPE => set_text(self.edit, ""),
                    VK_RETURN => {
                        self.done(hwnd, false);
                        return Some(0);
                    }
                    VK_DOWN => self.go(1),
                    VK_UP => self.go(-1),
                    VK_NEXT => self.go(page),
                    VK_PRIOR => self.go(-page),
                    _ => {}
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = (x_of(lp), y_of(lp));
                track_leave(hwnd);
                if self.scroll.dragging() {
                    let track = self.track();
                    self.scroll.drag_to(y, &track);
                    invalidate(hwnd);
                    return Some(0);
                }
                let (hot, bar) = (self.at(x, y), gfx::hit(&self.track(), x, y));
                if hot != self.hot || bar != self.scroll.hot {
                    self.hot = hot;
                    self.scroll.hot = bar;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = Hot::None;
                self.scroll.hot = false;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (x_of(lp), y_of(lp));
                let track = self.track();
                if self.scroll.press(x, y, &track) {
                    unsafe { SetCapture(hwnd) };
                    invalidate(hwnd);
                    return Some(0);
                }
                // the buttons answer when let go, so that the file's window doesn't get the rest of the click
                if let h @ Hot::Row(_) = self.at(x, y) {
                    self.click(hwnd, h);
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.scroll.release() {
                    unsafe { ReleaseCapture() };
                    invalidate(hwnd);
                    return Some(0);
                }
                let h = self.at(x_of(lp), y_of(lp));
                if !matches!(h, Hot::Row(_)) {
                    self.click(hwnd, h);
                }
                Some(0)
            }
            WM_LBUTTONDBLCLK => {
                if let Hot::Row(i) = self.at(x_of(lp), y_of(lp)) {
                    self.sel = Some(i);
                    self.done(hwnd, false);
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = hiword(wp) as i16 as i32;
                self.scroll.by(-d * self.s(ROW * 2) / 120);
                self.hot = Hot::None;
                invalidate(hwnd);
                Some(0)
            }
            crate::app::WM_APP_THEME => {
                self.look(hwnd);
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                self.look(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_forgives() {
        for (q, n) in [("note", "Notepad"), ("ntpd", "Notepad"), ("notpead", "Notepad"), ("vsc", "Visual Studio Code"), ("code studio", "Visual Studio Code"), ("chrmoe", "Google Chrome"), ("camara", "Cámara")] {
            assert!(fuzzy(q, n).is_some(), "{q} -> {n}");
        }
        assert!(fuzzy("zzz", "Notepad").is_none());
        assert!(fuzzy("note", "Notepad") > fuzzy("note", "OneNote"));
        assert!(fuzzy("note", "OneNote") > fuzzy("ntpd", "Notepad"));
    }

    #[test]
    fn choices_are_kept() {
        for h in [How::Packaged("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into()), How::Exe { exe: r"C:\Program Files\A b\c.exe".into(), args: "--x".into() }] {
            assert_eq!(How::parse(&h.text()), h);
        }
        assert_eq!(How::Packaged("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into()).stem(), "windowsnotepad");
    }
}
