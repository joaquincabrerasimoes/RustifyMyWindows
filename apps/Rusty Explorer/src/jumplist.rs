//! Jump lists: what a program offers on the right-click menu of its taskbar button. The files opened last with it, the
//! ones kept there, its own categories ("Most visited") and tasks ("New window").
//!
//! Windows and the programs write them, whatever the shell is, in two folders under `Recent`: AutomaticDestinations
//! (recent files, an OLE compound file with a shortcut for each and the list `DestList`) and CustomDestinations (what the
//! program made: categories of shortcuts one after the other). The name of a file is a checksum of the program's id.
//! They are only read; what the user keeps in a list here is in our settings (`jump_pins`).
use crate::config;
use crate::fileops::{CLSID_SHELLLINK, IID_ISHELLLINKW};
use crate::popmenu::{Icon, PItem, Sub};
use crate::sys::*;
use crate::util::*;
use std::collections::HashMap;
use std::ffi::c_void;

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(init: *const u8, len: u32) -> *mut c_void;
}

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const EXPLORER_ID: &str = "Microsoft.Windows.Explorer";
/// Ids in the menu: the entries, and the same ones under "Keep in this list".
const FIRST: u32 = 1000;
const KEEP: u32 = 2000;

#[derive(Clone, Debug)]
enum Open {
    /// A file or folder.
    Path(String),
    /// A shortcut, byte for byte.
    Link(Vec<u8>),
    /// What a packaged app gets when it is started.
    Packaged(String, String),
}
#[derive(Clone, Copy, Debug)]
enum Pic {
    None,
    /// In the system's image list.
    Sys(i32),
    /// Ours: destroyed with the list.
    Own(HICON),
}
#[derive(Debug)]
struct Entry {
    text: String,
    open: Open,
    pic: Pic,
    /// Kept in the list: by the program's own list, and by the user here.
    pinned: bool,
    ours: bool,
}
#[derive(Default)]
struct Section {
    title: String,
    /// None: a separator.
    items: Vec<Option<Entry>>,
    tasks: bool,
}
pub struct List {
    /// The id the user's own pins are kept under.
    id: String,
    /// What opens a file of it: the program's exe, or its packaged id.
    program: String,
    sections: Vec<Section>,
}
impl Drop for List {
    fn drop(&mut self) {
        for e in self.sections.iter().flat_map(|s| s.items.iter().flatten()) {
            if let Pic::Own(h) = e.pic {
                unsafe { DestroyIcon(h) };
            }
        }
    }
}

