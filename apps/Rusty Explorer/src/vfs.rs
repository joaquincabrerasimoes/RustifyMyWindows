//! Locations and listings: local folders, This PC, network (mapped drives,
//! network locations, FTP servers, SMB shares), FTP folders, the Recycle Bin and
//! recursive search. All listing functions run on worker threads.
use crate::config;
use crate::ftp;
use crate::icons;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loc {
    Local(String),
    ThisPc,
    Network,
    Recycle,
    /// \\server: lists the shares of a server.
    Server(String),
    /// (server id, absolute path)
    Ftp(String, String),
    Search(Box<Loc>, String),
    /// The files opened last and the folders opened most (recent.rs).
    Recent,
    /// A library of Windows: the path of its .library-ms file.
    Library(String),
    /// (a .zip file, the folder in it with /, "" at its top): archive.rs.
    Archive(String, String),
}

impl Loc {
    pub fn parse(s: &str) -> Option<Loc> {
        let t = s.trim().trim_matches('"').trim();
        if t.is_empty() {
            return None;
        }
        let lower = t.to_ascii_lowercase();
        match lower.as_str() {
            "shell:thispc" | "this pc" | "shell:mycomputerfolder" | "::{20d04fe0-3aea-1069-a2d8-08002b30309d}" | "computer" => return Some(Loc::ThisPc),
            "shell:network" | "network" | "shell:networkplacesfolder" => return Some(Loc::Network),
            "shell:recycle" | "recycle bin" | "shell:recyclebinfolder" | "::{645ff040-5081-101b-9f08-00aa002f954e}" => return Some(Loc::Recycle),
            "shell:recent" | "recent" => return Some(Loc::Recent),
            _ => {}
        }
        if lower.contains(".zip\\") {
            if let Some((file, inner)) = crate::archive::parse(&expand_env(t)) {
                return Some(Loc::Archive(file, inner));
            }
        }
        if lower.starts_with("ftp://") {
            let (id, path) = ftp::from_url(t)?;
            return Some(Loc::Ftp(id, if path.is_empty() { "/".into() } else { path }));
        }
        if lower.starts_with("file:///") {
            return Loc::parse(&t[8..].replace('/', "\\").replace("%20", " "));
        }
        if lower.starts_with("shell:") || lower.starts_with("::") {
            // Known folders such as shell:downloads resolve to real paths.
            unsafe {
                let mut pidl = std::ptr::null_mut();
                if SHParseDisplayName(wz(t).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) == 0 {
                    let mut buf = [0u16; 1024];
                    let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
                    CoTaskMemFree(pidl);
                    if ok != 0 {
                        return Some(Loc::Local(from_wz(&buf)));
                    }
                }
            }
            return None;
        }
        if let Some(rest) = t.strip_prefix("\\\\") {
            let parts: Vec<&str> = rest.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
            return match parts.len() {
                0 => Some(Loc::Network),
                1 => Some(Loc::Server(format!("\\\\{}", parts[0]))),
                _ => Some(Loc::Local(format!("\\\\{}", parts.join("\\")))),
            };
        }
        let e = expand_env(t).replace('/', "\\");
        if e.len() == 2 && e.ends_with(':') {
            return Some(Loc::Local(format!("{}\\", e.to_ascii_uppercase())));
        }
        let mut buf = vec![0u16; 4096];
        let n = unsafe { GetFullPathNameW(wz(&e).as_ptr(), 4096, buf.as_mut_ptr(), std::ptr::null_mut()) };
        let full = if n > 0 && (n as usize) < buf.len() { from_wz(&buf) } else { e };
        let full = if full.len() > 3 { full.trim_end_matches('\\').to_string() } else { full };
        if lower.ends_with(LIBRARY_EXT) {
            return Some(Loc::Library(full));
        }
        Some(Loc::Local(full))
    }

