//! The desktop: a "Progman" window spanning the virtual screen that draws the
//! wallpaper (decoded and scaled with WIC, honouring fill/fit/stretch/center/
//! tile/span) and the desktop icons (user + public Desktop folders, This PC,
//! Recycle Bin), with selection, open, rename, delete, context menus and drops.
//! While a program draws the wallpaper (livewall.rs) it has only the icons.
use crate::config;
use crate::dialogs;
use crate::fileops::{self, CtxResult};
use crate::gfx::{self, g, sc, Fonts};
use crate::icons;
use crate::popmenu::{self, Icon, PItem};
use crate::sys::*;
use crate::thumbs;
use crate::transfer::{self, Ep, Op, Policy};
use crate::util::*;
use crate::vfs::{self, Loc, Watcher};
use crate::{deskgrid, deskreg, livewall};
use core::ffi::c_void;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

static HWND_: AtomicIsize = AtomicIsize::new(0);
/// It is drawn, and its thread answers messages.
static READY: AtomicBool = AtomicBool::new(false);
const WM_CLOSE_DESKTOP: u32 = WM_APP + 1;
const WM_DIRCHG: u32 = WM_APP + 2;
const WM_ICONS: u32 = WM_APP + 3;
const WM_THUMB: u32 = WM_APP + 4;
const T_RELOAD: usize = 1;
/// The mouse rests on an icon: select it (one click to open), or describe it.
const T_HOVER: usize = 2;
const T_TIP: usize = 3;

const CLSID_WICIMAGINGFACTORY: GUID = guid(0xCACAF262, 0x9370, 0x4615, [0xA1, 0x3B, 0x9F, 0x55, 0x39, 0xDA, 0x4C, 0x0A]);
const IID_IWICIMAGINGFACTORY: GUID = guid(0xEC5EC8A9, 0xC395, 0x4314, [0x9C, 0x77, 0x54, 0xD7, 0xA9, 0x35, 0xFF, 0x70]);
const GUID_WICPIXELFORMAT32BPPPBGRA: GUID = guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x10]);

pub fn start() {
    std::thread::Builder::new()
        .name("desktop".into())
        .spawn(|| {
            com_init();
            register_class::<Desktop>("Progman", CS_DBLCLKS, IDC_ARROW);
            let v = virtual_screen();
            let d = Desktop::new();
            let h = create_window(d, "Progman", "Program Manager", WS_POPUP | WS_CLIPCHILDREN, WS_EX_TOOLWINDOW | WS_EX_ACCEPTFILES, v.left, v.top, v.right - v.left, v.bottom - v.top, 0);
            if h == 0 {
                return;
            }
            HWND_.store(h, Ordering::SeqCst);
            crate::showfolder::desktop(h);
            unsafe {
                ShowWindow(h, SW_SHOWNA);
                SetWindowPos(h, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                if let Some(f) = dynproc("user32.dll", b"SetShellWindow\0").filter(|_| !crate::app::test_mode()) {
                    let f: unsafe extern "system" fn(HWND) -> BOOL = std::mem::transmute(f);
                    f(h);
                }
                // (now, not when its turn comes: whoever waits for READY needs a thread that answers)
                UpdateWindow(h);
            }
            READY.store(true, Ordering::SeqCst);
            message_loop();
        })
        .ok();
}

/// (instead of the one in util.rs)
fn invalidate(h: HWND) {
    if livewall::on() {
        livewall::repaint(h);
    } else {
        crate::util::invalidate(h);
    }
}

/// Wait until the desktop answers messages. Its window can be found long before: at sign-in, reading the icons
/// takes seconds, and a program that sends it something meanwhile gets no answer.
pub fn wait_ready(most: std::time::Duration) -> bool {
    let t0 = std::time::Instant::now();
    while !READY.load(Ordering::SeqCst) {
        if t0.elapsed() > most {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    true
}

/// The desktop window (0: none).
pub fn hwnd() -> HWND {
    HWND_.load(Ordering::SeqCst)
}

pub fn close() {
    let h = HWND_.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe { SendMessageTimeoutW(h, WM_CLOSE_DESKTOP, 0, 0, SMTO_ABORTIFHUNG, 2000, std::ptr::null_mut()) };
    }
}

fn virtual_screen() -> RECT {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        gfx::rcw(x, y, GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    }
}

// ------------------------------------------------------------------ wallpaper

#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
    Span,
}

fn wallpaper_style() -> Style {
    let k = "Control Panel\\Desktop";
    let st = reg_get_string(HKEY_CURRENT_USER, k, "WallpaperStyle").unwrap_or_default();
    let tile = reg_get_string(HKEY_CURRENT_USER, k, "TileWallpaper").unwrap_or_default();
    match st.trim() {
        "10" => Style::Fill,
        "6" => Style::Fit,
        "2" => Style::Stretch,
        "22" => Style::Span,
        "0" if tile.trim() == "1" => Style::Tile,
        "0" => Style::Center,
        _ => Style::Fill,
    }
}

fn background_color() -> COLORREF {
    let s = reg_get_string(HKEY_CURRENT_USER, "Control Panel\\Colors", "Background").unwrap_or_default();
    let p: Vec<u8> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if p.len() == 3 {
        gfx::rgb(p[0], p[1], p[2])
    } else {
        gfx::rgb(0, 60, 110)
    }
}

fn wallpaper_path() -> String {
    let mut buf = [0u16; 1024];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as *mut c_void, 0) };
    from_wz(&buf)
}

/// Decoded image as top-down premultiplied BGRA.
struct Image {
    w: i32,
    h: i32,
    px: Vec<u8>,
}

/// Decode `path` scaled to (tw, th) with high quality (Fant) interpolation.
fn decode_scaled(factory: &Com, path: &str, size: Option<(i32, i32)>) -> Option<Image> {
    unsafe {
        type CreateDecoder = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, u32, u32, *mut *mut c_void) -> HRESULT;
        type GetFrame = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        type CreateConverter = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type CreateScaler = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type ConvInit = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
        type ScalerInit = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> HRESULT;
        type GetSize = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
        type CopyPixels = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
        let p = wz(path);
        let mut dec: *mut c_void = std::ptr::null_mut();
        if factory.f::<CreateDecoder>(3)(factory.0, p.as_ptr(), std::ptr::null(), 0x8000_0000, 1, &mut dec) != 0 {
            return None;
        }
        let dec = Com(dec);
        let mut frame: *mut c_void = std::ptr::null_mut();
        if dec.f::<GetFrame>(13)(dec.0, 0, &mut frame) != 0 {
            return None;
        }
        let frame = Com(frame);
        let mut conv: *mut c_void = std::ptr::null_mut();
        if factory.f::<CreateConverter>(10)(factory.0, &mut conv) != 0 {
            return None;
        }
        let conv = Com(conv);
        if conv.f::<ConvInit>(8)(conv.0, frame.0, &GUID_WICPIXELFORMAT32BPPPBGRA, 0, std::ptr::null_mut(), 0.0, 0) != 0 {
            return None;
        }
        let (mut w, mut h) = (0u32, 0u32);
        conv.f::<GetSize>(3)(conv.0, &mut w, &mut h);
        let mut source = conv.0;
        let _scaler_keep;
        if let Some((tw, th)) = size {
            if tw > 0 && th > 0 && (tw as u32 != w || th as u32 != h) {
                let mut sc_: *mut c_void = std::ptr::null_mut();
                if factory.f::<CreateScaler>(11)(factory.0, &mut sc_) == 0 {
                    let scaler = Com(sc_);
                    if scaler.f::<ScalerInit>(8)(scaler.0, conv.0, tw as u32, th as u32, 3) == 0 {
                        source = scaler.0;
                        w = tw as u32;
                        h = th as u32;
                    }
                    _scaler_keep = scaler;
                }
            }
        }
        let stride = w * 4;
        let mut px = vec![0u8; (stride * h) as usize];
        type SrcCopy = CopyPixels;
        let src = Com(source);
        let r = src.f::<SrcCopy>(7)(src.0, std::ptr::null(), stride, px.len() as u32, px.as_mut_ptr());
        std::mem::forget(src); // borrowed pointer, owned elsewhere
        if r != 0 {
            return None;
        }
        Some(Image { w: w as i32, h: h as i32, px })
    }
}

fn image_size(factory: &Com, path: &str) -> Option<(i32, i32)> {
    {
        unsafe {
            type CreateDecoder = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, u32, u32, *mut *mut c_void) -> HRESULT;
            type GetFrame = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
            type GetSize = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
            let p = wz(path);
            let mut dec: *mut c_void = std::ptr::null_mut();
            if factory.f::<CreateDecoder>(3)(factory.0, p.as_ptr(), std::ptr::null(), 0x8000_0000, 1, &mut dec) != 0 {
                return None;
            }
            let dec = Com(dec);
            let mut frame: *mut c_void = std::ptr::null_mut();
            if dec.f::<GetFrame>(13)(dec.0, 0, &mut frame) != 0 {
                return None;
            }
            let frame = Com(frame);
            let (mut w, mut h) = (0u32, 0u32);
            frame.f::<GetSize>(3)(frame.0, &mut w, &mut h);
            Some((w as i32, h as i32))
        }
    }
}