// ------------------------------------------------------------------ the files
/// The name of an id's files: CRC-64 of it in capitals, as UTF-16.
fn hash(id: &str) -> String {
    const POLY: u64 = 0x92C6_4265_D321_39A4;
    let mut c = u64::MAX;
    for b in id.to_uppercase().encode_utf16().flat_map(|u| u.to_le_bytes()) {
        c ^= b as u64;
        for _ in 0..8 {
            c = if c & 1 != 0 { c >> 1 ^ POLY } else { c >> 1 };
        }
    }
    format!("{c:x}")
}
fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(d: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(o..o.checked_add(8)?)?.try_into().ok()?))
}
fn wide_at(d: &[u8], o: usize, chars: usize) -> Option<String> {
    let b = d.get(o..o.checked_add(chars.checked_mul(2)?)?)?;
    Some(String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
}

/// The streams of a compound file (all are in its root).
fn streams(d: &[u8]) -> Option<HashMap<String, Vec<u8>>> {
    const END: u32 = 0xFFFF_FFF0;
    if !d.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        return None;
    }
    let (big, small) = (1usize << u16_at(d, 30)?.min(16), 1usize << u16_at(d, 32)?.min(16));
    let (tables, dir, cutoff, small_table) = (u32_at(d, 44)?, u32_at(d, 48)?, u32_at(d, 56)?, u32_at(d, 60)?);
    let sector = |i: u32| {
        let at = (i as usize + 1).checked_mul(big)?;
        d.get(at..at.checked_add(big)?.min(d.len()))
    };
    let numbers = |b: &[u8]| -> Vec<u32> { b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() };
    let mut next: Vec<u32> = vec![];
    // (109 of them are in the header, enough for 7 MB: these files are far smaller)
    for i in 0..tables.min(109) as usize {
        next.extend(numbers(sector(u32_at(d, 76 + i * 4)?)?));
    }
    // follow a chain; never longer than the table, or it goes round in circles
    fn chain<'a>(start: u32, next: &[u32], piece: impl Fn(u32) -> Option<&'a [u8]>) -> Option<Vec<u8>> {
        let (mut v, mut i, mut n) = (vec![], start, 0);
        while i < END {
            v.extend_from_slice(piece(i)?);
            i = *next.get(i as usize)?;
            n += 1;
            if n > next.len() {
                return None;
            }
        }
        Some(v)
    }
    let entries = chain(dir, &next, sector)?;
    let small_next = if small_table < END { numbers(&chain(small_table, &next, sector)?) } else { vec![] };
    let mut root: Vec<u8> = vec![];
    let mut out = HashMap::new();
    for e in entries.chunks_exact(128) {
        let len = u16_at(e, 64)? as usize;
        if !(2..=64).contains(&len) {
            continue;
        }
        let (start, size) = (u32_at(e, 116)?, u32_at(e, 120)?);
        match e[66] {
            5 => root = if start < END { chain(start, &next, sector)? } else { vec![] },
            2 => {
                let data = if size == 0 {
                    vec![]
                } else if size < cutoff {
                    chain(start, &small_next, |i| root.get((i as usize).checked_mul(small)?..(i as usize + 1).checked_mul(small)?))?
                } else {
                    chain(start, &next, sector)?
                };
                out.insert(wide_at(e, 0, len / 2 - 1)?, data.get(..size as usize)?.to_vec());
            }
            _ => {}
        }
    }
    Some(out)
}

/// A file in the list Windows keeps for a program.
struct Dest {
    path: String,
    time: u64,
    points: f32,
    pinned: Option<i32>,
    link: Vec<u8>,
}
fn destinations(file: &[u8]) -> Option<Vec<Dest>> {
    let mut all = streams(file)?;
    let d = all.remove("DestList")?;
    let (version, count) = (u32_at(&d, 0)?, u32_at(&d, 4)?);
    let mut v = vec![];
    let mut at = 32;
    for _ in 0..count.min(5000) {
        // (what could be read is better than nothing)
        let Some(id) = u32_at(&d, at + 88) else { break };
        // Windows 7 and 8 have a shorter entry
        let text = at + if version >= 3 { 128 } else { 112 };
        let Some(len) = u16_at(&d, text).map(|l| l as usize) else { break };
        let Some(path) = wide_at(&d, text + 2, len) else { break };
        let pin = u32_at(&d, at + 108)? as i32;
        v.push(Dest { path, time: u64_at(&d, at + 100)?, points: f32::from_bits(u32_at(&d, at + 96)?), pinned: (pin >= 0).then_some(pin), link: all.remove(&format!("{id:x}")).unwrap_or_default() });
        at = text + 2 + len * 2;
        if version >= 3 {
            // the size of what follows, which most don't have
            at += 4 + u32_at(&d, at).unwrap_or(0) as usize;
        }
    }
    Some(v)
}

