//! Opening and saving files, and the copies kept for recovery after a crash.

use crate::doc::*;
use crate::ora;
use crate::pix::*;
use crate::wic::{self, Decoded, Source};
use crate::win::{physical_memory, swap_file, Guid};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Ora,
    Png,
    Jpeg,
    Bmp,
    Gif,
    Tiff,
}

/// The formats that can be saved: name, extensions (the first is the usual one).
pub const FORMATS: &[(Format, &str, &[&str])] = &[
    (Format::Png, "PNG", &["png"]),
    (Format::Ora, "OpenRaster, keeps layers", &["ora"]),
    (Format::Jpeg, "JPEG", &["jpg", "jpeg", "jpe", "jfif"]),
    (Format::Bmp, "Bitmap", &["bmp", "dib"]),
    (Format::Gif, "GIF", &["gif"]),
    (Format::Tiff, "TIFF", &["tif", "tiff"]),
];

/// More that can be opened, when Windows has the codec.
pub const READ_ONLY: &[&str] = &["ico", "cur", "dds", "webp", "heic", "heif", "avif", "jxl", "jxr", "wdp", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf"];

impl Format {
    pub fn of(path: &Path) -> Option<Format> {
        let e = path.extension()?.to_string_lossy().to_lowercase();
        FORMATS.iter().find(|f| f.2.contains(&e.as_str())).map(|f| f.0)
    }
    pub fn info(self) -> &'static (Format, &'static str, &'static [&'static str]) {
        FORMATS.iter().find(|f| f.0 == self).unwrap_or(&FORMATS[0])
    }
    pub fn keeps_alpha(self) -> bool {
        matches!(self, Format::Ora | Format::Png | Format::Tiff | Format::Gif)
    }
    fn wic(self) -> &'static Guid {
        match self {
            Format::Jpeg => &wic::JPEG,
            Format::Bmp => &wic::BMP,
            Format::Gif => &wic::GIF,
            Format::Tiff => &wic::TIFF,
            _ => &wic::PNG,
        }
    }
}

/// The longest side of a picture.
pub const MAX_SIDE: i64 = 65_000;

/// Bytes one picture may take in memory: a part of the computer's.
pub fn max_bytes() -> usize {
    (physical_memory() / 3).clamp(256 << 20, 16 << 30) as usize
}

pub fn check_size(w: i64, h: i64) -> Result<(), String> {
    if w < 1 || h < 1 {
        return Err(tr!("The picture has no size: the file is damaged.").into());
    }
    if w > MAX_SIDE || h > MAX_SIDE || (w * h * 4) as u64 > (max_bytes() as u64).min(4 << 30) {
        return Err(tf!("A picture of {0} x {1} pixels is too large for this computer or for Rusty Paint.", w, h));
    }
    Ok(())
}

pub fn io_text(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => tr!("The file or folder doesn't exist.").into(),
        PermissionDenied => tr!("Windows doesn't allow it: the file is read-only or in use, or the folder is protected.").into(),
        StorageFull => tr!("The disk is full.").into(),
        _ => match e.raw_os_error() {
            Some(32 | 33) => tr!("Another program is using the file.").into(),
            _ => format!("{e}"),
        },
    }
}