    /// Stable string form, used for sidebar targets and change notifications.
    pub fn key(&self) -> String {
        match self {
            Loc::Local(p) => p.clone(),
            Loc::ThisPc => "shell:thispc".into(),
            Loc::Network => "shell:network".into(),
            Loc::Recycle => "shell:recycle".into(),
            Loc::Server(s) => s.clone(),
            Loc::Ftp(id, p) => format!("ftp://{id}{p}"),
            Loc::Search(b, q) => format!("search:{0}@{1}", q, b.key()),
            Loc::Recent => "shell:recent".into(),
            Loc::Library(p) => p.clone(),
            // (the \ tells its top from the file)
            Loc::Archive(f, p) => format!("{f}\\{}", p.replace('/', "\\")),
        }
    }
    pub fn display(&self) -> String {
        match self {
            Loc::Local(p) => p.clone(),
            Loc::ThisPc => tr!("This PC").into(),
            Loc::Network => tr!("Network").into(),
            Loc::Recycle => tr!("Recycle Bin").into(),
            Loc::Server(s) => s.clone(),
            Loc::Ftp(id, p) => {
                let s = ftp::server(id);
                let host = s.map(|s| s.host).unwrap_or_else(|| id.clone());
                format!("ftp://{host}{p}")
            }
            Loc::Search(b, q) => format!("Search \"{q}\" in {}", b.title()),
            Loc::Recent => tr!("Recent").into(),
            Loc::Library(p) => p.clone(),
            Loc::Archive(..) => self.key().trim_end_matches('\\').to_string(),
        }
    }
    pub fn title(&self) -> String {
        match self {
            Loc::Local(p) => {
                let t = p.trim_end_matches('\\');
                if t.len() == 2 && t.ends_with(':') {
                    // (runs on UI threads: a disc drive may take seconds to answer)
                    let root = format!("{t}\\");
                    if unsafe { GetDriveTypeW(wz(&root).as_ptr()) } == DRIVE_CDROM {
                        let known = DISCS.lock().unwrap().iter().find(|d| d.0.eq_ignore_ascii_case(&root)).map(|d| d.1.clone());
                        with_letter(known.unwrap_or_else(|| tr!("DVD Drive").into()), &root)
                    } else {
                        drive_label(&root)
                    }
                } else {
                    file_name(p).to_string()
                }
            }
            Loc::ThisPc => tr!("This PC").into(),
            Loc::Network => tr!("Network").into(),
            Loc::Recycle => tr!("Recycle Bin").into(),
            Loc::Server(s) => s.trim_start_matches('\\').to_string(),
            Loc::Ftp(id, p) => {
                if p == "/" || p.is_empty() {
                    ftp::server(id).map(|s| s.name).unwrap_or_else(|| id.clone())
                } else {
                    ftp::name_of(p)
                }
            }
            Loc::Search(_, q) => tf!("Search: {0}", q),
            Loc::Recent => tr!("Recent").into(),
            Loc::Library(p) => split_ext(file_name(p)).0.to_string(),
            Loc::Archive(f, p) => p.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(file_name(f)).to_string(),
        }
    }
    pub fn parent(&self) -> Option<Loc> {
        match self {
            Loc::Local(p) => {
                if p.starts_with("\\\\") {
                    return match parent_path(p) {
                        Some(pp) => Loc::parse(&pp),
                        None => Some(Loc::Network),
                    };
                }
                match parent_path(p) {
                    Some(pp) => Some(Loc::Local(pp)),
                    None => Some(Loc::ThisPc),
                }
            }
            Loc::Server(_) => Some(Loc::Network),
            Loc::Ftp(id, p) => match ftp::parent(p) {
                Some(pp) if p != "/" => Some(Loc::Ftp(id.clone(), pp)),
                _ => Some(Loc::Network),
            },
            Loc::Search(b, _) => Some((**b).clone()),
            Loc::Archive(f, p) if p.is_empty() => parent_path(f).map(Loc::Local),
            Loc::Archive(f, p) => Some(Loc::Archive(f.clone(), p.rsplit_once('/').map_or(String::new(), |x| x.0.to_string()))),
            _ => None,
        }
    }
    pub fn child(&self, name: &str) -> Option<Loc> {
        match self {
            Loc::Local(p) => Some(Loc::Local(join_path(p, name))),
            Loc::Ftp(id, p) => Some(Loc::Ftp(id.clone(), ftp::join(p, name))),
            Loc::Server(s) => Some(Loc::Local(format!("{s}\\{name}"))),
            Loc::Archive(f, p) => Some(Loc::Archive(f.clone(), if p.is_empty() { name.to_string() } else { format!("{p}/{name}") })),
            _ => None,
        }
    }
    /// Breadcrumb segments (label, location).
    pub fn crumbs(&self) -> Vec<(String, Loc)> {
        let mut v = Vec::new();
        let mut cur = Some(self.clone());
        while let Some(l) = cur {
            if let Loc::Search(..) = l {
                v.push((l.title(), l.clone()));
                cur = l.parent();
                continue;
            }
            let label = match &l {
                Loc::Local(p) if p.len() <= 3 && p.ends_with(":\\") && config::get().drive_letters => p.trim_end_matches('\\').to_string(),
                _ => l.title(),
            };
            v.push((label, l.clone()));
            cur = l.parent();
            if v.len() > 64 {
                break;
            }
        }
        v.reverse();
        v
    }
    pub fn local(&self) -> Option<&str> {
        match self {
            Loc::Local(p) => Some(p),
            _ => None,
        }
    }
    /// Can files be pasted / created here?
    pub fn writable(&self) -> bool {
        matches!(self, Loc::Local(_) | Loc::Ftp(..))
    }
    pub fn ep(&self) -> Option<crate::transfer::Ep> {
        match self {
            Loc::Local(p) => Some(crate::transfer::Ep::Local(p.clone())),
            Loc::Ftp(id, p) => Some(crate::transfer::Ep::Ftp(id.clone(), p.clone())),
            Loc::Archive(f, p) => Some(crate::transfer::Ep::Archive(f.clone(), p.clone())),
            _ => None,
        }
    }
    pub fn is_search(&self) -> bool {
        matches!(self, Loc::Search(..))
    }
}

// ------------------------------------------------------------------ items
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    Drive,
    Share,
    NetLoc,
    FtpServer,
    Special,
}

#[derive(Clone, Debug, Default)]
pub struct Extra {
    /// Where the item leads (if not loc/name).
    pub target: Option<Loc>,
    /// Secondary text: original location, containing folder, remote path...
    pub info: String,
    pub free: u64,
    pub total: u64,
    /// Drives: GetDriveType value (DRIVE_FIXED, DRIVE_REMOTE...), 0 otherwise.
    pub dtype: u32,
    /// Drives whose free space is still being queried in the background.
    pub space_pending: bool,
    /// Recycle bin: path of the $I metadata file and the original full path.
    pub ipath: String,
    pub orig: String,
}

#[derive(Clone, Debug)]
pub struct Item {
    /// UTF-16, null terminated.
    pub name: Vec<u16>,
    pub size: u64,
    pub mtime: u64,
    pub attrs: u32,
    pub kind: Kind,
    pub icon: i32,
    pub glyph: char,
    pub extra: Option<Box<Extra>>,
}