/// A category of the list a program made itself.
enum Category {
    Own(String, Vec<Vec<u8>>),
    Frequent,
    Recent,
    Tasks(Vec<Vec<u8>>),
}
fn categories(d: &[u8]) -> Vec<Category> {
    fn all(d: &[u8], v: &mut Vec<Category>) -> Option<()> {
        const FOOTER: u32 = 0xBABF_FBAB;
        let count = u32_at(d, 4)?;
        let mut at = 12;
        for _ in 0..count.min(100) {
            let kind = u32_at(d, at)?;
            at += 4;
            if kind == 1 {
                match u32_at(d, at)? {
                    1 => v.push(Category::Frequent),
                    2 => v.push(Category::Recent),
                    _ => {}
                }
                at += 4;
            } else {
                let mut name = String::new();
                if kind == 0 {
                    let n = u16_at(d, at)? as usize;
                    name = wide_at(d, at + 2, n)?;
                    at += 2 + n * 2;
                }
                let n = u32_at(d, at)?;
                let (links, end) = links(d, at + 4, n)?;
                at = end;
                v.push(if kind == 0 { Category::Own(name, links) } else { Category::Tasks(links) });
            }
            if u32_at(d, at)? != FOOTER {
                return None;
            }
            at += 4;
        }
        Some(())
    }
    let mut v = vec![];
    if all(d, &mut v).is_none() && d.len() > 12 {
        debug!("a jump list of {} bytes couldn't be read to its end", d.len());
    }
    v
}
/// Shortcuts one after the other, each after its class. Their length isn't written anywhere: Windows' own reader says
/// where one ends.
fn links(d: &[u8], start: usize, count: u32) -> Option<(Vec<Vec<u8>>, usize)> {
    const LINK: [u8; 16] = [1, 0x14, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
    let mut v = vec![];
    let mut at = start;
    for _ in 0..count.min(500) {
        if d.get(at..at + 16)? != LINK {
            return None;
        }
        let n = load(d.get(at + 16..)?)?.1;
        v.push(d.get(at + 16..at + 16 + n)?.to_vec());
        at += 16 + n;
    }
    Some((v, at))
}

// ------------------------------------------------------------------ shortcuts
/// A shortcut from memory, and how long it is.
fn load(d: &[u8]) -> Option<(Com, usize)> {
    const PERSIST_STREAM: GUID = guid(0x00000109, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
    unsafe {
        let p = SHCreateMemStream(d.as_ptr(), d.len() as u32);
        if p.is_null() {
            return None;
        }
        let stream = Com(p);
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_SHELLLINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELLLINKW, &mut p) != 0 || p.is_null() {
            return None;
        }
        let link = Com(p);
        let file = link.query(&PERSIST_STREAM)?;
        let read: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = file.f(5);
        if read(file.0, stream.0) != 0 {
            return None;
        }
        // IStream::Seek(0, from here): where it is now
        let seek: unsafe extern "system" fn(*mut c_void, i64, u32, *mut u64) -> HRESULT = stream.f(5);
        let mut at = 0u64;
        (seek(stream.0, 0, 1, &mut at) == 0 && at > 0).then_some((link, at as usize))
    }
}
#[repr(C)]
struct Key(GUID, u32);
const TITLE: Key = Key(guid(0xF29F85E0, 0x4FF9, 0x1068, [0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9]), 2);
const fn model(pid: u32) -> Key {
    Key(guid(0x9F4C2855, 0x9F79, 0x4B39, [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3]), pid)
}
const SEPARATOR: Key = model(6);
const CONTEXT: Key = model(20);
enum Value {
    None,
    Text(String),
    Yes,
}
fn property(link: &Com, key: &Key) -> Value {
    const STORE: GUID = guid(0x886D8EEB, 0x8CF2, 0x4446, [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99]);
    unsafe {
        let Some(store) = link.query(&STORE) else { return Value::None };
        let get: unsafe extern "system" fn(*mut c_void, *const Key, *mut c_void) -> HRESULT = store.f(5);
        let mut pv = [0u64; 3];
        if get(store.0, key, pv.as_mut_ptr() as *mut c_void) != 0 {
            return Value::None;
        }
        let v = match pv[0] as u16 {
            31 /*VT_LPWSTR*/ if pv[1] != 0 => Value::Text(from_ptr(pv[1] as *const u16)),
            11 /*VT_BOOL*/ if pv[1] as u16 != 0 => Value::Yes,
            _ => Value::None,
        };
        PropVariantClear(pv.as_mut_ptr() as *mut c_void);
        v
    }
}
/// A text that may be in the resources of a program or package.
fn plain(s: String) -> String {
    if s.starts_with('@') || s.starts_with("ms-resource:") { crate::audio::core::indirect_string(&s) } else { s }
}
/// What a shortcut of a program's own list is called and does. None: a separator.
fn entry(bytes: Vec<u8>, app: &str) -> Option<Entry> {
    let link = load(&bytes)?.0;
    if matches!(property(&link, &SEPARATOR), Value::Yes) {
        return None;
    }
    type Text = unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> HRESULT;
    let text = |slot: usize| {
        let mut b = [0u16; 2048];
        let get: Text = unsafe { link.f(slot) };
        if unsafe { get(link.0, b.as_mut_ptr(), b.len() as i32) } == 0 { from_wz(&b) } else { String::new() }
    };
    let path = {
        const RAW: u32 = 4;
        let mut b = [0u16; 1024];
        let get: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut WIN32_FIND_DATAW, u32) -> HRESULT = unsafe { link.f(3) };
        if unsafe { get(link.0, b.as_mut_ptr(), b.len() as i32, std::ptr::null_mut(), RAW) } == 0 { expand_env(&from_wz(&b)) } else { String::new() }
    };
    let title = match property(&link, &TITLE) {
        Value::Text(t) => plain(t),
        _ => String::new(),
    };
    let args = text(10);
    let name = [title, if args.is_empty() { file_name(&path).to_string() } else { String::new() }, plain(text(6)), file_name(&path).to_string()];
    let name = name.into_iter().find(|n| !n.trim().is_empty())?;
    // its own icon, or the one of what it opens
    let (icon, index) = {
        let mut b = [0u16; 1024];
        let mut i = 0i32;
        let get: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> HRESULT = unsafe { link.f(16) };
        if unsafe { get(link.0, b.as_mut_ptr(), b.len() as i32, &mut i) } == 0 { (expand_env(&from_wz(&b)), i) } else { (String::new(), 0) }
    };
    let own = if local(&icon) { crate::appicons::extract(&icon, index, crate::icons::px(crate::icons::Size::Small)) } else { 0 };
    let pic = if own != 0 {
        Pic::Own(own)
    } else if local(&path) {
        Pic::Sys(crate::icons::path_icon_sync(&path))
    } else {
        Pic::None
    };
    let open = match property(&link, &CONTEXT) {
        Value::Text(context) if path.is_empty() && app.contains('!') => Open::Packaged(app.to_string(), context),
        _ => Open::Link(bytes),
    };
    Some(Entry { text: name, open, pic, pinned: false, ours: false })
}
/// On a drive of this PC: others may take long to answer.
fn local(path: &str) -> bool {
    const REMOTE: u32 = 4;
    path.as_bytes().get(1) == Some(&b':') && path.get(..2).is_some_and(|d| unsafe { GetDriveTypeW(wz(&format!("{d}\\")).as_ptr()) } != REMOTE)
}
/// A file or folder of a list. None: it isn't there any more, or has no name to show.
fn file_entry(d: &Dest) -> Option<Entry> {
    let file = d.path.as_bytes().get(1) == Some(&b':') || d.path.starts_with("\\\\");
    if !file {
        // an address: only the shortcut knows its name
        let link = load(&d.link)?.0;
        let Value::Text(t) = property(&link, &TITLE) else { return None };
        let text = Some(plain(t)).filter(|t| !t.trim().is_empty())?;
        return Some(Entry { text, open: Open::Link(d.link.clone()), pic: Pic::None, pinned: d.pinned.is_some(), ours: false });
    }
    let here = local(&d.path);
    if here && !path_exists(&d.path) {
        return None;
    }
    let dir = here && is_dir(&d.path);
    let name = Some(file_name(&d.path)).filter(|n| !n.is_empty()).unwrap_or(&d.path);
    Some(Entry { text: name.to_string(), pic: Pic::Sys(crate::icons::ext_info(&ext_of(name), dir).0), open: Open::Path(d.path.clone()), pinned: d.pinned.is_some(), ours: false })
}