fn blit_image(dc: HDC, img: &Image, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32) {
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = img.w;
    bi.bmiHeader.biHeight = -img.h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    unsafe {
        // SetDIBitsToDevice uses bottom-up scan line numbering for the source rect.
        StretchDIBits(dc, x, y, w, h, sx, sy, w, h, img.px.as_ptr() as *const c_void, &bi, 0, SRCCOPY);
    }
}

/// Compose the wallpaper for every monitor into a bitmap covering the virtual screen.
fn compose(dc_ref: HDC, vs: &RECT) -> (HBITMAP, HDC) {
    let w = vs.right - vs.left;
    let h = vs.bottom - vs.top;
    unsafe {
        let mdc = CreateCompatibleDC(dc_ref);
        let bmp = CreateCompatibleBitmap(dc_ref, w.max(1), h.max(1));
        SelectObject(mdc, bmp);
        gfx::fill(mdc, &gfx::rc(0, 0, w, h), background_color());
        let path = wallpaper_path();
        if path.is_empty() || !path_exists(&path) {
            return (bmp, mdc);
        }
        let mut fp: *mut c_void = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_WICIMAGINGFACTORY, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_IWICIMAGINGFACTORY, &mut fp) != 0 {
            return (bmp, mdc);
        }
        let factory = Com(fp);
        let Some((iw, ih)) = image_size(&factory, &path) else { return (bmp, mdc) };
        let style = wallpaper_style();
        let targets: Vec<RECT> = if style == Style::Span {
            vec![*vs]
        } else {
            crate::taskbar::monitors()
                .into_iter()
                .map(|m| {
                    let mut mi: MONITORINFO = zeroed();
                    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                    GetMonitorInfoW(m, &mut mi);
                    mi.rcMonitor
                })
                .collect()
        };
        for t in targets {
            let (tw, th) = (t.right - t.left, t.bottom - t.top);
            let (ox, oy) = (t.left - vs.left, t.top - vs.top);
            match style {
                Style::Fill | Style::Span => {
                    let s = (tw as f64 / iw as f64).max(th as f64 / ih as f64);
                    let (sw, sh) = (((iw as f64) * s).ceil() as i32, ((ih as f64) * s).ceil() as i32);
                    if let Some(img) = decode_scaled(&factory, &path, Some((sw, sh))) {
                        blit_image(mdc, &img, ox, oy, tw, th, (sw - tw) / 2, (sh - th) / 2);
                    }
                }
                Style::Fit => {
                    let s = (tw as f64 / iw as f64).min(th as f64 / ih as f64);
                    let (sw, sh) = (((iw as f64) * s).round() as i32, ((ih as f64) * s).round() as i32);
                    if let Some(img) = decode_scaled(&factory, &path, Some((sw, sh))) {
                        blit_image(mdc, &img, ox + (tw - sw) / 2, oy + (th - sh) / 2, sw, sh, 0, 0);
                    }
                }
                Style::Stretch => {
                    if let Some(img) = decode_scaled(&factory, &path, Some((tw, th))) {
                        blit_image(mdc, &img, ox, oy, tw, th, 0, 0);
                    }
                }
                Style::Center => {
                    if let Some(img) = decode_scaled(&factory, &path, None) {
                        let (cw, ch) = (img.w.min(tw), img.h.min(th));
                        blit_image(mdc, &img, ox + (tw - cw) / 2, oy + (th - ch) / 2, cw, ch, (img.w - cw) / 2, (img.h - ch) / 2);
                    }
                }
                Style::Tile => {
                    if let Some(img) = decode_scaled(&factory, &path, None) {
                        let sv = SaveDC(mdc);
                        IntersectClipRect(mdc, ox, oy, ox + tw, oy + th);
                        let mut y = 0;
                        while y < th {
                            let mut x = 0;
                            while x < tw {
                                blit_image(mdc, &img, ox + x, oy + y, img.w, img.h, 0, 0);
                                x += img.w.max(1);
                            }
                            y += img.h.max(1);
                        }
                        RestoreDC(mdc, sv);
                    }
                }
            }
        }
        (bmp, mdc)
    }
}

// ------------------------------------------------------------------ icons

#[derive(Clone)]
struct DItem {
    name: String,
    path: String,
    loc: Option<Loc>,
    icon: i32,
    glyph: char,
    dir: bool,
    /// Last write time and size: the thumbnail cache key.
    mtime: u64,
    size: u64,
    attrs: u32,
}

/// This PC, the Recycle Bin and the other system icons the user turned on (Windows' "Desktop icon
/// settings", the values Explorer has too), with the pictures chosen for them.
fn system_items() -> Vec<DItem> {
    const HIDE: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
    // This PC and the Recycle Bin are there unless turned off, the others once turned on
    let shown = |class: &str, by_default: bool| reg_get_dword(HKEY_CURRENT_USER, HIDE, class).map_or(by_default, |v| v == 0);
    let profile = known_folder(&folders::PROFILE);
    let mut v = vec![];
    for (class, by_default, name, loc, glyph) in [
        (vfs::PC_CLASS, true, tr!("This PC").to_string(), Some(Loc::ThisPc), g::PC),
        (vfs::BIN_CLASS, true, tr!("Recycle Bin").into(), Some(Loc::Recycle), g::RECYCLE),
        (USER_CLASS, false, profile.as_deref().map(file_name).unwrap_or("User's Files").to_string(), profile.clone().map(Loc::Local), g::FOLDER),
        (vfs::NETWORK_CLASS, false, tr!("Network").into(), Some(Loc::Network), g::NETWORK),
        (CONTROL_PANEL_CLASS, false, CONTROL_PANEL.into(), None, g::SETTINGS),
    ] {
        if !shown(class, by_default) {
            continue;
        }
        // Windows' pictures (the bin has one for each state); a glyph only if one can't be read
        let icon = vfs::class_icon(class);
        v.push(DItem { name, path: String::new(), loc, icon, glyph, dir: true, mtime: 0, size: 0, attrs: 0 });
    }
    v
}
const USER_CLASS: &str = "{59031A47-3F72-44A7-89C5-5595FE6B30EE}";
const CONTROL_PANEL_CLASS: &str = "{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}";
/// The only system icon that isn't a place.
const CONTROL_PANEL: &str = "Control Panel";

/// Whether hidden files are shown, and those of Windows (Folder Options).
fn shown_files() -> (bool, bool) {
    let c = config::get();
    (c.show_hidden, c.show_system)
}
fn single_click() -> bool {
    config::get().single_click
}

fn load_items() -> Vec<DItem> {
    let mut v = system_items();
    let system = v.len();
    let mut seen = std::collections::HashSet::new();
    let (hidden, system_files) = shown_files();
    for id in [&folders::DESKTOP, &folders::PUBLIC_DESKTOP] {
        let Some(dir) = known_folder(id) else { continue };
        let mut found: Vec<DItem> = Vec::new();
        let _ = vfs::for_each_entry(&dir, &mut |fd: &WIN32_FIND_DATAW| {
            let name = from_wz(&fd.cFileName);
            if name == "." || name == ".." || !crate::fm::attrs_shown(fd.dwFileAttributes, hidden, system_files) {
                return true;
            }
            let path = join_path(&dir, &name);
            let is_dir = fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
            let display = if !is_dir && ext_of(&name) == "lnk" || ext_of(&name) == "url" { split_ext(&name).0.to_string() } else { name.clone() };
            found.push(DItem { name: display, path: path.clone(), loc: if is_dir { Some(Loc::Local(path)) } else { None }, icon: -1,
                glyph: if is_dir { g::FOLDER } else { g::DOCUMENT },
                dir: is_dir,
                mtime: fd.ftLastWriteTime.to_u64(),
                size: (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64,
                attrs: fd.dwFileAttributes,
            });
            true
        });
        for f in found {
            if seen.insert(f.name.to_lowercase()) {
                v.push(f);
            }
        }
    }
    v[system..].sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| unsafe { StrCmpLogicalW(wz(&a.name).as_ptr(), wz(&b.name).as_ptr()).cmp(&0) }));
    v
}

/// Icons being dragged inside the desktop (moved by dx, dy from where they were).
struct Drag {
    items: Vec<usize>,
    x0: i32,
    y0: i32,
    dx: i32,
    dy: i32,
    /// Where they would land if dropped now (free placement only).
    preview: Vec<(usize, RECT)>,
    /// A folder or the Recycle Bin under the cursor: dropping moves the files into it.
    target: Option<usize>,
}