impl Item {
    pub fn new(name: &str, kind: Kind) -> Item {
        Item { name: wz(name), size: 0, mtime: 0, attrs: 0, kind, icon: -1, glyph: '\0', extra: None }
    }
    pub fn wname(&self) -> &[u16] {
        &self.name[..self.name.len().saturating_sub(1)]
    }
    pub fn name_str(&self) -> String {
        String::from_utf16_lossy(self.wname())
    }
    pub fn is_container(&self) -> bool {
        self.kind != Kind::File
    }
    pub fn hidden(&self) -> bool {
        self.attrs & FILE_ATTRIBUTE_HIDDEN != 0
    }
    pub fn extra_mut(&mut self) -> &mut Extra {
        self.extra.get_or_insert_with(Default::default)
    }
    pub fn info(&self) -> &str {
        self.extra.as_ref().map(|e| e.info.as_str()).unwrap_or("")
    }
    /// The location this item opens / navigates to.
    pub fn target(&self, loc: &Loc) -> Option<Loc> {
        if let Some(t) = self.extra.as_ref().and_then(|e| e.target.clone()) {
            return Some(t);
        }
        loc.child(&self.name_str())
    }
    /// Local file system path, if the item has one.
    pub fn path(&self, loc: &Loc) -> Option<String> {
        match self.target(loc)? {
            Loc::Local(p) => Some(p),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ listing
pub type Sink<'a> = &'a mut dyn FnMut(Vec<Item>);

pub fn list(loc: &Loc, cancel: &AtomicBool, sink: Sink) -> Result<(), String> {
    match loc {
        Loc::Local(p) => list_local(p, cancel, sink),
        Loc::ThisPc => {
            sink(list_this_pc());
            Ok(())
        }
        Loc::Network => {
            sink(list_network());
            Ok(())
        }
        Loc::Recycle => {
            sink(list_recycle());
            Ok(())
        }
        Loc::Server(s) => list_shares(s).map(|v| sink(v)),
        Loc::Ftp(id, p) => {
            let entries = ftp::with_conn(id, |c| c.list(p))?;
            let items = entries
                .into_iter()
                .map(|e| {
                    let mut it = Item::new(&e.name, if e.is_dir { Kind::Dir } else { Kind::File });
                    it.size = e.size;
                    it.mtime = e.mtime;
                    if e.name.starts_with('.') {
                        it.attrs |= FILE_ATTRIBUTE_HIDDEN;
                    }
                    it
                })
                .collect();
            sink(items);
            Ok(())
        }
        Loc::Search(base, q) => crate::search::run(base, q, cancel, sink),
        Loc::Recent => {
            sink(crate::recent::list());
            Ok(())
        }
        Loc::Library(p) => list_library(p, cancel, sink),
        Loc::Archive(f, p) => crate::archive::list(f, p).map(|v| sink(v)),
    }
}

// ------------------------------------------------------------------ libraries
const LIBRARY_EXT: &str = ".library-ms";

fn read_library(path: &str) -> Option<String> {
    if needs_exact(path) {
        return None;
    }
    let b = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).into_owned())
}
/// The texts between `<tag ...>` and `</tag>`.
fn xml_texts(xml: &str, tag: &str) -> Vec<String> {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut v = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        rest = &rest[i + open.len()..];
        // (<url> is not <urls>)
        if !rest.starts_with(['>', ' ', '\t', '\r', '\n']) {
            continue;
        }
        let Some(a) = rest.find('>') else { break };
        let Some(b) = rest.find(&close) else { break };
        if a < b {
            let t = rest[a + 1..b].trim();
            v.push(t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"));
        }
        rest = &rest[b + close.len()..];
    }
    v
}
/// "{FDD39AD0-238F-46AF-ADB4-6C85480369C7}"
fn parse_guid(s: &str) -> Option<GUID> {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.len() != 32 {
        return None;
    }
    let n = |a: usize, b: usize| u32::from_str_radix(&h[a..b], 16).unwrap_or(0);
    let mut d4 = [0u8; 8];
    for (i, b) in d4.iter_mut().enumerate() {
        *b = n(16 + i * 2, 18 + i * 2) as u8;
    }
    Some(guid(n(0, 8), n(8, 12) as u16, n(12, 16) as u16, d4))
}
/// The folders a library shows together.
pub fn library_folders(path: &str) -> Vec<String> {
    let Some(xml) = read_library(path) else { return vec![] };
    let mut v: Vec<String> = vec![];
    for url in xml_texts(&xml, "url") {
        let p = if let Some(id) = url.strip_prefix("knownfolder:") {
            parse_guid(id).and_then(|g| known_folder(&g))
        } else {
            match Loc::parse(&url) {
                Some(Loc::Local(p)) => Some(p),
                _ => None,
            }
        };
        if let Some(p) = p.filter(|p| !v.iter().any(|o| same_path(o, p))) {
            v.push(p);
        }
    }
    v
}
/// The user's libraries that Windows shows in its sidebar: (name, path). Reads the disk.
pub fn libraries() -> Vec<(String, String)> {
    let dir = expand_env("%APPDATA%\\Microsoft\\Windows\\Libraries");
    let mut v = vec![];
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.to_ascii_lowercase().ends_with(LIBRARY_EXT) {
            continue;
        }
        let path = join_path(&dir, &name);
        let Some(xml) = read_library(&path) else { continue };
        if xml_texts(&xml, "isLibraryPinned").first().is_some_and(|t| t.eq_ignore_ascii_case("false")) {
            continue;
        }
        v.push((split_ext(&name).0.to_string(), path));
    }
    v.sort_by_key(|l| l.0.to_lowercase());
    v
}
fn list_library(path: &str, cancel: &AtomicBool, sink: Sink) -> Result<(), String> {
    if !path_exists(path) {
        return Err(tr!("This library no longer exists.").into());
    }
    let mut error = None;
    for dir in library_folders(path) {
        let mut each = |mut items: Vec<Item>| {
            for it in &mut items {
                let full = join_path(&dir, &it.name_str());
                let e = it.extra_mut();
                e.target = Some(Loc::Local(full));
                e.info = dir.clone();
            }
            sink(items)
        };
        // one folder that can't be read (a network drive that is off) doesn't hide the others
        if let Err(e) = list_local(&dir, cancel, &mut each) {
            error = Some(format!("{dir}: {e}"));
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
    }
    match error {
        Some(e) => {
            warn!("library: {e}");
            Ok(())
        }
        None => Ok(()),
    }
}

pub(crate) fn find_item(fd: &WIN32_FIND_DATAW) -> Option<Item> {
    let n = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(260);
    let name = &fd.cFileName[..n];
    if name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16] {
        return None;
    }
    let mut v = Vec::with_capacity(n + 1);
    v.extend_from_slice(name);
    v.push(0);
    let dir = fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
    Some(Item {
        name: v,
        size: ((fd.nFileSizeHigh as u64) << 32) | fd.nFileSizeLow as u64,
        mtime: fd.ftLastWriteTime.to_u64(),
        attrs: fd.dwFileAttributes,
        kind: if dir { Kind::Dir } else { Kind::File },
        icon: -1,
        glyph: '\0',
        extra: None,
    })
}

