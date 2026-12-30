//! Which icon each of our programs shows: ours, or the one of the Windows program it stands in for.
//!
//! Windows' icons are read from this PC's Windows, never shipped. Choosing one writes it to
//! `app-icons\<id>.ico` in the config folder, and that file is the choice: while it's there the program
//! uses it, without it it has its own icon. The other programs (shared/gui.rs, Rusty Task Manager) look
//! for the file with the name of their exe. `message()` tells every window that it changed.
use crate::sys::*;
use crate::thumbs::{self, Thumb};
use crate::util::*;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub struct App {
    /// Name of its .ico. For a program of its own: its exe, without ".exe".
    pub id: &'static str,
    /// On the page.
    pub name: &'static str,
    /// Its shortcut in the Start menu; empty when it has none.
    shortcut: &'static str,
    exe: &'static str,
    /// Resource of our icon in the exe.
    icon: u16,
    /// Of windows that are a program of their own but not an exe of their own.
    aumid: &'static str,
    sources: &'static [Source],
}
/// Where Windows has its icon, the best first, and what it is.
enum Source {
    /// A file with icons: which one (negative: resource id).
    File(&'static str, i32, &'static str),
    /// A packaged app: name of the package, id of the app in it (empty: the first).
    Package(&'static str, &'static str, &'static str),
}
use Source::{File, Package};

const SELF: &str = "rusty-explorer.exe";
pub const APPS: [App; 10] = [
    App { id: "rusty-explorer", name: "Folders", shortcut: "Rusty Explorer", exe: SELF, icon: ICON_APP, aumid: "", sources: &[File(r"%SystemRoot%\explorer.exe", 0, "File Explorer")] },
    App {
        id: "control-panel",
        name: "Control Panel",
        shortcut: "",
        exe: SELF,
        icon: ICON_CONTROL_PANEL,
        aumid: crate::applink::CONTROL_PANEL,
        sources: &[File(r"%SystemRoot%\System32\imageres.dll", -27, "Control Panel"), File(r"%SystemRoot%\System32\control.exe", 0, "Control Panel")],
    },
    App { id: "rusty-taskmanager", name: "Rusty Task Manager", shortcut: "Rusty Task Manager", exe: "rusty-taskmanager.exe", icon: 1, aumid: "", sources: &[File(r"%SystemRoot%\System32\Taskmgr.exe", 0, "Task Manager")] },
    App {
        id: "rusty-paint",
        name: "Rusty Paint",
        shortcut: "Rusty Paint",
        exe: "rusty-paint.exe",
        icon: 1,
        aumid: "",
        sources: &[Package("Microsoft.Paint", "", "Paint"), File(r"%SystemRoot%\System32\mspaint.exe", 0, "Paint")],
    },
    App {
        id: "rusty-photos",
        name: "Rusty Photos",
        shortcut: "Rusty Photos",
        exe: "rusty-photos.exe",
        icon: 1,
        aumid: "",
        sources: &[Package("Microsoft.Windows.Photos", "", "Photos"), File(r"%ProgramFiles%\Windows Photo Viewer\PhotoViewer.dll", 0, "Windows Photo Viewer")],
    },
    App {
        id: "rusty-camera",
        name: "Rusty Camera",
        shortcut: "Rusty Camera",
        exe: "rusty-camera.exe",
        icon: 1,
        aumid: "",
        sources: &[Package("Microsoft.WindowsCamera", "", "Camera"), File(r"%SystemRoot%\System32\imageres.dll", -46, "Windows' picture of a camera")],
    },
    App {
        id: "rusty-calculator",
        name: "Rusty Calculator",
        shortcut: "Rusty Calculator",
        exe: "rusty-calculator.exe",
        icon: 1,
        aumid: "",
        sources: &[Package("Microsoft.WindowsCalculator", "", "Calculator"), File(r"%SystemRoot%\System32\calc.exe", 0, "Calculator")],
    },
    App {
        id: "rusty-notepad",
        name: "Rusty Notepad",
        shortcut: "Rusty Notepad",
        exe: "rusty-notepad.exe",
        icon: 1,
        aumid: "",
        sources: &[Package("Microsoft.WindowsNotepad", "", "Notepad"), File(r"%SystemRoot%\System32\notepad.exe", 0, "Notepad"), File(r"%SystemRoot%\notepad.exe", 0, "Notepad")],
    },
    App {
        id: "snipping-tool",
        name: "Rusty Snipping Tool",
        shortcut: "Rusty Snipping Tool",
        exe: SELF,
        icon: ICON_SNIP,
        aumid: crate::applink::SNIPPING_TOOL,
        sources: &[Package("Microsoft.ScreenSketch", "", "Snipping Tool"), File(r"%SystemRoot%\System32\SnippingTool.exe", 0, "Snipping Tool")],
    },
    App {
        id: "calendar",
        name: "Calendar",
        shortcut: "",
        exe: SELF,
        icon: ICON_CALENDAR,
        aumid: crate::applink::CALENDAR,
        // Windows 11 has no Calendar app any more
        sources: &[Package("microsoft.windowscommunicationsapps", "microsoft.windowslive.calendar", "Calendar"), File(r"%SystemRoot%\System32\timedate.cpl", 0, "Date and Time")],
    },
];
const SIZES: [i32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

#[link(name = "user32")]
extern "system" {
    fn PrivateExtractIconsW(file: *const u16, index: i32, cx: i32, cy: i32, icons: *mut HICON, ids: *mut u32, n: u32, flags: u32) -> u32;
}
#[link(name = "shell32")]
extern "system" {
    fn Shell_GetCachedImageIndexW(file: *const u16, index: i32, flags: u32) -> i32;
}

// ------------------------------------------------------------------ the choice
fn path_of(i: usize) -> String {
    format!(r"{}\app-icons\{}.ico", crate::config::config_dir(), APPS[i].id)
}
/// The file with Windows' icon, when that is the one chosen.
fn chosen(i: usize) -> Option<String> {
    Some(path_of(i)).filter(|p| path_exists(p))
}
pub fn is_windows(i: usize) -> bool {
    chosen(i).is_some()
}
/// The exe of an app: this one, or where the installer puts it. None when it isn't installed.
pub fn exe_of(i: usize) -> Option<String> {
    let a = &APPS[i];
    if a.exe == SELF {
        return Some(exe_path());
    }
    let beside = parent_path(&exe_path()).and_then(|d| parent_path(&d));
    [beside, Some(expand_env(r"%ProgramFiles%\Rustify My Windows"))].into_iter().flatten().map(|d| join_path(&join_path(&d, a.name), a.exe)).find(|p| path_exists(p))
}
/// Whether to offer it on the page.
pub fn installed(i: usize) -> bool {
    exe_of(i).is_some()
}

/// The app with one of this exe's icons (`ICON_*`).
pub fn of_icon(icon: u16) -> usize {
    APPS.iter().position(|a| a.exe == SELF && a.icon == icon).unwrap_or(0)
}
/// The app behind an entry of Start or a pin (`name`: what it is called, may be empty) or a path: an exe, a
/// shortcut, an id with or without `shell:AppsFolder\`.
pub fn find(name: &str, path: &str) -> Option<usize> {
    let p = path.to_ascii_lowercase();
    let p = p.strip_prefix("shell:appsfolder\\").unwrap_or(&p);
    let file = file_name(p);
    let link = file.strip_suffix(".lnk");
    // the name first: the shortcut of the Snipping Tool starts the exe of the folders
    let called = |n: &str| !n.is_empty() && APPS.iter().any(|a| a.shortcut.eq_ignore_ascii_case(n));
    if let Some(n) = [Some(name), link].into_iter().flatten().find(|n| called(*n)) {
        return APPS.iter().position(|a| a.shortcut.eq_ignore_ascii_case(n));
    }
    if link.is_some() || p.is_empty() {
        return None;
    }
    APPS.iter().position(|a| !a.aumid.is_empty() && a.aumid.eq_ignore_ascii_case(p)).or_else(|| APPS.iter().position(|a| a.exe == file))
}
/// The app of a window, by its exe and id.
pub fn of_window(exe: &str, aumid: Option<&str>) -> Option<usize> {
    aumid.and_then(|a| APPS.iter().position(|x| x.aumid.eq_ignore_ascii_case(a) && !a.is_empty())).or_else(|| find("", exe))
}

// ------------------------------------------------------------------ the icons
/// The chosen icon at this size. Kept for the life of the process: don't destroy it. 0 when there is none.
pub fn hicon(i: usize, px: i32) -> HICON {
    match chosen(i) {
        Some(p) => match kept(i, px, true, || unsafe { LoadImageW(0, wz(&p).as_ptr() as usize, 1 /*IMAGE_ICON*/, px, px, 0x10 /*LR_LOADFROMFILE*/) } as HICON) {
            0 => ours(i, px),
            h => h,
        },
        None => ours(i, px),
    }
}
/// Our own icon.
pub fn ours(i: usize, px: i32) -> HICON {
    kept(i, px, false, || {
        if APPS[i].exe == SELF {
            return unsafe { LoadImageW(hinst(), APPS[i].icon as usize, 1, px, px, 0) } as HICON;
        }
        exe_of(i).map_or(0, |p| extract(&p, 0, px))
    })
}
fn kept(i: usize, px: i32, windows: bool, make: impl FnOnce() -> HICON) -> HICON {
    static KEPT: Mutex<Vec<((usize, i32, bool), HICON)>> = Mutex::new(Vec::new());
    if let Some(k) = KEPT.lock().unwrap().iter().find(|k| k.0 == (i, px, windows)) {
        return k.1;
    }
    let h = make();
    if h != 0 {
        KEPT.lock().unwrap().push(((i, px, windows), h));
    }
    h
}
/// An icon of a file, for the caller to destroy; 0: it has none.
pub fn extract(file: &str, index: i32, px: i32) -> HICON {
    let (mut h, mut id) = (0, 0);
    let n = unsafe { PrivateExtractIconsW(wz(file).as_ptr(), index, px, px, &mut h, &mut id, 1, 0) };
    if n == 0 || n == u32::MAX {
        0
    } else {
        h
    }
}
/// The first icon of a file that isn't ours to choose (a plugin's), kept for the next time; another `version` of it
/// is read again. None: it has none.
pub fn of_file(file: &str, version: &str, px: i32) -> Option<HICON> {
    nth_of_file(file, 0, version, px)
}
pub fn nth_of_file(file: &str, index: i32, version: &str, px: i32) -> Option<HICON> {
    #[link(name = "shell32")]
    extern "system" {
        fn SHDefExtractIconW(file: *const u16, index: i32, flags: u32, large: *mut HICON, small: *mut HICON, size: u32) -> i32;
    }
    type Kept = Vec<((String, i32, String, i32), HICON)>;
    static ICONS: Mutex<Kept> = Mutex::new(Vec::new());
    let key = (file.to_string(), index, version.to_string(), px);
    let mut v = ICONS.lock().unwrap();
    let icon = match v.iter().find(|x| x.0 == key) {
        Some(x) => x.1,
        None => {
            let mut h: HICON = 0;
            if unsafe { SHDefExtractIconW(wz(&key.0).as_ptr(), index, 0, &mut h, std::ptr::null_mut(), px as u32) } != 0 {
                h = 0;
            }
            v.push((key, h));
            h
        }
    };
    (icon != 0).then_some(icon)
}
/// The chosen icon in the system's image list, when it's Windows': our own is the one the shell finds anyway.
pub fn index(name: &str, path: &str) -> Option<i32> {
    // Windows' Control Panel and Settings open our Control Panel, and look like it. With Windows' icons
    // chosen, each keeps its own
    let settings = crate::taskbar::opens_settings(path);
    if settings || path.to_ascii_lowercase().trim_start_matches("shell:appsfolder\\") == "microsoft.windows.controlpanel" {
        if chosen(of_icon(ICON_CONTROL_PANEL)).is_some() {
            return None;
        }
        return Some(unsafe { Shell_GetCachedImageIndexW(wz(&exe_path()).as_ptr(), -(ICON_CONTROL_PANEL as i32), 0) }).filter(|i| *i >= 0);
    }
    // the same for the entries of Start that open ours (not for the files themselves)
    if let Some(a) = Some(path).filter(|_| !name.is_empty()).and_then(crate::standin::of) {
        let i = a.icon();
        if chosen(i).is_some() {
            return None;
        }
        let at = if APPS[i].exe == SELF { -(APPS[i].icon as i32) } else { 0 };
        return Some(unsafe { Shell_GetCachedImageIndexW(wz(&exe_of(i)?).as_ptr(), at, 0) }).filter(|i| *i >= 0);
    }
    let file = chosen(find(name, path)?)?;
    Some(unsafe { Shell_GetCachedImageIndexW(wz(&file).as_ptr(), 0, 0) }).filter(|i| *i >= 0)
}
/// The first icon inside of a file, in the system's image list. For a .dll the shell only has the picture of its type.
pub fn inside(file: &str) -> Option<i32> {
    Some(unsafe { Shell_GetCachedImageIndexW(wz(file).as_ptr(), 0, 0) }).filter(|i| *i >= 0)
}
/// Where Windows finds the icon of one of our windows ("file,index").
pub fn location(icon: u16) -> String {
    chosen(of_icon(icon)).map_or_else(|| format!("{},-{icon}", exe_path()), |p| format!("{p},0"))
}

/// An icon of Windows, in the sizes it has.
pub struct Found {
    pub what: &'static str,
    sizes: Vec<Thumb>,
}
impl Found {
    /// The one to make `px` pixels of.
    pub fn at(&self, px: i32) -> Option<&Thumb> {
        self.sizes.iter().find(|t| t.w >= px).or(self.sizes.last())
    }
}
static FOUND: Mutex<Vec<Option<Arc<Found>>>> = Mutex::new(Vec::new());
/// Read Windows' icons (on a thread: from the disk).
pub fn load() {
    let v = APPS.iter().map(|a| a.sources.iter().find_map(read).map(Arc::new)).collect();
    *FOUND.lock().unwrap() = v;
}
/// Windows' icon for an app. None before `load` is done, or when this Windows doesn't have it.
pub fn windows(i: usize) -> Option<Arc<Found>> {
    FOUND.lock().unwrap().get(i)?.clone()
}
fn read(s: &Source) -> Option<Found> {
    let (sizes, what) = match *s {
        File(path, index, what) => {
            let path = expand_env(path);
            if !path_exists(&path) {
                return None;
            }
            let one = |px: i32| {
                let h = extract(&path, index, px);
                let t = thumbs::from_icon(h);
                if h != 0 {
                    unsafe { DestroyIcon(h) };
                }
                t
            };
            (SIZES.into_iter().filter_map(one).collect(), what)
        }
        Package(name, app, what) => (logo(name, app)?, what),
    };
    Some(Found { what, sizes }).filter(|f| !f.sizes.is_empty())
}
/// The icon of a packaged app, from the pictures in its folder.
fn logo(package: &str, app: &str) -> Option<Vec<Thumb>> {
    let mut files = package_files(package, None, app)?.files;
    files.retain(|f| matches!(f.0, Picture::Bare | Picture::Sized));
    if files.iter().any(|f| f.0 == Picture::Bare) {
        files.retain(|f| f.0 == Picture::Bare);
    }
    let one = |px: i32| {
        // that size, or the next larger one made smaller
        let f = files.iter().find(|f| f.1 >= px)?;
        thumbs::from_memory(&std::fs::read(&f.2).ok()?, px).filter(|t| t.w == px && t.h == px)
    };
    Some(SIZES.into_iter().filter_map(one).collect())
}

/// What a picture of a package is for.
#[derive(Clone, Copy, PartialEq)]
enum Picture {
    /// "unplated": to be seen without a colored square behind it.
    Bare,
    /// The same, for light backgrounds.
    BareLight,
    /// An icon of a certain size.
    Sized,
    /// The one for tiles, with an empty border.
    Tile,
}
struct Pictures {
    /// What it is for, its size and its path; the smallest first.
    files: Vec<(Picture, i32, String)>,
    /// The app asks for a color of its own behind the pictures that aren't "unplated".
    colored: bool,
}
/// The folder of a package. `publisher`: the last part of its family name, when it is known.
pub fn package_root(package: &str, publisher: Option<&str>) -> Option<String> {
    const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    // Name_Version_Architecture_Resource_Publisher; the resource is empty for the app itself
    let version = |full: &str| -> Option<Vec<u32>> {
        let f: Vec<&str> = full.split('_').collect();
        let same = f.len() == 5 && f[0].eq_ignore_ascii_case(package) && f[3].is_empty() && publisher.is_none_or(|p| f[4].eq_ignore_ascii_case(p));
        same.then(|| f[1].split('.').map(|n| n.parse().unwrap_or(0)).collect())
    };
    let full = crate::cpanel::reg_keys(HKEY_CURRENT_USER, PACKAGES).into_iter().filter_map(|k| Some((version(&k)?, k))).max()?.1;
    reg_get_string(HKEY_CURRENT_USER, &format!("{PACKAGES}\\{full}"), "PackageRootFolder")
}
/// The pictures of a packaged app.
fn package_files(package: &str, publisher: Option<&str>, app: &str) -> Option<Pictures> {
    let root = package_root(package, publisher)?;
    let xml = String::from_utf8_lossy(&std::fs::read(join_path(&root, "AppxManifest.xml")).ok()?).into_owned();
    // (this keeps every byte where it is)
    let low = xml.to_ascii_lowercase();
    let from = if app.is_empty() { 0 } else { low.find(&format!("id=\"{}\"", app.to_ascii_lowercase()))? };
    let value = |range: std::ops::Range<usize>, key: &str| -> Option<String> {
        let at = range.start + low[range.clone()].find(key)? + key.len();
        Some(xml[at..at + xml[at..].find('"')?].to_string())
    };
    const KEY: &str = "square44x44logo=\"";
    let at = from + low[from..].find(KEY)?;
    let base = join_path(&root, &value(at..low.len(), KEY)?.replace('/', "\\"));
    let element = low[..at].rfind('<')?..at + low[at..].find('>')?;
    let colored = value(element, "backgroundcolor=\"").is_some_and(|c| !c.eq_ignore_ascii_case("transparent"));
    // the picture is there as "Logo.targetsize-32_altform-unplated.png" and so on
    let stem = format!("{}.", split_ext(file_name(&base)).0.to_lowercase());
    let dir = parent_path(&base)?;
    let mut files = vec![];
    for f in std::fs::read_dir(&dir).ok()?.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let low = name.to_lowercase();
        let Some(rest) = low.strip_prefix(&stem).filter(|r| r.ends_with("png") && !r.contains("contrast")) else { continue };
        let number = |key: &str| -> Option<i32> { rest[rest.find(key)? + key.len()..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok() };
        let (kind, px) = match (number("targetsize-"), number("scale-")) {
            (Some(px), _) if rest.contains("altform-unplated") => (Picture::Bare, px),
            (Some(px), _) if rest.contains("lightunplated") => (Picture::BareLight, px),
            (Some(px), _) => (Picture::Sized, px),
            (None, Some(scale)) => (Picture::Tile, 44 * scale / 100),
            (None, None) if rest == "png" => (Picture::Tile, 44),
            _ => continue,
        };
        files.push((kind, px, join_path(&dir, &name)));
    }
    files.sort_by_key(|f| f.1);
    Some(Pictures { files, colored })
}

// ------------------------------------------------------------------ packaged apps
// Windows draws a square in the accent color behind the icon of a packaged app that has no "unplated"
// picture, which shows as colored corners on a taskbar. So their icons are read from the package; they
// have numbers of their own, that `icons` takes like the ones of the system's image list.
const PACKAGED: i32 = 0x4000_0000;
struct Packaged {
    /// Family_publisher!App, lower case.
    id: String,
    /// None: Windows' icon is the one to use.
    pictures: Option<Pictures>,
    made: Vec<((i32, bool), HICON)>,
}
static KNOWN: Mutex<Vec<Packaged>> = Mutex::new(Vec::new());

/// The number of a packaged app's own icon, by its id (with or without `shell:AppsFolder\`). None: it isn't a
/// packaged app, or its icon is better taken from Windows. The first time it reads the package's folder.
pub fn packaged(id: &str) -> Option<i32> {
    let low = id.to_ascii_lowercase();
    let low = low.strip_prefix("shell:appsfolder\\").unwrap_or(&low);
    let (family, app) = low.split_once('!')?;
    let (name, publisher) = family.rsplit_once('_')?;
    let mut known = KNOWN.lock().unwrap();
    let at = match known.iter().position(|k| k.id == low) {
        Some(i) => i,
        None => {
            let pictures = package_files(name, Some(publisher), app).filter(|p| {
                let bare = p.files.iter().any(|f| matches!(f.0, Picture::Bare | Picture::BareLight));
                bare || !p.colored && !p.files.is_empty()
            });
            known.push(Packaged { id: low.to_string(), pictures, made: vec![] });
            known.len() - 1
        }
    };
    known[at].pictures.is_some().then_some(PACKAGED + at as i32)
}
pub fn is_packaged(index: i32) -> bool {
    index >= PACKAGED
}
/// The icon with a number of `packaged`, kept for the life of the process: don't destroy it. 0: it can't be read.
pub fn packaged_icon(index: i32, px: i32) -> HICON {
    let light = !crate::gfx::is_dark();
    let mut known = KNOWN.lock().unwrap();
    let Some(k) = known.get_mut((index - PACKAGED) as usize) else { return 0 };
    if let Some(m) = k.made.iter().find(|m| m.0 == (px, light)) {
        return m.1;
    }
    let h = k.pictures.as_ref().and_then(|p| packaged_picture(&p.files, px, light)).unwrap_or(0);
    k.made.push(((px, light), h));
    h
}
fn packaged_picture(files: &[(Picture, i32, String)], px: i32, light: bool) -> Option<HICON> {
    let order = if light { [Picture::BareLight, Picture::Bare] } else { [Picture::Bare, Picture::BareLight] };
    let kind = order.into_iter().chain([Picture::Sized, Picture::Tile]).find(|k| files.iter().any(|f| f.0 == *k))?;
    let of_kind = || files.iter().filter(|f| f.0 == kind);
    let f = of_kind().find(|f| f.1 >= px).or(of_kind().last())?;
    let t = thumbs::from_memory(&std::fs::read(&f.2).ok()?, px).filter(|t| t.w > 0 && t.h > 0 && t.w <= px && t.h <= px)?;
    // in the middle, when it is smaller
    let mut all = vec![0u32; (px * px) as usize];
    let (x, y) = (((px - t.w) / 2) as usize, ((px - t.h) / 2) as usize);
    for (i, row) in t.pixels().chunks_exact(t.w as usize).enumerate() {
        let at = (y + i) * px as usize + x;
        all[at..at + row.len()].copy_from_slice(row);
    }
    #[link(name = "user32")]
    extern "system" {
        fn CreateIconFromResourceEx(bits: *const u8, n: u32, icon: BOOL, version: u32, cx: i32, cy: i32, flags: u32) -> HICON;
    }
    let image = icon_image(px, px, &all);
    let h = unsafe { CreateIconFromResourceEx(image.as_ptr(), image.len() as u32, 1, 0x0003_0000, px, px, 0) };
    (h != 0).then_some(h)
}

/// A picture as icon files have it: a bitmap without its file header, then an empty mask.
fn icon_image(w: i32, h: i32, px: &[u32]) -> Vec<u8> {
    let mut data: Vec<u8> = vec![];
    // BITMAPINFOHEADER; the height counts the mask too
    for v in [40u32, w as u32, h as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        data.extend(v.to_le_bytes());
    }
    for row in px.chunks(w as usize).rev() {
        for &p in row {
            // icons have straight alpha
            let a = p >> 24;
            let c = |s: u32| if a == 0 { 0 } else { (((p >> s & 255) * 255 + a / 2) / a).min(255) as u8 };
            data.extend([c(0), c(8), c(16), a as u8]);
        }
    }
    data.resize(data.len() + ((w as usize + 31) / 32 * 4) * h as usize, 0);
    data
}

/// An .ico file: a table, then each picture as a bitmap without its file header.
fn ico(sizes: &[Thumb]) -> Vec<u8> {
    let mut table: Vec<u8> = [0u16, 1, sizes.len() as u16].iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut data: Vec<u8> = vec![];
    for t in sizes {
        let start = data.len();
        data.extend(icon_image(t.w, t.h, t.pixels()));
        // 0 stands for 256
        table.extend([t.w as u8, t.h as u8, 0, 0, 1, 0, 32, 0]);
        table.extend(((data.len() - start) as u32).to_le_bytes());
        table.extend(((6 + 16 * sizes.len() + start) as u32).to_le_bytes());
    }
    table.extend(data);
    table
}

// ------------------------------------------------------------------ changing it
/// Give an app (None: all of them) Windows' icon or ours, and tell every window. Returns at once.
pub fn choose(which: Option<usize>, windows_icon: bool) {
    std::thread::spawn(move || {
        com_init();
        for i in (0..APPS.len()).filter(|i| which.is_none_or(|w| w == *i)) {
            let path = path_of(i);
            let r = if !windows_icon {
                if !path_exists(&path) {
                    continue;
                }
                std::fs::remove_file(&path)
            } else {
                let Some(f) = windows(i) else { continue };
                std::fs::create_dir_all(parent_path(&path).unwrap_or_default()).and_then(|_| std::fs::write(&path, ico(&f.sizes)))
            };
            if let Err(e) = r {
                warn!("icon of {}: {e}", APPS[i].name);
            }
            // SHCNE_UPDATEITEM
            unsafe { SHChangeNotify(0x2000, SHCNF_PATHW, wz(&path).as_ptr() as _, std::ptr::null()) };
        }
        let stamp = unsafe { GetTickCount64() } as isize;
        // first the windows get their icon, then the taskbars ask for it
        for step in [0, 1] {
            let mut r = 0;
            unsafe { SendMessageTimeoutW(HWND_BROADCAST, message(), step, stamp, SMTO_ABORTIFHUNG, 200, &mut r) };
        }
    });
}
/// Sent to every window when an icon changed. wParam 0: take the new one, 1: draw the others' again.
/// lParam: different each time.
pub fn message() -> u32 {
    static M: OnceLock<u32> = OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(wz("RustifyMyWindows.AppIcons").as_ptr()) })
}
/// Name of the property with the icon (`ICON_*`) of a window that doesn't have its class's.
pub const PROP: &str = "RE_ICON";
/// For every window of ours that gets `message()`.
pub fn changed(hwnd: HWND, step: WPARAM, stamp: LPARAM) {
    static LAST: AtomicIsize = AtomicIsize::new(0);
    if step != 0 {
        invalidate(hwnd);
        return;
    }
    if LAST.swap(stamp, Ordering::SeqCst) != stamp {
        crate::icons::renew_ours();
    }
    unsafe {
        let own = GetPropW(hwnd, wz(PROP).as_ptr());
        if own != 0 {
            set_window_icon(hwnd, own as u16);
        } else if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION {
            // SM_CXICON, SM_CXSMICON
            SetClassLongPtrW(hwnd, GCLP_HICON, hicon(0, GetSystemMetrics(11)));
            SetClassLongPtrW(hwnd, GCLP_HICONSM, hicon(0, GetSystemMetrics(49)));
            SetWindowPos(hwnd, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }
}
