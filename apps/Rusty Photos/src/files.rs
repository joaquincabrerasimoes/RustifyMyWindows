//! Which files are pictures and videos, their order, their dates, and replacing one safely.

use crate::gui::wz;
use std::cmp::Ordering;
use std::ffi::c_void;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Read by codecs that every Windows has.
pub const PICTURES: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "bmp", "dib", "gif", "tif", "tiff", "ico", "jxr", "wdp"];
/// These need an extension from the Microsoft Store.
pub const EXTRA: &[&str] = &["webp", "heic", "heif", "hif", "avif", "jxl"];
/// Camera RAW, also an extension.
pub const RAW: &[&str] = &["dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "orf", "rw2", "raf", "pef", "srw", "erf", "raw"];
pub const VIDEOS: &[&str] = &["mp4", "m4v", "mov", "avi", "wmv", "mkv", "webm", "3gp", "3g2", "mts", "m2ts", "mpg", "mpeg"];

#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn StrCmpLogicalW(a: *const u16, b: *const u16) -> i32;
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct SystemTime {
    year: u16,
    month: u16,
    weekday: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn FileTimeToSystemTime(ft: *const u64, st: *mut SystemTime) -> i32;
    fn SystemTimeToTzSpecificLocalTime(tz: *const c_void, utc: *const SystemTime, local: *mut SystemTime) -> i32;
    fn ReplaceFileW(replaced: *const u16, replacement: *const u16, backup: *const u16, flags: u32, a: *mut c_void, b: *mut c_void) -> i32;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Picture,
    Video,
}

/// The extension, in small letters.
pub fn extension(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn kind(p: &Path) -> Option<Kind> {
    let e = extension(p);
    let has = |l: &[&str]| l.contains(&e.as_str());
    if has(PICTURES) || has(EXTRA) || has(RAW) {
        Some(Kind::Picture)
    } else if has(VIDEOS) {
        Some(Kind::Video)
    } else {
        None
    }
}

pub fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

/// Sort by file name in Explorer's order (picture2 before picture10), preparing each name once.
pub fn sort_natural<T>(v: &mut [T], name: impl Fn(&T) -> String) {
    v.sort_by_cached_key(|x| Natural(wz(&name(x))));
}
#[derive(PartialEq, Eq)]
struct Natural(Vec<u16>);
impl Ord for Natural {
    fn cmp(&self, o: &Natural) -> Ordering {
        unsafe { StrCmpLogicalW(self.0.as_ptr(), o.0.as_ptr()) }.cmp(&0).then_with(|| self.0.cmp(&o.0))
    }
}
impl PartialOrd for Natural {
    fn partial_cmp(&self, o: &Natural) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub size: u64,
    /// Last change, as seconds since 1970 on this PC's clock.
    pub modified: i64,
    /// When it was taken (or the last change, if the file doesn't say).
    pub date: i64,
    pub video: bool,
    /// Its contents are only in the cloud: reading them would download the file.
    pub online_only: bool,
}

const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
/// FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS
const ONLINE_ONLY: u32 = 0x1000 | 0x4_0000 | 0x40_0000;

/// The pictures and videos of one folder, unsorted, and its subfolders.
pub fn list(dir: &Path) -> std::io::Result<(Vec<Item>, Vec<PathBuf>)> {
    let (mut items, mut dirs) = (vec![], vec![]);
    for e in std::fs::read_dir(dir)?.flatten() {
        let Ok(t) = e.file_type() else { continue };
        // links and junctions can lead back here
        if t.is_symlink() && !e.path().is_file() {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        if m.file_attributes() & HIDDEN_OR_SYSTEM != 0 {
            continue;
        }
        let path = e.path();
        if t.is_dir() {
            dirs.push(path);
        } else if let Some(k) = kind(&path) {
            let modified = local_seconds(m.last_write_time());
            items.push(Item { path, size: m.len(), modified, date: modified, video: k == Kind::Video, online_only: m.file_attributes() & ONLINE_ONLY != 0 });
        }
    }
    Ok((items, dirs))
}

/// The pictures and videos of a folder in Explorer's order.
pub fn neighbours(dir: &Path) -> Vec<Item> {
    let mut v = list(dir).map(|x| x.0).unwrap_or_default();
    sort_natural(&mut v, |i| name(&i.path));
    v
}

// ---- dates ----

/// Days since 1970 of a date (proleptic Gregorian).
pub fn days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m as i64 + if m > 2 { -3 } else { 9 }) + 2) / 5 + d as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// Year, month and day of a number of days since 1970.
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// A FILETIME as seconds since 1970 on this PC's clock, with the time zone of that date.
pub fn local_seconds(filetime: u64) -> i64 {
    let (mut utc, mut local) = (SystemTime::default(), SystemTime::default());
    let ok = unsafe { FileTimeToSystemTime(&filetime, &mut utc) != 0 && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0 };
    if !ok {
        return (filetime / 10_000_000) as i64 - 11_644_473_600;
    }
    days(local.year as i64, local.month as u32, local.day as u32) * 86400 + local.hour as i64 * 3600 + local.minute as i64 * 60 + local.second as i64
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// June 2024
pub fn month_text(seconds: i64) -> String {
    let (y, m, _) = civil(seconds.div_euclid(86400));
    format!("{} {y}", MONTHS[m as usize - 1])
}

/// 12 June 2024, 14:33
pub fn date_text(seconds: i64) -> String {
    let (y, m, d) = civil(seconds.div_euclid(86400));
    let s = seconds.rem_euclid(86400);
    format!("{d} {} {y}, {:02}:{:02}", MONTHS[m as usize - 1], s / 3600, s / 60 % 60)
}

pub fn size_text(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["bytes", "KB", "MB", "GB"] {
        if v < 1024.0 || unit == "GB" {
            return if unit == "bytes" { format!("{n} bytes") } else { format!("{v:.1} {unit}") };
        }
        v /= 1024.0;
    }
    String::new()
}

// ---- writing ----

/// A name next to a file for writing its new version.
fn temp_name(target: &Path) -> PathBuf {
    let base = format!(".{}.{}", name(target), std::process::id());
    (0..).map(|i| target.with_file_name(format!("{base}-{i}.tmp"))).find(|p| !p.exists()).unwrap()
}

/// Write a file whole or not at all: `write` makes a new file next to it, which takes its place
/// once it is complete.
pub fn replace<T>(target: &Path, write: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
    let new = temp_name(target);
    let gone = |e: String| {
        let _ = std::fs::remove_file(&new);
        e
    };
    let out = write(&new).map_err(gone)?;
    let synced = std::fs::OpenOptions::new().write(true).open(&new).and_then(|f| f.sync_all());
    synced.map_err(|e| gone(format!("The file couldn't be written: {e}")))?;
    let old_there = target.exists();
    // ReplaceFileW keeps the old file's permissions and creation date
    if old_there && unsafe { ReplaceFileW(wz(&target.to_string_lossy()).as_ptr(), wz(&new.to_string_lossy()).as_ptr(), std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut()) } != 0 {
        return Ok(out);
    }
    if let Err(e) = std::fs::rename(&new, target) {
        // never delete the only copy left
        if old_there && !target.exists() {
            return Err(format!("The new picture is in {}, but it couldn't be renamed: {e}", new.display()));
        }
        return Err(gone(format!("The file couldn't be replaced: {e}")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(kind(Path::new("a.JPG")), Some(Kind::Picture));
        assert_eq!(kind(Path::new("a.b.HeIc")), Some(Kind::Picture));
        assert_eq!(kind(Path::new("a.mov")), Some(Kind::Video));
        assert_eq!(kind(Path::new("jpg")), None);
        assert_eq!(kind(Path::new("a.txt")), None);
    }

    #[test]
    fn explorer_order() {
        let mut v: Vec<String> = ["b10.png", "b2.png", "a.png", "B1.png", "b02.png"].map(String::from).to_vec();
        sort_natural(&mut v, |s| s.clone());
        assert_eq!(v[0], "a.png");
        assert_eq!(v[1], "B1.png");
        assert_eq!(v[4], "b10.png");
    }

    #[test]
    fn calendar() {
        assert_eq!(days(1970, 1, 1), 0);
        assert_eq!(days(2024, 2, 29), 19782);
        for d in (-200_000..200_000).step_by(17) {
            let (y, m, dd) = civil(d);
            assert_eq!(days(y, m, dd), d);
        }
        assert_eq!(date_text(1_718_202_785), "12 June 2024, 14:33");
        assert_eq!(month_text(-1), "December 1969");
    }

    #[test]
    fn replaced_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("rusty-photos-replace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.txt");
        std::fs::write(&f, "old").unwrap();
        let r: Result<(), String> = replace(&f, |p| {
            std::fs::write(p, "half").unwrap();
            Err("the encoder failed".into())
        });
        assert!(r.is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "old");
        replace(&f, |p| std::fs::write(p, "new").map_err(|e| e.to_string())).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new");
        replace(&dir.join("b.txt"), |p| std::fs::write(p, "b").map_err(|e| e.to_string())).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "no temporary files left");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