/// Iterate the entries of a local directory (fast path: basic info, large fetch).
pub fn for_each_entry(dir: &str, mut f: impl FnMut(&WIN32_FIND_DATAW) -> bool) -> Result<(), String> {
    let pattern = long_path(&join_path(dir, "*"));
    unsafe {
        let mut fd: WIN32_FIND_DATAW = zeroed();
        let h = FindFirstFileExW(pattern.as_ptr(), FIND_EX_INFO_BASIC, &mut fd, FIND_EX_SEARCH_NAME_MATCH, std::ptr::null_mut(), FIND_FIRST_EX_LARGE_FETCH);
        if h == INVALID_HANDLE_VALUE {
            let e = GetLastError();
            if e == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            return Err(error_text(e));
        }
        loop {
            if !f(&fd) {
                break;
            }
            if FindNextFileW(h, &mut fd) == 0 {
                break;
            }
        }
        FindClose(h);
    }
    Ok(())
}

fn list_local(path: &str, cancel: &AtomicBool, sink: Sink) -> Result<(), String> {
    let mut batch = Vec::with_capacity(1024);
    let mut sent = 0usize;
    let r = for_each_entry(path, |fd| {
        if let Some(it) = find_item(fd) {
            batch.push(it);
            // Progressive display for huge folders.
            if batch.len() >= if sent == 0 { 2048 } else { 16384 } {
                sent += batch.len();
                sink(std::mem::take(&mut batch));
            }
        }
        !cancel.load(Ordering::Relaxed)
    });
    if !batch.is_empty() || sent == 0 {
        sink(batch);
    }
    r
}

pub struct DriveInfo {
    pub root: String,
    pub dtype: u32,
    pub label: String,
    pub free: u64,
    pub total: u64,
    pub icon: i32,
}

