//! Cloud files (OneDrive and the like, through Windows' Cloud Files API): which files are only
//! online, and "Always keep on this device" / "Free up space". Those two are file attributes, as
//! in Explorer (`attrib +p`, `attrib +u`); the app that syncs the folder does the rest.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::OnceLock;

const PINNED: u32 = 0x80000;
const UNPINNED: u32 = 0x100000;
const RECALL_ON_OPEN: u32 = 0x40000;
const RECALL_ON_DATA_ACCESS: u32 = 0x400000;

/// Reading the file would download it.
pub fn online_only(attrs: u32) -> bool {
    attrs != u32::MAX && attrs & (FILE_ATTRIBUTE_OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}
pub fn attributes(path: &str) -> u32 {
    unsafe { GetFileAttributesW(long_path(path).as_ptr()) }
}

/// Is the path in a folder that some app syncs with cloud files?
fn synced(path: &str) -> bool {
    type Info = unsafe extern "system" fn(*const u16, i32, *mut c_void, u32, *mut u32) -> HRESULT;
    static F: OnceLock<Option<Info>> = OnceLock::new();
    // missing on Windows without the cloud files feature
    let f = F.get_or_init(|| unsafe {
        let m = LoadLibraryW(wz("cldapi.dll").as_ptr());
        if m == 0 {
            return None;
        }
        let p = GetProcAddress(m, b"CfGetSyncRootInfoByPath\0".as_ptr());
        if p.is_null() { None } else { Some(std::mem::transmute::<*const c_void, Info>(p)) }
    });
    let Some(f) = f else { return false };
    let mut id = 0i64; // CF_SYNC_ROOT_BASIC_INFO
    let mut n = 0u32;
    unsafe { f(wz(path).as_ptr(), 0, &mut id as *mut i64 as *mut c_void, 8, &mut n) >= 0 }
}

/// Which of the two commands make sense for these items: (keep, free up).
pub fn choices(paths: &[String]) -> (bool, bool) {
    if !paths.first().is_some_and(|p| synced(p)) {
        return (false, false);
    }
    let mut c = (false, false);
    for p in paths.iter().take(200) {
        let a = attributes(p);
        if a == u32::MAX {
            continue;
        }
        c.0 |= a & PINNED == 0;
        c.1 |= a & FILE_ATTRIBUTE_DIRECTORY != 0 || !(online_only(a) || a & UNPINNED != 0);
    }
    c
}

/// Mark the items, and everything in the folders among them.
pub fn set_keep(paths: Vec<String>, keep: bool) {
    std::thread::Builder::new()
        .name("cloud-pin".into())
        .spawn(move || {
            for p in &paths {
                mark(p, keep);
            }
        })
        .ok();
}
fn mark(path: &str, keep: bool) {
    let a = attributes(path);
    if a == u32::MAX {
        return;
    }
    // read-only, hidden, system, archive, not indexed: the others can't be set this way
    let n = a & (0x1 | 0x2 | 0x4 | 0x20 | 0x2000) | if keep { PINNED } else { UNPINNED };
    unsafe { SetFileAttributesW(long_path(path).as_ptr(), n) };
    if a & FILE_ATTRIBUTE_DIRECTORY != 0 {
        for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| !t.is_symlink()) {
                mark(&e.path().display().to_string(), keep);
            }
        }
    }
}
