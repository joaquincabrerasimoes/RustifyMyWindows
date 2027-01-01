//! Disc images mounted through the optional Windows Virtual Disk API.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::{Mutex, OnceLock};

const VENDOR: GUID = guid(0xec984aec, 0xa0f9, 0x47e9, [0x90, 0x1f, 0x71, 0x41, 0x5a, 0x66, 0x34, 0x5b]);
#[repr(C)]
struct StorageType {
    device: u32,
    vendor: GUID,
}
#[repr(C)]
struct OpenParams {
    version: u32,
    depth: u32,
}
#[repr(C)]
struct AttachParams {
    version: u32,
    reserved: u32,
}
type Open = unsafe extern "system" fn(*const StorageType, *const u16, u32, u32, *const OpenParams, *mut HANDLE) -> u32;
type Attach = unsafe extern "system" fn(HANDLE, *const c_void, u32, u32, *const AttachParams, *mut c_void) -> u32;
type Detach = unsafe extern "system" fn(HANDLE, u32, u32) -> u32;
type Physical = unsafe extern "system" fn(HANDLE, *mut u32, *mut u16) -> u32;
type Dependency = unsafe extern "system" fn(HANDLE, u32, u32, *mut c_void, *mut u32) -> u32;
struct Api {
    open: Open,
    attach: Attach,
    detach: Detach,
    physical: Physical,
    dependency: Dependency,
}
fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let dll = LoadLibraryW(wz("virtdisk.dll").as_ptr());
        if dll == 0 {
            return None;
        }
        let proc = |s: &[u8]| GetProcAddress(dll, s.as_ptr());
        let (o, a, d, p) = (
            proc(b"OpenVirtualDisk\0"),
            proc(b"AttachVirtualDisk\0"),
            proc(b"DetachVirtualDisk\0"),
            proc(b"GetVirtualDiskPhysicalPath\0"),
        );
        let dep = proc(b"GetStorageDependencyInformation\0");
        if o.is_null() || a.is_null() || d.is_null() || p.is_null() || dep.is_null() {
            return None;
        }
        Some(Api {
            open: std::mem::transmute(o),
            attach: std::mem::transmute(a),
            detach: std::mem::transmute(d),
            physical: std::mem::transmute(p),
            dependency: std::mem::transmute(dep),
        })
    })
    .as_ref()
}
fn kind(path: &str) -> Option<u32> {
    match ext_of(file_name(path)).as_str() {
        "iso" | "img" => Some(1),
        "vhd" => Some(2),
        "vhdx" => Some(3),
        _ => None,
    }
}
pub fn is_image(path: &str) -> bool {
    kind(path).is_some()
}
fn checked(path: &str) -> Result<u32, String> {
    let k = kind(path).ok_or_else(|| tr!("This file is not a disk image.").to_string())?;
    if !std::path::Path::new(path).is_absolute() || path.contains(['"', '\0']) {
        return Err(tr!("This disk image path is invalid.").into());
    }
    let a = crate::cloudfiles::attributes(path);
    if a == u32::MAX || a & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Err(tr!("The disk image could not be found.").into());
    }
    if crate::cloudfiles::online_only(a) {
        return Err(tr!("Make this file available offline before mounting it.").into());
    }
    if a & (0x200 | 0x800) != 0 {
        return Err(tr!("Windows cannot mount a compressed or sparse disk image.").into());
    }
    Ok(k)
}
fn error(e: u32) -> String {
    match e {
        2 | 3 => tr!("The disk image could not be found.").into(),
        5 => tr!("Mounting this disk image needs administrator rights.").into(),
        32 | 33 => tr!("The disk image is in use.").into(),
        53 | 67 | 665 | 1231 => tr!("Windows cannot mount this disk image from a network location.").into(),
        618 | 6002 => tr!("Windows cannot mount an image from a compressed or encrypted drive.").into(),
        87 | 1117 | 1392 => tr!("The disk image is damaged or Windows cannot read it.").into(),
        _ => tf!("Windows could not mount the disk image. Error {0}.", e),
    }
}
struct Disk(HANDLE);
impl Drop for Disk {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn open(path: &str, k: u32, access: u32) -> Result<Disk, String> {
    let a = api().ok_or_else(|| tr!("Windows Virtual Disk is not available.").to_string())?;
    let mut h = 0;
    let e = unsafe {
        (a.open)(
            &StorageType { device: k, vendor: VENDOR },
            long_path(path).as_ptr(),
            access,
            0,
            &OpenParams { version: 1, depth: 1 },
            &mut h,
        )
    };
    if e == 0 {
        Ok(Disk(h))
    } else {
        Err(error(e))
    }
}
fn physical(h: HANDLE) -> Option<String> {
    let mut b = [0u16; 512];
    let mut bytes = (b.len() * 2) as u32;
    (unsafe { (api()?.physical)(h, &mut bytes, b.as_mut_ptr()) } == 0).then(|| from_wz(&b))
}
fn letter_for(p: &str) -> Option<char> {
    let lower = p.to_ascii_lowercase();
    let optical = lower.contains("cdrom");
    let number = lower
        .rsplit_once(if optical { "cdrom" } else { "physicaldrive" })?
        .1
        .parse::<u32>()
        .ok()?;
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let h = unsafe {
            CreateFileW(
                wz(&format!(r"\\.\{}:", letter)).as_ptr(),
                0,
                FILE_SHARE_READ | 2,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                0,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            continue;
        }
        let h = Disk(h);
        let mut out = [0u32; 16];
        let mut used = 0;
        let code = if optical { 0x2d1080 } else { 0x560000 };
        let ok = unsafe {
            DeviceIoControl(
                h.0,
                code,
                std::ptr::null(),
                0,
                out.as_mut_ptr().cast(),
                64,
                &mut used,
                std::ptr::null_mut(),
            )
        } != 0;
        if ok && (if optical { out[1] } else { out[2] }) == number {
            return Some(letter);
        }
    }
    None
}
fn mounted(path: &str, k: u32) -> Option<Option<char>> {
    // A permanent attachment requires DETACH access to reopen it.
    let h = open(path, k, 0x80000 | 0x40000).ok()?;
    physical(h.0).map(|p| letter_for(&p))
}
fn mount_inner(path: &str) -> Result<Option<char>, String> {
    let k = checked(path)?;
    if let Some(l) = mounted(path, k) {
        return Ok(l);
    }
    let h = open(path, k, 0x80000 | if k == 1 { 0x10000 } else { 0x20000 })?;
    let e = unsafe {
        (api().unwrap().attach)(
            h.0,
            std::ptr::null(),
            4 | if k == 1 { 1 } else { 0 },
            0,
            &AttachParams { version: 1, reserved: 0 },
            std::ptr::null_mut(),
        )
    };
    if e != 0 {
        return Err(error(e));
    }
    let p = physical(h.0);
    for _ in 0..30 {
        if let Some(l) = p.as_deref().and_then(letter_for) {
            return Ok(Some(l));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(None)
}
fn known() -> &'static Mutex<Vec<(char, String)>> {
    static K: OnceLock<Mutex<Vec<(char, String)>>> = OnceLock::new();
    K.get_or_init(|| Mutex::new(vec![]))
}
#[repr(C)]
struct DependencyEntry {
    flags: u32,
    provider_flags: u32,
    storage: StorageType,
    ancestor: u32,
    device: *const u16,
    host: *const u16,
    volume: *const u16,
    relative: *const u16,
}
fn dependency_string(buf: &[u64], p: *const u16) -> Option<String> {
    let start = buf.as_ptr() as usize;
    let end = start + buf.len() * 8;
    let at = p as usize;
    if at < start || at >= end || at & 1 != 0 {
        return None;
    }
    let len = (end - at) / 2;
    let s = unsafe { std::slice::from_raw_parts(p, len) };
    let n = s.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&s[..n]))
}
fn discover(letter: char) -> Option<String> {
    let a = api()?;
    let name = format!(r"\\.\{}:", letter);
    let h = unsafe {
        CreateFileW(
            wz(&name).as_ptr(),
            0,
            FILE_SHARE_READ | 2,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    let h = Disk(h);
    let mut buf = [0u64; 2048];
    let p = buf.as_mut_ptr().cast::<u32>();
    unsafe { *p = 2 }; // STORAGE_DEPENDENCY_INFO_VERSION_2
    let mut used = 0;
    if unsafe { (a.dependency)(h.0, 1 /* what it is in */, (buf.len() * 8) as u32, p.cast(), &mut used) } != 0 {
        return None;
    }
    let count = unsafe { *p.add(1) } as usize;
    if count == 0 || count > (buf.len() * 8 - 8) / std::mem::size_of::<DependencyEntry>() {
        return None;
    }
    let entries = unsafe { std::slice::from_raw_parts(p.add(2).cast::<DependencyEntry>(), count) };
    for e in entries {
        if !matches!(e.storage.device, 1..=3) || e.storage.vendor != VENDOR {
            continue;
        }
        let (Some(host), Some(relative)) = (dependency_string(&buf, e.host), dependency_string(&buf, e.relative)) else {
            continue;
        };
        let path = format!("{}\\{}", host.trim_end_matches('\\'), relative.trim_start_matches('\\'));
        // The dependency belongs to this volume; opening a VHD for DETACH may itself require elevation.
        if kind(&path) == Some(e.storage.device) && checked(&path).is_ok() {
            return Some(path);
        }
    }
    None
}
pub fn mount(path: &str) {
    let path = path.to_string();
    std::thread::spawn(move || {
        if (kind(&path) == Some(1) || crate::logging::elevated())
            && std::fs::metadata(format!("{}:Zone.Identifier", path)).is_ok()
            && !crate::dialogs::confirm(
                0,
                tr!("Open File - Security Warning"),
                tr!("This disk image came from the Internet. Do you want to mount it?"),
            )
        {
            return;
        }
        let result = if kind(&path).is_some_and(|k| k != 1) && !crate::logging::elevated() {
            match checked(&path) {
                Err(e) => Err(e),
                Ok(k) => {
                    let before = unsafe { GetLogicalDrives() };
                    if crate::cpanel::run_elevated("diskimage", &["mount", &path]) {
                        // (without administrator rights Windows may not say where it is: then the drive that is new)
                        Ok(mounted(&path, k).flatten().or_else(|| new_drive(before)))
                    } else {
                        Err(tr!("The disk image was not mounted.").into())
                    }
                }
            }
        } else {
            mount_inner(&path)
        };
        match result {
            Ok(Some(l)) => {
                let mut k = known().lock().unwrap();
                k.retain(|(o, _)| *o != l);
                k.push((l, path));
                drop(k);
                crate::fm::open_window(crate::vfs::Loc::Local(format!("{l}:\\")), None);
            }
            Ok(None) => crate::dialogs::info(0, tr!("The disk image is mounted, but Windows did not assign it a drive letter.")),
            Err(e) => crate::dialogs::error(0, &e),
        }
    });
}
pub fn elevated(args: &[String]) -> i32 {
    if !crate::logging::elevated() || args.len() < 2 || checked(&args[1]).is_err() {
        return 2;
    }
    if args.len() == 3 && args[0] == "unmount" {
        let Some(letter) = args[2].chars().next().filter(|_| args[2].len() == 1) else {
            return 2;
        };
        if mounted(&args[1], kind(&args[1]).unwrap()) != Some(Some(letter.to_ascii_uppercase())) {
            return 2;
        }
        return if unmount_inner(&args[1]).is_ok() { 0 } else { 1 };
    }
    if args.len() != 2 || args[0] != "mount" {
        return 2;
    }
    if std::fs::metadata(format!("{}:Zone.Identifier", args[1])).is_ok()
        && !crate::dialogs::confirm(
            0,
            tr!("Open File - Security Warning"),
            tr!("This disk image came from the Internet. Do you want to mount it?"),
        )
    {
        return 1;
    }
    if mount_inner(&args[1]).is_ok() {
        0
    } else {
        1
    }
}
/// The image a drive is made of. Asked each time: it may be gone, and its letter another drive's.
fn image_of(letter: char) -> Option<String> {
    let letter = letter.to_ascii_uppercase();
    // (local disks and optical drives only, never a network drive that may not answer)
    if !matches!(unsafe { GetDriveTypeW(wz(&format!("{letter}:\\")).as_ptr()) }, 3 | 5) {
        return None;
    }
    let ours = known().lock().unwrap().iter().find(|(l, _)| *l == letter).map(|(_, p)| p.clone());
    discover(letter).or_else(|| ours.filter(|p| kind(p).and_then(|k| mounted(p, k)).flatten() == Some(letter)))
}
fn new_drive(before: u32) -> Option<char> {
    for _ in 0..30 {
        let new = unsafe { GetLogicalDrives() } & !before;
        if let Some(l) = (0..26).filter(|i| new & (1 << i) != 0).map(|i| (b'A' + i as u8) as char).find(|l| discover(*l).is_some()) {
            return Some(l);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    None
}
pub fn is_image_drive(letter: char) -> bool {
    image_of(letter).is_some()
}
pub fn unmount(letter: char) {
    std::thread::spawn(move || {
        let letter = letter.to_ascii_uppercase();
        let Some(path) = image_of(letter) else { return };
        let result = if kind(&path).is_some_and(|k| k != 1) && !crate::logging::elevated() {
            if crate::cpanel::run_elevated("diskimage", &["unmount", &path, &letter.to_string()]) {
                Ok(())
            } else {
                Err(tr!("The disk image was not ejected.").into())
            }
        } else {
            unmount_inner(&path)
        };
        if let Err(e) = result {
            crate::dialogs::error(0, &e)
        } else {
            known().lock().unwrap().retain(|(l, _)| *l != letter);
        }
    });
}
fn unmount_inner(path: &str) -> Result<(), String> {
    let k = checked(path)?;
    let h = open(path, k, 0x40000)?;
    let e = unsafe { (api().unwrap().detach)(h.0, 0, 0) };
    if e == 0 {
        Ok(())
    } else {
        Err(error(e))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_kinds() {
        assert_eq!(kind("C:\\a.ISO"), Some(1));
        assert_eq!(kind("C:\\a.vhdx"), Some(3));
        assert_eq!(kind("C:\\a.txt"), None);
    }
    #[test]
    fn dependency_pointer_stays_in_buffer() {
        let mut b = [0u64; 4];
        let p = b.as_mut_ptr().cast::<u16>();
        unsafe {
            *p = b'V' as u16;
            *p.add(1) = 0;
        }
        assert_eq!(dependency_string(&b, p), Some("V".into()));
        assert_eq!(dependency_string(&b, std::ptr::null()), None);
    }
}