/// Time and size of a file, to notice when another program changes it.
pub type Stamp = Option<(SystemTime, u64)>;
pub fn stamp(p: &Path) -> Stamp {
    let m = fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

pub struct Loaded {
    pub state: State,
    pub format: Option<Format>,
    /// What saving over the file would lose.
    pub lost: Vec<String>,
    pub stamp: Stamp,
}

pub fn open(path: &Path) -> Result<Loaded, String> {
    let io = |e: std::io::Error| io_text(&e);
    let stamp = stamp(path);
    let mut f = File::open(path).map_err(io)?;
    let len = f.metadata().map_err(io)?.len();
    if len == 0 {
        return Err(tr!("The file is empty.").into());
    }
    if len > max_bytes() as u64 {
        return Err(tr!("The file is too large.").into());
    }
    let mut head = Vec::new();
    (&mut f).take(64).read_to_end(&mut head).map_err(io)?;
    if ora::is_ora(&head) || (head.starts_with(b"PK") && Format::of(path) == Some(Format::Ora)) {
        f.read_to_end(&mut head).map_err(io)?;
        let (state, lost) = ora::read(&head)?;
        return Ok(Loaded { state, format: Some(Format::Ora), lost, stamp });
    }
    drop(f);
    let d = match wic::decode(&Source::File(path)) {
        Err(e) if head.starts_with(&[0, 0, 1, 0]) => icon_png(&std::fs::read(path).map_err(io)?).ok_or(e)?,
        d => d?,
    };
    let mut state = State::new(d.px.w, d.px.h, CLEAR);
    state.layers[0].opaque = d.px.is_opaque();
    state.layers[0].px = d.px;
    state.dpi = d.dpi;
    Ok(Loaded { state, format: Format::of(path).filter(|f| *f != Format::Ora), lost: d.lost, stamp })
}

/// The largest PNG in an icon: Windows' codec refuses the small ones that other programs write.
fn icon_png(b: &[u8]) -> Option<Decoded> {
    let u = |i: usize, n: usize| Some(b.get(i..i + n)?.iter().rev().fold(0usize, |v, b| v << 8 | *b as usize));
    let (mut best, n) = (None::<Decoded>, u(4, 2)?);
    for i in 0..n.min(256) {
        let at = 6 + i * 16;
        let (len, from) = (u(at + 8, 4)?, u(at + 12, 4)?);
        let Some(png) = b.get(from..from.checked_add(len)?).filter(|p| p.starts_with(b"\x89PNG")) else { continue };
        if let Ok(d) = wic::decode(&Source::Memory(png)) {
            if best.as_ref().is_none_or(|b| d.px.w > b.px.w) {
                best = Some(d);
            }
        }
    }
    let mut d = best?;
    if n > 1 {
        d.lost.push(tf!("only the largest of the icon's {0} pictures is open", n));
    }
    Some(d)
}

/// The picture as one opaque layer, transparent parts white.
fn on_white(b: &Bitmap) -> Bitmap {
    let mut b = b.clone();
    let r = b.rect();
    b.edit(r, |_, _, p| over(WHITE, p, 255));
    b
}

static COUNT: AtomicU32 = AtomicU32::new(0);

/// Save whole or not at all: write a file next to it, check it, then swap.
pub fn save(state: &State, path: &Path, format: Format, quality: f32) -> Result<Stamp, String> {
    let s = state.resolved();
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().ok_or(tr!("That isn't a file name."))?;
    // MoveFileEx would replace a read-only file's contents behind the user's back
    if fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(tr!("The file is read-only.").into());
    }
    let mut tmp = std::ffi::OsString::from("~");
    tmp.push(name);
    tmp.push(format!(".{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let tmp = dir.join(tmp);
    let io = |e: std::io::Error| io_text(&e);
    // never over a file that is already there
    let file = OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(io)?;
    let write = || -> Result<(), String> {
        if format == Format::Ora {
            let w = ora::write(&s, BufWriter::with_capacity(1 << 20, file))?;
            w.into_inner().map_err(|e| io_text(e.error()))?.sync_all().map_err(io)?;
        } else {
            drop(file);
            let mut px = s.flat();
            let alpha = format.keeps_alpha() && !px.is_opaque();
            if !alpha {
                px = on_white(&px);
            }
            wic::encode(&px, s.dpi, format.wic(), quality, alpha, Some(&tmp))?;
            OpenOptions::new().write(true).open(&tmp).and_then(|f| f.sync_all()).map_err(io)?;
        }
        // read it back before the old file goes away
        let back = open(&tmp).map_err(|e| tf!("The file written couldn't be read back: {0}", e))?;
        if (back.state.w, back.state.h) != (s.w, s.h) || (format == Format::Ora && back.state.layers.len() != s.layers.len()) {
            return Err(tr!("The file written isn't right.").into());
        }
        swap_file(&tmp, path).map_err(io)
    };
    let r = write();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r.map(|_| stamp(path))
}

// ---- recovery ----------------------------------------------------------------------------------

/// A folder for copies of the open picture. Each running Rusty Paint has its own files there:
/// `<id>.lock` (held open while it runs), `<id>.ora` and `<id>.txt` (the file it came from).
pub fn recovery_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("RustyPaint").join("recovery")
}

pub struct Recovery {
    dir: PathBuf,
    id: String,
    _lock: File,
}

pub struct Found {
    pub ora: PathBuf,
    pub from: Option<PathBuf>,
    pub when: Option<SystemTime>,
}

impl Recovery {
    pub fn start(dir: &Path) -> Option<Recovery> {
        use std::os::windows::fs::OpenOptionsExt;
        fs::create_dir_all(dir).ok()?;
        let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let id = format!("{t}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        // no sharing: as long as this process lives nobody else can open it
        let lock = OpenOptions::new().write(true).create_new(true).share_mode(0).open(dir.join(format!("{id}.lock"))).ok()?;
        Some(Recovery { dir: dir.into(), id, _lock: lock })
    }
    fn file(&self, ext: &str) -> PathBuf {
        self.dir.join(format!("{}.{ext}", self.id))
    }
    /// Where `save_copy` writes, for another thread.
    pub fn target(&self) -> PathBuf {
        self.file("ora")
    }
    /// The picture is safe: forget the copy.
    pub fn clear(&self) {
        let _ = fs::remove_file(self.file("ora"));
        let _ = fs::remove_file(self.file("txt"));
    }
    /// A normal end.
    pub fn finish(self) {
        self.clear();
        let lock = self.file("lock");
        drop(self);
        let _ = fs::remove_file(lock);
    }
}

pub fn save_copy(state: &State, target: &Path, from: Option<&Path>) -> Result<(), String> {
    save(state, target, Format::Ora, 1.0)?;
    let mut f = File::create(target.with_extension("txt")).map_err(|e| io_text(&e))?;
    f.write_all(from.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default().as_bytes()).map_err(|e| io_text(&e))
}

/// Copies left by a Rusty Paint that no longer runs. Its other leftovers are removed.
pub fn abandoned(dir: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let ext = p.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        if ext == "lock" {
            // fails while its process has it open
            if fs::remove_file(&p).is_ok() && !p.with_extension("ora").exists() {
                let _ = fs::remove_file(p.with_extension("txt"));
            }
        }
    }
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|e| e == "ora") && !p.with_extension("lock").exists() {
            let from = fs::read_to_string(p.with_extension("txt")).ok().filter(|s| !s.is_empty()).map(PathBuf::from);
            out.push(Found { from, when: fs::metadata(&p).and_then(|m| m.modified()).ok(), ora: p });
        }
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.when));
    out
}

pub fn forget(ora: &Path) {
    let _ = fs::remove_file(ora);
    let _ = fs::remove_file(ora.with_extension("txt"));
}