/// The name given to a drive; empty when it has none.
pub fn volume_name(root: &str) -> String {
    let mut buf = [0u16; 261];
    let ok = unsafe { GetVolumeInformationW(wz(root).as_ptr(), buf.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
    if ok != 0 { from_wz(&buf) } else { String::new() }
}
/// A drive of this PC whose name can be changed.
pub fn can_name(root: &str) -> bool {
    is_root_path(root) && !root.starts_with('\\') && matches!(unsafe { GetDriveTypeW(wz(&format!("{}\\", root.trim_end_matches('\\'))).as_ptr()) }, DRIVE_REMOVABLE | DRIVE_FIXED | DRIVE_RAMDISK)
}
/// Names of the discs in the drives, as of the last listing: (root, name).
static DISCS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// A drive's name with its letter, unless the letters are off in Folder Options.
fn with_letter(name: String, root: &str) -> String {
    if config::get().drive_letters { format!("{name} ({})", &root[..2]) } else { name }
}
/// What is in a drive that may be empty. Waits a moment at most: a disc that spins up, or a
/// drive that hangs, counts as there.
#[derive(Clone)]
enum Media {
    Named(String),
    There,
    Empty,
}
fn media(root: &str) -> Media {
    let (tx, rx) = std::sync::mpsc::channel();
    let r = root.to_string();
    let _ = std::thread::Builder::new().name("drive-media".into()).spawn(move || {
        let mut name = [0u16; 261];
        let ok = unsafe { GetVolumeInformationW(wz(&r).as_ptr(), name.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
        let e = unsafe { GetLastError() };
        let _ = tx.send(if ok != 0 {
            Media::Named(from_wz(&name))
        } else if matches!(e, 21 /*ERROR_NOT_READY*/ | 1112 /*ERROR_NO_MEDIA_IN_DRIVE*/) {
            Media::Empty
        } else {
            // locked by BitLocker, not formatted...
            Media::There
        });
    });
    rx.recv_timeout(std::time::Duration::from_millis(2500)).unwrap_or(Media::There)
}
fn drive_label(root: &str) -> String {
    let mut name = [0u16; 261];
    unsafe {
        let mut flags = 0;
        let mut fs = [0u16; 64];
        if GetDriveTypeW(wz(root).as_ptr()) != DRIVE_REMOTE
            && GetVolumeInformationW(wz(root).as_ptr(), name.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), &mut flags, fs.as_mut_ptr(), 64) != 0
        {
            let l = from_wz(&name);
            if !l.is_empty() {
                return with_letter(l, root);
            }
        }
    }
    kind_label(root)
}
/// The name of a drive that has none of its own.
fn kind_label(root: &str) -> String {
    let t = unsafe { GetDriveTypeW(wz(root).as_ptr()) };
    let kind = match t {
        DRIVE_FIXED => tr!("Local Disk"),
        DRIVE_REMOVABLE => tr!("Removable Disk"),
        DRIVE_CDROM => tr!("DVD Drive"),
        DRIVE_REMOTE => tr!("Network Drive"),
        DRIVE_RAMDISK => tr!("RAM Disk"),
        _ => tr!("Drive"),
    };
    with_letter(kind.into(), root)
}

#[repr(C)]
struct SHSTOCKICONINFO {
    cb_size: u32,
    h_icon: HICON,
    i_sys_image_index: i32,
    i_icon: i32,
    sz_path: [u16; 260],
}
#[link(name = "shell32")]
extern "system" {
    fn SHGetStockIconInfo(siid: i32, flags: u32, info: *mut SHSTOCKICONINFO) -> HRESULT;
}
const SIID_DRIVENET: i32 = 9;
const SHGSI_SYSICONINDEX: u32 = 0x4000;

/// System image list index of a stock shell icon (no disk or network access).
fn stock_icon(siid: i32) -> i32 {
    let mut s = SHSTOCKICONINFO { cb_size: std::mem::size_of::<SHSTOCKICONINFO>() as u32, h_icon: 0, i_sys_image_index: -1, i_icon: 0, sz_path: [0; 260] };
    if unsafe { SHGetStockIconInfo(siid, SHGSI_SYSICONINDEX, &mut s) } == 0 {
        s.i_sys_image_index
    } else {
        -1
    }
}

/// Drives whose free space can take long to query (or hang: a disconnected
/// network drive, an optical drive spinning up). Query them on their own thread.
pub fn slow_drive(dtype: u32) -> bool {
    dtype == DRIVE_REMOTE || dtype == DRIVE_CDROM
}

/// (free for the user, total) bytes of a volume. Blocking.
pub fn drive_space(root: &str) -> Option<(u64, u64)> {
    let (mut a, mut t) = (0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExW(wz(root).as_ptr(), &mut a, &mut t, std::ptr::null_mut()) } != 0 && t > 0 {
        Some((a, t))
    } else {
        None
    }
}

/// Explorer's name for a mapped drive: last folder of the remote path, then
/// the rest of it: "Data (\\server\Share) (Y:)".
pub(crate) fn remote_drive_label(remote: &str, letter: &str) -> String {
    let r = remote.trim_end_matches('\\');
    match r.rsplit_once('\\') {
        Some((base, last)) if base.len() > 2 && !last.is_empty() => format!("{last} ({base}) ({letter})"),
        _ => format!("{r} ({letter})"),
    }
}

/// Human readable drive type, like Explorer's Type column.
pub fn drive_type_name(dtype: u32) -> &'static str {
    match dtype {
        DRIVE_FIXED => tr!("Local Disk"),
        DRIVE_REMOVABLE => tr!("Removable Disk"),
        DRIVE_CDROM => tr!("CD Drive"),
        DRIVE_REMOTE => tr!("Network Drive"),
        DRIVE_RAMDISK => tr!("RAM Disk"),
        _ => tr!("Drive"),
    }
}

/// Enumerate drives. With `with_space`, the free space of fast volumes is
/// queried; slow ones (network, optical, see `slow_drive`) are left at 0 for
/// the caller to query in the background. Call from a worker thread.
pub fn drives(with_space: bool) -> Vec<DriveInfo> {
    let mut v = Vec::new();
    let (letters, hide_empty) = {
        let c = config::get();
        (c.drive_letters, c.hide_empty_drives)
    };
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let wr = wz(&root);
        let dtype = unsafe { GetDriveTypeW(wr.as_ptr()) };
        let inside = if matches!(dtype, DRIVE_REMOVABLE | DRIVE_CDROM) { Some(media(&root)) } else { None };
        if hide_empty && matches!(inside, Some(Media::Empty)) {
            continue;
        }
        let mut remote = String::new();
        if dtype == DRIVE_REMOTE {
            let mut buf = [0u16; 1024];
            let mut n = 1024u32;
            unsafe {
                if WNetGetConnectionW(wz(&root[..2]).as_ptr(), buf.as_mut_ptr(), &mut n) == 0 {
                    remote = from_wz(&buf);
                }
            }
        }
        let label = if dtype == DRIVE_REMOTE && !remote.is_empty() {
            let l = remote_drive_label(&remote, &root[..2]);
            if letters { l } else { l.trim_end_matches(&format!(" ({})", &root[..2])).to_string() }
        } else {
            match &inside {
                Some(Media::Named(n)) if !n.is_empty() => with_letter(n.clone(), &root),
                Some(_) => kind_label(&root),
                None => drive_label(&root),
            }
        };
        if dtype == DRIVE_CDROM {
            let mut d = DISCS.lock().unwrap();
            d.retain(|o| o.0 != root);
            if let Some(Media::Named(n)) = &inside {
                if !n.is_empty() {
                    d.push((root.clone(), n.clone()));
                }
            }
        }
        let (mut free, mut total) = (0u64, 0u64);
        if with_space && !slow_drive(dtype) {
            unsafe { GetDiskFreeSpaceExW(wr.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
        }
        // Asking the shell for the icon of an unreachable network drive can
        // block for a long time: use the stock network drive icon.
        let icon = if dtype == DRIVE_REMOTE {
            match icons::cached_path_icon(&root) {
                Some(i) if i >= 0 => i,
                _ => stock_icon(SIID_DRIVENET),
            }
        } else {
            icons::path_icon_sync(&root)
        };
        v.push(DriveInfo { root, dtype, label, free, total, icon });
    }
    v
}

fn list_this_pc() -> Vec<Item> {
    let mut v = Vec::new();
    for (label, id) in [
        (tr!("Desktop"), folders::DESKTOP),
        (tr!("Documents"), folders::DOCUMENTS),
        (tr!("Downloads"), folders::DOWNLOADS),
        (tr!("Music"), folders::MUSIC),
        (tr!("Pictures"), folders::PICTURES),
        (tr!("Videos"), folders::VIDEOS),
    ] {
        if let Some(p) = known_folder(&id) {
            let mut it = Item::new(label, Kind::Special);
            it.icon = icons::path_icon_sync(&p);
            it.extra_mut().target = Some(Loc::Local(p.clone()));
            it.extra_mut().info = tr!("Folder").into();
            v.push(it);
        }
    }
    for d in drives(true) {
        let mut it = Item::new(&d.label, Kind::Drive);
        it.icon = d.icon;
        it.size = d.total;
        let e = it.extra_mut();
        e.target = Some(Loc::Local(d.root.clone()));
        e.dtype = d.dtype;
        e.space_pending = slow_drive(d.dtype);
        set_drive_space(&mut it, if d.total > 0 { Some((d.free, d.total)) } else { None });
        v.push(it);
    }
    // Saved network locations and FTP servers sit next to the mapped drives,
    // in the "Network locations" group.
    v.extend(list_network().into_iter().filter(|i| i.kind != Kind::Drive));
    v
}

/// Store the capacity of a drive item (from the listing or a background query).
pub fn set_drive_space(it: &mut Item, space: Option<(u64, u64)>) {
    let (free, total) = space.unwrap_or((0, 0));
    it.size = total;
    let e = it.extra_mut();
    e.free = free;
    e.total = total;
    e.info = if total > 0 { tf!("{0} free of {1}", fmt_size(free), fmt_size(total)) } else { String::new() };
}

pub struct Mapped {
    pub local: String,
    pub remote: String,
    pub connected: bool,
}
/// Mapped network drives (connected and remembered).
pub fn mapped_drives() -> Vec<Mapped> {
    let mut out: Vec<Mapped> = Vec::new();
    for (scope, connected) in [(RESOURCE_CONNECTED, true), (RESOURCE_REMEMBERED, false)] {
        unsafe {
            let mut h: HANDLE = 0;
            if WNetOpenEnumW(scope, RESOURCETYPE_DISK, 0, std::ptr::null(), &mut h) != 0 {
                continue;
            }
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let mut count = u32::MAX;
                let mut size = buf.len() as u32;
                let r = WNetEnumResourceW(h, &mut count, buf.as_mut_ptr() as *mut c_void, &mut size);
                if r != 0 {
                    break;
                }
                let arr = std::slice::from_raw_parts(buf.as_ptr() as *const NETRESOURCEW, count as usize);
                for nr in arr {
                    let local = from_ptr(nr.lpLocalName);
                    let remote = from_ptr(nr.lpRemoteName);
                    if local.is_empty() {
                        continue;
                    }
                    if !out.iter().any(|m| m.local.eq_ignore_ascii_case(&local)) {
                        out.push(Mapped { local, remote, connected });
                    }
                }
            }
            WNetCloseEnum(h);
        }
    }
    out.sort_by(|a, b| a.local.cmp(&b.local));
    out
}

fn list_network() -> Vec<Item> {
    let mut v = Vec::new();
    let cfg = config::snapshot();
    for m in mapped_drives() {
        let mut it = Item::new(&if cfg.drive_letters { format!("{} ({})", m.remote, m.local) } else { m.remote.clone() }, Kind::Drive);
        it.glyph = crate::gfx::g::MAP_DRIVE;
        it.icon = if m.connected { icons::path_icon_sync(&format!("{}\\", m.local)) } else { -1 };
        let e = it.extra_mut();
        e.target = Some(Loc::Local(format!("{}\\", m.local)));
        e.dtype = DRIVE_REMOTE;
        e.info = if m.connected { tr!("Mapped network drive").into() } else { tr!("Disconnected network drive").into() };
        v.push(it);
    }
    for n in &cfg.netlocs {
        let mut it = Item::new(&n.name, Kind::NetLoc);
        it.glyph = crate::gfx::g::NETWORK;
        let e = it.extra_mut();
        e.target = Loc::parse(&n.path);
        e.info = n.path.clone();
        v.push(it);
    }
    for s in &cfg.ftp {
        let mut it = Item::new(&s.name, Kind::FtpServer);
        it.glyph = crate::gfx::g::GLOBE;
        let e = it.extra_mut();
        e.target = Some(Loc::Ftp(s.id.clone(), if s.path.is_empty() { "/".into() } else { s.path.clone() }));
        e.info = format!("ftp://{}:{}", s.host, s.port);
        v.push(it);
    }
    v
}

fn list_shares(server: &str) -> Result<Vec<Item>, String> {
    let mut v = Vec::new();
    unsafe {
        let mut buf: *mut u8 = std::ptr::null_mut();
        let (mut read, mut total, mut resume) = (0u32, 0u32, 0u32);
        let r = NetShareEnum(wz(server).as_ptr(), 1, &mut buf, u32::MAX, &mut read, &mut total, &mut resume);
        if r != 0 && r != ERROR_MORE_DATA {
            return Err(tf!("Cannot list shares of {0}: {1}", server, error_text(r)));
        }
        let arr = std::slice::from_raw_parts(buf as *const SHARE_INFO_1, read as usize);
        for s in arr {
            let name = from_ptr(s.shi1_netname);
            let special = s.shi1_type & 0x8000_0000 != 0;
            let disk = s.shi1_type & 0xFF == 0;
            if !disk {
                continue;
            }
            let mut it = Item::new(&name, Kind::Share);
            it.glyph = crate::gfx::g::FOLDER;
            if special {
                it.attrs |= FILE_ATTRIBUTE_HIDDEN;
            }
            let e = it.extra_mut();
            e.target = Some(Loc::Local(format!("{server}\\{name}")));
            e.info = from_ptr(s.shi1_remark);
            v.push(it);
        }
        if !buf.is_null() {
            NetApiBufferFree(buf as *mut c_void);
        }
    }
    Ok(v)
}

// ------------------------------------------------------------------ recycle bin
pub fn user_sid() -> String {
    static SID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SID.get_or_init(|| unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return String::new();
        }
        let mut buf = vec![0u8; 512];
        let mut n = 0u32;
        let mut out = String::new();
        if GetTokenInformation(tok, 1, buf.as_mut_ptr() as *mut c_void, 512, &mut n) != 0 {
            let sa = &*(buf.as_ptr() as *const SID_AND_ATTRIBUTES);
            let mut s: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(sa.Sid, &mut s) != 0 {
                out = from_ptr(s);
                LocalFree(s as isize);
            }
        }
        CloseHandle(tok);
        out
    })
    .clone()
}

