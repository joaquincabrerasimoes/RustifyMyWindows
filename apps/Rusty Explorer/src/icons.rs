//! Icons come from the shell's system image list. Extension based icons and type
//! names are cached; icons that need disk access (exe, lnk, ico...) are loaded on
//! background threads so the UI never blocks.
use crate::sys::*;
use crate::util::*;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

pub const IID_IIMAGELIST: GUID = guid(0x46EB5926, 0x582E, 0x4017, [0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50]);

pub struct Images {
    pub small: HIMAGELIST,
    pub large: HIMAGELIST,
    pub xl: HIMAGELIST,
    pub small_px: i32,
    pub large_px: i32,
    pub xl_px: i32,
}
static IMAGES: OnceLock<Images> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Small,
    Large,
    Xl,
}

pub fn images() -> &'static Images {
    IMAGES.get_or_init(|| unsafe {
        let mut sfi: SHFILEINFOW = zeroed();
        let small = SHGetFileInfoW(wz("C:\\").as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON) as HIMAGELIST;
        let get = |i: i32| -> HIMAGELIST {
            let mut p = std::ptr::null_mut();
            if SHGetImageList(i, &IID_IIMAGELIST, &mut p) == 0 {
                p as HIMAGELIST
            } else {
                0
            }
        };
        let large = get(SHIL_LARGE);
        let mut xl = get(SHIL_EXTRALARGE);
        if xl == 0 {
            xl = large;
        }
        let px = |il: HIMAGELIST, d: i32| -> i32 {
            let (mut cx, mut cy) = (0, 0);
            if il != 0 && ImageList_GetIconSize(il, &mut cx, &mut cy) != 0 {
                cx
            } else {
                d
            }
        };
        Images { small, large, xl, small_px: px(small, 16), large_px: px(large, 32), xl_px: px(xl, 48) }
    })
}

pub fn px(size: Size) -> i32 {
    let i = images();
    match size {
        Size::Small => i.small_px,
        Size::Large => i.large_px,
        Size::Xl => i.xl_px,
    }
}

pub fn draw(dc: HDC, index: i32, x: i32, y: i32, size: Size) {
    if index < 0 {
        return;
    }
    if crate::appicons::is_packaged(index) {
        let p = px(size);
        unsafe { DrawIconEx(dc, x, y, crate::appicons::packaged_icon(index, p), p, p, 0, 0, DI_NORMAL) };
        return;
    }
    let i = images();
    let il = match size {
        Size::Small => i.small,
        Size::Large => i.large,
        Size::Xl => i.xl,
    };
    if il != 0 {
        unsafe { ImageList_Draw(il, index, dc, x, y, ILD_TRANSPARENT) };
    }
}
/// Draw an icon centred inside a rect.
pub fn draw_centered(dc: HDC, index: i32, r: &RECT, size: Size) {
    let p = px(size);
    draw(dc, index, (r.left + r.right - p) / 2, (r.top + r.bottom - p) / 2, size);
}
/// HICON copy of a system image list entry (caller owns it).
pub fn icon_handle(index: i32, size: Size) -> HICON {
    if crate::appicons::is_packaged(index) {
        return match crate::appicons::packaged_icon(index, px(size)) {
            0 => 0,
            h => unsafe { CopyIcon(h) },
        };
    }
    let i = images();
    let il = match size {
        Size::Small => i.small,
        Size::Large => i.large,
        Size::Xl => i.xl,
    };
    if index < 0 || il == 0 {
        return 0;
    }
    unsafe { ImageList_GetIcon(il, index, ILD_TRANSPARENT) }
}

// ------------------------------------------------------------------ extension cache
type ExtEntry = (i32, Arc<Vec<u16>>);
static EXT: OnceLock<Mutex<HashMap<String, ExtEntry>>> = OnceLock::new();

/// (icon index, type name) for a file extension, or for folders when `dir`.
pub fn ext_info(ext: &str, dir: bool) -> ExtEntry {
    let key = if dir { "<dir>".to_string() } else { ext.to_string() };
    let map = EXT.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(e) = map.lock().unwrap().get(&key) {
        return e.clone();
    }
    let (name, attr) = if dir { ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY) } else { (format!("file.{ext}"), FILE_ATTRIBUTE_NORMAL) };
    let mut sfi: SHFILEINFOW = zeroed();
    unsafe {
        SHGetFileInfoW(
            wz(&name).as_ptr(),
            attr,
            &mut sfi,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_USEFILEATTRIBUTES | SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_TYPENAME,
        )
    };
    let mut tn = from_wz(&sfi.szTypeName);
    if tn.is_empty() {
        tn = if dir {
            "File folder".into()
        } else if ext.is_empty() {
            "File".into()
        } else {
            format!("{} File", ext.to_uppercase())
        };
    }
    let e: ExtEntry = (sfi.iIcon, Arc::new(w(&tn)));
    map.lock().unwrap().insert(key, e.clone());
    e
}

