//! Online-only files, with Windows' Cloud Files API (cldapi.dll and the cldflt.sys driver, the
//! ones Microsoft's app uses): a file is there with its name, size and date, and Windows asks
//! this process for its content when a program reads it.
//!
//! The DLL is loaded at run time, and the driver may be missing (some stripped-down Windows):
//! then `connect` fails and the sync downloads everything instead.
#![allow(non_snake_case)]

use crate::disk::{self, Loc, ATTR_PINNED, ATTR_UNPINNED};
use crate::graph::{answer, item, Client, Fail, GRAPH};
use crate::hash::QuickXor;
use crate::live::Did;
use crate::{http, lk, net, Shared};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *const c_void, disp: u32, flags: u32, tmpl: isize) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn GetLastError() -> u32;
    fn GetFileAttributesW(name: *const u16) -> u32;
    fn SetFileAttributesW(name: *const u16, attrs: u32) -> i32;
}
#[link(name = "ntdll")]
extern "system" {
    fn RtlSetProcessPlaceholderCompatibilityMode(mode: i8) -> i8;
}

type HRESULT = i32;

// ------------------------------------------------------------------ cfapi.h

#[repr(C)]
struct SyncRegistration {
    size: u32,
    provider: *const u16,
    version: *const u16,
    root_identity: *const c_void,
    root_identity_len: u32,
    file_identity: *const c_void,
    file_identity_len: u32,
    provider_id: [u8; 16],
}
#[repr(C)]
struct SyncPolicies {
    size: u32,
    hydration: u16,
    hydration_modifier: u16,
    population: u16,
    population_modifier: u16,
    in_sync: u32,
    hard_link: u32,
    management: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FsMetadata {
    created: i64,
    accessed: i64,
    written: i64,
    changed: i64,
    attrs: u32,
    _pad: u32,
    size: i64,
}
#[repr(C)]
struct CreateInfo {
    name: *const u16,
    meta: FsMetadata,
    identity: *const c_void,
    identity_len: u32,
    flags: u32,
    result: HRESULT,
    usn: i64,
}
#[repr(C)]
struct CallbackInfo {
    size: u32,
    connection: i64,
    context: *const c_void,
    volume_guid: *const u16,
    volume_dos: *const u16,
    volume_serial: u32,
    root_file_id: i64,
    root_identity: *const c_void,
    root_identity_len: u32,
    file_id: i64,
    file_size: i64,
    identity: *const u8,
    identity_len: u32,
    path: *const u16,
    transfer: i64,
    priority: u8,
    correlation: *const c_void,
    process: *const c_void,
    request: i64,
}
#[repr(C)]
struct FetchData {
    param_size: u32,
    flags: u64, // u32 and padding: the union starts at 8
    offset: i64,
    length: i64,
}
#[repr(C)]
struct Rename {
    param_size: u32,
    flags: u64,
    target: *const u16,
}
#[repr(C)]
struct Registration {
    kind: u32,
    callback: Option<unsafe extern "system" fn(*const CallbackInfo, *const c_void)>,
}
#[repr(C)]
struct OperationInfo {
    size: u32,
    kind: u32,
    connection: i64,
    transfer: i64,
    correlation: *const c_void,
    status: *const c_void,
    request: i64,
}
#[repr(C)]
struct TransferData {
    param_size: u32,
    _pad: u32,
    flags: u32,
    status: i32,
    buffer: *const u8,
    offset: i64,
    length: i64,
}
#[repr(C)]
struct AckRename {
    param_size: u32,
    _pad: u32,
    flags: u32,
    status: i32,
    // room for the largest member of the union
    _rest: [u64; 4],
}

const CB_FETCH_DATA: u32 = 0;
const CB_CANCEL_FETCH_DATA: u32 = 2;
const CB_NOTIFY_RENAME: u32 = 11;
const CB_NONE: u32 = u32::MAX;
const OP_TRANSFER_DATA: u32 = 0;
const OP_ACK_RENAME: u32 = 7;
const STATUS_AUTHENTICATION_FAILED: i32 = 0xC000_CF0Fu32 as i32;
const STATUS_NETWORK_UNAVAILABLE: i32 = 0xC000_CF11u32 as i32;
const STATUS_UNSUCCESSFUL: i32 = 0xC000_CF12u32 as i32;

struct Api {
    register: unsafe extern "system" fn(*const u16, *const SyncRegistration, *const SyncPolicies, u32) -> HRESULT,
    connect: unsafe extern "system" fn(*const u16, *const Registration, *const c_void, u32, *mut i64) -> HRESULT,
    disconnect: unsafe extern "system" fn(i64) -> HRESULT,
    execute: unsafe extern "system" fn(*const OperationInfo, *mut c_void) -> HRESULT,
    create: unsafe extern "system" fn(*const u16, *mut CreateInfo, u32, u32, *mut u32) -> HRESULT,
    convert: unsafe extern "system" fn(isize, *const c_void, u32, u32, *mut i64, *mut c_void) -> HRESULT,
    update: unsafe extern "system" fn(isize, *const FsMetadata, *const c_void, u32, *const c_void, u32, u32, *mut i64, *mut c_void) -> HRESULT,
    hydrate: unsafe extern "system" fn(isize, i64, i64, u32, *mut c_void) -> HRESULT,
    dehydrate: unsafe extern "system" fn(isize, i64, i64, u32, *mut c_void) -> HRESULT,
    state: unsafe extern "system" fn(u32, u32) -> u32,
}

fn api() -> Option<&'static Api> {
    static A: OnceLock<Option<Api>> = OnceLock::new();
    A.get_or_init(|| unsafe {
        let m = LoadLibraryExW(wz("cldapi.dll").as_ptr(), 0, 0x800); // from System32 only
        if m == 0 {
            return None;
        }
        macro_rules! f {
            ($name:literal) => {{
                let p = GetProcAddress(m, concat!($name, "\0").as_ptr());
                if p.is_null() {
                    return None;
                }
                std::mem::transmute(p)
            }};
        }
        Some(Api {
            register: f!("CfRegisterSyncRoot"),
            connect: f!("CfConnectSyncRoot"),
            disconnect: f!("CfDisconnectSyncRoot"),
            execute: f!("CfExecute"),
            create: f!("CfCreatePlaceholders"),
            convert: f!("CfConvertToPlaceholder"),
            update: f!("CfUpdatePlaceholder"),
            hydrate: f!("CfHydratePlaceholder"),
            dehydrate: f!("CfDehydratePlaceholder"),
            state: f!("CfGetPlaceholderStateFromAttributeTag"),
        })
    })
    .as_ref()
}

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
unsafe fn from_wz(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let n = (0..32768).take_while(|&i| *p.add(i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}
fn check(what: &str, hr: HRESULT) -> Result<(), String> {
    if hr >= 0 { Ok(()) } else { Err(tf!("{0}: error {1}", what, format!("{:#010x}", hr as u32))) }
}

/// Windows shows cloud files to most programs as plain ones: this process must tell them apart.
pub fn see_placeholders() {
    unsafe { RtlSetProcessPlaceholderCompatibilityMode(2) }; // PHCM_EXPOSE_PLACEHOLDERS
}

/// CF_PLACEHOLDER_STATE_* of a listed item; 0 when it isn't a cloud file.
pub fn state(attrs: u32, tag: u32) -> u32 {
    if tag & 0xFFFF_0FFF != 0x9000_001A {
        return 0; // not IO_REPARSE_TAG_CLOUD_*
    }
    match api().map(|a| unsafe { (a.state)(attrs, tag) }) {
        Some(u32::MAX) | None => 0,
        Some(s) => s,
    }
}

// ------------------------------------------------------------------ placeholders

pub const IN_USE: &str = "it's in use";

struct Handle(isize);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

const READ_DATA: u32 = 0x1;
const READ_ATTRIBUTES: u32 = 0x80;
const WRITE_DAC: u32 = 0x40000;
const SYNCHRONIZE: u32 = 0x100000;
const SHARE_READ: u32 = 1;
const SHARE_ALL: u32 = 7;

fn open(path: &str, access: u32, share: u32) -> Result<Handle, String> {
    // OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS (folders)
    let h = unsafe { CreateFileW(wz(path).as_ptr(), access | READ_ATTRIBUTES | SYNCHRONIZE, share, std::ptr::null(), 3, 0x0200_0000, 0) };
    if h == -1 {
        return Err(match unsafe { GetLastError() } {
            5 | 32 | 33 => IN_USE.into(),
            e => tf!("error {0}", e),
        });
    }
    Ok(Handle(h))
}

/// The path without `\\\\?\\` when it's short enough: not every call here takes that form.
fn plain(path: &str) -> &str {
    if path.len() < 240 { path.strip_prefix(r"\\?\").unwrap_or(path) } else { path }
}

pub struct New<'a> {
    pub name: &'a str,
    pub id: &'a str,
    pub size: u64,
    pub mtime: i64,
}

/// Placeholders for files of one folder; the outcome of each.
pub fn create(dir: &str, files: &[New]) -> Vec<Result<(), String>> {
    let Some(a) = api() else { return files.iter().map(|_| Err(tr!("no cloud files").to_string())).collect() };
    let names: Vec<Vec<u16>> = files.iter().map(|f| wz(f.name)).collect();
    let mut list: Vec<CreateInfo> = files
        .iter()
        .zip(&names)
        .map(|(f, n)| {
            let t = disk::unix_to_filetime(if f.mtime > 0 { f.mtime } else { crate::time::now() }) as i64;
            CreateInfo {
                name: n.as_ptr(),
                meta: FsMetadata { created: t, accessed: t, written: t, changed: t, attrs: 0x80, _pad: 0, size: f.size as i64 },
                identity: f.id.as_ptr() as *const c_void,
                identity_len: f.id.len() as u32,
                flags: 2,                      // MARK_IN_SYNC
                result: 0x8000_4005u32 as i32, // E_FAIL, for those it doesn't get to
                usn: 0,
            }
        })
        .collect();
    let mut done = 0u32;
    let hr = unsafe { (a.create)(wz(plain(dir)).as_ptr(), list.as_mut_ptr(), list.len() as u32, 0, &mut done) };
    list.iter().map(|c| check("create", if c.result >= 0 && hr < 0 && done == 0 { hr } else { c.result })).collect()
}

/// A new version in OneDrive of a file whose content isn't here.
pub fn update(path: &str, id: &str, size: u64, mtime: i64) -> Result<(), String> {
    let a = api().ok_or(tr!("no cloud files"))?;
    let pinned = unsafe { GetFileAttributesW(wz(path).as_ptr()) };
    let pinned = pinned != u32::MAX && pinned & ATTR_PINNED != 0;
    if pinned {
        // a pinned file can't be made online-only; the next round downloads it again
        set_pin(path, Pin::Neither);
    }
    let r = open(path, READ_DATA | WRITE_DAC, 0).and_then(|h| {
        // zero: leave as it is
        let m = FsMetadata { written: if mtime > 0 { disk::unix_to_filetime(mtime) as i64 } else { 0 }, size: size as i64, ..Default::default() };
        // VERIFY_IN_SYNC, MARK_IN_SYNC, DEHYDRATE
        check("update", unsafe { (a.update)(h.0, &m, id.as_ptr() as *const c_void, id.len() as u32, std::ptr::null(), 0, 1 | 2 | 4, std::ptr::null_mut(), std::ptr::null_mut()) })
    });
    if pinned {
        set_pin(path, Pin::Keep);
    }
    r
}

/// Make an item that is equal on both sides a cloud file marked as in sync. Nobody can be
/// writing to it meanwhile, and it must still be what the listing saw.
pub fn mark(path: &str, id: &str, l: &Loc) -> Result<(), String> {
    let a = api().ok_or(tr!("no cloud files"))?;
    let h = if l.dir { open(path, WRITE_DAC, SHARE_ALL)? } else { open(path, READ_DATA | WRITE_DAC, SHARE_READ)? };
    if !l.dir && !disk::stat(path).is_some_and(|(_, s, m)| l.same_file(s, m)) {
        return Err(tr!("it changed").into());
    }
    let (p, n) = (id.as_ptr() as *const c_void, id.len() as u32);
    let hr = unsafe {
        if l.placeholder() {
            (a.update)(h.0, std::ptr::null(), p, n, std::ptr::null(), 0, 2, std::ptr::null_mut(), std::ptr::null_mut())
        } else {
            (a.convert)(h.0, p, n, 1, std::ptr::null_mut(), std::ptr::null_mut())
        }
    };
    check("mark", hr)
}

/// Download the content of an online-only file; returns when it's all here. Windows asks for it
/// through `fetch_data`, like when a program opens the file.
pub fn hydrate(path: &str) -> Result<(), String> {
    let a = api().ok_or(tr!("no cloud files"))?;
    let h = open(path, READ_DATA | WRITE_DAC, SHARE_ALL)?;
    check("download", unsafe { (a.hydrate)(h.0, 0, -1, 0, std::ptr::null_mut()) })
}

/// Drop the local content. Windows refuses when the file has changes that aren't in OneDrive.
pub fn dehydrate(path: &str, l: &Loc) -> Result<(), String> {
    let a = api().ok_or(tr!("no cloud files"))?;
    let h = open(path, READ_DATA | WRITE_DAC, 0)?;
    if !disk::stat(path).is_some_and(|(_, s, m)| l.same_file(s, m)) {
        return Err(tr!("it changed").into());
    }
    check("free", unsafe { (a.dehydrate)(h.0, 0, -1, 0, std::ptr::null_mut()) })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pin {
    Keep,
    /// Make it online-only.
    Free,
    Neither,
}
/// The same attributes `attrib +p` and `attrib +u` set.
pub fn set_pin(path: &str, pin: Pin) {
    let w = wz(path);
    unsafe {
        let a = GetFileAttributesW(w.as_ptr());
        if a == u32::MAX {
            return;
        }
        // read-only, hidden, system, archive, not indexed: the others can't be set this way
        let mut n = a & (0x1 | 0x2 | 0x4 | 0x20 | 0x2000);
        match pin {
            Pin::Keep => n |= ATTR_PINNED,
            Pin::Free => n |= ATTR_UNPINNED,
            Pin::Neither => {}
        }
        if a & (ATTR_PINNED | ATTR_UNPINNED) != n & (ATTR_PINNED | ATTR_UNPINNED) {
            SetFileAttributesW(w.as_ptr(), if n == 0 { 0x80 } else { n });
        }
    }
}

// ------------------------------------------------------------------ the connection

/// The synced folder, connected: Windows asks this process for contents until it's dropped.
pub struct Cloud(i64);
impl Drop for Cloud {
    fn drop(&mut self) {
        if let Some(a) = api() {
            unsafe { (a.disconnect)(self.0) };
        }
    }
}

struct Server {
    sh: Arc<Shared>,
    client: Arc<Client>,
    /// Transfers going on, by transfer key: set to true to cancel.
    active: Mutex<HashMap<i64, Arc<AtomicBool>>>,
    /// How many downloads run, of `Settings::threads`.
    slots: Mutex<usize>,
    freed: Condvar,
}

pub fn connect(root: &str, sh: Arc<Shared>, client: Arc<Client>) -> Result<Cloud, String> {
    let a = api().ok_or("cldapi.dll is missing")?;
    if !disk::is_ntfs(root) {
        return Err(tr!("the folder isn't on an NTFS drive").into());
    }
    let path = wz(root);
    let (name, version) = (wz("Rusty Explorer OneDrive Sync"), wz(env!("CARGO_PKG_VERSION")));
    let identity = format!("onedrive-sync{}", sh.slot());
    let reg = SyncRegistration {
        size: std::mem::size_of::<SyncRegistration>() as u32,
        provider: name.as_ptr(),
        version: version.as_ptr(),
        root_identity: identity.as_ptr() as *const c_void,
        root_identity_len: identity.len() as u32,
        file_identity: std::ptr::null(),
        file_identity_len: 0,
        provider_id: [0x5e, 0x1d, 0x8a, 0x37, 0x92, 0x4c, 0x6b, 0x4f, 0xa3, 0x0e, 0x71, 0xc8, 0x2d, 0x94, 0x5b, 0xe6],
    };
    let pol = SyncPolicies {
        size: std::mem::size_of::<SyncPolicies>() as u32,
        hydration: 2,          // FULL: a program that reads gets the whole file downloaded
        hydration_modifier: 4, // AUTO_DEHYDRATION_ALLOWED: Storage Sense may free old ones
        population: 3,         // ALWAYS_FULL: every name is on the disk
        population_modifier: 0,
        in_sync: 0,
        hard_link: 0,
        management: 0,
    };
    // DISABLE_ON_DEMAND_POPULATION_ON_ROOT, MARK_IN_SYNC_ON_ROOT; first as an UPDATE of itself
    let hr = unsafe {
        let hr = (a.register)(path.as_ptr(), &reg, &pol, 1 | 2 | 4);
        if hr >= 0 { hr } else { (a.register)(path.as_ptr(), &reg, &pol, 2 | 4) }
    };
    check(tr!("registering the folder"), hr)?;
    let table = [
        Registration { kind: CB_FETCH_DATA, callback: Some(fetch_data) },
        Registration { kind: CB_CANCEL_FETCH_DATA, callback: Some(cancel_fetch) },
        Registration { kind: CB_NOTIFY_RENAME, callback: Some(renaming) },
        Registration { kind: CB_NONE, callback: None },
    ];
    // never freed: a callback may still be running after a disconnect
    let server: &'static Server = Box::leak(Box::new(Server { sh, client, active: Mutex::new(HashMap::new()), slots: Mutex::new(0), freed: Condvar::new() }));
    let mut key = 0i64;
    // REQUIRE_FULL_FILE_PATH, BLOCK_SELF_IMPLICIT_HYDRATION (reading one by mistake here fails)
    let hr = unsafe { (a.connect)(path.as_ptr(), table.as_ptr(), server as *const Server as *const c_void, 4 | 8, &mut key) };
    check(tr!("connecting the folder"), hr)?;
    Ok(Cloud(key))
}

// ------------------------------------------------------------------ what Windows asks

/// What identifies a request in its answers.
#[derive(Clone, Copy)]
struct Call {
    connection: i64,
    transfer: i64,
    request: i64,
}
impl Call {
    unsafe fn of(i: &CallbackInfo) -> Call {
        Call { connection: i.connection, transfer: i.transfer, request: i.request }
    }
    fn info(&self, kind: u32) -> OperationInfo {
        OperationInfo { size: std::mem::size_of::<OperationInfo>() as u32, kind, connection: self.connection, transfer: self.transfer, correlation: std::ptr::null(), status: std::ptr::null(), request: self.request }
    }
    fn data(&self, offset: u64, data: &[u8]) -> Result<(), String> {
        let mut p = TransferData { param_size: std::mem::size_of::<TransferData>() as u32, _pad: 0, flags: 0, status: 0, buffer: data.as_ptr(), offset: offset as i64, length: data.len() as i64 };
        let a = api().ok_or(tr!("no cloud files"))?;
        check("transfer", unsafe { (a.execute)(&self.info(OP_TRANSFER_DATA), &mut p as *mut TransferData as *mut c_void) })
    }
    fn failed(&self, status: i32, offset: u64, length: u64) {
        let mut p = TransferData { param_size: std::mem::size_of::<TransferData>() as u32, _pad: 0, flags: 0, status, buffer: std::ptr::null(), offset: offset as i64, length: length as i64 };
        if let Some(a) = api() {
            unsafe { (a.execute)(&self.info(OP_TRANSFER_DATA), &mut p as *mut TransferData as *mut c_void) };
        }
    }
    fn rename(&self, status: i32) {
        // the size counts up to the end of this member
        let mut p = AckRename { param_size: 16, _pad: 0, flags: 0, status, _rest: [0; 4] };
        if let Some(a) = api() {
            unsafe { (a.execute)(&self.info(OP_ACK_RENAME), &mut p as *mut AckRename as *mut c_void) };
        }
    }
}

/// A program reads an online-only file (or `hydrate` asked).
unsafe extern "system" fn fetch_data(info: *const CallbackInfo, params: *const c_void) {
    let (i, p) = (&*info, &*(params as *const FetchData));
    let server: &'static Server = &*(i.context as *const Server);
    let call = Call::of(i);
    let id = if i.identity.is_null() { String::new() } else { String::from_utf8_lossy(std::slice::from_raw_parts(i.identity, i.identity_len as usize)).into_owned() };
    let (offset, length, size) = (p.offset.max(0) as u64, p.length.max(0) as u64, i.file_size.max(0) as u64);
    let cancel = Arc::new(AtomicBool::new(false));
    lk(&server.active).insert(call.transfer, cancel.clone());
    let started = std::thread::Builder::new().spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| server.fetch(&call, &id, offset, length, size, &cancel)));
        let mut active = lk(&server.active);
        if active.get(&call.transfer).is_some_and(|c| Arc::ptr_eq(c, &cancel)) {
            active.remove(&call.transfer);
        }
        drop(active);
        let status = match r {
            Ok(Ok(())) => return,
            Ok(Err(f)) => {
                let (m, s) = match f {
                    Fail::Abort(m) if crate::oauth::is_signed_out() => (m, STATUS_AUTHENTICATION_FAILED),
                    Fail::Abort(m) => (m, STATUS_NETWORK_UNAVAILABLE),
                    Fail::Item(m) => (m, STATUS_UNSUCCESSFUL),
                    Fail::Stale | Fail::Soon => ("it changed in OneDrive".into(), STATUS_UNSUCCESSFUL),
                };
                server.sh.host.log("warn", &tf!("an online-only file could not be downloaded: {0}", m));
                s
            }
            Err(_) => STATUS_UNSUCCESSFUL,
        };
        call.failed(status, offset, length);
    });
    if started.is_err() {
        call.failed(STATUS_UNSUCCESSFUL, offset, length);
    }
}

