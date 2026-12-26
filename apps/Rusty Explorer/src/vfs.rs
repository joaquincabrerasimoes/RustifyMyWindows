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
            _ => {}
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
            Loc::Search(b, q) => format!("search:{q}@{}", b.key()),
        }
    }
    pub fn display(&self) -> String {
        match self {
            Loc::Local(p) => p.clone(),
            Loc::ThisPc => "This PC".into(),
            Loc::Network => "Network".into(),
            Loc::Recycle => "Recycle Bin".into(),
            Loc::Server(s) => s.clone(),
            Loc::Ftp(id, p) => {
                let s = ftp::server(id);
                let host = s.map(|s| s.host).unwrap_or_else(|| id.clone());
                format!("ftp://{host}{p}")
            }
            Loc::Search(b, q) => format!("Search \"{q}\" in {}", b.title()),
        }
    }
    pub fn title(&self) -> String {
        match self {
            Loc::Local(p) => {
                let t = p.trim_end_matches('\\');
                if t.len() == 2 && t.ends_with(':') {
                    drive_label(&format!("{t}\\"))
                } else {
                    file_name(p).to_string()
                }
            }
            Loc::ThisPc => "This PC".into(),
            Loc::Network => "Network".into(),
            Loc::Recycle => "Recycle Bin".into(),
            Loc::Server(s) => s.trim_start_matches('\\').to_string(),
            Loc::Ftp(id, p) => {
                if p == "/" || p.is_empty() {
                    ftp::server(id).map(|s| s.name).unwrap_or_else(|| id.clone())
                } else {
                    ftp::name_of(p)
                }
            }
            Loc::Search(_, q) => format!("Search: {q}"),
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
            _ => None,
        }
    }
    pub fn child(&self, name: &str) -> Option<Loc> {
        match self {
            Loc::Local(p) => Some(Loc::Local(join_path(p, name))),
            Loc::Ftp(id, p) => Some(Loc::Ftp(id.clone(), ftp::join(p, name))),
            Loc::Server(s) => Some(Loc::Local(format!("{s}\\{name}"))),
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
                Loc::Local(p) if p.len() <= 3 && p.ends_with(":\\") => p.trim_end_matches('\\').to_string(),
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
        Loc::Search(base, q) => search(base, q, cancel, sink),
    }
}

fn find_item(fd: &WIN32_FIND_DATAW) -> Option<Item> {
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
                return format!("{} ({})", l, &root[..2]);
            }
        }
    }
    let t = unsafe { GetDriveTypeW(wz(root).as_ptr()) };
    let kind = match t {
        DRIVE_FIXED => "Local Disk",
        DRIVE_REMOVABLE => "Removable Disk",
        DRIVE_CDROM => "DVD Drive",
        DRIVE_REMOTE => "Network Drive",
        DRIVE_RAMDISK => "RAM Disk",
        _ => "Drive",
    };
    format!("{kind} ({})", &root[..2])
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
        DRIVE_FIXED => "Local Disk",
        DRIVE_REMOVABLE => "Removable Disk",
        DRIVE_CDROM => "CD Drive",
        DRIVE_REMOTE => "Network Drive",
        DRIVE_RAMDISK => "RAM Disk",
        _ => "Drive",
    }
}