// ------------------------------------------------------------------ a program's list
/// What is known of a program from its button.
pub struct Program {
    /// Its ids, the best one first.
    pub ids: Vec<String>,
    /// Its exe, or its packaged id.
    pub program: String,
    /// The file manager: its folders are ours.
    pub folders: bool,
}

/// Reads the list on a thread; None when there is nothing, or it takes too long to wait with the menu.
pub fn of(p: Program) -> Option<List> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        com_init();
        let _ = tx.send(read(p));
    });
    let l = rx.recv_timeout(std::time::Duration::from_millis(800)).ok()?;
    (!l.sections.is_empty()).then_some(l)
}
fn read(p: Program) -> List {
    let most = reg_get_dword(HKEY_CURRENT_USER, ADVANCED, "JumpListItems_Maximum").unwrap_or(10).clamp(1, 30) as usize;
    // Windows' switch "Show recommended files in Start, recent files in File Explorer, and items in Jump Lists"
    let recent = reg_get_dword(HKEY_CURRENT_USER, ADVANCED, "Start_TrackDocs") != Some(0);
    let id = if p.folders { EXPLORER_ID.to_string() } else { p.ids.first().cloned().unwrap_or_default() };
    let dir = expand_env("%APPDATA%\\Microsoft\\Windows\\Recent");
    let file = |folder: &str, ext: &str| {
        let ids = if p.folders { &[][..] } else { &p.ids[..] };
        ids.iter().find_map(|id| std::fs::read(format!("{dir}\\{folder}\\{}.{ext}", hash(id))).ok()).unwrap_or_default()
    };
    let mut dests = destinations(&file("AutomaticDestinations", "automaticDestinations-ms")).unwrap_or_default();
    let custom = categories(&file("CustomDestinations", "customDestinations-ms"));
    let mut sections: Vec<Section> = vec![];

    // the ones kept in the list, by the program's list and by the user here
    let mut kept: Vec<&Dest> = dests.iter().filter(|d| d.pinned.is_some()).collect();
    kept.sort_by_key(|d| d.pinned);
    let mut pinned: Vec<Entry> = kept.into_iter().filter_map(file_entry).collect();
    for path in pins(&id) {
        if !pinned.iter().any(|e| matches!(&e.open, Open::Path(x) if same_path(x, &path))) {
            let d = Dest { path, time: 0, points: 0.0, pinned: Some(0), link: vec![] };
            pinned.extend(file_entry(&d).map(|e| Entry { ours: true, ..e }));
        }
    }
    let is_kept = |e: &Entry, pinned: &[Entry]| matches!(&e.open, Open::Path(p) if pinned.iter().any(|k| matches!(&k.open, Open::Path(x) if same_path(x, p))));
    let mut left = most;
    dests.retain(|d| d.pinned.is_none());
    let mut add = |title: &str, entries: &mut dyn Iterator<Item = Entry>, sections: &mut Vec<Section>| {
        let items: Vec<Option<Entry>> = entries.filter(|e| !is_kept(e, &pinned)).take(left).map(Some).collect();
        left -= items.len();
        if !items.is_empty() {
            sections.push(Section { title: title.into(), items, tasks: false });
        }
    };
    if p.folders {
        let mut own = crate::recent::paths().into_iter().filter_map(|path| file_entry(&Dest { path, time: 0, points: 0.0, pinned: None, link: vec![] }));
        add(tr!("Recent"), &mut own, &mut sections);
    } else if recent {
        let by_time = |d: &mut Vec<Dest>| d.sort_by_key(|d| std::cmp::Reverse(d.time));
        if custom.is_empty() {
            by_time(&mut dests);
            add(tr!("Recent"), &mut dests.iter().filter_map(file_entry), &mut sections);
        }
        for c in &custom {
            match c {
                Category::Recent => {
                    by_time(&mut dests);
                    add(tr!("Recent"), &mut dests.iter().filter_map(file_entry), &mut sections);
                }
                Category::Frequent => {
                    dests.sort_by(|a, b| b.points.total_cmp(&a.points));
                    add(tr!("Frequent"), &mut dests.iter().filter_map(file_entry), &mut sections);
                }
                Category::Own(name, links) => add(&plain(name.clone()), &mut links.iter().filter_map(|l| entry(l.clone(), &id)), &mut sections),
                Category::Tasks(_) => {}
            }
        }
    }
    if !pinned.is_empty() {
        sections.insert(0, Section { title: tr!("Pinned").into(), items: pinned.into_iter().map(Some).collect(), tasks: false });
    }
    for c in custom {
        if let Category::Tasks(links) = c {
            let items: Vec<Option<Entry>> = links.into_iter().take(20).map(|l| entry(l, &id)).collect();
            if items.iter().any(|i| i.is_some()) {
                sections.push(Section { title: tr!("Tasks").into(), items, tasks: true });
            }
        }
    }
    List { id, program: p.program, sections }
}