fn recycle_dirs() -> Vec<String> {
    let sid = user_sid();
    let mut v = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let t = unsafe { GetDriveTypeW(wz(&root).as_ptr()) };
        if t != DRIVE_FIXED && t != DRIVE_REMOVABLE {
            continue;
        }
        let d = format!("{root}$Recycle.Bin\\{sid}");
        if is_dir(&d) {
            v.push(d);
        }
    }
    v
}

/// Parse a $I metadata file: (original path, size, deletion time).
fn parse_recycle_info(path: &str) -> Option<(String, u64, u64)> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 24 {
        return None;
    }
    let ver = u64::from_le_bytes(data[0..8].try_into().ok()?);
    let size = u64::from_le_bytes(data[8..16].try_into().ok()?);
    let time = u64::from_le_bytes(data[16..24].try_into().ok()?);
    let name: Vec<u16> = if ver >= 2 {
        let len = u32::from_le_bytes(data.get(24..28)?.try_into().ok()?) as usize;
        data.get(28..28 + len * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    } else {
        data.get(24..24 + 520)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    };
    Some((from_wz(&name), size, time))
}

pub(crate) fn list_recycle() -> Vec<Item> {
    recycle_dirs().iter().flat_map(|d| list_bin(d)).collect()
}
/// What is in one of the `recycle_dirs`.
/// Also what lost its `$I` file (Windows leaves such folders when it can't delete all of one, and
/// doesn't show them any more): it has no original place.
pub(crate) fn list_bin(dir: &str) -> Vec<Item> {
    let mut v = Vec::new();
    let mut known = std::collections::HashSet::new();
    let mut found = Vec::new();
    {
        let _ = for_each_entry(dir, |fd| {
            let name = from_wz(&fd.cFileName);
            if name.starts_with("$R") {
                found.extend(find_item(fd).map(|it| (name.clone(), it)));
            }
            if let Some(rest) = name.strip_prefix("$I") {
                let ipath = join_path(dir, &name);
                let rpath = join_path(dir, &format!("$R{rest}"));
                if let Some((orig, size, time)) = parse_recycle_info(&ipath) {
                    let attrs = unsafe { GetFileAttributesW(long_path(&rpath).as_ptr()) };
                    if attrs == INVALID_FILE_ATTRIBUTES {
                        return true;
                    }
                    let dirk = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
                    let mut it = Item::new(file_name(&orig), if dirk { Kind::Dir } else { Kind::File });
                    it.size = size;
                    it.mtime = time;
                    it.attrs = attrs;
                    known.insert(format!("$R{rest}"));
                    let e = it.extra_mut();
                    e.target = Some(Loc::Local(rpath));
                    e.info = parent_path(&orig).unwrap_or_default();
                    e.ipath = ipath;
                    e.orig = orig;
                    v.push(it);
                }
            }
            true
        });
    }
    for (name, mut it) in found {
        if !known.contains(&name) {
            let e = it.extra_mut();
            e.target = Some(Loc::Local(join_path(dir, &name)));
            e.info = tr!("Unknown (left over from an earlier delete)").into();
            v.push(it);
        }
    }
    v
}