/// Its name in Explorer's list of places (see deskreg.rs), without what follows the `>`.
fn item_name(it: &DItem) -> String {
    match (&it.loc, it.path.is_empty()) {
        (Some(Loc::ThisPc), true) => format!("::{}", vfs::PC_CLASS),
        (Some(Loc::Recycle), true) => format!("::{}", vfs::BIN_CLASS),
        (Some(Loc::Network), true) => format!("::{}", vfs::NETWORK_CLASS),
        (Some(_), true) => format!("::{USER_CLASS}"),
        (None, true) => format!("::{CONTROL_PANEL_CLASS}"),
        _ => file_name(&it.path).to_string(),
    }
}
fn item_key(it: &DItem) -> String {
    item_name(it).to_lowercase()
}
/// Icon sizes of the View menu: its number, name and pixels at 96 DPI.
/// What Ctrl and the mouse wheel go through, at 96 DPI. They are far enough apart for `counted_with` to tell them.
const ZOOM: [i32; 7] = [32, 48, 64, 96, 128, 192, 256];
const SIZES: [(usize, &str, i32); 3] = [(15, "Large icons", 96), (16, "Medium icons", 48), (17, "Small icons", 32)];

struct Desktop {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    wall: (HBITMAP, HDC),
    /// Instead of `bb` while there can be a live wallpaper behind.
    over: livewall::Surface,
    items: Vec<DItem>,
    sel: Vec<bool>,
    focus: Option<usize>,
    hover: Option<usize>,
    rects: Vec<RECT>,
    watchers: Vec<Watcher>,
    press: Option<(i32, i32, usize)>,
    band: Option<(i32, i32, i32, i32)>,
    drag: Option<Drag>,
    /// The places of the icons (free placement), the ones Windows Explorer has.
    store: deskreg::Store,
    /// The screen in `store` of each area of the grid.
    on: Vec<Option<usize>>,
    /// The size of the icons at 96 DPI.
    icon: i32,
    /// What the wheel turned with Ctrl that isn't a whole notch yet.
    wheel: i32,
    /// (auto arrange, align to grid) as last laid out, to spot changes from Settings.
    mode: (bool, bool),
    /// The work areas in window coordinates, primary first, and their cells.
    grid: deskgrid::Grid,
    /// `shown_files` when the icons were read.
    files: (bool, bool),
    /// The font of names, underlined.
    under: HFONT,
    /// The description of an icon is on screen.
    tip: bool,
}

