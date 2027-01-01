//! The Recycle Bin, on Windows' own files but without its code, which is slow and stops at names
//! it can't handle ("Invalid MS-DOS function" with a file called `nul` anywhere inside a folder).
//!
//! Each drive has a `$Recycle.Bin\<user>` folder. An item in it is two files: `$R<id>`, the item
//! itself, and `$I<id>`, what it was called. Moving one there is a rename, whatever it contains.
//! Windows' Explorer shows and restores what is put here, and the other way around.
use crate::sys::*;
use crate::transfer::{self, Ep, Job, Op, Policy};
use crate::util::*;
use crate::vfs;
use core::ffi::c_void;
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

/// Why an item didn't go to the bin. It is where it was.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// It can't go there, but could be deleted for good.
    NoBin(&'static str),
    /// Administrator rights are needed.
    Rights,
    Other(String),
}

/// Send files and folders to the bin. Blocks, and asks when something is in the way.
pub fn delete(paths: Vec<String>, hwnd: HWND) {
    let mut todo = paths;
    let mut completed = Vec::new();
    loop {
        let eps: Vec<Ep> = todo.iter().cloned().map(Ep::Local).collect();
        let job = transfer::quiet(Op::Recycle, &eps);
        let (failed, done) = put_all(&job, &vfs::user_sid(), &todo);
        completed.extend(done);
        transfer::finish(&job, &eps);
        let of = |f: &dyn Fn(&Why) -> bool| -> Vec<String> { failed.iter().filter(|x| f(&x.1)).map(|x| x.0.clone()).collect() };
        let what = |v: &[String]| if v.len() == 1 { format!("\"{}\"", file_name(&v[0])) } else { tf!("{0} items", v.len()) };

        let rights = of(&|w| *w == Why::Rights);
        if !rights.is_empty() {
            elevate(&rights);
            let left: Vec<String> = rights.into_iter().filter(|p| path_exists(p)).collect();
            if !left.is_empty() {
                crate::dialogs::error(hwnd, &tf!("{0} can't be deleted without administrator rights.", what(&left)));
            }
        }
        let never = of(&|w| matches!(w, Why::NoBin(_)));
        if let Some(Why::NoBin(why)) = failed.iter().map(|x| &x.1).find(|w| matches!(w, Why::NoBin(_))) {
            let ask = tf!("{0} can't go to the Recycle Bin: {1}\n\nDelete permanently? This can't be undone.", what(&never), why);
            if crate::dialogs::confirm(hwnd, tr!("Delete permanently"), &ask) {
                transfer::start(Op::Delete, never.into_iter().map(Ep::Local).collect(), None, Policy::Ask);
            }
        }
        let other = of(&|w| matches!(w, Why::Other(_)));
        let Some(Why::Other(why)) = failed.iter().map(|x| &x.1).find(|w| matches!(w, Why::Other(_))) else { break };
        if !crate::dialogs::confirm(hwnd, tr!("Delete"), &tf!("{0} can't be deleted: {1}\n\nTry again?", what(&other), why)) {
            break;
        }
        todo = other;
    }
    crate::undo::deleted_many(completed);
}

/// The bin of a drive.
struct Bin {
    dir: String,
    /// Bytes it may hold.
    max: u64,
}