/// Restore recycled items to their original locations.
pub fn recycle_restore(items: &[Item]) -> Vec<String> {
    let mut errs = Vec::new();
    for it in items {
        let Some(e) = &it.extra else { continue };
        let Some(Loc::Local(rpath)) = &e.target else { continue };
        if e.orig.is_empty() {
            errs.push(tf!("{0}: Windows lost where it was. Open it and copy what you need.", it.name_str()));
            continue;
        }
        let mut dest = e.orig.clone();
        if path_exists(&dest) {
            let (stem, ext) = split_ext(file_name(&e.orig));
            let par = parent_path(&e.orig).unwrap_or_default();
            let mut i = 2;
            while path_exists(&dest) {
                dest = join_path(&par, &format!("{stem} ({i}){ext}"));
                i += 1;
            }
        }
        if let Some(par) = parent_path(&dest) {
            let _ = std::fs::create_dir_all(&par);
        }
        unsafe {
            if MoveFileExW(long_path(rpath).as_ptr(), long_path(&dest).as_ptr(), MOVEFILE_COPY_ALLOWED) == 0 {
                errs.push(format!("{}: {}", e.orig, last_error()));
                continue;
            }
            DeleteFileW(long_path(&e.ipath).as_ptr());
        }
        app_changed(&dest);
    }
    crate::app::location_changed("shell:recycle");
    errs
}
/// Delete recycled items for good.
pub fn recycle_purge(items: &[Item]) {
    for it in items {
        let Some(e) = &it.extra else { continue };
        if let Some(Loc::Local(rpath)) = &e.target {
            if is_dir(rpath) {
                let _ = std::fs::remove_dir_all(rpath);
            } else {
                unsafe {
                    SetFileAttributesW(long_path(rpath).as_ptr(), FILE_ATTRIBUTE_NORMAL);
                    DeleteFileW(long_path(rpath).as_ptr());
                }
            }
            unsafe { DeleteFileW(long_path(&e.ipath).as_ptr()) };
        }
    }
    crate::app::location_changed("shell:recycle");
}
/// Empty the bins and wait for it (`recycle::empty` shows the progress).
pub fn recycle_empty() {
    recycle_purge(&list_recycle());
}
/// How many items the bins have, and their size.
pub fn recycle_count() -> (i64, i64) {
    let v = list_recycle();
    (v.len() as i64, v.iter().map(|i| i.size as i64).sum())
}
/// Something is in the Recycle Bin (quicker than counting it).
fn recycle_has_items() -> bool {
    let mut any = false;
    for dir in recycle_dirs() {
        let _ = for_each_entry(&dir, |fd| {
            any |= from_wz(&fd.cFileName).starts_with("$R");
            !any
        });
        if any {
            break;
        }
    }
    any
}
/// This user's Recycle Bin folder on Windows' drive.
pub fn system_recycle_dir() -> String {
    format!("{}\\$Recycle.Bin\\{}", expand_env("%SystemDrive%"), user_sid())
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn Shell_GetCachedImageIndexW(file: *const u16, index: i32, flags: u32) -> i32;
}
/// System image list index of the icon Windows shows for one of its own places, by class: the one
/// the user chose, or Windows' own. -1 when there is none. Reads the disk.
pub fn class_icon(class: &str) -> i32 {
    let value = if class != BIN_CLASS {
        ""
    } else if recycle_has_items() {
        "full"
    } else {
        "empty"
    };
    crate::cpanel::place_icon(class, value).map_or(-1, |(f, i)| unsafe { Shell_GetCachedImageIndexW(wz(&f).as_ptr(), i, 0) })
}
pub const PC_CLASS: &str = "{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const BIN_CLASS: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";
pub const NETWORK_CLASS: &str = "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
/// The same for This PC, Network and the Recycle Bin; None for other locations.
pub fn place_icon(loc: &Loc) -> Option<i32> {
    let class = match loc {
        Loc::ThisPc => PC_CLASS,
        Loc::Network => NETWORK_CLASS,
        Loc::Recycle => BIN_CLASS,
        _ => return None,
    };
    Some(class_icon(class)).filter(|&i| i >= 0)
}
fn app_changed(path: &str) {
    if let Some(p) = parent_path(path) {
        crate::app::location_changed(&p);
    }
}