impl Desktop {
    fn new() -> Desktop {
        let dpi = unsafe { GetDpiForSystem() };
        if !crate::app::test_mode() {
            // the places of versions before 0.7.0: now they are Windows Explorer's
            let _ = std::fs::remove_file(join_path(&config::config_dir(), "desktop-icons.ini"));
            // the arrangement too is the one the user had there
            if let Some((auto, snap)) = deskreg::flags() {
                let c = config::shared();
                if (c.desktop_auto_arrange, c.desktop_grid) != (auto, snap) {
                    config::update(|c| (c.desktop_auto_arrange, c.desktop_grid) = (auto, snap));
                }
            }
        }
        let cfg = config::shared();
        Desktop {
            hwnd: 0,
            dpi,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            wall: (0, 0),
            over: Default::default(),
            items: vec![],
            sel: vec![],
            focus: None,
            hover: None,
            rects: vec![],
            watchers: vec![],
            press: None,
            band: None,
            drag: None,
            store: deskreg::Store::load(),
            on: vec![],
            icon: deskreg::icon_size(),
            wheel: 0,
            mode: (cfg.desktop_auto_arrange, cfg.desktop_grid),
            grid: deskgrid::Grid::default(),
            files: (cfg.show_hidden, cfg.show_system),
            under: crate::fm::underlined(dpi),
            tip: false,
        }
    }
    /// The mouse is on another icon, or on none.
    fn hover_changed(&mut self) {
        self.stop_hover();
        if self.hover.is_some() {
            let (single, tips) = {
                let c = config::get();
                (c.single_click, c.item_tips)
            };
            let ms = crate::fm::hover_ms();
            unsafe {
                if single {
                    SetTimer(self.hwnd, T_HOVER, ms, std::ptr::null());
                }
                if tips {
                    SetTimer(self.hwnd, T_TIP, ms + 200, std::ptr::null());
                }
            }
        }
    }
    fn stop_hover(&mut self) {
        unsafe {
            KillTimer(self.hwnd, T_HOVER);
            KillTimer(self.hwnd, T_TIP);
        }
        if std::mem::take(&mut self.tip) {
            crate::tooltip::hide();
        }
    }
    /// The icon the mouse rests on, while it does nothing else.
    fn rested_on(&self) -> Option<usize> {
        let idle = self.press.is_none() && self.band.is_none() && self.drag.is_none() && crate::fm::resting(self.hwnd);
        self.hover.filter(|&i| idle && i < self.items.len())
    }
    /// One click to open: pointing at an icon selects it. With Ctrl or Shift the clicks do.
    fn hover_select(&mut self) {
        let Some(i) = self.rested_on() else { return };
        if !self.sel[i] && !key_down(VK_CONTROL) && !key_down(VK_SHIFT) {
            self.sel.iter_mut().for_each(|s| *s = false);
            self.sel[i] = true;
            self.focus = Some(i);
            invalidate(self.hwnd);
        }
    }
    fn show_tip(&mut self) {
        let Some(it) = self.rested_on().map(|i| &self.items[i]) else { return };
        if it.path.is_empty() {
            return;
        }
        let kind = if it.dir { tr!("File folder").to_string() } else { String::from_utf16_lossy(&icons::ext_info(&ext_of(&it.path), false).1) };
        let mut text = tf!("Type: {0}", kind);
        if !it.dir {
            text += &format!("\nSize: {}", fmt_size(it.size));
        }
        text += &tf!("\nDate modified: {0}", fmt_time(it.mtime));
        let p = cursor_pos();
        crate::tooltip::show(&text, p.x, p.y, false);
        self.tip = true;
    }
    fn save_places(&mut self) {
        // the two characters at the end are Explorer's: what kind of item it is
        let names: Vec<(String, String)> = self.items.iter().map(|it| (item_key(it), format!("{}>{}", item_name(it), if it.dir && !it.path.is_empty() { "\\ " } else { "  " }))).collect();
        self.store.save(&names);
    }
    /// The places are where the icons are now, on the screens there are now.
    fn remember_places(&mut self) {
        let old = std::mem::take(&mut self.store.places);
        self.store.places = self.on_screen(old);
        self.store.screens = self.grid.areas.iter().enumerate().map(|(i, a)| deskreg::Screen::new(a.cols, a.rows, i == 0)).collect();
        self.on = (0..self.grid.areas.len()).map(Some).collect();
        for (it, r) in self.items.iter().zip(&self.rects) {
            self.store.places.insert(item_key(it), self.grid.place(r.left, r.top));
        }
        self.save_places();
    }
    /// Places of the store, by area of the grid: without the ones on screens that aren't there.
    fn on_screen(&self, places: HashMap<String, deskgrid::Place>) -> HashMap<String, deskgrid::Place> {
        let area = |screen: usize| self.on.iter().position(|o| *o == Some(screen));
        places.into_iter().filter_map(|(k, p)| Some((k, deskgrid::Place { screen: area(p.screen)?, ..p }))).collect()
    }
    /// The size of the icons on the screen.
    fn icon_px(&self) -> i32 {
        if self.icon == 48 {
            icons::px(icons::Size::Xl)
        } else {
            self.s(self.icon)
        }
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn set_icon_size(&mut self, px: i32) {
        if px == self.icon {
            return;
        }
        self.stop_hover();
        self.icon = px;
        deskreg::set_icon_size(px);
        self.layout();
        invalidate(self.hwnd);
    }
    /// Ctrl and the mouse wheel: the next size for each notch, larger when it turns away from the user.
    fn zoom(&mut self, delta: i32) {
        const NOTCH: i32 = 120;
        if self.wheel.signum() == -delta.signum() {
            self.wheel = 0;
        }
        self.wheel += delta;
        let mut px = self.icon;
        for _ in 0..(self.wheel / NOTCH).abs() {
            let next = if delta > 0 { ZOOM.iter().find(|z| **z > px) } else { ZOOM.iter().rev().find(|z| **z < px) };
            px = next.copied().unwrap_or(px);
        }
        self.wheel %= NOTCH;
        self.set_icon_size(px);
    }
    /// The room of an icon of this size with its name. Explorer's measures: 75 x 98 with icons of 48 pixels.
    fn cell_of(&self, icon: i32) -> (i32, i32) {
        (self.s(deskreg::spacing().max(icon + 27)), self.s(icon + 50))
    }
    /// The size the icons had when the places in `store` were kept, from how many fitted on the primary screen
    /// (`area`): a change of size alone keeps the places, so that the way back finds them.
    fn counted_with(&self, area: &RECT) -> i32 {
        let Some(s) = self.store.screens.iter().find(|s| s.primary).or(self.store.screens.first()) else { return self.icon };
        let fits = |icon: i32| {
            let (w, h) = self.cell_of(icon);
            // (rounding may leave one more or less)
            (gfx::width(area) / w.max(1)).abs_diff(s.cols as i32) <= 1 && (gfx::height(area) / h.max(1)).abs_diff(s.rows as i32) <= 1
        };
        std::iter::once(self.icon).chain(ZOOM).find(|z| fits(*z)).unwrap_or(self.icon)
    }
    fn release_wall(&mut self) {
        livewall::set_wall(0);
        crate::gpu::not_still(self.wall.0);
        unsafe {
            if self.wall.1 != 0 {
                DeleteDC(self.wall.1);
            }
            if self.wall.0 != 0 {
                DeleteObject(self.wall.0);
            }
        }
        self.wall = (0, 0);
    }
    fn reload_wallpaper(&mut self) {
        self.release_wall();
        let vs = virtual_screen();
        unsafe {
            let dc = GetDC(self.hwnd);
            self.wall = compose(dc, &vs);
            ReleaseDC(self.hwnd, dc);
        }
        livewall::set_wall(self.wall.1);
        invalidate(self.hwnd);
    }
    fn reload_items(&mut self) {
        let keep: Vec<String> = self.items.iter().zip(&self.sel).filter(|(_, s)| **s).map(|(i, _)| i.name.clone()).collect();
        self.stop_hover();
        self.files = shown_files();
        self.items = load_items();
        for it in self.items.iter_mut() {
            if !it.path.is_empty() {
                it.icon = icons::path_icon_sync(&it.path);
            }
        }
        self.sel = self.items.iter().map(|i| keep.contains(&i.name)).collect();
        self.layout();
        invalidate(self.hwnd);
    }
    fn layout(&mut self) {
        // Work areas in window coordinates, the primary monitor's first, then from the left.
        let vs = virtual_screen();
        let primary = crate::taskbar::primary_monitor();
        let mut areas: Vec<(bool, RECT)> = crate::taskbar::monitors()
            .into_iter()
            .map(|m| {
                let mut mi: MONITORINFO = zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                unsafe { GetMonitorInfoW(m, &mut mi) };
                (m != primary, gfx::rc(mi.rcWork.left - vs.left, mi.rcWork.top - vs.top, mi.rcWork.right - vs.left, mi.rcWork.bottom - vs.top))
            })
            .collect();
        areas.sort_by_key(|a| (a.0, a.1.left, a.1.top));
        if areas.is_empty() {
            areas.push((false, gfx::rc(0, 0, vs.right - vs.left, vs.bottom - vs.top)));
        }
        let cell = self.cell_of(self.icon);
        // the screens are known by how many icons fitted on them, with the size the icons had then
        let counted = self.counted_with(&areas[0].1);
        let then = self.cell_of(counted);
        let guess: Vec<(i32, i32)> = areas.iter().map(|a| (gfx::width(&a.1) / then.0.max(1), gfx::height(&a.1) / then.1.max(1))).collect();
        self.on = self.store.screens_of(&guess);
        let known = |i: usize| self.on[i].filter(|_| counted == self.icon).map(|n| (self.store.screens[n].cols, self.store.screens[n].rows));
        self.grid = deskgrid::Grid { areas: areas.iter().enumerate().map(|(i, a)| deskgrid::Area::new(a.1, cell, known(i))).collect() };
        let cfg = config::shared();
        self.mode = (cfg.desktop_auto_arrange, cfg.desktop_grid);
        if cfg.desktop_auto_arrange {
            self.rects = deskgrid::auto(self.items.len(), &self.grid);
        } else {
            let keys: Vec<String> = self.items.iter().map(item_key).collect();
            self.rects = deskgrid::free(&keys, &self.on_screen(self.store.places.clone()), &self.grid, cfg.desktop_grid);
            // New icons keep the place they got. One that had to move, because its screen is gone or smaller, goes
            // back when the screen does.
            let (mut new, mut other_screens) = (false, false);
            for (k, r) in keys.into_iter().zip(&self.rects) {
                if self.store.places.contains_key(&k) {
                    continue;
                }
                let p = self.grid.place(r.left, r.top);
                let Some(screen) = self.on[p.screen] else {
                    other_screens = true;
                    break;
                };
                self.store.places.insert(k, deskgrid::Place { screen, ..p });
                new = true;
            }
            if other_screens {
                self.remember_places();
            } else if new {
                self.save_places();
            }
        }
    }
    /// Arrangement settings changed (View menu or Settings).
    fn mode_changed(&mut self) {
        let cfg = config::shared();
        let now = (cfg.desktop_auto_arrange, cfg.desktop_grid);
        if now == self.mode {
            return;
        }
        if self.mode.0 && !now.0 {
            // leaving auto arrange: icons stay where auto arrange put them
            self.remember_places();
        }
        deskreg::set_flags(now.0, now.1);
        self.layout();
        invalidate(self.hwnd);
    }
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if !config::get().desktop_icons || livewall::icons_hidden() {
            return None;
        }
        // the last drawn is on top
        self.rects.iter().rposition(|r| gfx::hit(r, x, y))
    }
    /// Icon under (x, y) that is not being dragged.
    fn hit_except(&self, x: i32, y: i32, skip: &[usize]) -> Option<usize> {
        self.rects.iter().enumerate().rev().find(|(i, r)| !skip.contains(i) && gfx::hit(r, x, y)).map(|(i, _)| i)
    }
    /// Can dropped files go into this icon (a folder or the Recycle Bin)?
    fn is_drop_target(&self, i: usize) -> bool {
        let it = &self.items[i];
        it.dir && !it.path.is_empty() || it.loc == Some(Loc::Recycle)
    }
    /// Everything a drag draws, for invalidating only that.
    fn drag_bounds(&self) -> Option<RECT> {
        let d = self.drag.as_ref()?;
        let mut rs: Vec<RECT> = d.items.iter().filter_map(|&i| self.rects.get(i)).map(|r| gfx::rc(r.left + d.dx, r.top + d.dy, r.right + d.dx, r.bottom + d.dy)).collect();
        rs.extend(d.preview.iter().map(|p| p.1));
        rs.extend(d.target.and_then(|i| self.rects.get(i)).copied());
        let first = *rs.first()?;
        let u = rs.iter().fold(first, |a, r| gfx::rc(a.left.min(r.left), a.top.min(r.top), a.right.max(r.right), a.bottom.max(r.bottom)));
        Some(gfx::rc(u.left - 4, u.top - 4, u.right + 4, u.bottom + 4))
    }
    fn invalidate_drag(&self) {
        if livewall::on() {
            livewall::repaint(self.hwnd);
        } else if let Some(r) = self.drag_bounds() {
            unsafe { InvalidateRect(self.hwnd, &r, 0) };
        }
    }
    fn update_drag(&mut self, x: i32, y: i32) {
        self.invalidate_drag();
        let cfg = config::shared();
        let Some((items, x0, y0)) = self.drag.as_ref().map(|d| (d.items.clone(), d.x0, d.y0)) else { return };
        let (dx, dy) = (x - x0, y - y0);
        let target = self.hit_except(x, y, &items).filter(|&i| self.is_drop_target(i));
        let preview = if target.is_none() && !cfg.desktop_auto_arrange && cfg.desktop_grid {
            deskgrid::drop(&self.rects, &items, dx, dy, &self.grid, true)
        } else {
            vec![]
        };
        if let Some(d) = self.drag.as_mut() {
            (d.dx, d.dy, d.target, d.preview) = (dx, dy, target, preview);
        }
        self.invalidate_drag();
    }
    fn cancel_drag(&mut self) {
        self.invalidate_drag();
        self.drag = None;
    }
    /// Release after an internal drag: into a folder / the Recycle Bin, or to a new place.
    fn finish_drag(&mut self) {
        self.invalidate_drag();
        let Some(d) = self.drag.take() else { return };
        let paths: Vec<String> = d.items.iter().map(|&i| &self.items[i]).filter(|i| !i.path.is_empty()).map(|i| i.path.clone()).collect();
        if let Some(t) = d.target {
            let it = self.items[t].clone();
            if paths.is_empty() {
                return;
            }
            if it.loc == Some(Loc::Recycle) && it.path.is_empty() {
                transfer::recycle(paths, self.hwnd);
            } else {
                let op = if key_down(VK_CONTROL) { Op::Copy } else { Op::Move };
                transfer::start(op, paths.into_iter().map(Ep::Local).collect(), Some(Ep::Local(it.path)), Policy::Ask);
            }
            return;
        }
        let cfg = config::shared();
        if cfg.desktop_auto_arrange {
            return; // auto arrange decides the places: the icons go back
        }
        for (i, r) in deskgrid::drop(&self.rects, &d.items, d.dx, d.dy, &self.grid, cfg.desktop_grid) {
            self.rects[i] = r;
        }
        self.remember_places();
        invalidate(self.hwnd);
    }
    /// Files dropped from another window at (x, y): with free placement they appear there.
    fn place_incoming(&mut self, names: &[String], x: i32, y: i32) {
        if config::get().desktop_auto_arrange || names.is_empty() {
            return;
        }
        if self.on.contains(&None) {
            self.remember_places();
        }
        let g = &self.grid;
        let moving: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
        let mut taken: std::collections::HashSet<deskgrid::Cell> =
            self.items.iter().zip(&self.rects).filter(|(it, _)| !moving.contains(&item_key(it))).map(|(_, r)| g.nearest(r.left, r.top)).collect();
        let (x, y) = (x - g.areas[0].px / 2, y - g.areas[0].py / 3);
        for k in moving {
            if let Some(c) = deskgrid::nearest_free(g, &taken, x, y) {
                taken.insert(c);
                let r = g.cell(c);
                let p = g.place(r.left, r.top);
                self.store.places.insert(k, deskgrid::Place { screen: self.on[c.0].unwrap_or(0), ..p });
            }
        }
        self.save_places();
        self.layout();
        invalidate(self.hwnd);
    }
    fn selected(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|&i| self.sel[i]).collect()
    }
    fn selected_paths(&self) -> Vec<String> {
        self.selected().into_iter().map(|i| &self.items[i]).filter(|i| !i.path.is_empty()).map(|i| i.path.clone()).collect()
    }
    fn open(&mut self, i: usize) {
        let it = self.items[i].clone();
        if let Some(l) = it.loc {
            crate::fm::open_window(l, None);
        } else if it.path.is_empty() {
            crate::cpanel::open(None);
        } else {
            fileops::open_file(self.hwnd, &it.path);
        }
    }
    fn draw(&mut self, dc: HDC, r: &RECT, clip: &RECT) {
        unsafe {
            IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom);
            if self.wall.1 != 0 {
                if crate::gpu::on(dc) {
                    crate::gpu::still(self.wall.0);
                }
                BitBlt(dc, clip.left, clip.top, gfx::width(clip), gfx::height(clip), self.wall.1, clip.left, clip.top, SRCCOPY);
            } else {
                gfx::fill(dc, r, background_color());
            }
        }
        if config::get().desktop_icons && !livewall::icons_hidden() {
            self.draw_icons(dc, clip);
        }
        unsafe { SelectClipRgn(dc, 0) };
    }
    /// Only the icons, over a live wallpaper.
    fn draw_over(&mut self) {
        let c = client_rect(self.hwnd);
        let icons = config::get().desktop_icons && !livewall::icons_hidden();
        let band = self.band.map(|(x0, y0, x1, y1)| gfx::rc(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)));
        let now = if icons { livewall::around(self.rects.iter().copied().chain(self.drag_bounds()).chain(band)).map(|r| gfx::inflate(&r, 2, 2)) } else { None };
        let mut over = std::mem::take(&mut self.over);
        over.show(self.hwnd, c.right, c.bottom, now, |dc, r| {
            unsafe { IntersectClipRect(dc, r.left, r.top, r.right, r.bottom) };
            if icons {
                self.draw_icons(dc, r);
            }
            unsafe { SelectClipRgn(dc, 0) };
        });
        self.over = over;
    }
    fn draw_icons(&mut self, dc: HDC, clip: &RECT) {
        let t = gfx::theme();
        let mut wanted = Vec::new();
        let dragging: Vec<usize> = self.drag.as_ref().map(|d| d.items.clone()).unwrap_or_default();
        // where dragged icons would land (grid), under everything else
        if let Some(d) = &self.drag {
            for (_, pr) in &d.preview {
                if gfx::intersects(pr, clip) {
                    gfx::alpha_fill(dc, pr, gfx::rgb(255, 255, 255), 28);
                    gfx::frame(dc, pr, gfx::blend(t.accent, gfx::rgb(255, 255, 255), 0.5));
                }
            }
        }
        let target = self.drag.as_ref().and_then(|d| d.target);
        for i in 0..self.items.len() {
            let Some(cr) = self.rects.get(i).copied() else { break };
            if dragging.contains(&i) || !gfx::intersects(&cr, clip) {
                continue;
            }
            if self.sel[i] {
                gfx::alpha_fill(dc, &cr, t.accent, 90);
                gfx::frame(dc, &cr, gfx::blend(t.accent, gfx::rgb(255, 255, 255), 0.4));
            } else if target == Some(i) {
                gfx::alpha_fill(dc, &cr, t.accent, 70);
                gfx::frame(dc, &cr, t.accent);
            } else if self.hover == Some(i) && self.drag.is_none() {
                gfx::alpha_fill(dc, &cr, gfx::rgb(255, 255, 255), 40);
            }
            self.draw_item(dc, i, &cr, &mut wanted);
        }
        // dragged icons follow the cursor, on top
        if let Some((dx, dy)) = self.drag.as_ref().map(|d| (d.dx, d.dy)) {
            for &i in &dragging {
                let Some(r) = self.rects.get(i) else { continue };
                let cr = gfx::rc(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy);
                if gfx::intersects(&cr, clip) {
                    gfx::alpha_fill(dc, &cr, t.accent, 60);
                    self.draw_item(dc, i, &cr, &mut wanted);
                }
            }
        }
        thumbs::want(self.hwnd, WM_THUMB, 0, wanted);
        if let Some((x0, y0, x1, y1)) = self.band {
            let br = gfx::rc(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1));
            gfx::alpha_fill(dc, &br, t.accent, 60);
            gfx::frame(dc, &br, t.accent);
        }
    }
    fn draw_item(&self, dc: HDC, i: usize, cr: &RECT, wanted: &mut Vec<(thumbs::Key, String)>) {
        let it = &self.items[i];
        let ip = self.icon_px();
        let ir = gfx::rcw(cr.left + (gfx::width(cr) - ip) / 2, cr.top + self.s(2), ip, ip);
        // Image (and video...) files show a thumbnail when one is available.
        let key = if config::get().show_thumbnails && !it.dir && !it.path.is_empty() && thumbs::eligible(&it.path, &ext_of(&it.path), it.attrs) {
            Some(thumbs::Key::new(&it.path, it.mtime, it.size, ip))
        } else {
            None
        };
        let thumb = match key.map(|k| (thumbs::lookup(&k), k)) {
            Some((thumbs::Look::Ready(t), _)) => Some(t),
            Some((thumbs::Look::Missing, k)) => {
                wanted.push((k, it.path.clone()));
                None
            }
            _ => None,
        };
        if let Some(t) = thumb {
            thumbs::draw_in(dc, &t, &ir, true);
            let badge = config::get().thumb_type_icon;
            if badge {
                crate::fm::type_badge(dc, &t, &ir, true, icons::ext_info(&ext_of(&it.path), false).0, self.dpi);
            }
        } else if it.icon >= 0 && self.icon == 48 {
            icons::draw(dc, it.icon, ir.left, ir.top, icons::Size::Xl);
        } else if let Some(t) = thumbs::icon_image(it.icon, ip) {
            thumbs::draw_in(dc, &t, &ir, true);
        } else {
            gfx::glyph(dc, self.fonts.icon_xl, it.glyph, &ir, gfx::rgb(255, 255, 255));
        }
        let lr = gfx::rc(cr.left + self.s(1), ir.bottom + self.s(4), cr.right - self.s(1), cr.bottom);
        let flags = DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL | DT_NOPREFIX;
        let sh = gfx::rc(lr.left + 1, lr.top + 1, lr.right + 1, lr.bottom + 1);
        let line = {
            let c = config::get();
            c.single_click && (c.underline_always || self.hover == Some(i))
        };
        let nf = if line && self.under != 0 { self.under } else { self.fonts.ui };
        gfx::text(dc, &it.name, &sh, gfx::rgb(0, 0, 0), nf, flags);
        gfx::text(dc, &it.name, &lr, gfx::rgb(255, 255, 255), nf, flags);
    }    fn desktop_dir() -> Option<String> {
        known_folder(&folders::DESKTOP)
    }
    fn background_menu(&mut self, x: i32, y: i32) {
        let cfg = config::shared();
        let m = Menu::new();
        let view = Menu::new();
        for (id, name, px) in SIZES {
            view.check(id as _, name, self.icon == px);
        }
        view.sep().check(11, tr!("Auto arrange icons"), cfg.desktop_auto_arrange);
        view.check(12, tr!("Align icons to grid"), cfg.desktop_grid).sep();
        view.check(10, tr!("Show desktop icons"), cfg.desktop_icons);
        let (changes, credit) = (crate::cpanel::background_changes(), crate::cpanel::background_credit());
        if changes {
            view.sep().item(13, tr!("Next desktop background"));
        }
        if credit.is_some() {
            view.item(14, tr!("About this picture"));
        }
        m.sub(tr!("View"), view);
        m.item(1, tr!("Refresh")).sep();
        let (undo, redo) = crate::undo::labels();
        if let Some(label) = undo { m.item(30, &label); }
        if let Some(label) = redo { m.item(31, &label); }
        m.sep();
        m.item_if(2, tr!("Paste"), fileops::can_paste());
        let new = Menu::new();
        new.item(3, tr!("Folder")).item(4, tr!("Text document"));
        m.sub(tr!("New"), new).sep();
        m.item(5, tr!("Open in Terminal")).item(6, tr!("Open Desktop folder")).sep();
        m.item(7, tr!("Display settings")).item(8, tr!("Personalize")).item(9, "Rusty Explorer settings");
        let hwnd = self.hwnd;
        let id = if crate::ctxmenu::classic() {
            m.show(hwnd, x, y)
        } else {
            use crate::ctxmenu::{Ctx, HostItem, Picked};
            let mut ctx = Ctx::background(&Self::desktop_dir().unwrap_or_default(), true);
            ctx.view = SIZES.iter().map(|&(id, name, px)| HostItem::new(id as _, name, self.icon == px)).collect();
            ctx.view.extend([
                HostItem::sep(),
                HostItem::new(11, tr!("Auto arrange icons"), cfg.desktop_auto_arrange),
                HostItem::new(12, tr!("Align icons to grid"), cfg.desktop_grid),
                HostItem::new(10, tr!("Show desktop icons"), cfg.desktop_icons),
            ]);
            if changes {
                ctx.view.extend([HostItem::sep(), HostItem::new(13, tr!("Next desktop background"), false)]);
            }
            if credit.is_some() {
                ctx.view.push(HostItem::new(14, tr!("About this picture"), false));
            }
            match crate::ctxmenu::show(hwnd, x, y, &ctx) {
                Picked::HostItem(i) => i as usize,
                Picked::Host("refresh") => 1,
                Picked::Host("undo") => 30,
                Picked::Host("redo") => 31,
                Picked::Host("new_folder") => 3,
                Picked::Created(p, ..) => {
                    crate::undo::created(p);
                    self.reload_items();
                    0
                }
                _ => 0,
            }
        };
        let dir = Self::desktop_dir();
        match id {
            30 => crate::undo::run(hwnd, true),
            31 => crate::undo::run(hwnd, false),
            10 => config::update(|c| c.desktop_icons = !c.desktop_icons),
            13 => crate::cpanel::next_background(),
            14 => {
                if let Some((title, credit, link)) = credit {
                    let text = [title.as_str(), credit.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
                    if link.is_empty() {
                        dialogs::info(hwnd, &text);
                    } else if dialogs::confirm(hwnd, tr!("About this picture"), &tf!("{0}\n\nRead more about it in your browser?", text)) {
                        crate::taskbar::launch(&link);
                    }
                }
            }
            11 => {
                config::update(|c| c.desktop_auto_arrange = !c.desktop_auto_arrange);
                self.mode_changed();
            }
            12 => {
                config::update(|c| c.desktop_grid = !c.desktop_grid);
                self.mode_changed();
            }
            15..=17 => self.set_icon_size(SIZES[id - 15].2),
            1 => {
                self.reload_items();
                self.reload_wallpaper();
            }
            2 => {
                if let (Some((srcs, cut)), Some(d)) = (fileops::clipboard_sources(hwnd), dir) {
                    transfer::start(if cut { Op::Move } else { Op::Copy }, srcs, Some(Ep::Local(d)), Policy::Ask);
                    if cut {
                        fileops::clear_cut(hwnd);
                    }
                }
            }
            3 => {
                if let Some(d) = dir {
                    let names: Vec<String> = self.items.iter().map(|i| file_name(&i.path).to_string()).collect();
                    let n = vfs::unique_name(tr!("New folder"), &names);
                    match vfs::make_dir(&Loc::Local(d), &n) {
                        Ok(Loc::Local(path)) => crate::undo::created(path),
                        Err(e) => dialogs::error(hwnd, &e),
                        _ => {},
                    }
                }
            }
            4 => {
                if let Some(d) = dir {
                    let names: Vec<String> = self.items.iter().map(|i| file_name(&i.path).to_string()).collect();
                    if let Err(e) = fileops::new_text_file(&d, &names) {
                        dialogs::error(hwnd, &e);
                    }
                }
            }
            5 => {
                if let Some(d) = dir {
                    fileops::terminal_here(hwnd, &d)
                }
            }
            6 => {
                if let Some(d) = dir {
                    crate::fm::open_window(Loc::Local(d), None)
                }
            }
            7 => {
                crate::taskbar::launch("ms-settings:display");
            }
            8 => {
                crate::taskbar::launch("ms-settings:personalization");
            }
            9 => crate::cpanel::open_own(""),
            _ => {}
        }
    }
    fn item_menu(&mut self, x: i32, y: i32) {
        let hwnd = self.hwnd;
        let sel = self.selected();
        if sel.len() == 1 && self.items[sel[0]].path.is_empty() {
            let it = self.items[sel[0]].clone();
            let mut items = vec![PItem::new(1, tr!("Open"), Icon::Glyph('\u{E8E5}')), PItem::new(2, tr!("Open in new window"), Icon::Glyph('\u{E8A7}'))];
            if it.loc == Some(Loc::Recycle) {
                items.push(PItem::sep());
                items.push(PItem::new(3, tr!("Empty Recycle Bin"), Icon::Glyph(g::DELETE)));
            }
            if it.loc == Some(Loc::ThisPc) {
                items.push(PItem::sep());
                items.push(PItem::new(4, tr!("Properties"), Icon::Glyph(g::INFO)));
            }
            let chosen = if crate::ctxmenu::classic() {
                let m = Menu::new();
                for i in &items {
                    let _ = if i.sep { m.sep() } else { m.item(i.id as usize, &i.label) };
                }
                m.show(hwnd, x, y) as u32
            } else {
                popmenu::track(hwnd, x, y, items, &mut |_| vec![], false).unwrap_or(0)
            };
            match chosen {
                1 | 2 => self.open(sel[0]),
                4 => fileops::pc_properties(),
                3 => {
                    let (n, _) = vfs::recycle_count();
                    if n > 0 && dialogs::confirm(hwnd, tr!("Empty Recycle Bin"), &tf!("Permanently delete all {0} item(s) in the Recycle Bin?", n)) {
                        crate::recycle::empty();
                    }
                }
                _ => {}
            }
            return;
        }
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        let dirs = paths.iter().all(|p| is_dir(p));
        if !crate::ctxmenu::classic() {
            use crate::ctxmenu::{Ctx, Picked};
            let sel: Vec<(String, bool)> = paths.iter().map(|p| (p.clone(), is_dir(p))).collect();
            match crate::ctxmenu::show(hwnd, x, y, &Ctx::items(sel, &Self::desktop_dir().unwrap_or_default())) {
                Picked::Host("open") | Picked::Host("open_new_tab") | Picked::Host("open_new_window") => {
                    for i in self.selected() {
                        self.open(i);
                    }
                }
                Picked::Host("rename") => self.rename(),
                Picked::Host("delete") => self.delete(key_down(VK_SHIFT)),
                _ => {}
            }
            self.reload_items();
            return;
        }
        match fileops::shell_menu(hwnd, &paths, x, y, &|_m: &Menu| {}, dirs) {
            CtxResult::Verb(v) => match v.as_str() {
                "open" | "explore" | "opennewwindow" | "opennewtab" => {
                    for i in self.selected() {
                        self.open(i);
                    }
                }
                "rename" => self.rename(),
                "delete" => self.delete(key_down(VK_SHIFT)),
                "cut" | "copy" => {
                    let eps: Vec<Ep> = paths.iter().map(|p| Ep::Local(p.clone())).collect();
                    fileops::copy_to_clipboard(hwnd, &eps, v == "cut");
                }
                "paste" => {
                    if let Some((srcs, cut)) = fileops::clipboard_sources(hwnd) {
                        if is_dir(&paths[0]) {
                            transfer::start(if cut { Op::Move } else { Op::Copy }, srcs, Some(Ep::Local(paths[0].clone())), Policy::Ask);
                        }
                    }
                }
                "link" => {
                    fileops::shell_menu(hwnd, &paths, x, y, &|_| {}, false);
                }
                _ => {}
            },
            _ => {}
        }
        self.reload_items();
    }
    fn rename(&mut self) {
        let Some(i) = self.focus.filter(|&i| !self.items[i].path.is_empty()) else { return };
        let it = self.items[i].clone();
        let cur = file_name(&it.path).to_string();
        if let Some(n) = dialogs::prompt(self.hwnd, tr!("Rename"), tr!("New name"), &cur) {
            let n = n.trim();
            if !n.is_empty() && n != cur {
                let paths = self.selected_paths();
                if paths.len() > 1 {
                    let (hwnd, title, base) = (self.hwnd, n.to_string(), crate::undo::base_name(n, file_name(&it.path)));
                    let hold = crate::undo::hold();
                    std::thread::spawn(move || {
                        let _hold = hold;
                        let mut done = Vec::new();
                        for (i, from) in paths.into_iter().enumerate() {
                            if is_protected(&from) { dialogs::error(hwnd, &transfer::refusal(file_name(&from))); continue; }
                            let name = if is_dir(&from) { format!("{title} ({})", i + 1) }
                                else { format!("{base} ({}){}", i + 1, split_ext(file_name(&from)).1) };
                            let Ok(name) = new_name(&name) else { continue };
                            let Some(par) = parent_path(&from) else { continue };
                            let to = join_path(&par, name);
                            if unsafe { MoveFileExW(long_path(&from).as_ptr(), long_path(&to).as_ptr(), 0) } == 0 {
                                dialogs::error(hwnd, &last_error());
                            } else {
                                done.push((from, to));
                                crate::app::location_changed(&par);
                            }
                        }
                        crate::undo::renamed_many(done);
                    });
                    return;
                }
                if let Some(par) = parent_path(&it.path) {
                    let r = new_name(n).and_then(|n| {
                        let dst = join_path(&par, n);
                        if unsafe { MoveFileExW(long_path(&it.path).as_ptr(), long_path(&dst).as_ptr(), 0) } == 0 { Err(last_error()) } else { Ok(()) }
                    });
                    if let Err(e) = r {
                        dialogs::error(self.hwnd, &e);
                    } else {
                        crate::undo::renamed(it.path.clone(), join_path(&par, n));
                    }
                }
            }
        }
        self.reload_items();
    }
    fn delete(&mut self, permanent: bool) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        if permanent {
            if dialogs::confirm(self.hwnd, tr!("Delete permanently"), &tf!("Permanently delete {0} item(s)?", paths.len())) {
                transfer::start(Op::Delete, paths.into_iter().map(Ep::Local).collect(), None, Policy::Ask);
            }
        } else {
            transfer::recycle(paths, self.hwnd);
        }
    }
    /// Files were dropped at `pt`. What it starts.
    fn dropped(&mut self, files: Vec<String>, pt: POINT) -> Option<std::sync::Arc<transfer::Job>> {
        let target = self.hit(pt.x, pt.y).and_then(|i| self.items.get(i).cloned());
        let on_desktop = target.is_none();
        let d = match target {
            Some(it) if it.dir && !it.path.is_empty() => it.path,
            Some(it) if it.loc == Some(Loc::Recycle) => {
                transfer::recycle(files, self.hwnd);
                return None;
            }
            _ => Self::desktop_dir()?,
        };
        if on_desktop {
            // onto the desktop itself: the files appear (or move) where they were dropped
            let names: Vec<String> = files.iter().map(|f| file_name(f).to_string()).collect();
            self.place_incoming(&names, pt.x, pt.y);
        }
        let eps: Vec<Ep> = files.into_iter().filter(|f| parent_path(f).is_none_or(|p| !same_path(&p, &d))).map(Ep::Local).collect();
        if eps.is_empty() || (!key_down(VK_CONTROL) && crate::ctxmenu::link_drives(self.hwnd, &eps, &Ep::Local(d.clone()))) {
            return None;
        }
        let op = if key_down(VK_SHIFT) {
            Op::Move
        } else if key_down(VK_CONTROL) {
            Op::Copy
        } else {
            match &eps[0] {
                Ep::Local(p) if volume_of(p) == volume_of(&d) => Op::Move,
                _ => Op::Copy,
            }
        };
        Some(transfer::start(op, eps, Some(Ep::Local(d)), Policy::Ask))
    }
}