/// Enumerate drives. With `with_space`, the free space of fast volumes is
/// queried; slow ones (network, optical, see `slow_drive`) are left at 0 for
/// the caller to query in the background. Call from a worker thread.
pub fn drives(with_space: bool) -> Vec<DriveInfo> {
    let mut v = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let wr = wz(&root);
        let dtype = unsafe { GetDriveTypeW(wr.as_ptr()) };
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
            remote_drive_label(&remote, &root[..2])
        } else {
            drive_label(&root)
        };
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
        ("Desktop", folders::DESKTOP),
        ("Documents", folders::DOCUMENTS),
        ("Downloads", folders::DOWNLOADS),
        ("Music", folders::MUSIC),
        ("Pictures", folders::PICTURES),
        ("Videos", folders::VIDEOS),
    ] {
        if let Some(p) = known_folder(&id) {
            let mut it = Item::new(label, Kind::Special);
            it.icon = icons::path_icon_sync(&p);
            it.extra_mut().target = Some(Loc::Local(p.clone()));
            it.extra_mut().info = "Folder".into();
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
    e.info = if total > 0 { format!("{} free of {}", fmt_size(free), fmt_size(total)) } else { String::new() };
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
    for m in mapped_drives() {
        let mut it = Item::new(&format!("{} ({})", m.remote, m.local), Kind::Drive);
        it.glyph = crate::gfx::g::MAP_DRIVE;
        it.icon = if m.connected { icons::path_icon_sync(&format!("{}\\", m.local)) } else { -1 };
        let e = it.extra_mut();
        e.target = Some(Loc::Local(format!("{}\\", m.local)));
        e.dtype = DRIVE_REMOTE;
        e.info = if m.connected { "Mapped network drive".into() } else { "Disconnected network drive".into() };
        v.push(it);
    }
    let cfg = config::snapshot();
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
            return Err(format!("Cannot list shares of {server}: {}", error_text(r)));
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

fn list_recycle() -> Vec<Item> {
    let mut v = Vec::new();
    for dir in recycle_dirs() {
        let _ = for_each_entry(&dir, |fd| {
            let name = from_wz(&fd.cFileName);
            if let Some(rest) = name.strip_prefix("$I") {
                let ipath = join_path(&dir, &name);
                let rpath = join_path(&dir, &format!("$R{rest}"));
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
    v
}

/// Restore recycled items to their original locations.
pub fn recycle_restore(items: &[Item]) -> Vec<String> {
    let mut errs = Vec::new();
    for it in items {
        let Some(e) = &it.extra else { continue };
        let Some(Loc::Local(rpath)) = &e.target else { continue };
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
pub fn recycle_empty(hwnd: HWND) {
    unsafe { SHEmptyRecycleBinW(hwnd, std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOSOUND) };
    crate::app::location_changed("shell:recycle");
}
pub fn recycle_count() -> (i64, i64) {
    let mut q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
    unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut q) };
    (q.i64NumItems, q.i64Size)
}
/// Something is in the Recycle Bin (quicker than counting it).
fn recycle_has_items() -> bool {
    let mut any = false;
    for dir in recycle_dirs() {
        let _ = for_each_entry(&dir, |fd| {
            any |= from_wz(&fd.cFileName).starts_with("$I");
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

// ------------------------------------------------------------------ search
fn wildcard(pat: &[char], s: &[char]) -> bool {
    // Iterative glob match supporting * and ?
    let (mut p, mut i, mut star, mut mark) = (0usize, 0usize, None, 0usize);
    while i < s.len() {
        if p < pat.len() && (pat[p] == '?' || pat[p] == s[i]) {
            p += 1;
            i += 1;
        } else if p < pat.len() && pat[p] == '*' {
            star = Some(p);
            mark = i;
            p += 1;
        } else if let Some(sp) = star {
            p = sp + 1;
            mark += 1;
            i = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == '*' {
        p += 1;
    }
    p == pat.len()
}

fn search(base: &Loc, query: &str, cancel: &AtomicBool, sink: Sink) -> Result<(), String> {
    let q = query.to_lowercase();
    let pat: Vec<char> = q.chars().collect();
    let glob = q.contains('*') || q.contains('?');
    let matches = |name: &str| -> bool {
        let n = name.to_lowercase();
        if glob {
            wildcard(&pat, &n.chars().collect::<Vec<_>>())
        } else {
            n.contains(&q)
        }
    };
    match base {
        Loc::Local(root) => {
            let mut stack = vec![root.clone()];
            let mut batch = Vec::new();
            let mut last = std::time::Instant::now();
            while let Some(dir) = stack.pop() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let _ = for_each_entry(&dir, |fd| {
                    if let Some(mut it) = find_item(fd) {
                        let name = it.name_str();
                        let full = join_path(&dir, &name);
                        if it.kind == Kind::Dir && fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                            stack.push(full.clone());
                        }
                        if matches(&name) {
                            let e = it.extra_mut();
                            e.target = Some(Loc::Local(full));
                            e.info = dir.clone();
                            batch.push(it);
                        }
                    }
                    !cancel.load(Ordering::Relaxed)
                });
                if !batch.is_empty() && (batch.len() > 500 || last.elapsed().as_millis() > 150) {
                    sink(std::mem::take(&mut batch));
                    last = std::time::Instant::now();
                }
            }
            sink(batch);
            Ok(())
        }
        Loc::Ftp(id, root) => {
            let mut stack = vec![root.clone()];
            let mut conn = ftp::connect(id).map_err(|e| e.to_string())?;
            while let Some(dir) = stack.pop() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(entries) = conn.list(&dir) else { continue };
                let mut batch = Vec::new();
                for e in entries {
                    let full = ftp::join(&dir, &e.name);
                    if e.is_dir {
                        stack.push(full.clone());
                    }
                    if matches(&e.name) {
                        let mut it = Item::new(&e.name, if e.is_dir { Kind::Dir } else { Kind::File });
                        it.size = e.size;
                        it.mtime = e.mtime;
                        let x = it.extra_mut();
                        x.target = Some(Loc::Ftp(id.clone(), full));
                        x.info = dir.clone();
                        batch.push(it);
                    }
                }
                sink(batch);
            }
            ftp::give_back(id, conn);
            Ok(())
        }
        _ => Err("Search is not available here".into()),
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
        return Err("A file name can't contain any of the following characters: \\ / : * ? \" < > |".into());
    }
    match item.target(loc) {
        Some(Loc::Local(p)) => {
            let to = join_path(&parent_path(&p).unwrap_or_default(), new_name);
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
        _ => Err("This item can't be renamed.".into()),
    }
}
pub fn make_dir(loc: &Loc, name: &str) -> Result<Loc, String> {
    match loc {
        Loc::Local(p) => {
            let full = join_path(p, name);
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
        _ => Err("You can't create a folder here.".into()),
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