/// Put everything in the bins of its drives, several at a time; returns what didn't go.
fn put_all(job: &Job, sid: &str, paths: &[String]) -> (Vec<(String, Why)>, Vec<(String, Receipt)>) {
    let started = now();
    let mut bins: HashMap<String, Result<Bin, Why>> = HashMap::new();
    for p in paths {
        bins.entry(root_of(p)).or_insert_with_key(|root| bin_of(root, sid));
    }
    let found = measure(job, paths);
    job.total_files.store(paths.len() as u64, Relaxed);
    job.phase.store(transfer::RUNNING, Relaxed);
    let failed = Mutex::new(vec![]);
    let done = Mutex::new(vec![]);
    let next = AtomicUsize::new(0);
    transfer::crew(job, &|| paths.len().saturating_sub(next.load(Relaxed)), &|n| {
            while job.wanted(n) && job.go() {
                let i = next.fetch_add(1, Relaxed);
                let Some(p) = paths.get(i) else { break };
                job.set_current(p);
                let r = match &bins[&root_of(p)] {
                    Err(e) => Err(e.clone()),
                    Ok(_) if found[i].online.load(Relaxed) => {
                        // moving it would download it first
                        Err(Why::NoBin(tr!("it is only online, or has files that are. If the service has a recycle bin, like OneDrive, it will be in that one.")))
                    }
                    Ok(b) if found[i].size.load(Relaxed) > b.max => Err(Why::NoBin(tr!("it is bigger than the Recycle Bin."))),
                    Ok(b) => put(p, found[i].size.load(Relaxed), &b.dir),
                };
                match r {
                    Ok(receipt) => done.lock().unwrap_or_else(|e| e.into_inner()).push((p.clone(), receipt)),
                    Err(e) => failed.lock().unwrap_or_else(|e| e.into_inner()).push((p.clone(), e)),
                }
                job.done_files.fetch_add(1, Relaxed);
            }
    });
    for b in bins.values().flatten() {
        make_room(b, started);
    }
    (failed.into_inner().unwrap_or_else(|e| e.into_inner()), done.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// `D:\`, or nothing for a path without a drive.
fn root_of(p: &str) -> String {
    p.get(..3).filter(|r| r.ends_with(":\\")).map(|r| r.to_ascii_uppercase()).unwrap_or_default()
}

#[derive(Default)]
struct Found {
    size: AtomicU64,
    /// Something of it is online only.
    online: AtomicBool,
}
/// The size of each path with everything inside it. Folders are shared out between threads.
fn measure(job: &Job, paths: &[String]) -> Vec<Found> {
    let out: Vec<Found> = paths.iter().map(|_| Found::default()).collect();
    let mut first = vec![];
    for (i, p) in paths.iter().enumerate() {
        let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
        if unsafe { GetFileAttributesExW(long_path(p).as_ptr(), 0, &mut d) } == 0 {
            continue;
        }
        out[i].online.store(crate::cloudfiles::online_only(d.dwFileAttributes), Relaxed);
        if d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            out[i].size.store((d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64, Relaxed);
        } else if !std::fs::symlink_metadata(from_wz(&long_path(p))).is_ok_and(|m| m.file_type().is_symlink()) {
            first.push((i, p.clone()));
        }
    }
    if first.is_empty() {
        return out;
    }
    // folders in the list or being read
    let open = AtomicUsize::new(first.len());
    let list = Mutex::new(first);
    transfer::crew(job, &|| open.load(Relaxed), &|n| {
                while open.load(Relaxed) > 0 && job.wanted(n) && job.go() {
                    let one = list.lock().unwrap_or_else(|e| e.into_inner()).pop();
                    let Some((i, dir)) = one else {
                        std::thread::sleep(std::time::Duration::from_micros(200));
                        continue;
                    };
                    let mut more = vec![];
                    let _ = vfs::for_each_entry(&dir, |fd| {
                        let name = from_wz(&fd.cFileName);
                        if name == "." || name == ".." {
                            return true;
                        }
                        if crate::cloudfiles::online_only(fd.dwFileAttributes) {
                            out[i].online.store(true, Relaxed);
                        }
                        if fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
                            out[i].size.fetch_add((fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64, Relaxed);
                        } else if !is_link(fd) {
                            more.push((i, join_path(&dir, &name)));
                        }
                        true
                    });
                    open.fetch_add(more.len(), Relaxed);
                    list.lock().unwrap_or_else(|e| e.into_inner()).extend(more);
                    open.fetch_sub(1, Relaxed);
                }
    });
    out
}
/// A folder that is another one somewhere else (junction, symbolic link).
fn is_link(fd: &WIN32_FIND_DATAW) -> bool {
    fd.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && fd.dwReserved0 & 0x2000_0000 /*name surrogate*/ != 0
}

#[link(name = "kernel32")]
extern "system" {
    fn GetVolumeNameForVolumeMountPointW(root: *const u16, out: *mut u16, n: u32) -> BOOL;
}
#[link(name = "advapi32")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(s: *const u16, rev: u32, sd: *mut *mut c_void, n: *mut u32) -> BOOL;
}
#[repr(C)]
struct SECURITY_ATTRIBUTES {
    len: u32,
    sd: *mut c_void,
    inherit: BOOL,
}

/// The user's bin on a drive, with what Windows' Recycle Bin properties say about it.
fn bin_of(root: &str, sid: &str) -> Result<Bin, Why> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
    if root.is_empty() || unsafe { GetDriveTypeW(wz(root).as_ptr()) } != DRIVE_FIXED {
        return Err(Why::NoBin(tr!("this drive has none.")));
    }
    let mut b = [0u16; 64];
    // a folder shown as a drive (subst) isn't one
    if unsafe { GetVolumeNameForVolumeMountPointW(wz(root).as_ptr(), b.as_mut_ptr(), 64) } == 0 {
        return Err(Why::NoBin(tr!("this drive has none.")));
    }
    let volume = from_wz(&b);
    let key = format!("{KEY}\\{}", volume.trim_start_matches(r"\\?\Volume").trim_end_matches('\\'));
    let off = reg_get_dword(HKEY_CURRENT_USER, &key, "NukeOnDelete") == Some(1)
        || [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].iter().any(|h| reg_get_dword(*h, r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer", "NoRecycleFiles") == Some(1));
    if off {
        return Err(Why::NoBin(tr!("it is turned off for this drive.")));
    }
    let max = match reg_get_dword(HKEY_CURRENT_USER, &key, "MaxCapacity") {
        Some(mb) => (mb as u64) << 20,
        None => {
            let (mut free, mut total) = (0u64, 0u64);
            unsafe { GetDiskFreeSpaceExW(wz(root).as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
            total / 20
        }
    };
    let dir = format!("{root}$Recycle.Bin\\{sid}");
    make_bin(root, &dir, sid).map_err(Why::Other)?;
    Ok(Bin { dir, max })
}
/// Create the bin of a drive that has none yet, as Windows does: only for its user.
fn make_bin(root: &str, dir: &str, sid: &str) -> Result<(), String> {
    let plain = |p: &str| {
        let a = unsafe { GetFileAttributesW(wz(p).as_ptr()) };
        match a {
            INVALID_FILE_ATTRIBUTES => Ok(false),
            // never through a link to somewhere else
            a if a & FILE_ATTRIBUTE_DIRECTORY == 0 || a & FILE_ATTRIBUTE_REPARSE_POINT != 0 => Err(tr!("the Recycle Bin of this drive is damaged.").to_string()),
            _ => Ok(true),
        }
    };
    let top = format!("{root}$Recycle.Bin");
    let hide = |p: &str| unsafe { SetFileAttributesW(wz(p).as_ptr(), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) };
    if !plain(&top)? {
        if unsafe { CreateDirectoryW(wz(&top).as_ptr(), std::ptr::null_mut()) } == 0 {
            return Err(last_error());
        }
        hide(&top);
    }
    if plain(dir)? {
        return Ok(());
    }
    unsafe {
        let mut sa = SECURITY_ATTRIBUTES { len: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, sd: std::ptr::null_mut(), inherit: 0 };
        let rights = format!("D:PAI(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid})");
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(wz(&rights).as_ptr(), 1, &mut sa.sd, std::ptr::null_mut()) == 0 {
            return Err(last_error());
        }
        let made = CreateDirectoryW(wz(dir).as_ptr(), &mut sa as *mut SECURITY_ATTRIBUTES as *mut c_void) != 0;
        let e = last_error();
        LocalFree(sa.sd as isize);
        if !made {
            return Err(e);
        }
    }
    // what makes Windows' Explorer show it as the bin
    let ini = join_path(dir, "desktop.ini");
    let _ = std::fs::write(&ini, "[.ShellClassInfo]\r\nCLSID={645FF040-5081-101B-9F08-00AA002F954E}\r\nLocalizedResourceName=@%SystemRoot%\\system32\\shell32.dll,-8964\r\n");
    hide(&ini);
    hide(dir);
    Ok(())
}

/// Move one file or folder into a bin.
#[derive(Clone)]
pub struct Receipt { pub info: String, pub item: String }
fn put(path: &str, size: u64, bin: &str) -> Result<Receipt, Why> {
    // the bin shows the type of the file by the extension of $R
    let ext = split_ext(file_name(path)).1;
    let ext = if needs_exact(&format!("C:\\x{ext}")) || ext.len() > 40 { "" } else { ext };
    let (info, item) = write_info(bin, ext, &info_of(path, size)).map_err(Why::Other)?;
    // no copying: a rename does all of it or nothing
    if unsafe { MoveFileExW(long_path(path).as_ptr(), long_path(&item).as_ptr(), 0) } != 0 {
        return Ok(Receipt { info, item });
    }
    let code = unsafe { GetLastError() };
    unsafe { DeleteFileW(wz(&info).as_ptr()) };
    Err(match code {
        17 /*ERROR_NOT_SAME_DEVICE*/ => Why::NoBin(tr!("it is on another drive that is shown in this folder.")),
        32 /*ERROR_SHARING_VIOLATION*/ => Why::Other(tr!("a program is using it.").into()),
        // also what a folder says when a program uses something inside
        ERROR_ACCESS_DENIED if may_delete(path) => Why::Other(tr!("a program is using it, or something inside.").into()),
        ERROR_ACCESS_DENIED => Why::Rights,
        c => Why::Other(error_text(c)),
    })
}
pub fn put_tracked(path: &str) -> Result<Receipt, String> {
    let reason = |e| match e { Why::NoBin(s) => s.to_string(), Why::Rights => tr!("Administrator rights are needed.").into(), Why::Other(s) => s };
    let bin = bin_of(&root_of(path), &vfs::user_sid()).map_err(reason)?;
    fn size(path: &str) -> Result<u64, String> {
        let meta = std::fs::symlink_metadata(from_wz(&long_path(path))).map_err(|e| e.to_string())?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || crate::cloudfiles::online_only(meta.file_attributes()) {
            return Err(tr!("A link or online-only item cannot be moved to the Recycle Bin safely.").into());
        }
        if !meta.is_dir() { return Ok(meta.len()); }
        let mut bytes = 0u64;
        for entry in std::fs::read_dir(from_wz(&long_path(path))).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            bytes = bytes.saturating_add(size(&entry.path().to_string_lossy())?);
        }
        Ok(bytes)
    }
    let size = size(path)?;
    if size > bin.max { return Err(tr!("The item is bigger than the Recycle Bin.").into()); }
    put(path, size, &bin.dir).map_err(reason)
}
pub fn restore_tracked(receipt: &Receipt, path: &str) -> Result<(), String> {
    if path_exists(path) { return Err(tf!("Cannot undo: {0} already exists.", file_name(path))); }
    if let Some(parent) = parent_path(path) { std::fs::create_dir_all(from_wz(&long_path(&parent))).map_err(|e| e.to_string())?; }
    unsafe {
        if MoveFileExW(long_path(&receipt.item).as_ptr(), long_path(path).as_ptr(), 0) == 0 { return Err(last_error()); }
        DeleteFileW(long_path(&receipt.info).as_ptr());
    }
    Ok(())
}
/// This process has the right to delete it.
fn may_delete(path: &str) -> bool {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let h = unsafe { CreateFileW(long_path(path).as_ptr(), 0x10000 /*DELETE*/, share, std::ptr::null_mut(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | 0x0020_0000 /*FILE_FLAG_OPEN_REPARSE_POINT*/, 0) };
    if h == INVALID_HANDLE_VALUE {
        return unsafe { GetLastError() } != ERROR_ACCESS_DENIED;
    }
    unsafe { CloseHandle(h) };
    true
}

/// Write an `$I` with a name nobody uses; returns its path and the one of its `$R`.
fn write_info(bin: &str, ext: &str, data: &[u8]) -> Result<(String, String), String> {
    const ABC: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut n = now() ^ ((std::process::id() as u64) << 40) ^ (COUNT.fetch_add(1, Relaxed) << 24);
    for _ in 0..1000 {
        n = n.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        let mut x = n >> 20;
        let mut id = String::new();
        for _ in 0..6 {
            id.push(ABC[(x % 36) as usize] as char);
            x /= 36;
        }
        let (info, item) = (join_path(bin, &format!("$I{id}{ext}")), join_path(bin, &format!("$R{id}{ext}")));
        if path_exists(&item) {
            continue;
        }
        // creating it takes the name, also from other threads and programs
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&info) {
            Ok(mut f) => {
                if let Err(e) = std::io::Write::write_all(&mut f, data) {
                    drop(f);
                    let _ = std::fs::remove_file(&info);
                    return Err(e.to_string());
                }
                return Ok((info, item));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(tr!("the Recycle Bin has no free name.").into())
}
/// Now, as Windows counts it (100 ns since 1601).
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| (d.as_nanos() / 100) as u64) + 116_444_736_000_000_000
}
/// The `$I` file of Windows 10 and later: version, size, when, length of the path, the path.
fn info_of(path: &str, size: u64) -> Vec<u8> {
    let name = wz(path);
    let mut v = Vec::with_capacity(28 + name.len() * 2);
    v.extend(2u64.to_le_bytes());
    v.extend(size.to_le_bytes());
    v.extend(now().to_le_bytes());
    v.extend((name.len() as u32).to_le_bytes());
    v.extend(name.iter().flat_map(|c| c.to_le_bytes()));
    v
}

/// Over its size, a bin loses what was deleted longest ago, as with Windows. Never what was
/// deleted since `started`.
fn make_room(bin: &Bin, started: u64) {
    let mut items: Vec<vfs::Item> = vfs::list_bin(&bin.dir);
    // (leftovers of Windows only go when the user empties the bin)
    items.retain(|i| i.extra.as_ref().is_some_and(|e| !e.ipath.is_empty()));
    let mut used: u64 = items.iter().map(|i| i.size).sum();
    if used <= bin.max {
        return;
    }
    items.sort_by_key(|i| i.mtime);
    let mut old = vec![];
    for i in items {
        if used <= bin.max || i.mtime >= started {
            break;
        }
        used = used.saturating_sub(i.size);
        old.push(i);
    }
    info!("Recycle Bin {}: full, removing the {} oldest", bin.dir, old.len());
    vfs::recycle_purge(&old);
}

/// Delete everything in the bins, with the Transfers window showing it.
pub fn empty() {
    let items = vfs::list_recycle();
    let eps: Vec<Ep> = items.iter().filter_map(|i| i.extra.as_ref()?.target.as_ref()?.local().map(|p| Ep::Local(p.to_string()))).collect();
    if eps.is_empty() {
        return;
    }
    let job = transfer::start(Op::Delete, eps, None, Policy::Ask);
    std::thread::spawn(move || {
        while !matches!(job.phase.load(Relaxed), transfer::DONE | transfer::CANCELLED) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // the names of what is gone
        for e in items.iter().filter_map(|i| i.extra.as_ref()) {
            if e.target.as_ref().and_then(|t| t.local()).is_some_and(|p| !path_exists(p)) && !e.ipath.is_empty() {
                unsafe { DeleteFileW(long_path(&e.ipath).as_ptr()) };
            }
        }
        crate::app::location_changed("shell:recycle");
    });
}

/// Ask for administrator rights, once, and put these in the user's bin with them.
fn elevate(paths: &[String]) {
    let sid = vfs::user_sid();
    let mut from = 0;
    while from < paths.len() {
        // what fits in a command line
        let mut len = 0;
        let n = paths[from..].iter().take_while(|p| { len += p.len() + 3; len < 30_000 }).count().max(1);
        let mut args = vec![sid.as_str()];
        args.extend(paths[from..from + n].iter().map(|p| p.as_str()));
        if !crate::cpanel::run_elevated("recycle", &args) {
            return;
        }
        from += n;
    }
}
/// The part of `elevate` with administrator rights: the user, and the paths.
pub fn elevated(args: &[String]) -> i32 {
    let Some((sid, paths)) = args.split_first() else { return 1 };
    let fine = sid.starts_with("S-1-") && sid[4..].chars().all(|c| c.is_ascii_digit() || c == '-');
    if !fine || paths.is_empty() || paths.iter().any(|p| root_of(p).is_empty() || is_protected(p) || p.split('\\').any(|s| s == "." || s == "..")) {
        return 1;
    }
    let eps: Vec<Ep> = paths.iter().cloned().map(Ep::Local).collect();
    let job = transfer::sample(Op::Recycle, &eps, "");
    put_all(&job, sid, paths).0.len().min(1) as i32
}