impl Wnd for Desktop {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                self.hwnd = hwnd;
                self.dpi = dpi_of(hwnd);
                self.fonts = Fonts::new(self.dpi);
                crate::app::register(hwnd);
                unsafe {
                    crate::droptarget::register(hwnd);
                    DragAcceptFiles(hwnd, 1);
                    ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, std::ptr::null_mut());
                    ChangeWindowMessageFilterEx(hwnd, 0x0049, MSGFLT_ALLOW, std::ptr::null_mut());
                }
                livewall::make_view(hwnd);
                self.reload_wallpaper();
                self.reload_items();
                // the bin too: its picture shows whether it is empty
                let folders = [known_folder(&folders::DESKTOP), known_folder(&folders::PUBLIC_DESKTOP), Some(vfs::system_recycle_dir())];
                for d in folders {
                    if let Some(d) = d {
                        if let Some(w) = Watcher::new(&d, hwnd, WM_DIRCHG, 0) {
                            self.watchers.push(w);
                        }
                    }
                }
                Some(0)
            }
            livewall::WM_SPAWN => {
                if livewall::spawn(hwnd, self.wall.1) {
                    self.bb.release();
                    self.draw_over();
                }
                Some(0)
            }
            livewall::WM_REPAINT => {
                livewall::repainting();
                self.draw_over();
                Some(0)
            }
            WM_PAINT if livewall::on() => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    BeginPaint(hwnd, &mut ps);
                    EndPaint(hwnd, &ps);
                }
                livewall::repaint(hwnd);
                Some(0)
            }
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    self.draw(dc, &r, &ps.rcPaint);
                    self.bb.present(wdc, &ps.rcPaint);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_WINDOWPOSCHANGING if livewall::on() => {
                livewall::keep_order(lp);
                Some(0)
            }
            WM_WINDOWPOSCHANGING => {
                // Always stay at the bottom of the z-order.
                let wpos = unsafe { &mut *(lp as *mut WINDOWPOS) };
                wpos.hwndInsertAfter = HWND_BOTTOM;
                wpos.flags &= !SWP_NOZORDER;
                Some(0)
            }
            WM_MOUSEACTIVATE => Some(MA_ACTIVATE),
            WM_ACTIVATE if livewall::on() => {
                livewall::settle(hwnd);
                None
            }
            WM_ACTIVATE => {
                unsafe { SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
                None
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let (x, y) = (x_of(lp), y_of(lp));
                if let Some((px, py, _)) = self.press {
                    if (x - px).abs() > self.s(4) || (y - py).abs() > self.s(4) {
                        // Drag the selected icons around the desktop; leaving it (over a window
                        // or the taskbar) turns this into a normal file drag.
                        self.press = None;
                        self.hover = None;
                        self.drag = Some(Drag { items: self.selected(), x0: px, y0: py, dx: 0, dy: 0, preview: vec![], target: None });
                        self.update_drag(x, y);
                    }
                    return Some(0);
                }
                if self.drag.is_some() {
                    let mut p = POINT { x, y };
                    unsafe { ClientToScreen(hwnd, &mut p) };
                    let over = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
                    if over != hwnd && over != 0 {
                        let paths = self.selected_paths();
                        if !paths.is_empty() {
                            self.cancel_drag();
                            unsafe { ReleaseCapture() };
                            fileops::drag_files(hwnd, &paths);
                            self.reload_items();
                            return Some(0);
                        }
                    }
                    self.update_drag(x, y);
                    return Some(0);
                }
                if let Some(b) = &mut self.band {
                    b.2 = x;
                    b.3 = y;
                    let br = gfx::rc(b.0.min(b.2), b.1.min(b.3), b.0.max(b.2), b.1.max(b.3));
                    for (i, r) in self.rects.iter().enumerate() {
                        self.sel[i] = gfx::intersects(r, &br);
                    }
                    invalidate(hwnd);
                    return Some(0);
                }
                let h = self.hit(x, y);
                if h != self.hover {
                    self.hover = h;
                    self.hover_changed();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_SETCURSOR if loword(lp as usize) == 1 && self.hover.is_some() && self.drag.is_none() && single_click() => {
                unsafe { SetCursor(LoadCursorW(0, IDC_HAND)) };
                Some(1)
            }
            WM_MOUSELEAVE => {
                self.stop_hover();
                self.hover = None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (x_of(lp), y_of(lp));
                let ctrl = wp & MK_CONTROL != 0;
                self.stop_hover();
                unsafe { SetFocus(hwnd) };
                match self.hit(x, y) {
                    Some(i) => {
                        if ctrl {
                            self.sel[i] = !self.sel[i];
                        } else if !self.sel[i] {
                            self.sel.iter_mut().for_each(|s| *s = false);
                            self.sel[i] = true;
                        }
                        self.focus = Some(i);
                        self.press = Some((x, y, i));
                    }
                    None => {
                        if !ctrl {
                            self.sel.iter_mut().for_each(|s| *s = false);
                        }
                        self.band = Some((x, y, x, y));
                    }
                }
                unsafe { SetCapture(hwnd) };
                invalidate(hwnd);
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp != hwnd && self.drag.is_some() {
                    self.cancel_drag();
                }
                None
            }
            WM_LBUTTONUP => {
                if self.drag.is_some() {
                    let (x, y) = (x_of(lp), y_of(lp));
                    self.update_drag(x, y);
                    self.finish_drag();
                    unsafe { ReleaseCapture() };
                    return Some(0);
                }
                unsafe { ReleaseCapture() };
                if let Some((_, _, i)) = self.press.take() {
                    if wp & MK_CONTROL == 0 {
                        self.sel.iter_mut().for_each(|s| *s = false);
                        self.sel[i] = true;
                        if wp & MK_SHIFT == 0 && self.hit(x_of(lp), y_of(lp)) == Some(i) && single_click() {
                            self.open(i);
                        }
                    }
                }
                self.band = None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDBLCLK => {
                // (with one click to open, the first one did)
                if let Some(i) = self.hit(x_of(lp), y_of(lp)).filter(|_| !single_click()) {
                    self.open(i);
                }
                Some(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = (x_of(lp), y_of(lp));
                let mut p = POINT { x, y };
                unsafe { ClientToScreen(hwnd, &mut p) };
                self.stop_hover();
                match self.hit(x, y) {
                    Some(i) => {
                        if !self.sel[i] {
                            self.sel.iter_mut().for_each(|s| *s = false);
                            self.sel[i] = true;
                        }
                        self.focus = Some(i);
                        invalidate(hwnd);
                        self.item_menu(p.x, p.y);
                    }
                    None => {
                        self.sel.iter_mut().for_each(|s| *s = false);
                        invalidate(hwnd);
                        self.background_menu(p.x, p.y);
                    }
                }
                Some(0)
            }
            // (Windows sends the wheel to the window under the mouse too: only when the desktop is the one in use)
            WM_MOUSEWHEEL if loword(wp) as usize & MK_CONTROL != 0 && unsafe { GetFocus() } == hwnd => {
                let busy = self.press.is_some() || self.band.is_some() || self.drag.is_some();
                if !busy && config::get().desktop_icons && !livewall::icons_hidden() {
                    self.zoom((hiword(wp) as i16) as i32);
                }
                Some(0)
            }
            WM_KEYDOWN => {
                let ctrl = key_down(VK_CONTROL);
                if ctrl && wp as u32 == b'Z' as u32 {
                    crate::undo::run(hwnd, !key_down(VK_SHIFT));
                    return Some(0);
                }
                if ctrl && wp as u32 == b'Y' as u32 {
                    crate::undo::run(hwnd, false);
                    return Some(0);
                }
                match wp as u32 {
                    VK_RETURN => {
                        for i in self.selected() {
                            self.open(i);
                        }
                    }
                    VK_DELETE => self.delete(key_down(VK_SHIFT)),
                    VK_F2 => self.rename(),
                    VK_F5 => {
                        self.reload_items();
                        self.reload_wallpaper();
                    }
                    k if ctrl && k == b'A' as u32 => {
                        self.sel.iter_mut().for_each(|s| *s = true);
                    }
                    k if ctrl && (k == b'C' as u32 || k == b'X' as u32) => {
                        let eps: Vec<Ep> = self.selected_paths().into_iter().map(Ep::Local).collect();
                        if !eps.is_empty() {
                            fileops::copy_to_clipboard(hwnd, &eps, k == b'X' as u32);
                        }
                    }
                    k if ctrl && k == b'V' as u32 => {
                        if let (Some((srcs, cut)), Some(d)) = (fileops::clipboard_sources(hwnd), Self::desktop_dir()) {
                            transfer::start(if cut { Op::Move } else { Op::Copy }, srcs, Some(Ep::Local(d)), Policy::Ask);
                        }
                    }
                    VK_ESCAPE if self.drag.is_some() => {
                        self.cancel_drag();
                        unsafe { ReleaseCapture() };
                    }
                    k @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) => {
                        if !self.items.is_empty() {
                            // the nearest icon that way: works for any arrangement
                            let (dx, dy) = match k {
                                VK_UP => (0, -1),
                                VK_DOWN => (0, 1),
                                VK_LEFT => (-1, 0),
                                _ => (1, 0),
                            };
                            let to = match self.focus {
                                Some(f) => deskgrid::neighbour(&self.rects, f, dx, dy).unwrap_or(f),
                                None => 0,
                            };
                            self.sel.iter_mut().for_each(|s| *s = false);
                            self.sel[to] = true;
                            self.focus = Some(to);
                        }
                    }
                    _ => return None,
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_DROPFILES => {
                let (files, pt) = fileops::dropped_files(wp);
                self.dropped(files, pt);
                Some(0)
            }
            crate::droptarget::WM_DROPPED => {
                crate::droptarget::taken(wp, lp, |files, pt| self.dropped(files, pt));
                Some(0)
            }
            WM_DIRCHG => {
                unsafe { SetTimer(hwnd, T_RELOAD, 250, std::ptr::null()) };
                Some(0)
            }
            WM_TIMER if wp == T_RELOAD => {
                unsafe { KillTimer(hwnd, T_RELOAD) };
                self.reload_items();
                Some(0)
            }
            WM_TIMER if wp == T_HOVER => {
                unsafe { KillTimer(hwnd, T_HOVER) };
                self.hover_select();
                Some(0)
            }
            WM_TIMER if wp == T_TIP => {
                unsafe { KillTimer(hwnd, T_TIP) };
                self.show_tip();
                Some(0)
            }
            WM_ICONS => Some(0),
            WM_THUMB => {
                let d = unsafe { take_box::<thumbs::Done>(lp) };
                if let Some(i) = self.items.iter().position(|it| it.path.to_lowercase() == d.path) {
                    if let Some(r) = self.rects.get(i) {
                        if livewall::on() {
                            livewall::repaint(hwnd);
                        } else {
                            unsafe { InvalidateRect(hwnd, r, 0) };
                        }
                    }
                }
                Some(0)
            }
            WM_SETTINGCHANGE => {
                if lp != 0 && unsafe { from_ptr(lp as *const u16) } == crate::cpanel::ICONS_CHANGED {
                    // not here: the sender waits, and an icon's file can be slow
                    unsafe { SetTimer(hwnd, T_RELOAD, 50, std::ptr::null()) };
                    return None;
                }
                if wp as u32 == SPI_SETDESKWALLPAPER || wp as u32 == SPI_SETWORKAREA || lp != 0 && unsafe { from_ptr(lp as *const u16) } == "Control Panel\\Desktop" {
                    self.layout();
                    self.reload_wallpaper();
                }
                None
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                let v = virtual_screen();
                unsafe { SetWindowPos(hwnd, HWND_BOTTOM, v.left, v.top, v.right - v.left, v.bottom - v.top, SWP_NOACTIVATE) };
                livewall::resize(&v);
                self.dpi = dpi_of(hwnd);
                self.fonts = Fonts::new(self.dpi);
                unsafe { DeleteObject(self.under) };
                self.under = crate::fm::underlined(self.dpi);
                self.layout();
                self.reload_wallpaper();
                Some(0)
            }
            crate::app::WM_APP_CONFIG => {
                self.mode_changed();
                self.stop_hover();
                if self.files != shown_files() {
                    unsafe { SetTimer(hwnd, T_RELOAD, 50, std::ptr::null()) };
                }
                invalidate(hwnd);
                Some(0)
            }
            crate::app::WM_APP_LOC_CHANGED => {
                let _ = unsafe { take_box::<String>(lp) };
                unsafe { SetTimer(hwnd, T_RELOAD, 250, std::ptr::null()) };
                Some(0)
            }
            WM_CLOSE => Some(0), // Alt+F4 on the desktop: the shell decides (do nothing here)
            WM_CLOSE_DESKTOP => {
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                crate::droptarget::unregister(hwnd);
                thumbs::cancel(hwnd);
                self.stop_hover();
                livewall::end();
                self.release_wall();
                unsafe {
                    DeleteObject(self.under);
                    PostQuitMessage(0);
                }
                Some(0)
            }
            _ => None,
        }
    }
}