unsafe extern "system" fn cancel_fetch(info: *const CallbackInfo, _params: *const c_void) {
    let i = &*info;
    let server: &'static Server = &*(i.context as *const Server);
    if let Some(c) = lk(&server.active).get(&i.transfer) {
        c.store(true, SeqCst);
    }
}

/// Something is being renamed. When an online-only file leaves the folder it needs its content
/// first: outside, nobody would download it, and here it counts as deleted.
unsafe extern "system" fn renaming(info: *const CallbackInfo, params: *const c_void) {
    let (i, p) = (&*info, &*(params as *const Rename));
    let server: &'static Server = &*(i.context as *const Server);
    let call = Call::of(i);
    let flags = p.flags as u32;
    let target = from_wz(p.target).to_lowercase();
    let leaves = flags & 2 != 0 && flags & 4 == 0;
    // deleting is not moving it away
    if !leaves || target.contains(r"\$recycle.bin\") {
        call.rename(0);
        return;
    }
    let path = format!(r"\\?\{}{}", from_wz(i.volume_dos), from_wz(i.path));
    let is_dir = flags & 1 != 0;
    let started = std::thread::Builder::new().spawn(move || {
        let ok = std::panic::catch_unwind(|| all_here(&path, is_dir)).unwrap_or(false);
        if !ok {
            server.sh.host.log("warn", &tf!("{0} can't leave the OneDrive folder: not all of it could be downloaded", path));
        }
        call.rename(if ok { 0 } else { STATUS_UNSUCCESSFUL });
    });
    if started.is_err() {
        call.rename(STATUS_UNSUCCESSFUL);
    }
}