// ------------------------------------------------------------------ watcher
pub struct Watcher {
    stop: HANDLE,
}
impl Watcher {
    /// Watch a local folder; posts `msg` (wparam = tag) to `hwnd` on changes.
    pub fn new(path: &str, hwnd: HWND, msg: u32, tag: usize) -> Option<Watcher> {
        let stop = unsafe { CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) };
        if stop == 0 {
            return None;
        }
        let p = path.to_string();
        let stop_copy = stop;
        std::thread::Builder::new()
            .name("dir-watch".into())
            .spawn(move || unsafe {
                let h = FindFirstChangeNotificationW(
                    long_path(&p).as_ptr(),
                    0,
                    FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES,
                );
                if h == INVALID_HANDLE_VALUE {
                    CloseHandle(stop_copy);
                    return;
                }
                let handles = [h, stop_copy];
                loop {
                    let r = WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE);
                    if r != WAIT_OBJECT_0 {
                        break;
                    }
                    PostMessageW(hwnd, msg, tag, 0);
                    // Coalesce bursts of changes.
                    if WaitForSingleObject(stop_copy, 120) == WAIT_OBJECT_0 {
                        break;
                    }
                    if FindNextChangeNotification(h) == 0 {
                        break;
                    }
                }
                FindCloseChangeNotification(h);
                CloseHandle(stop_copy);
            })
            .ok()?;
        Some(Watcher { stop })
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        // The thread owns the handle and closes it after it sees the signal.
        unsafe { SetEvent(self.stop) };
    }
}

// ------------------------------------------------------------------ network drives
pub fn free_drive_letters() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    let used: Vec<String> = mapped_drives().into_iter().map(|m| m.local.to_ascii_uppercase()).collect();
    (b'D'..=b'Z')
        .rev()
        .map(|c| c as char)
        .filter(|c| mask & (1 << (*c as u8 - b'A')) == 0 && !used.contains(&format!("{c}:")))
        .collect()
}
pub fn map_drive(letter: Option<char>, remote: &str, user: &str, pass: &str, persist: bool, hwnd: HWND) -> Result<(), String> {
    let local = letter.map(|c| wz(&format!("{c}:")));
    let rem = wz(remote);
    let nr = NETRESOURCEW {
        dwScope: 0,
        dwType: RESOURCETYPE_DISK,
        dwDisplayType: 0,
        dwUsage: 0,
        lpLocalName: local.as_ref().map_or(std::ptr::null_mut(), |l| l.as_ptr() as *mut u16),
        lpRemoteName: rem.as_ptr() as *mut u16,
        lpComment: std::ptr::null_mut(),
        lpProvider: std::ptr::null_mut(),
    };
    let u = wz(user);
    let p = wz(pass);
    let flags = if persist { CONNECT_UPDATE_PROFILE } else { 0 } | if user.is_empty() && hwnd != 0 { CONNECT_INTERACTIVE } else { 0 };
    let r = unsafe {
        WNetAddConnection2W(
            &nr,
            if pass.is_empty() && user.is_empty() { std::ptr::null() } else { p.as_ptr() },
            if user.is_empty() { std::ptr::null() } else { u.as_ptr() },
            flags,
        )
    };
    let _ = hwnd;
    crate::app::broadcast(crate::app::WM_APP_DRIVES, 0, 0);
    if r == 0 {
        Ok(())
    } else {
        Err(error_text(r))
    }
}
pub fn disconnect_drive(name: &str, forget: bool) -> Result<(), String> {
    let r = unsafe { WNetCancelConnection2W(wz(name.trim_end_matches('\\')).as_ptr(), if forget { CONNECT_UPDATE_PROFILE } else { 0 }, 1) };
    crate::app::broadcast(crate::app::WM_APP_DRIVES, 0, 0);
    if r == 0 {
        Ok(())
    } else {
        Err(error_text(r))
    }
}

// ------------------------------------------------------------------ simple ops
pub fn rename(loc: &Loc, item: &Item, new_name: &str) -> Result<(), String> {
    if new_name.is_empty() || new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err(tr!("A file name can't contain any of the following characters: \\ / : * ? \" < > |").into());
    }
    match item.target(loc) {
        Some(Loc::Local(p)) => {
            let to = join_path(&parent_path(&p).unwrap_or_default(), crate::util::new_name(new_name)?);
            unsafe {
                if MoveFileExW(long_path(&p).as_ptr(), long_path(&to).as_ptr(), 0) == 0 {
                    return Err(last_error());
                }
            }
            Ok(())
        }
        Some(Loc::Ftp(id, p)) => {
            let to = ftp::join(&ftp::parent(&p).unwrap_or("/".into()), new_name);
            ftp::with_conn(&id, |c| c.rename(&p, &to))
        }
        _ => Err(tr!("This item can't be renamed.").into()),
    }
}
pub fn make_dir(loc: &Loc, name: &str) -> Result<Loc, String> {
    match loc {
        Loc::Local(p) => {
            let full = join_path(p, new_name(name)?);
            unsafe {
                if CreateDirectoryW(long_path(&full).as_ptr(), std::ptr::null_mut()) == 0 {
                    return Err(last_error());
                }
            }
            Ok(Loc::Local(full))
        }
        Loc::Ftp(id, p) => {
            let full = ftp::join(p, name);
            ftp::with_conn(id, |c| c.mkdir(&full))?;
            Ok(Loc::Ftp(id.clone(), full))
        }
        _ => Err(tr!("You can't create a folder here.").into()),
    }
}
/// A name that doesn't clash with `existing` ("New folder (2)").
pub fn unique_name(base: &str, existing: &[String]) -> String {
    let taken = |n: &str| existing.iter().any(|e| e.eq_ignore_ascii_case(n));
    if !taken(base) {
        return base.to_string();
    }
    let (stem, ext) = split_ext(base);
    for i in 2.. {
        let n = format!("{stem} ({i}){ext}");
        if !taken(&n) {
            return n;
        }
    }
    unreachable!()
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn windows_icons_for_places() {
        com_init();
        let v: Vec<i32> = [Loc::ThisPc, Loc::Network, Loc::Recycle].iter().map(|l| place_icon(l).unwrap_or(-1)).collect();
        assert!(v.iter().all(|&i| i >= 0) && v[0] != v[1] && v[1] != v[2] && v[0] != v[2], "{v:?}");
    }
}