/// Extensions whose icon depends on the file itself.
pub fn needs_own_icon(ext: &str) -> bool {
    matches!(ext, "exe" | "lnk" | "ico" | "url" | "cpl" | "msc" | "scr" | "appref-ms" | "cur" | "ani" | "msi" | "website")
}

static PATH_ICONS: OnceLock<Mutex<HashMap<String, i32>>> = OnceLock::new();
fn path_cache() -> &'static Mutex<HashMap<String, i32>> {
    PATH_ICONS.get_or_init(|| Mutex::new(HashMap::new()))
}
pub fn cached_path_icon(path: &str) -> Option<i32> {
    path_cache().lock().unwrap().get(&path.to_ascii_lowercase()).copied()
}
/// Blocking icon lookup for a real path (may hit the disk or network).
pub fn path_icon_sync(path: &str) -> i32 {
    if let Some(i) = cached_path_icon(path) {
        return i;
    }
    if let Some(i) = crate::appicons::index("", path) {
        path_cache().lock().unwrap().insert(path.to_ascii_lowercase(), i);
        return i;
    }
    // an online-only file would be downloaded for its icon
    let a = crate::cloudfiles::attributes(path);
    if crate::cloudfiles::online_only(a) && a & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return ext_info(&ext_of(path), false).0;
    }
    let mut sfi: SHFILEINFOW = zeroed();
    let ok = unsafe { SHGetFileInfoW(wz(path).as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON) };
    let idx = if ok != 0 { sfi.iIcon } else { -1 };
    path_cache().lock().unwrap().insert(path.to_ascii_lowercase(), idx);
    idx
}
/// The icons chosen for our own programs changed: look for them again.
pub fn renew_ours() {
    let ours: Vec<String> = {
        let mut c = path_cache().lock().unwrap();
        let v: Vec<String> = c.keys().filter(|p| crate::appicons::find("", p).is_some()).cloned().collect();
        c.retain(|p, _| !v.contains(p));
        v
    };
    for p in ours {
        path_icon_sync(&p);
    }
}
pub fn pidl_icon(pidl: *const core::ffi::c_void) -> i32 {
    let mut sfi: SHFILEINFOW = zeroed();
    let ok = unsafe { SHGetFileInfoW(pidl as *const u16, 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON) };
    if ok != 0 {
        sfi.iIcon
    } else {
        -1
    }
}

// ------------------------------------------------------------------ async loader
pub struct IconJob {
    pub hwnd: HWND,
    pub msg: u32,
    pub tag: usize,
    pub path: String,
}
pub struct IconDone {
    pub path: String,
    pub icon: i32,
}
struct Queue {
    jobs: Mutex<Vec<IconJob>>,
    cv: Condvar,
}
static QUEUE: OnceLock<Queue> = OnceLock::new();

fn queue() -> &'static Queue {
    QUEUE.get_or_init(|| {
        for _ in 0..2 {
            std::thread::Builder::new()
                .name("icon-loader".into())
                .spawn(|| {
                    com_init();
                    let q = queue();
                    loop {
                        let job = {
                            let mut g = q.jobs.lock().unwrap();
                            while g.is_empty() {
                                g = q.cv.wait(g).unwrap();
                            }
                            g.pop().unwrap() // newest first: what the user is looking at now
                        };
                        let icon = path_icon_sync(&job.path);
                        post_box(job.hwnd, job.msg, job.tag, IconDone { path: job.path, icon });
                    }
                })
                .ok();
        }
        Queue { jobs: Mutex::new(Vec::new()), cv: Condvar::new() }
    })
}
pub fn request(job: IconJob) {
    let q = queue();
    let mut g = q.jobs.lock().unwrap();
    if g.len() > 4000 {
        g.drain(..1000);
    }
    g.push(job);
    q.cv.notify_one();
}
/// Drop pending requests for a window (e.g. after navigating away).
pub fn cancel(hwnd: HWND) {
    if let Some(q) = QUEUE.get() {
        q.jobs.lock().unwrap().retain(|j| j.hwnd != hwnd);
    }
}