/// Download what is online-only in `path`.
fn all_here(path: &str, is_dir: bool) -> bool {
    if !is_dir {
        return disk::attributes(path) & disk::ATTR_RECALL == 0 || hydrate(path).is_ok();
    }
    let Ok(list) = std::fs::read_dir(path) else { return false };
    for e in list {
        let Ok(e) = e else { return false };
        let Ok(t) = e.file_type() else { return false };
        if !t.is_symlink() && !all_here(&e.path().display().to_string(), t.is_dir()) {
            return false;
        }
    }
    true
}

impl Server {
    fn fetch(&self, call: &Call, id: &str, offset: u64, length: u64, size: u64, cancel: &AtomicBool) -> Result<(), Fail> {
        // not `Shared::stop`: files can be opened while the sync is paused
        let stop = || cancel.load(SeqCst) || self.sh.host.stopping();
        let _slot = self.slot(&stop)?;
        if id.is_empty() {
            return Err(Fail::Item(tr!("it doesn't say which file of OneDrive it is").into()));
        }
        let j = answer(&self.client.authed("GET", &format!("{GRAPH}/me/drive/items/{}", http::form_encode(id)), &[], None, &stop)?)?;
        let r = item(&j, "").ok_or(Fail::Stale)?;
        // the content must be the one this placeholder stands for
        let (same, path) = match lk(&self.sh.db).base.get(id) {
            Some(b) => (b.size == size && b.same_remote(&r), b.path.clone()),
            None => (r.size == size, r.name.clone()),
        };
        if !same || r.size != size {
            self.sh.force.store(true, SeqCst); // the sync updates the placeholder
            return Err(Fail::Stale);
        }
        let url = j.str("@microsoft.graph.downloadUrl").ok_or_else(|| Fail::Item(tr!("OneDrive didn't give the address of its content").into()))?;

        // whole 4 KB blocks, except at the end of the file
        let start = offset & !4095;
        let end = (offset + length).div_ceil(4096).saturating_mul(4096).min(size);
        const PIECE: usize = 1 << 20;
        let moving = self.sh.live.moving(&path, false, end - start);
        let mut hash = QuickXor::new();
        let mut sent = start;
        let mut buf: Vec<u8> = vec![];
        let mut tries = 0;
        while sent + (buf.len() as u64) < end {
            let from = sent + buf.len() as u64;
            let mut take = |b: &[u8]| {
                let room = (end - sent) as usize - buf.len();
                let b = &b[..b.len().min(room)];
                hash.update(b);
                buf.extend_from_slice(b);
                moving.add(b.len() as u64);
                // the last piece waits for the check below
                while buf.len() > PIECE {
                    call.data(sent, &buf[..PIECE])?;
                    buf.drain(..PIECE);
                    sent += PIECE as u64;
                }
                Ok(())
            };
            let a = net::send("GET", url, &[format!("Range: bytes={0}-{1}", from, end - 1)], None, Some(&mut take), &stop);
            match a {
                // 200: a server that ignored the range, fine only from the start
                Ok(a) if a.status == 206 || (a.status == 200 && from == 0) => {}
                Ok(a) if a.status == 200 => return Err(Fail::Item(tr!("OneDrive can't continue a download").into())),
                Ok(a) if a.status < 500 && a.status != 429 => return Err(Fail::Item(tf!("the download was refused (HTTP {0})", a.status))),
                Err(_) if stop() => return Err(Fail::Item("cancelled".into())),
                Ok(_) | Err(_) => {}
            }
            if sent + (buf.len() as u64) < end {
                tries += 1;
                if tries > 4 {
                    return Err(Fail::Abort(tr!("the download was interrupted").into()));
                }
                crate::graph::rest(1 << tries, &stop)?;
            }
        }
        if start == 0 && end == size && !r.hash.is_empty() && hash.finish() != r.hash {
            return Err(Fail::Item(tr!("what was downloaded isn't the file OneDrive listed").into()));
        }
        if !buf.is_empty() {
            call.data(sent, &buf).map_err(Fail::Item)?;
        }
        if start == 0 && end == size {
            self.sh.live.record(Did::Down, &path);
        }
        Ok(())
    }

    /// Wait for a free download.
    fn slot(&self, stop: &dyn Fn() -> bool) -> Result<Slot<'_>, Fail> {
        let mut n = lk(&self.slots);
        while *n >= self.sh.settings().threads.max(4) {
            if stop() {
                return Err(Fail::Item("cancelled".into()));
            }
            n = self.freed.wait_timeout(n, std::time::Duration::from_millis(500)).unwrap_or_else(|e| e.into_inner()).0;
        }
        *n += 1;
        Ok(Slot(self))
    }
}
struct Slot<'a>(&'a Server);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *lk(&self.0.slots) -= 1;
        self.0.freed.notify_one();
    }
}