/// What the user keeps in the list of a program: lines "id|path" in the settings.
fn pins(id: &str) -> Vec<String> {
    let c = config::snapshot();
    c.jump_pins.iter().filter_map(|l| l.split_once('|')).filter(|(i, _)| i.eq_ignore_ascii_case(id)).map(|(_, p)| p.to_string()).collect()
}

// ------------------------------------------------------------------ in the menu
fn picture(e: &Entry) -> Icon {
    match e.pic {
        Pic::None => Icon::None,
        Pic::Sys(i) if i < 0 => Icon::None,
        Pic::Sys(i) => Icon::Sys(i),
        Pic::Own(h) => Icon::HIcon(h),
    }
}
impl List {
    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.sections.iter().flat_map(|s| s.items.iter().flatten())
    }
    /// The rows above the ones of the button itself.
    pub fn menu(&self) -> Vec<PItem> {
        let label = |s: &str| {
            let short: String = s.chars().take(60).collect();
            let more = if short.len() < s.len() { "\u{2026}" } else { "" };
            format!("{short}{more}").replace('&', "&&")
        };
        let mut v = vec![];
        let mut keep = vec![];
        let mut id = 0;
        for s in &self.sections {
            v.push(PItem::new(0, &label(&s.title), Icon::None).enabled(false));
            for e in &s.items {
                let Some(e) = e else {
                    v.push(PItem::sep());
                    continue;
                };
                v.push(PItem::new(FIRST + id, &label(&e.text), picture(e)));
                if !s.tasks && matches!(e.open, Open::Path(_)) {
                    // (one that the program's own list keeps can't be taken out from here)
                    keep.push(PItem::new(KEEP + id, &label(&e.text), Icon::None).checked(e.pinned).enabled(!e.pinned || e.ours));
                }
                id += 1;
            }
            v.push(PItem::sep());
        }
        if !keep.is_empty() {
            v.push(PItem::new(0, tr!("Keep in this list"), Icon::Glyph(crate::gfx::g::PIN)).sub(Sub::Items(keep)));
            v.push(PItem::sep());
        }
        v
    }
    /// One of the rows was chosen. False: it isn't one of ours.
    pub fn chosen(&self, id: u32) -> bool {
        if id >= KEEP {
            if let Some(Entry { open: Open::Path(p), ours, .. }) = self.entries().nth((id - KEEP) as usize) {
                let line = format!("{}|{p}", self.id);
                config::update(|c| {
                    c.jump_pins.retain(|l| !l.eq_ignore_ascii_case(&line));
                    if !ours {
                        c.jump_pins.push(line.clone());
                    }
                });
            }
            return true;
        }
        if id < FIRST {
            return false;
        }
        let Some(e) = self.entries().nth((id - FIRST) as usize) else { return true };
        match &e.open {
            Open::Path(p) => self.open_path(p),
            Open::Packaged(app, args) => {
                let (app, args) = (app.clone(), args.clone());
                std::thread::spawn(move || {
                    com_init();
                    crate::wpn::open_app(&app, &args);
                });
            }
            Open::Link(bytes) => open_link(bytes.clone()),
        }
        true
    }
    fn open_path(&self, p: &str) {
        if local(p) && is_dir(p) {
            crate::fm::open_window(crate::vfs::Loc::Local(p.to_string()), None);
        } else if self.program.is_empty() || ext_of(p) == "lnk" {
            crate::fileops::open_file(0, p);
        } else {
            // with the program of the list, which isn't always the one that opens its type
            crate::openwith::open_in(&self.program, p);
        }
    }
}
/// Start what a shortcut says, all of it (folder, administrator...): Windows reads it from a file.
fn open_link(bytes: Vec<u8>) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let dir = join_path(&temp_dir(), "RustyExplorer");
    let file = join_path(&dir, &format!("jump-{0}-{1}.lnk", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
    std::thread::spawn(move || {
        com_init();
        let _ = std::fs::create_dir_all(&dir);
        if let Err(e) = std::fs::write(&file, &bytes) {
            warn!("an entry of a jump list couldn't be opened: {e}");
            return;
        }
        if !shell_exec(0, &file, "", None, None) {
            warn!("an entry of a jump list couldn't be opened: {}", last_error());
        }
        std::thread::sleep(std::time::Duration::from_secs(10));
        let _ = std::fs::remove_file(&file);
    });
}
