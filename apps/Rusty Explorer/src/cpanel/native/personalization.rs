//! Personalization: background, colours, themes, lock screen, Start, taskbar, touch keyboard,
//! dynamic lighting, fonts, device usage and the Copilot key.
//!
//! Every page is a `Sheet`: a list of rows made anew for each paint and click from the settings
//! as they are now. Rusty Explorer draws the desktop, the taskbar and Start itself, so those pages
//! change its own settings, and Windows' value of the same thing with it.
//!
//! The desktop (desktop.rs) shows one picture. A picture per display is composed into one image of
//! the whole desktop with the "Span" fit; a slideshow is a scheduled task that runs this exe
//! (`--settings-do personalization slideshow-next`), and so is the picture of the day
//! (spotlight.rs). What was chosen is in wallpaper.ini.
use super::*;
use crate::config::{self, Config};
use crate::cpanel::sysdata::Key;
use crate::dialogs;
use crate::gfx::{self, rgb};
use crate::quick::winrt::{self, iid};
use core::ffi::c_void;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

mod art;

pub(crate) fn wallpaper_for_guide(w: usize, h: usize) -> Vec<u8> { art::paint(0, w, h) }
mod darkmode;
mod keyboard;
mod lighting;
mod lockshow;
mod spotlight;
mod themekit;
pub use darkmode::start as start_dark_mode;
pub use themekit::{place_icon, ICONS_CHANGED};

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const THEMES: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const START: &str = r"Software\Microsoft\Windows\CurrentVersion\Start";
const DESKTOP: &str = r"Control Panel\Desktop";
const WALLPAPERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers";
const LIGHTING: &str = r"Software\Microsoft\Lighting";
const LOCK: &str = r"Software\Microsoft\Windows\CurrentVersion\Lock Screen";
const CDM: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const TABTIP: &str = r"Software\Microsoft\TabletTip\1.7";
const BRANDED_KEY: &str = r"Software\Microsoft\Windows\Shell\BrandedKey";
const INTENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudExperienceHost\Intent";
const HIDE_ICONS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
const FONTS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";
const LOGON_POLICY: &str = r"Software\Policies\Microsoft\Windows\System";

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SetSysColors(n: i32, which: *const i32, colors: *const u32) -> BOOL;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn AddFontResourceW(file: *const u16) -> i32;
    fn RemoveFontResourceW(file: *const u16) -> BOOL;
}
#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn SHLoadIndirectString(src: *const u16, out: *mut u16, n: u32, reserved: *mut *mut c_void) -> HRESULT;
}
#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    fn PowerGetActiveScheme(root: HKEY, out: *mut *mut GUID) -> u32;
    fn PowerSetActiveScheme(root: HKEY, scheme: *const GUID) -> u32;
    fn PowerReadACValueIndex(root: HKEY, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerReadDCValueIndex(root: HKEY, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerWriteACValueIndex(root: HKEY, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
    fn PowerWriteDCValueIndex(root: HKEY, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
}

// ------------------------------------------------------------------ entry points
pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    fn sheet<T: Sheet + 'static>(t: T) -> Option<Box<dyn Native>> {
        Some(Box::new(Shown(t)))
    }
    let p = match key {
        "Personalization" => sheet(Overview { hwnd, list: Load::new(hwnd, themes) }),
        "PersonalizeBackground2" => sheet(Background { hwnd, pics: Load::new(hwnd, windows_pictures), display: 0 }),
        "PersonalizeColors2" => sheet(Colors),
        "PersonalizeThemes" => sheet(Themes { hwnd, list: Load::new(hwnd, themes) }),
        "PersonalizeDL" => sheet(lighting::Lighting::new(hwnd)),
        "PersonalizeLockScreen2" => sheet(LockScreen { hwnd, now: Load::new(hwnd, lock_info) }),
        "PersonalizeTextInput" => sheet(List { rows: text_input_rows, full: false, hides: TEXT_INPUT_HIDES }),
        "Start" | "Start2" => sheet(List { rows: start_rows, full: true, hides: &[] }),
        "StartPlaces2" => sheet(List { rows: places_rows, full: true, hides: &[] }),
        // always whole: Windows' own search settings of this page crash outside its Settings app
        "Taskbar2" => sheet(List { rows: taskbar_rows, full: true, hides: &[] }),
        "PersonalizeCopilot" => sheet(List { rows: copilot_rows, full: true, hides: &[] }),
        "PersonalizeFonts" => sheet(Fonts { hwnd, list: Load::new(hwnd, families), find: String::new(), mine: false }),
        "UserIntent2" => sheet(List { rows: intent_rows, full: true, hides: &[] }),
        _ => None,
    };
    if p.is_some() {
        NOTE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    p
}

/// The parts that need administrator rights, and the slideshow's task (which has none).
pub fn elevated(args: &[String]) -> i32 {
    let ok = match args.first().map(|s| s.as_str()) {
        Some("slideshow-next") => return i32::from(!slideshow_next(false)),
        Some("logon-picture") => {
            if args.get(1).is_some_and(|a| a == "1") {
                reg_delete_value(HKEY_LOCAL_MACHINE, LOGON_POLICY, "DisableLogonBackgroundImage") || logon_picture()
            } else {
                set_dword_at(HKEY_LOCAL_MACHINE, LOGON_POLICY, "DisableLogonBackgroundImage", 1)
            }
        }
        Some("font-install") => args[1..].iter().filter(|f| install_font(f, true).is_err()).count() == 0,
        Some("font-remove") => args[1..].iter().filter(|t| remove_font(t, true).is_err()).count() == 0,
        _ => return 2,
    };
    i32::from(!ok)
}

/// What went wrong (or right) in the last change, shown at the top of the page.
static NOTE: Mutex<String> = Mutex::new(String::new());
fn note(hwnd: HWND, s: &str) {
    *NOTE.lock().unwrap_or_else(|e| e.into_inner()) = s.to_string();
    invalidate(hwnd);
}
/// Do something slow, then draw the page again.
fn work(hwnd: HWND, f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        com_init();
        f();
        invalidate(hwnd);
    });
}
/// WM_SETTINGCHANGE can wait on slow programs: not on the UI thread.
fn tell(area: &'static str) {
    std::thread::spawn(move || announce(area));
}

// ------------------------------------------------------------------ rows
type Get<'a, T> = Box<dyn Fn() -> T + 'a>;
type Do<'a, T> = Box<dyn Fn(T, HWND) + 'a>;
enum Kind<'a> {
    Section,
    Para,
    Switch(Get<'a, bool>, Do<'a, bool>),
    Pick(Vec<String>, Get<'a, Option<usize>>, Do<'a, usize>),
    Range(f64, f64, Get<'a, f64>, Do<'a, f64>),
    Button(String, Do<'a, ()>),
    Nav(Hot),
    Draw(Box<dyn Fn(&mut Pen) + 'a>),
}
struct Row<'a> {
    name: String,
    desc: String,
    level: i32,
    kind: Kind<'a>,
}
impl<'a> Row<'a> {
    fn new(name: &str, desc: &str, kind: Kind<'a>) -> Row<'a> {
        Row { name: name.into(), desc: desc.into(), level: 0, kind }
    }
    fn section(name: &str) -> Row<'a> {
        Row::new(name, "", Kind::Section)
    }
    fn para(text: &str) -> Row<'a> {
        Row::new(text, "", Kind::Para)
    }
    fn nav(name: &str, desc: &str, key: &str) -> Row<'a> {
        Row::new(name, desc, Kind::Nav(go(key)))
    }
    fn draw(f: impl Fn(&mut Pen) + 'a) -> Row<'a> {
        Row::new("", "", Kind::Draw(Box::new(f)))
    }
    fn button(name: &str, desc: &str, label: &str, f: impl Fn(HWND) + 'a) -> Row<'a> {
        Row::new(name, desc, Kind::Button(label.into(), Box::new(move |_, h| f(h))))
    }
    fn switch(name: &str, desc: &str, get: impl Fn() -> bool + 'a, set: impl Fn(bool, HWND) + 'a) -> Row<'a> {
        Row::new(name, desc, Kind::Switch(Box::new(get), Box::new(set)))
    }
    fn pick(name: &str, desc: &str, opts: &[&str], get: impl Fn() -> Option<usize> + 'a, set: impl Fn(usize, HWND) + 'a) -> Row<'a> {
        Row::new(name, desc, Kind::Pick(opts.iter().map(|s| s.to_string()).collect(), Box::new(get), Box::new(set)))
    }
    /// A 0/1 value of HKCU.
    fn reg(name: &str, desc: &str, key: &'static str, value: &'static str, def: u32, area: &'static str) -> Row<'a> {
        Row::switch(name, desc, move || dword(key, value, def) != 0, move |v, h| {
            save(h, set_dword(key, value, v as u32));
            tell(area);
        })
    }
    /// A choice kept as a number in HKCU.
    fn reg_pick(name: &str, desc: &str, key: &'static str, value: &'static str, def: u32, opts: &'static [(u32, &'static str)], area: &'static str) -> Row<'a> {
        let names: Vec<&str> = opts.iter().map(|o| o.1).collect();
        Row::pick(name, desc, &names, move || opts.iter().position(|o| o.0 == dword(key, value, def)), move |i, h| {
            save(h, set_dword(key, value, opts[i].0));
            tell(area);
        })
    }
    /// A switch of Rusty Explorer's own settings.
    fn cfg(name: &str, desc: &str, get: fn(&Config) -> bool, set: fn(&mut Config, bool)) -> Row<'a> {
        Row::switch(name, desc, move || get(&config::get()), move |v, _| {
            let old = config::snapshot();
            config::update(|c| set(c, v));
            mirror(&old);
        })
    }
    fn cfg_pick(name: &str, desc: &str, opts: &[&str], get: fn(&Config) -> usize, set: fn(&mut Config, usize)) -> Row<'a> {
        Row::pick(name, desc, opts, move || Some(get(&config::get())), move |v, _| {
            let old = config::snapshot();
            config::update(|c| set(c, v));
            mirror(&old);
        })
    }
    fn sub(mut self) -> Row<'a> {
        self.level = 1;
        self
    }
    /// Rows are found again by their text: the list may have changed since it was drawn.
    /// Ids below 0x8000_0000 are the page's own.
    fn id(&self) -> u32 {
        self.name.bytes().chain(self.level.to_string().bytes()).fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193)) | 0x8000_0000
    }
}

trait Sheet {
    fn rows(&self) -> Vec<Row<'_>>;
    /// Something `Kind::Draw` drew was clicked.
    fn hit(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
    fn full(&self) -> bool {
        true
    }
    fn hides(&self, _id: &str) -> bool {
        false
    }
}
/// A page of plain rows.
struct List {
    rows: fn() -> Vec<Row<'static>>,
    full: bool,
    hides: &'static [&'static str],
}
impl Sheet for List {
    fn rows(&self) -> Vec<Row<'_>> {
        (self.rows)()
    }
    fn full(&self) -> bool {
        self.full
    }
    fn hides(&self, id: &str) -> bool {
        self.hides.contains(&id)
    }
}

struct Shown<T>(T);
impl<T: Sheet> Native for Shown<T> {
    fn draw(&self, p: &mut Pen) {
        let n = NOTE.lock().unwrap_or_else(|e| e.into_inner()).clone();
        p.para(&n, p.t.danger);
        for r in self.0.rows() {
            let id = r.id();
            let ctl = match &r.kind {
                Kind::Section => {
                    p.section(&r.name);
                    continue;
                }
                Kind::Para => {
                    p.para(&r.name, p.t.dim);
                    continue;
                }
                Kind::Nav(h) => {
                    p.nav_row(&r.name, &r.desc, r.level, h.clone());
                    continue;
                }
                Kind::Draw(f) => {
                    f(p);
                    continue;
                }
                Kind::Switch(get, _) => Ctl::Switch(get()),
                Kind::Pick(opts, get, _) => Ctl::Combo(get().and_then(|i| opts.get(i).cloned()).unwrap_or_else(|| tr!("Choose").into())),
                Kind::Range(lo, hi, get, _) => Ctl::Slider(get(), *lo, *hi),
                Kind::Button(l, _) => Ctl::Button(l.clone()),
            };
            p.native_row(&r.name, &r.desc, r.level, ctl, true, id);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        note(hwnd, "");
        if id < 0x8000_0000 {
            return self.0.hit(id, hwnd, x, y);
        }
        let rows = self.0.rows();
        let Some(r) = rows.iter().find(|r| r.id() == id) else { return };
        match &r.kind {
            Kind::Switch(get, set) => set(!get(), hwnd),
            Kind::Pick(opts, get, set) => {
                if let Some(i) = choose(hwnd, x, y, opts, get()) {
                    set(i, hwnd);
                }
            }
            Kind::Button(_, f) => f((), hwnd),
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, f: f64, hwnd: HWND) {
        let rows = self.0.rows();
        if let Some(Kind::Range(lo, hi, _, set)) = rows.iter().find(|r| r.id() == id).map(|r| &r.kind) {
            set((lo + f * (hi - lo)).round(), hwnd);
        }
    }
    fn hides(&self, id: &str) -> bool {
        self.0.hides(id)
    }
    fn replaces(&self) -> bool {
        self.0.full()
    }
}

// ------------------------------------------------------------------ registry
fn dword(key: &str, value: &str, def: u32) -> u32 {
    reg_get_dword(HKEY_CURRENT_USER, key, value).unwrap_or(def)
}
fn set_value(root: HKEY, key: &str, value: &str, kind: u32, data: &[u8]) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(value).as_ptr(), 0, kind, data.as_ptr(), data.len() as u32);
        RegCloseKey(k);
        r == 0
    }
}
fn set_dword_at(root: HKEY, key: &str, value: &str, v: u32) -> bool {
    set_value(root, key, value, REG_DWORD, &v.to_le_bytes())
}
fn set_dword(key: &str, value: &str, v: u32) -> bool {
    set_dword_at(HKEY_CURRENT_USER, key, value, v)
}
fn save(hwnd: HWND, ok: bool) {
    if !ok {
        note(hwnd, tr!("Windows didn't let this setting change."));
    }
}

// ------------------------------------------------------------------ pictures
/// Decoded picture, top-down BGRA.
struct Img {
    w: i32,
    h: i32,
    px: Vec<u8>,
}
impl Img {
    fn draw(&self, dc: HDC, x: i32, y: i32) {
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: self.w, biHeight: -self.h, biPlanes: 1, biBitCount: 32, ..Default::default() }, bmiColors: [0] };
        unsafe { StretchDIBits(dc, x, y, self.w, self.h, 0, 0, self.w, self.h, self.px.as_ptr() as *const c_void, &bi, 0, SRCCOPY) };
    }
}

const CLSID_WIC: GUID = iid("cacaf262-9370-4615-a13b-9f5539da4c0a");
const IID_WIC: GUID = iid("ec5ec8a9-c395-4314-9c77-54d7a935ff70");
const WIC_PBGRA: GUID = iid("6fddc324-4e03-4bfe-b185-3d77768dc910");

/// Decode a picture; `size` gives the size wanted from the picture's own.
fn decode(path: &str, size: impl Fn(i32, i32) -> (i32, i32)) -> Option<Img> {
    type Out = *mut *mut c_void;
    type Decoder = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, u32, u32, Out) -> HRESULT;
    type Frame = unsafe extern "system" fn(*mut c_void, u32, Out) -> HRESULT;
    type Make = unsafe extern "system" fn(*mut c_void, Out) -> HRESULT;
    type Convert = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
    type Scale = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> HRESULT;
    type Size = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
    type Copy = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
    if let Some(i) = art_of(path).filter(|_| !path_exists(path)) {
        // ours, not on the disk yet: painted in the size that is asked for
        let (w, h) = size(3840, 2160);
        let (w, h) = (w.clamp(1, 16384), h.clamp(1, 16384));
        return Some(Img { w, h, px: art::paint(i, w as usize, h as usize) });
    }
    unsafe {
        let made = |r: HRESULT, p: *mut c_void| (r == 0 && !p.is_null()).then(|| Com(p));
        let mut p = std::ptr::null_mut();
        let r = CoCreateInstance(&CLSID_WIC, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_WIC, &mut p);
        let wic = made(r, p)?;
        let mut p = std::ptr::null_mut();
        let r = wic.f::<Decoder>(3)(wic.0, wz(path).as_ptr(), std::ptr::null(), 0x8000_0000, 1, &mut p);
        let dec = made(r, p)?;
        let mut p = std::ptr::null_mut();
        let r = dec.f::<Frame>(13)(dec.0, 0, &mut p);
        let frame = made(r, p)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.f::<Size>(3)(frame.0, &mut w, &mut h);
        if w == 0 || h == 0 || w > 32767 || h > 32767 {
            return None;
        }
        let (tw, th) = size(w as i32, h as i32);
        let (tw, th) = (tw.clamp(1, 32767), th.clamp(1, 32767));
        let mut p = std::ptr::null_mut();
        let r = wic.f::<Make>(11)(wic.0, &mut p);
        let scaler = made(r, p)?;
        if scaler.f::<Scale>(8)(scaler.0, frame.0, tw as u32, th as u32, 3 /*Fant*/) != 0 {
            return None;
        }
        let mut p = std::ptr::null_mut();
        let r = wic.f::<Make>(10)(wic.0, &mut p);
        let conv = made(r, p)?;
        if conv.f::<Convert>(8)(conv.0, scaler.0, &WIC_PBGRA, 0, std::ptr::null_mut(), 0.0, 0) != 0 {
            return None;
        }
        let stride = tw as usize * 4;
        let mut px = vec![0u8; stride * th as usize];
        (conv.f::<Copy>(7)(conv.0, std::ptr::null(), stride as u32, px.len() as u32, px.as_mut_ptr()) == 0).then_some(Img { w: tw, h: th, px })
    }
}
/// The picture put on a (w, h) area of `back` with one of the fits.
fn placed(path: &str, w: i32, h: i32, fit: Fit, back: COLORREF) -> Option<Img> {
    let img = decode(path, |iw, ih| {
        let (a, b) = (w as f64 / iw as f64, h as f64 / ih as f64);
        let by = |s: f64| ((iw as f64 * s).round() as i32, (ih as f64 * s).round() as i32);
        match fit {
            Fit::Fill | Fit::Span => by(a.max(b)),
            Fit::Fit => by(a.min(b)),
            Fit::Stretch => (w, h),
            Fit::Tile | Fit::Center => (iw, ih),
        }
    })?;
    let bg = [(back >> 16) as u8, (back >> 8) as u8, back as u8, 255];
    let mut px: Vec<u8> = bg.iter().copied().cycle().take(w as usize * h as usize * 4).collect();
    let (ox, oy) = if fit == Fit::Tile { (0, 0) } else { ((w - img.w) / 2, (h - img.h) / 2) };
    for y in 0..h {
        let sy = if fit == Fit::Tile { y % img.h } else { y - oy };
        if sy < 0 || sy >= img.h {
            continue;
        }
        for x in 0..w {
            let sx = if fit == Fit::Tile { x % img.w } else { x - ox };
            if sx >= 0 && sx < img.w {
                let (s, d) = ((sy as usize * img.w as usize + sx as usize) * 4, (y as usize * w as usize + x as usize) * 4);
                px[d..d + 3].copy_from_slice(&img.px[s..s + 3]);
            }
        }
    }
    Some(Img { w, h, px })
}

type Previews = HashMap<(String, i32, i32), Option<Arc<Img>>>;
static PREVIEWS: Mutex<Option<Previews>> = Mutex::new(None);
/// A picture filling `r`; it is decoded on a thread the first time.
fn preview(p: &Pen, hwnd: HWND, path: &str, r: &RECT) {
    let (w, h) = (gfx::width(r), gfx::height(r));
    gfx::fill(p.dc, r, p.t.input);
    if path.is_empty() || w < 1 || h < 1 || r.bottom < p.clip.top || r.top > p.clip.bottom {
        return;
    }
    let key = (path.to_lowercase(), w, h);
    let mut g = PREVIEWS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    match map.get(&key) {
        Some(Some(i)) => i.draw(p.dc, r.left, r.top),
        Some(None) => {}
        None => {
            if map.len() > 300 {
                map.clear();
            }
            map.insert(key.clone(), None);
            let path = path.to_string();
            std::thread::spawn(move || {
                if crate::cloudfiles::online_only(crate::cloudfiles::attributes(&path)) {
                    return;
                }
                com_init();
                let i = placed(&path, w, h, Fit::Fill, 0).map(Arc::new);
                if let Some(m) = PREVIEWS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    m.insert(key, i);
                }
                invalidate(hwnd);
            });
        }
    }
}
/// Pictures to pick from; picture i is `Hot::Native(base + i, false)`.
fn grid(p: &mut Pen, hwnd: HWND, list: &[String], current: &str, base: u32) {
    let (w, h, gap) = (p.s(112), p.s(70), p.s(8));
    let left = p.x + p.s(28);
    let mut x = left;
    p.gap(4);
    for (i, f) in list.iter().enumerate() {
        if x + w > p.x + p.w {
            x = left;
            p.y += h + gap;
        }
        let r = gfx::rcw(x, p.y, w, h);
        preview(p, hwnd, f, &r);
        let hot = Hot::Native(base + i as u32, false);
        if same_path(f, current) || p.hover.as_ref() == Some(&hot) {
            let c = p.t.accent;
            for d in 0..p.s(2) {
                gfx::frame(p.dc, &gfx::inflate(&r, d, d), c);
            }
        }
        p.hots.push((r, hot));
        x += w + gap;
    }
    p.y += h + p.s(10);
}
/// Colour squares, `cols` per line; colour i is `Hot::Native(base + i, false)`.
fn swatches(p: &mut Pen, colors: &[COLORREF], cols: usize, current: COLORREF, base: u32) {
    let (k, gap) = (p.s(34), p.s(4));
    let x0 = p.x + p.s(28);
    p.gap(4);
    for (i, &c) in colors.iter().enumerate() {
        let r = gfx::rcw(x0 + (i % cols) as i32 * (k + gap), p.y + (i / cols) as i32 * (k + gap), k, k);
        gfx::round_fill(p.dc, &r, p.s(3), c);
        let hot = Hot::Native(base + i as u32, false);
        if p.hover.as_ref() == Some(&hot) {
            gfx::round_frame(p.dc, &r, p.s(3), p.t.text);
        }
        if c == current {
            let light = (c & 0xff) * 299 + (c >> 8 & 0xff) * 587 + (c >> 16 & 0xff) * 114 > 150_000;
            gfx::glyph(p.dc, p.f.icon_sm, '\u{E73E}', &r, if light { 0 } else { 0xff_ffff });
        }
        p.hots.push((r, hot));
    }
    p.y += colors.len().div_ceil(cols.max(1)) as i32 * (k + gap) + p.s(8);
}

/// Windows' 48 accent colours, eight a line.
fn palette() -> Vec<COLORREF> {
    // columns of six, as Windows has them
    const C: [u32; 48] = [
        0x00B9FF, 0x5648E7, 0xD77800, 0xBC9900, 0x74757A, 0x767676, 0x008CFF, 0x2311E8, 0xB16300, 0x9A7D2D, 0x585A5D, 0x484A4C, //
        0x0C63F7, 0x5E00EA, 0xD88C8E, 0xC3B700, 0x8A7668, 0x7E7969, 0x1050CA, 0x5200C3, 0xD6696B, 0x878303, 0x6B5C51, 0x59544A, //
        0x013BDA, 0x8C00E3, 0xB86487, 0x94B200, 0x737C56, 0x647C64, 0x5069EF, 0x7700BF, 0xA94D74, 0x748501, 0x606848, 0x545E52, //
        0x3834D1, 0xB339C2, 0xC246B1, 0x6ACC00, 0x058249, 0x457584, 0x4343FF, 0x89009A, 0x981788, 0x3E8910, 0x107C10, 0x5F737E,
    ];
    (0..48).map(|i| C[i % 8 * 6 + i / 8]).collect()
}

// ------------------------------------------------------------------ dialogs
pub const IMAGES: (&str, &str) = ("Pictures", "*.jpg;*.jpeg;*.jfif;*.png;*.bmp;*.dib;*.gif;*.tif;*.tiff;*.wdp;*.heic;*.heif;*.avif;*.webp");
#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
/// The Open dialog. `filter` None picks a folder.
pub fn pick_files(hwnd: HWND, title: &str, filter: Option<(&str, &str)>, many: bool) -> Vec<String> {
    #[repr(C)]
    struct Spec {
        name: *const u16,
        spec: *const u16,
    }
    type Show = unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT;
    type Types = unsafe extern "system" fn(*mut c_void, u32, *const Spec) -> HRESULT;
    type SetU32 = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
    type GetU32 = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
    type SetStr = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;
    type GetObj = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type ItemAt = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
    type Name = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> HRESULT;
    const CLSID: GUID = iid("dc1c5a9c-e88a-4dde-a5a1-60f82a20aef7");
    const IID: GUID = iid("d57c7288-d4ad-4768-be02-9d969532d960");
    let mut out = vec![];
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&CLSID, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID, &mut p) != 0 || p.is_null() {
            return out;
        }
        let d = Com(p);
        let mut opts = 0u32;
        d.f::<GetU32>(10)(d.0, &mut opts);
        // file system only; a folder, or files that exist
        opts |= 0x40 | if filter.is_none() { 0x20 } else { 0x1000 } | if many { 0x200 } else { 0 };
        d.f::<SetU32>(9)(d.0, opts);
        d.f::<SetStr>(17)(d.0, wz(title).as_ptr());
        if let Some((n, s)) = filter {
            let (n, s) = (wz(n), wz(s));
            d.f::<Types>(4)(d.0, 1, &Spec { name: n.as_ptr(), spec: s.as_ptr() });
        }
        // where it starts the first time: Windows remembers the last folder after that
        let start = if filter.is_some_and(|f| f != IMAGES) { &folders::DOWNLOADS } else { &folders::PICTURES };
        if let Some(dir) = known_folder(start) {
            const ITEM: GUID = iid("43826d1e-e718-42ee-bc55-a1e261c37bfe"); // IShellItem
            let mut p = std::ptr::null_mut();
            if SHCreateItemFromParsingName(wz(&dir).as_ptr(), std::ptr::null_mut(), &ITEM, &mut p) == 0 && !p.is_null() {
                let it = Com(p);
                type SetObj = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
                d.f::<SetObj>(11)(d.0, it.0);
            }
        }
        if d.f::<Show>(3)(d.0, hwnd) != 0 {
            return out;
        }
        let mut p = std::ptr::null_mut();
        if d.f::<GetObj>(27)(d.0, &mut p) != 0 || p.is_null() {
            return out;
        }
        let items = Com(p);
        let mut n = 0u32;
        items.f::<GetU32>(7)(items.0, &mut n);
        for i in 0..n {
            let mut p = std::ptr::null_mut();
            if items.f::<ItemAt>(8)(items.0, i, &mut p) != 0 || p.is_null() {
                continue;
            }
            let it = Com(p);
            let mut s: *mut u16 = std::ptr::null_mut();
            if it.f::<Name>(5)(it.0, 0x8005_8000 /*SIGDN_FILESYSPATH*/, &mut s) == 0 {
                out.push(take_cotask_str(s));
            }
        }
    }
    out.retain(|s| !s.is_empty());
    out
}
/// The Save As dialog.
fn pick_save(hwnd: HWND, title: &str, filter: (&str, &str), name: &str, ext: &str) -> Option<String> {
    #[repr(C)]
    struct Spec {
        name: *const u16,
        spec: *const u16,
    }
    type Show = unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT;
    type Types = unsafe extern "system" fn(*mut c_void, u32, *const Spec) -> HRESULT;
    type SetStr = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;
    type GetObj = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type Name = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> HRESULT;
    const CLSID: GUID = iid("c0b4e2f3-ba21-4773-8dba-335ec946eb8b");
    const IID: GUID = iid("84bccd23-5fde-4cdb-aea4-af64b83d78ab");
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&CLSID, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID, &mut p) != 0 || p.is_null() {
            return None;
        }
        let d = Com(p);
        let (n, s) = (wz(filter.0), wz(filter.1));
        d.f::<Types>(4)(d.0, 1, &Spec { name: n.as_ptr(), spec: s.as_ptr() });
        d.f::<SetStr>(15)(d.0, wz(name).as_ptr());
        d.f::<SetStr>(17)(d.0, wz(title).as_ptr());
        d.f::<SetStr>(22)(d.0, wz(ext).as_ptr());
        if d.f::<Show>(3)(d.0, hwnd) != 0 {
            return None;
        }
        let mut p = std::ptr::null_mut();
        if d.f::<GetObj>(20)(d.0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let it = Com(p);
        let mut s: *mut u16 = std::ptr::null_mut();
        (it.f::<Name>(5)(it.0, 0x8005_8000 /*SIGDN_FILESYSPATH*/, &mut s) == 0).then(|| take_cotask_str(s)).filter(|s| !s.is_empty())
    }
}
/// The Windows colour dialog.
fn pick_color(hwnd: HWND, now: COLORREF) -> Option<COLORREF> {
    #[repr(C)]
    struct Choose {
        size: u32,
        owner: HWND,
        inst: isize,
        rgb: u32,
        custom: *mut u32,
        flags: u32,
        data: isize,
        hook: isize,
        template: *const u16,
    }
    static CUSTOM: Mutex<[u32; 16]> = Mutex::new([0xff_ffff; 16]);
    let f = dynproc("comdlg32.dll", b"ChooseColorW\0")?;
    let mut custom = *CUSTOM.lock().ok()?;
    let mut c = Choose { size: std::mem::size_of::<Choose>() as u32, owner: hwnd, inst: 0, rgb: now & 0xff_ffff, custom: custom.as_mut_ptr(), flags: 0x103 /*RGBINIT, FULLOPEN, ANYCOLOR*/, data: 0, hook: 0, template: std::ptr::null() };
    let ok = unsafe {
        let f: unsafe extern "system" fn(*mut Choose) -> BOOL = std::mem::transmute(f);
        f(&mut c) != 0
    };
    if let Ok(mut g) = CUSTOM.lock() {
        *g = custom;
    }
    ok.then_some(c.rgb & 0xff_ffff)
}

// ------------------------------------------------------------------ wallpaper
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit {
    Fill,
    Fit,
    Stretch,
    Tile,
    Center,
    Span,
}
const FITS: [(Fit, &str, &str, &str); 6] = [
    (Fit::Fill, "Fill", "10", "0"),
    (Fit::Fit, "Fit", "6", "0"),
    (Fit::Stretch, "Stretch", "2", "0"),
    (Fit::Tile, "Tile", "0", "1"),
    (Fit::Center, "Center", "0", "0"),
    (Fit::Span, "Span", "22", "0"),
];
fn fit_index() -> usize {
    let get = |v| reg_get_string(HKEY_CURRENT_USER, DESKTOP, v).unwrap_or_default().trim().to_string();
    let (style, tile) = (get("WallpaperStyle"), get("TileWallpaper"));
    FITS.iter().position(|f| f.2 == style && (style != "0" || (f.3 == "1") == (tile == "1"))).unwrap_or(0)
}
fn wallpaper() -> String {
    let mut buf = [0u16; 1024];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as *mut c_void, 0) };
    from_wz(&buf)
}
fn background_color() -> COLORREF {
    let s = reg_get_string(HKEY_CURRENT_USER, r"Control Panel\Colors", "Background").unwrap_or_default();
    let v: Vec<u8> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() == 3 { rgb(v[0], v[1], v[2]) } else { 0 }
}
fn recent_pictures() -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for i in 0..5 {
        if let Some(p) = reg_get_string(HKEY_CURRENT_USER, WALLPAPERS, &format!("BackgroundHistoryPath{0}", i)) {
            if !p.is_empty() && !v.iter().any(|x| same_path(x, &p)) {
                v.push(p);
            }
        }
    }
    v
}

/// The pictures that come with Windows.
fn windows_pictures() -> Vec<String> {
    fn walk(dir: &str, depth: u32, out: &mut Vec<String>) {
        let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| (e.file_type().is_ok_and(|t| t.is_dir()), e.path().display().to_string())).collect();
        all.sort();
        for (folder, p) in all {
            if folder && depth > 0 {
                walk(&p, depth - 1, out);
            } else if !folder && is_picture(&p) {
                out.push(p);
            }
        }
    }
    let mut v = vec![];
    walk(&expand_env("%WINDIR%\\Web\\Wallpaper"), 2, &mut v);
    v
}
/// Rusty Explorer's own pictures (`art.rs`). A file is only written when it is used.
fn art_dir() -> String {
    join_path(&config::config_dir(), "pictures")
}
fn art_path(i: usize) -> String {
    join_path(&art_dir(), &format!("{}.png", art::ALL[i].0))
}
fn art_of(path: &str) -> Option<usize> {
    (0..art::ALL.len()).find(|&i| same_path(&art_path(i), path))
}
fn there(path: &str) -> bool {
    art_of(path).is_some() || path_exists(path)
}
/// Write one of our pictures, for the biggest display, if `path` is one that isn't there yet.
fn paint_file(path: &str) {
    let Some(i) = art_of(path).filter(|_| !path_exists(path)) else { return };
    let (w, h) = displays().iter().map(|d| (gfx::width(&d.r), gfx::height(&d.r))).max_by_key(|d| d.0 as i64 * d.1 as i64).unwrap_or((1920, 1080));
    let (w, h) = (w.max(640) as u32, h.max(360) as u32);
    let _ = std::fs::create_dir_all(art_dir());
    let part = format!("{path}.part.png");
    let ok = crate::capture::save_png(&part, w, h, &art::paint(i, w as usize, h as usize)).and_then(|_| std::fs::rename(&part, path).map_err(|e| e.to_string()));
    if let Err(e) = ok {
        error!("{path}: {e}");
    }
}
/// Our pictures as themes: a .theme file each, with its mode and accent.
fn art_themes() -> Vec<String> {
    let _ = std::fs::create_dir_all(art_dir());
    art::ALL
        .iter()
        .enumerate()
        .map(|(i, (name, _, dark, accent))| {
            let file = join_path(&art_dir(), &format!("{name}.theme"));
            let mode = if *dark { tr!("Dark") } else { tr!("Light") };
            let s = format!("[Theme]\r\nDisplayName={0}\r\n\r\n[Control Panel\\Desktop]\r\nWallpaper={1}\r\nTileWallpaper=0\r\nWallpaperStyle=10\r\n\r\n[VisualStyles]\r\nAutoColorization=0\r\nColorizationColor=0XC4{2}\r\nSystemMode={3}\r\nAppMode={3}\r\n", name, art_path(i), format!("{:06X}", accent), mode);
            let s = themekit::utf16(&s);
            if std::fs::read(&file).ok().as_deref() != Some(&s) {
                let _ = std::fs::write(&file, &s);
            }
            file
        })
        .collect()
}

/// What the background is made of (wallpaper.ini beside config.ini).
#[derive(Clone, Default, PartialEq)]
struct Wall {
    slideshow: bool,
    /// A new picture every day.
    daily: bool,
    folder: String,
    minutes: u32,
    shuffle: bool,
    battery: bool,
    /// The fit of each display's picture when they are different.
    fit: usize,
    /// (display device, picture) while each display has its own.
    each: Vec<(String, String)>,
}
/// Changes to the wallpaper, one at a time.
static WALL: Mutex<()> = Mutex::new(());
fn wall_path() -> String {
    join_path(&config::config_dir(), "wallpaper.ini")
}
fn composite_path() -> String {
    join_path(&config::config_dir(), "wallpaper.png")
}
fn wall() -> Wall {
    let mut w = Wall { minutes: 30, ..Default::default() };
    for l in std::fs::read_to_string(wall_path()).unwrap_or_default().lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        match k {
            "slideshow" => w.slideshow = v == "1",
            "daily" => w.daily = v == "1",
            "folder" => w.folder = v.into(),
            "minutes" => w.minutes = v.parse().unwrap_or(30),
            "shuffle" => w.shuffle = v == "1",
            "battery" => w.battery = v == "1",
            "fit" => w.fit = v.parse::<usize>().unwrap_or(0).min(4),
            "display" => w.each.extend(v.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))),
            _ => {}
        }
    }
    w
}
fn save_wall(w: &Wall) {
    let mut s = format!("slideshow={}\ndaily={}\nfolder={}\nminutes={}\nshuffle={}\nbattery={}\nfit={}\n", w.slideshow as u8, w.daily as u8, w.folder, w.minutes, w.shuffle as u8, w.battery as u8, w.fit);
    for (d, p) in &w.each {
        s.push_str(&format!("display={d}|{p}\n"));
    }
    let _ = std::fs::create_dir_all(config::config_dir());
    let _ = std::fs::write(wall_path(), s);
}

/// Show a picture ("" = only the colour), telling the desktop (ours or Explorer's).
fn show_picture(path: &str, fit: usize) -> bool {
    paint_file(path);
    let f = FITS[fit.min(5)];
    reg_set_string(HKEY_CURRENT_USER, DESKTOP, "WallpaperStyle", f.2);
    reg_set_string(HKEY_CURRENT_USER, DESKTOP, "TileWallpaper", f.3);
    let mut p = wz(path);
    let ok = unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, p.as_mut_ptr() as *mut c_void, 3 /*save, announce*/) } != 0;
    if ok && !path.is_empty() && dword(DESKTOP, "AutoColorization", 0) == 1 {
        if let Some(c) = main_color(path) {
            set_accent(c);
        }
    }
    ok
}
/// One picture (or, with "", the plain colour) for the whole desktop from now on.
fn set_picture(path: &str, fit: usize) -> bool {
    let _g = WALL.lock().unwrap_or_else(|e| e.into_inner());
    let mut w = wall();
    if w.slideshow || w.daily {
        unschedule();
    }
    (w.slideshow, w.daily) = (false, false);
    w.each.clear();
    save_wall(&w);
    let ok = show_picture(path, fit);
    let mut recent = recent_pictures();
    if ok && !path.is_empty() && !recent.iter().any(|r| same_path(r, path)) {
        recent.insert(0, path.to_string());
        for (i, r) in recent.iter().take(5).enumerate() {
            reg_set_string(HKEY_CURRENT_USER, WALLPAPERS, &format!("BackgroundHistoryPath{0}", i), r);
        }
    }
    ok
}
fn set_background_color(c: COLORREF) {
    let c = c & 0xff_ffff;
    reg_set_string(HKEY_CURRENT_USER, r"Control Panel\Colors", "Background", &format!("{} {} {}", c & 0xff, c >> 8 & 0xff, c >> 16));
    unsafe { SetSysColors(1, &1 /*COLOR_BACKGROUND*/, &c) };
}

struct Display {
    device: String,
    r: RECT,
    primary: bool,
}
fn displays() -> Vec<Display> {
    #[repr(C)]
    struct InfoEx {
        mi: MONITORINFO,
        device: [u16; 32],
    }
    let mut v: Vec<Display> = crate::taskbar::monitors()
        .into_iter()
        .filter_map(|m| {
            let mut i: InfoEx = zeroed();
            i.mi.cbSize = std::mem::size_of::<InfoEx>() as u32;
            (unsafe { GetMonitorInfoW(m, &mut i as *mut InfoEx as *mut MONITORINFO) } != 0).then(|| Display { device: from_wz(&i.device), r: i.mi.rcMonitor, primary: i.mi.dwFlags & 1 != 0 })
        })
        .collect();
    v.sort_by_key(|d| (!d.primary, d.r.left, d.r.top));
    v
}
fn bounds(v: &[Display]) -> RECT {
    let min = |f: fn(&RECT) -> i32| v.iter().map(|d| f(&d.r)).min().unwrap_or(0);
    let max = |f: fn(&RECT) -> i32| v.iter().map(|d| f(&d.r)).max().unwrap_or(1);
    gfx::rc(min(|r| r.left), min(|r| r.top), max(|r| r.right), max(|r| r.bottom))
}
/// Give each display its own picture: they are put together into one that spans them all.
fn set_each(each: Vec<(String, String)>, fit: usize) -> bool {
    let _g = WALL.lock().unwrap_or_else(|e| e.into_inner());
    let ds = displays();
    let b = bounds(&ds);
    let (w, h) = (gfx::width(&b), gfx::height(&b));
    let back = background_color();
    let bg = [(back >> 16) as u8, (back >> 8) as u8, back as u8, 255];
    let mut px: Vec<u8> = bg.iter().copied().cycle().take(w as usize * h as usize * 4).collect();
    for d in &ds {
        let Some((_, path)) = each.iter().find(|e| e.0 == d.device) else { continue };
        let Some(img) = placed(path, gfx::width(&d.r), gfx::height(&d.r), FITS[fit.min(4)].0, back) else { continue };
        let row = img.w as usize * 4;
        for y in 0..img.h as usize {
            let at = ((d.r.top - b.top) as usize + y) * w as usize * 4 + (d.r.left - b.left) as usize * 4;
            px[at..at + row].copy_from_slice(&img.px[y * row..(y + 1) * row]);
        }
    }
    let _ = std::fs::create_dir_all(config::config_dir());
    if let Err(e) = crate::capture::save_png(&composite_path(), w as u32, h as u32, &px) {
        error!("wallpaper of each display: {e}");
        return false;
    }
    let mut s = wall();
    if s.slideshow || s.daily {
        unschedule();
    }
    (s.slideshow, s.daily) = (false, false);
    s.each = each;
    s.fit = fit;
    save_wall(&s);
    show_picture(&composite_path(), 5)
}

// ---- slideshow
const TASK: &str = "Rusty Explorer Slideshow";
/// When Rusty Explorer is uninstalled: its slideshow must not go on without it.
pub fn remove_slideshow_task() {
    unschedule();
}
const EVERY: [(u32, &str); 6] = [(1, "1 minute"), (10, "10 minutes"), (30, "30 minutes"), (60, "1 hour"), (360, "6 hours"), (1440, "1 day")];

fn schtasks(args: &[&str]) -> bool {
    std::process::Command::new(expand_env("%WINDIR%\\System32\\schtasks.exe")).args(args).creation_flags(0x0800_0000).output().is_ok_and(|o| o.status.success())
}
fn unschedule() {
    schtasks(&["/Delete", "/TN", TASK, "/F"]);
}
/// A task of this user changes the picture; it needs nothing running.
fn schedule(w: &Wall) -> bool {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Changes the desktop background (Rusty Explorer).</Description></RegistrationInfo>
  <Triggers><TimeTrigger><Repetition><Interval>PT{}M</Interval></Repetition><StartBoundary>2024-01-01T00:00:00</StartBoundary><Enabled>true</Enabled></TimeTrigger></Triggers>
  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>{}</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT5M</ExecutionTimeLimit><Enabled>true</Enabled></Settings>
  <Actions Context="Author"><Exec><Command>{}</Command><Arguments>--settings-do personalization slideshow-next</Arguments></Exec></Actions>
</Task>
"#,
        if w.daily { spotlight::EVERY_MIN } else { w.minutes.max(1) },
        !w.battery && !w.daily,
        esc(&exe_path())
    );
    let file = join_path(&config::config_dir(), "slideshow-task.xml");
    let bytes: Vec<u8> = std::iter::once(0xfeffu16).chain(xml.encode_utf16()).flat_map(|c| c.to_le_bytes()).collect();
    let _ = std::fs::create_dir_all(config::config_dir());
    let ok = std::fs::write(&file, bytes).is_ok() && schtasks(&["/Create", "/TN", TASK, "/XML", &file, "/F"]);
    let _ = std::fs::remove_file(&file);
    ok
}
/// The pictures that can be a background, by extension.
pub const PICTURE_TYPES: &str = "jpg jpeg jfif png bmp dib gif tif tiff wdp heic heif avif webp";
fn is_picture(p: &str) -> bool {
    PICTURE_TYPES.split(' ').any(|e| e == ext_of(p))
}
/// "Set as desktop background" of the right-click menu: this picture on every display.
pub fn set_background(path: String) {
    std::thread::spawn(move || {
        com_init();
        let w = wall();
        let fit = if w.each.is_empty() { fit_index() } else { w.fit };
        if !set_picture(&path, fit) {
            let e = last_error();
            crate::dialogs::error(0, &tf!("\"{0}\" couldn't be set as the background.\n{1}", file_name(&path), e));
        }
    });
}
fn pictures_in(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path().display().to_string()).filter(|p| is_picture(p)).collect();
    v.sort_by(|a, b| unsafe { StrCmpLogicalW(wz(a).as_ptr(), wz(b).as_ptr()) }.cmp(&0));
    v
}
/// The next picture of the slideshow. False when there is none.
fn slideshow_next(by_hand: bool) -> bool {
    let _g = WALL.lock().unwrap_or_else(|e| e.into_inner());
    let w = wall();
    if w.daily {
        return spotlight::next(by_hand);
    }
    if !w.slideshow {
        // switched off while the task stayed
        if !by_hand {
            unschedule();
        }
        return false;
    }
    let v = pictures_in(&w.folder);
    if v.is_empty() {
        return false;
    }
    let now = v.iter().position(|p| same_path(p, &wallpaper()));
    let mut i = match now {
        _ if w.shuffle => (now_filetime() / 10_007 % v.len() as u64) as usize,
        Some(i) => (i + 1) % v.len(),
        None => 0,
    };
    if w.shuffle && Some(i) == now {
        i = (i + 1) % v.len();
    }
    show_picture(&v[i], fit_index())
}
fn start_slideshow(hwnd: HWND, change: impl FnOnce(&mut Wall) + Send + 'static) {
    work(hwnd, move || {
        let on = {
            let _g = WALL.lock().unwrap_or_else(|e| e.into_inner());
            let mut w = wall();
            let was = w.slideshow && w.each.is_empty();
            change(&mut w);
            (w.slideshow, w.daily) = (true, false);
            w.each.clear();
            save_wall(&w);
            if !schedule(&w) {
                note(hwnd, tr!("The slideshow can't start: Windows' Task Scheduler didn't accept it."));
            }
            was
        };
        let shown = wallpaper();
        if (!on || !pictures_in(&wall().folder).iter().any(|p| same_path(p, &shown))) && !slideshow_next(true) {
            note(hwnd, tr!("There are no pictures in this folder."));
        }
    });
}

/// A new picture every day from now on.
fn start_daily(hwnd: HWND) {
    work(hwnd, move || {
        let ok = {
            let _g = WALL.lock().unwrap_or_else(|e| e.into_inner());
            let mut w = wall();
            (w.slideshow, w.daily) = (false, true);
            w.each.clear();
            save_wall(&w);
            schedule(&w)
        };
        if !slideshow_next(true) {
            note(hwnd, tr!("No picture could be downloaded. It is tried again every few hours."));
        } else if !ok {
            note(hwnd, tr!("The picture won't change by itself: Windows' Task Scheduler didn't accept it."));
        }
    });
}
/// For the desktop's menu: does the background change by itself?
pub fn background_changes() -> bool {
    let w = wall();
    w.slideshow || w.daily
}
/// The next picture of the slideshow, or another picture of the day.
pub fn next_background() {
    std::thread::spawn(|| {
        com_init();
        slideshow_next(true);
    });
}
/// Title, credit and address of the picture of the day.
pub fn background_credit() -> Option<(String, String, String)> {
    let p = wall().daily.then(spotlight::now)?;
    (!p.title.is_empty() || !p.credit.is_empty()).then_some((p.title, p.credit, p.link))
}

struct Background {
    hwnd: HWND,
    pics: Load<Vec<String>>,
    /// The display the pictures are for, while each has its own.
    display: usize,
}
const RECENT: u32 = 100;
const DISPLAYS: u32 = 600;
const PICTURES: u32 = 700;
const OURS: u32 = 900;
const BACK_COLORS: u32 = 200;
impl Background {
    /// 0 picture, 1 solid colour, 2 slideshow, 3 a picture per display, 4 picture of the day.
    fn kind(w: &Wall, now: &str) -> usize {
        if w.daily {
            4
        } else if w.slideshow {
            2
        } else if !w.each.is_empty() && same_path(now, &composite_path()) {
            3
        } else {
            usize::from(now.is_empty())
        }
    }
    /// The displays as they are arranged, with what they show.
    fn draw_displays(&self, p: &mut Pen, w: &Wall, now: &str, kind: usize) {
        let ds = displays();
        let b = bounds(&ds);
        let k = (p.s(420).min(p.w) as f64 / gfx::width(&b).max(1) as f64).min(p.s(190) as f64 / gfx::height(&b).max(1) as f64);
        let at = |v: i32| (v as f64 * k) as i32;
        for (i, d) in ds.iter().enumerate() {
            let r = gfx::inflate(&gfx::rc(p.x + at(d.r.left - b.left), p.y + at(d.r.top - b.top), p.x + at(d.r.right - b.left), p.y + at(d.r.bottom - b.top)), -p.s(1), -p.s(1));
            if kind == 1 {
                gfx::fill(p.dc, &r, background_color());
            } else {
                let own = w.each.iter().find(|e| kind == 3 && e.0 == d.device).map(|e| e.1.as_str());
                preview(p, self.hwnd, own.unwrap_or(if kind == 3 { "" } else { now }), &r);
            }
            gfx::frame(p.dc, &r, p.t.border);
            if kind == 3 {
                // its number, and the one the pictures below are for
                let hot = Hot::Native(DISPLAYS + i as u32, false);
                if i == self.display.min(ds.len() - 1) || p.hover.as_ref() == Some(&hot) {
                    gfx::frame(p.dc, &r, p.t.accent);
                    gfx::frame(p.dc, &gfx::inflate(&r, -1, -1), p.t.accent);
                }
                let n = gfx::rcw(r.left + p.s(6), r.top + p.s(6), p.s(22), p.s(22));
                gfx::round_fill(p.dc, &n, p.s(4), p.t.flyout);
                gfx::text(p.dc, &(i + 1).to_string(), &n, p.t.text, p.f.bold, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                p.hots.push((r, hot));
            }
        }
        p.y += at(gfx::height(&b)) + p.s(16);
    }
}
impl Background {
    fn recent() -> Vec<String> {
        recent_pictures().into_iter().filter(|p| there(p) && art_of(p).is_none()).collect()
    }
    /// Every picture there is to choose from; `now` is the one in use.
    fn draw_pictures(&self, p: &mut Pen, now: &str) {
        let recent = Self::recent();
        if !recent.is_empty() {
            p.para(tr!("Recent images"), p.t.dim);
            grid(p, self.hwnd, &recent, now, RECENT);
        }
        if let Some(v) = self.pics.get().as_ref().filter(|v| !v.is_empty()) {
            p.para(tr!("From Windows"), p.t.dim);
            grid(p, self.hwnd, v, now, PICTURES);
        }
        p.para(tr!("From Rusty Explorer"), p.t.dim);
        grid(p, self.hwnd, &(0..art::ALL.len()).map(art_path).collect::<Vec<_>>(), now, OURS);
    }
    fn picture(&self, id: u32) -> Option<String> {
        match id {
            OURS.. => (id < OURS + art::ALL.len() as u32).then(|| art_path((id - OURS) as usize)),
            PICTURES.. => self.pics.get().as_ref()?.get((id - PICTURES) as usize).cloned(),
            _ => Self::recent().into_iter().nth(id.checked_sub(RECENT)? as usize),
        }
    }
    /// Use a picture: everywhere, or on the chosen display when each has its own.
    fn choose(&self, hwnd: HWND, f: String) {
        let i = self.display;
        work(hwnd, move || {
            let mut w = wall();
            if Self::kind(&w, &wallpaper()) != 3 {
                return save(hwnd, set_picture(&f, fit_index()));
            }
            let ds = displays();
            let Some(d) = ds.get(i).or(ds.first()) else { return };
            w.each.retain(|e| e.0 != d.device);
            w.each.push((d.device.clone(), f));
            save(hwnd, set_each(w.each, w.fit));
        });
    }
}
impl Sheet for Background {
    fn rows(&self) -> Vec<Row<'_>> {
        let (w, now) = (wall(), wallpaper());
        let kind = Self::kind(&w, &now);
        let many = displays().len() > 1;
        let kinds = [(0, tr!("Picture")), (1, tr!("Solid color")), (2, tr!("Slideshow")), (4, tr!("Picture of the day"))];
        let (names, at) = (kinds.map(|k| k.1), kinds.iter().position(|k| k.0 == if kind == 3 { 0 } else { kind }));
        let (w1, now1) = (w.clone(), now.clone());
        let mut v = vec![
            Row::draw(move |p| self.draw_displays(p, &w1, &now1, kind)),
            Row::pick(tr!("Personalize your background"), tr!("A picture background applies to your current desktop. Solid color or slideshow backgrounds apply to all your desktops."), &names, move || at, move |i, h| match kinds[i].0 {
                _ if Some(i) == at => {}
                0 => work(h, move || {
                    let p = recent_pictures().into_iter().find(|p| there(p)).or_else(|| windows_pictures().into_iter().next()).unwrap_or_else(|| art_path(0));
                    save(h, set_picture(&p, fit_index()));
                }),
                1 => work(h, move || save(h, set_picture("", fit_index()))),
                2 => {
                    let mut f = wall().folder;
                    if !is_dir(&f) {
                        f = pick_files(h, tr!("Choose a picture album for your slideshow"), None, false).pop().unwrap_or_default();
                    }
                    if !f.is_empty() {
                        start_slideshow(h, move |w| w.folder = f);
                    }
                }
                _ => start_daily(h),
            }),
        ];
        if matches!(kind, 0 | 3) && (many || kind == 3) {
            v.push(Row::pick(tr!("Displays"), tr!("One background for all of them, or one for each"), &[tr!("The same on all displays"), tr!("A different one on each display")], move || Some(usize::from(kind == 3)), move |i, h| {
                if i == usize::from(kind == 3) {
                    return;
                }
                let (w, now) = (wall(), wallpaper());
                work(h, move || {
                    let ok = if i == 1 {
                        set_each(displays().into_iter().map(|d| (d.device, now.clone())).collect(), fit_index().min(4))
                    } else {
                        // the main display's picture goes on all of them
                        let f = displays().first().and_then(|d| w.each.iter().find(|e| e.0 == d.device)).map(|e| e.1.clone()).unwrap_or_else(|| art_path(0));
                        set_picture(&f, w.fit)
                    };
                    save(h, ok);
                });
            }).sub());
        }
        match kind {
            0 => {
                v.push(Row::draw(move |p| self.draw_pictures(p, &now)));
                v.push(Row::button(tr!("Choose a photo"), "", tr!("Browse photos"), |h| {
                    if let Some(f) = pick_files(h, tr!("Choose a photo"), Some(IMAGES), false).pop() {
                        work(h, move || save(h, set_picture(&f, fit_index())));
                    }
                }).sub());
            }
            1 => {
                v.push(Row::draw(|p| swatches(p, &palette(), 8, background_color(), BACK_COLORS)));
                v.push(Row::button(tr!("Custom colors"), "", tr!("View colors"), |h| {
                    if let Some(c) = pick_color(h, background_color()) {
                        work(h, move || {
                            set_background_color(c);
                            save(h, set_picture("", fit_index()));
                        });
                    }
                }).sub());
            }
            2 => {
                v.push(Row::button(tr!("Choose a picture album for a slideshow"), &w.folder, tr!("Browse"), |h| {
                    if let Some(f) = pick_files(h, tr!("Choose a picture album for your slideshow"), None, false).pop() {
                        start_slideshow(h, move |w| w.folder = f);
                    }
                }).sub());
                let every: Vec<&str> = EVERY.iter().map(|e| e.1).collect();
                let m = w.minutes;
                v.push(Row::pick(tr!("Change picture every"), "", &every, move || EVERY.iter().position(|e| e.0 == m), |i, h| start_slideshow(h, move |w| w.minutes = EVERY[i].0)).sub());
                let (shuffle, battery) = (w.shuffle, w.battery);
                v.push(Row::switch(tr!("Shuffle the picture order"), "", move || shuffle, |on, h| start_slideshow(h, move |w| w.shuffle = on)).sub());
                v.push(Row::switch(tr!("Let slideshow run even if I'm on battery power"), "", move || battery, |on, h| start_slideshow(h, move |w| w.battery = on)).sub());
                v.push(Row::button(tr!("Next picture"), "", tr!("Show"), |h| {
                    work(h, move || {
                        if !slideshow_next(true) {
                            note(h, tr!("There are no pictures in this folder."));
                        }
                    })
                }).sub());
            }
            4 => v.extend(spotlight::rows()),
            _ => {
                let mine = displays().get(self.display).and_then(|d| w.each.iter().find(|e| e.0 == d.device)).map(|e| e.1.clone()).unwrap_or_default();
                v.push(Row::draw(move |p| {
                    p.para(&tf!("Click a display above, then a picture for it. Now: display {0}", self.display + 1), p.t.text);
                    self.draw_pictures(p, &mine);
                }));
                for (i, d) in displays().into_iter().enumerate() {
                    let path = w.each.iter().find(|e| e.0 == d.device).map(|e| e.1.clone()).unwrap_or_default();
                    let name = tf!("Display {0}{1} ({2} x {3})", i + 1, if d.primary { ", main" } else { "" }, gfx::width(&d.r), gfx::height(&d.r));
                    v.push(Row::button(&name, &path, tr!("Browse photos"), move |h| {
                        let Some(f) = pick_files(h, tr!("Choose a photo"), Some(IMAGES), false).pop() else { return };
                        let mut w = wall();
                        w.each.retain(|e| e.0 != d.device);
                        w.each.push((d.device.clone(), f));
                        work(h, move || save(h, set_each(w.each, w.fit)));
                    }).sub());
                }
                v.push(Row::button(tr!("Arrange the pictures again"), tr!("After connecting, removing or moving displays"), tr!("Refresh"), |h| {
                    let w = wall();
                    work(h, move || save(h, set_each(w.each, w.fit)));
                }).sub());
            }
        }
        if kind != 1 {
            let names: Vec<&str> = FITS.iter().map(|f| f.1).take(if kind == 3 { 5 } else { 6 }).collect();
            let fit = w.fit;
            v.push(Row::pick(tr!("Choose a fit for your desktop image"), "", &names, move || Some(if kind == 3 { fit } else { fit_index() }), move |i, h| {
                work(h, move || {
                    let w = wall();
                    save(h, if kind == 3 { set_each(w.each, i) } else { show_picture(&wallpaper(), i) });
                })
            }).sub());
            if kind != 3 {
                v.push(Row::button(tr!("Color around the picture"), tr!("Seen when the picture doesn't cover the whole desktop"), tr!("View colors"), |h| {
                    if let Some(c) = pick_color(h, background_color()) {
                        work(h, move || {
                            set_background_color(c);
                            save(h, show_picture(&wallpaper(), fit_index()));
                        });
                    }
                }).sub());
            }
        }
        v.push(Row::section(tr!("Desktop icons")));
        v.extend(icon_rows());
        v.push(Row::section(tr!("Related settings")));
        v.push(Row::nav(tr!("Contrast themes"), tr!("Color themes for low vision, light sensitivity"), "EaseOfAccessHighContrast2"));
        v
    }
    fn hit(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if (BACK_COLORS..BACK_COLORS + 48).contains(&id) {
            let c = palette()[(id - BACK_COLORS) as usize];
            work(hwnd, move || {
                set_background_color(c);
                save(hwnd, set_picture("", fit_index()));
            });
        } else if (DISPLAYS..PICTURES).contains(&id) {
            self.display = (id - DISPLAYS) as usize;
        } else if let Some(f) = self.picture(id) {
            self.choose(hwnd, f);
        }
    }
}

fn icon_rows() -> Vec<Row<'static>> {
    vec![
        Row::nav(tr!("Desktop icon settings"), tr!("Which system icons are shown, and their pictures"), "PersonalizeThemes"),
        Row::cfg(tr!("Show desktop icons"), tr!("Files of your Desktop folders, This PC and the Recycle Bin"), |c| c.desktop_icons, |c, v| c.desktop_icons = v),
        Row::cfg(tr!("Auto arrange desktop icons"), tr!("Keep icons in columns from the top left, sorted by name. Turn off to drag them anywhere"), |c| c.desktop_auto_arrange, |c, v| c.desktop_auto_arrange = v),
        Row::cfg(tr!("Align desktop icons to grid"), tr!("Icons you drag snap to an even grid"), |c| c.desktop_grid, |c, v| c.desktop_grid = v),
    ]
}

// ------------------------------------------------------------------ colours
/// COLORREF (0xBBGGRR) <-> 0xRRGGBB
fn swap(c: u32) -> u32 {
    (c & 0xff) << 16 | c & 0xff00 | c >> 16 & 0xff
}
fn accent() -> COLORREF {
    reg_get_dword(HKEY_CURRENT_USER, DWM, "AccentColor").or_else(|| reg_get_dword(HKEY_CURRENT_USER, ACCENT, "AccentColorMenu")).unwrap_or(0xD47800) & 0xff_ffff
}
/// The colour that stands out in a picture.
fn main_color(path: &str) -> Option<COLORREF> {
    let img = decode(path, |_, _| (64, 64))?;
    let mut by_hue = [(0f64, 0f64, 0f64, 0f64); 12];
    for p in img.px.chunks_exact(4) {
        let (b, g, r) = (p[0] as f64, p[1] as f64, p[2] as f64);
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        let d = hi - lo;
        if d < 24.0 || hi < 40.0 {
            continue;
        }
        let hue = if hi == r { ((g - b) / d).rem_euclid(6.0) } else if hi == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        let k = d / 255.0;
        let s = &mut by_hue[(hue * 2.0) as usize % 12];
        *s = (s.0 + r * k, s.1 + g * k, s.2 + b * k, s.3 + k);
    }
    let s = by_hue.iter().max_by(|a, b| a.3.total_cmp(&b.3))?;
    if s.3 < 4.0 {
        return Some(0x767676);
    }
    let (r, g, b) = (s.0 / s.3, s.1 / s.3, s.2 / s.3);
    // white text must be readable on it, and it on black
    let hi = r.max(g).max(b);
    let k = hi.clamp(120.0, 215.0) / hi;
    Some(rgb((r * k) as u8, (g * k) as u8, (b * k) as u8))
}
/// Make a colour the accent: Windows' own functions derive its shades and tell DWM. They have no
/// name in the SDK, so without them the registry values alone are left for the next sign-in.
fn set_accent(c: COLORREF) {
    let c = c & 0xff_ffff;
    let argb = 0xC400_0000 | swap(c);
    unsafe {
        // GetUserColorPreference / SetUserColorPreference (uxtheme, the second only by number;
        // Microsoft's public symbols give the names): the start colour and the accent, 8 bytes
        type GetPref = unsafe extern "system" fn(*mut [u32; 2], i32) -> HRESULT;
        type SetPref = unsafe extern "system" fn(*const [u32; 2], i32) -> HRESULT;
        if let (Some(get), Some(set)) = (dynproc("uxtheme.dll", b"GetUserColorPreference\0"), dynord("uxtheme.dll", 122)) {
            let (get, set): (GetPref, SetPref) = (std::mem::transmute(get), std::mem::transmute(set));
            let mut pref = [0u32; 2];
            if get(&mut pref, 0) == 0 {
                pref[1] = c;
                set(&pref, 1);
            }
        }
        // DwmpGetColorizationParameters / DwmpSetColorizationParameters: colour and afterglow come
        // first; 0 = keep it in the registry too
        type GetDwm = unsafe extern "system" fn(*mut [u32; 16]) -> HRESULT;
        type SetDwm = unsafe extern "system" fn(*const [u32; 16], u32) -> HRESULT;
        if let (Some(get), Some(set)) = (dynord("dwmapi.dll", 127), dynord("dwmapi.dll", 131)) {
            let (get, set): (GetDwm, SetDwm) = (std::mem::transmute(get), std::mem::transmute(set));
            let mut v = [0u32; 16];
            if get(&mut v) == 0 {
                v[0] = argb;
                v[1] = argb;
                set(&v, 0);
            }
        }
    }
    set_dword(DWM, "AccentColor", 0xff00_0000 | c);
    set_dword(DWM, "ColorizationColor", argb);
    set_dword(DWM, "ColorizationAfterglow", argb);
    set_dword(ACCENT, "AccentColorMenu", 0xff00_0000 | c);
    colors_changed();
}
/// Rusty Explorer takes the colours just chosen, also if it was set to be always dark or light.
fn follow_windows() {
    if config::get().theme != 0 {
        config::update(|c| c.theme = 0);
    }
}
fn colors_changed() {
    crate::settings::apply_theme();
    announce("ImmersiveColorSet");
}
fn recent_colors() -> Vec<COLORREF> {
    let mut v: Vec<COLORREF> = vec![];
    for i in 0..6 {
        if let Some(c) = reg_get_dword(HKEY_CURRENT_USER, &format!("{THEMES}\\History\\Colors"), &format!("ColorHistory{0}", i)) {
            if !v.contains(&(c & 0xff_ffff)) {
                v.push(c & 0xff_ffff);
            }
        }
    }
    v
}
/// An accent the user chose.
fn choose_accent(hwnd: HWND, c: COLORREF) {
    let mut recent = recent_colors();
    if !recent.contains(&c) {
        recent.insert(0, c);
        for (i, r) in recent.iter().take(6).enumerate() {
            set_dword(&format!("{THEMES}\\History\\Colors"), &format!("ColorHistory{0}", i), *r);
        }
    }
    set_dword(DESKTOP, "AutoColorization", 0);
    work(hwnd, move || set_accent(c));
}
fn set_mode(hwnd: HWND, windows: Option<bool>, apps: Option<bool>) {
    let mut ok = true;
    if let Some(l) = windows {
        ok &= set_dword(PERSONALIZE, "SystemUsesLightTheme", l as u32);
    }
    if let Some(l) = apps {
        ok &= set_dword(PERSONALIZE, "AppsUseLightTheme", l as u32);
    }
    save(hwnd, ok);
    follow_windows();
    crate::settings::apply_theme();
    tell("ImmersiveColorSet");
}

struct Colors;
const ACCENTS: u32 = 300;
const ACCENTS_RECENT: u32 = 400;
/// "Custom" was chosen while both modes are still the same.
static CUSTOM_MODE: AtomicBool = AtomicBool::new(false);
impl Sheet for Colors {
    fn rows(&self) -> Vec<Row<'_>> {
        let light = |v| dword(PERSONALIZE, v, 1) != 0;
        let (win, apps) = (light("SystemUsesLightTheme"), light("AppsUseLightTheme"));
        let custom = win != apps || CUSTOM_MODE.load(Ordering::Relaxed);
        let mut v = vec![Row::pick(tr!("Choose your mode"), tr!("Change the colors that appear in Windows and your apps"), &[tr!("Light"), tr!("Dark"), tr!("Custom")], move || Some(if custom { 2 } else { usize::from(!win) }), |i, h| {
            CUSTOM_MODE.store(i == 2, Ordering::Relaxed);
            if i < 2 {
                set_mode(h, Some(i == 0), Some(i == 0));
            }
        })];
        if custom {
            v.push(Row::pick(tr!("Choose your default Windows mode"), "", &[tr!("Light"), tr!("Dark")], move || Some(usize::from(!win)), |i, h| set_mode(h, Some(i == 0), None)).sub());
            v.push(Row::pick(tr!("Choose your default app mode"), "", &[tr!("Light"), tr!("Dark")], move || Some(usize::from(!apps)), |i, h| set_mode(h, None, Some(i == 0))).sub());
        }
        v.extend(darkmode::rows());
        v.push(Row::pick("Rusty Explorer's colors", tr!("The taskbar, Start, folders and this window. Choosing a mode or a theme makes it follow Windows again"), &[tr!("Follow Windows"), tr!("Dark"), tr!("Light")], || Some(config::get().theme.min(2) as usize), |i, _| {
            config::update(|c| c.theme = i as u8);
            crate::settings::apply_theme();
        }));
        v.push(Row::reg(tr!("Transparency effects"), tr!("Windows and surfaces appear translucent"), PERSONALIZE, "EnableTransparency", 1, "ImmersiveColorSet"));
        let auto = dword(DESKTOP, "AutoColorization", 0) == 1;
        v.push(Row::pick(tr!("Accent color"), tr!("Automatic takes it from your background"), &[tr!("Automatic"), tr!("Manual")], move || Some(usize::from(!auto)), |i, h| {
            save(h, set_dword(DESKTOP, "AutoColorization", u32::from(i == 0)));
            if i == 0 {
                work(h, || {
                    let p = wallpaper();
                    set_accent(if p.is_empty() { background_color() } else { main_color(&p).unwrap_or(0xD47800) });
                });
            }
        }));
        if !auto {
            v.push(Row::draw(|p| {
                let recent = recent_colors();
                if !recent.is_empty() {
                    p.para(tr!("Recent colors"), p.t.dim);
                    swatches(p, &recent, 8, accent(), ACCENTS_RECENT);
                }
                p.para(tr!("Windows colors"), p.t.dim);
                swatches(p, &palette(), 8, accent(), ACCENTS);
            }));
        }
        v.push(Row::button(tr!("Custom colors"), &tf!("Now #{0}", format!("{:06X}", swap(accent()))), tr!("View colors"), |h| {
            if let Some(c) = pick_color(h, accent()) {
                choose_accent(h, c);
            }
        }).sub());
        v.push(Row::reg(tr!("Show accent color on Start and taskbar"), tr!("Windows' own Start and taskbar, in the dark mode only"), PERSONALIZE, "ColorPrevalence", 0, "ImmersiveColorSet").sub());
        v.push(Row::reg(tr!("Show accent color on title bars and windows borders"), "", DWM, "ColorPrevalence", 0, "ImmersiveColorSet").sub());
        v.push(Row::section(tr!("Related settings")));
        v.push(Row::nav(tr!("Contrast themes"), tr!("Color themes for low vision, light sensitivity"), "EaseOfAccessHighContrast2"));
        v
    }
    fn hit(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let c = if id >= ACCENTS_RECENT { recent_colors().get((id - ACCENTS_RECENT) as usize).copied() } else { palette().get(id.wrapping_sub(ACCENTS) as usize).copied() };
        if let Some(c) = c {
            choose_accent(hwnd, c);
        }
    }
}

// ------------------------------------------------------------------ themes
/// A .theme file: [section] and its key=value lines.
#[derive(Default)]
struct Ini(Vec<(String, String, String)>);
impl Ini {
    fn read(path: &str) -> Ini {
        let b = std::fs::read(path).unwrap_or_default();
        let text = if b.starts_with(&[0xff, 0xfe]) {
            String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
        } else {
            std::str::from_utf8(&b).map(|s| s.trim_start_matches('\u{feff}').to_string()).unwrap_or_else(|_| b.iter().map(|&c| c as char).collect())
        };
        let mut sec = String::new();
        let mut v = vec![];
        for l in text.lines().map(str::trim) {
            if l.starts_with('[') && l.ends_with(']') {
                sec = l[1..l.len() - 1].to_lowercase();
            } else if let Some((k, x)) = l.split_once('=').filter(|_| !l.starts_with(';')) {
                v.push((sec.clone(), k.trim().to_string(), x.trim().to_string()));
            }
        }
        Ini(v)
    }
    fn get(&self, sec: &str, key: &str) -> Option<&str> {
        self.0.iter().find(|x| x.0.eq_ignore_ascii_case(sec) && x.1.eq_ignore_ascii_case(key)).map(|x| x.2.as_str()).filter(|s| !s.is_empty())
    }
}
struct Theme {
    file: String,
    name: String,
    /// Picture ("" = plain colour), the plain colour, the accent, dark apps.
    picture: String,
    color: COLORREF,
    accent: Option<COLORREF>,
    dark: bool,
    mine: bool,
}
fn my_themes() -> String {
    expand_env("%LOCALAPPDATA%\\Microsoft\\Windows\\Themes")
}
/// A file a theme names: with its variables, or beside the theme.
fn theme_file(theme: &str, s: &str) -> String {
    let low = s.to_ascii_lowercase();
    let s = if let Some(i) = low.find("%resourcedir%") { format!("{}%WINDIR%\\Resources{}", &s[..i], &s[i + 13..]) } else { s.to_string() };
    let s = expand_env(&s);
    if Path::new(&s).is_absolute() {
        return s;
    }
    let dir = parent_path(theme).unwrap_or_default();
    let p = join_path(&dir, &s);
    // unpacked without its folders
    if path_exists(&p) { p } else { join_path(&dir, file_name(&s)) }
}
fn rgb_text(s: &str) -> Option<COLORREF> {
    let v: Vec<u8> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (v.len() == 3).then(|| rgb(v[0], v[1], v[2]))
}
fn read_theme(file: &str) -> Theme {
    let i = Ini::read(file);
    let mut name = i.get("Theme", "DisplayName").unwrap_or_default().to_string();
    if name.starts_with('@') {
        let mut buf = [0u16; 260];
        let r = unsafe { SHLoadIndirectString(wz(&expand_env(&name)).as_ptr(), buf.as_mut_ptr(), 260, std::ptr::null_mut()) };
        name = if r == 0 { from_wz(&buf) } else { String::new() };
    }
    if name.is_empty() {
        name = split_ext(file_name(file)).0.to_string();
    }
    Theme {
        file: file.into(),
        name,
        picture: i.get(DESKTOP, "Wallpaper").map(|p| theme_file(file, p)).unwrap_or_default(),
        color: i.get(r"Control Panel\Colors", "Background").and_then(rgb_text).unwrap_or(0),
        accent: i.get("VisualStyles", "ColorizationColor").and_then(|s| u32::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()).map(|c| swap(c & 0xff_ffff)),
        dark: i.get("VisualStyles", "AppMode").is_some_and(|m| m.eq_ignore_ascii_case("dark")),
        mine: file.to_lowercase().starts_with(&my_themes().to_lowercase()),
    }
}
fn themes() -> Vec<Theme> {
    fn walk(dir: &str, depth: u32, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path().display().to_string();
            match e.file_type() {
                Ok(t) if t.is_dir() && depth > 0 => walk(&p, depth - 1, out),
                Ok(t) if t.is_file() && ext_of(&p) == "theme" => out.push(p),
                _ => {}
            }
        }
    }
    let mut files = vec![];
    walk(&expand_env("%WINDIR%\\Resources\\Themes"), 0, &mut files);
    walk(&my_themes(), 3, &mut files);
    // Windows Spotlight needs Explorer; ours is a kind of background
    files.retain(|f| !file_name(f).eq_ignore_ascii_case("spotlight.theme"));
    let mut v: Vec<Theme> = files.iter().map(|f| read_theme(f)).collect();
    // a stripped-down Windows has its themes without their pictures: nothing to show
    v.retain(|t| t.mine || t.picture.is_empty() || there(&t.picture));
    v.extend(art_themes().iter().map(|f| read_theme(f)));
    v
}
fn apply_theme(file: &str) -> bool {
    let (t, i) = (read_theme(file), Ini::read(file));
    if i.0.is_empty() {
        return false;
    }
    if i.get(r"Control Panel\Colors", "Background").is_some() || t.picture.is_empty() {
        set_background_color(t.color);
    }
    let vs = |k| i.get("VisualStyles", k);
    set_dword(DESKTOP, "AutoColorization", u32::from(vs("AutoColorization") == Some("1")));
    for (key, value) in [("SystemMode", "SystemUsesLightTheme"), ("AppMode", "AppsUseLightTheme")] {
        if let Some(m) = vs(key) {
            set_dword(PERSONALIZE, value, u32::from(!m.eq_ignore_ascii_case("dark")));
        }
    }
    CUSTOM_MODE.store(false, Ordering::Relaxed);
    follow_windows();
    let tile = i.get(DESKTOP, "TileWallpaper").unwrap_or("0");
    let style = i.get(DESKTOP, "WallpaperStyle").unwrap_or("10");
    let fit = FITS.iter().position(|f| f.2 == style && (style != "0" || (f.3 == "1") == (tile == "1"))).unwrap_or(0);
    let picture = if there(&t.picture) { t.picture.clone() } else { String::new() };
    let mut ok = set_picture(&picture, fit);
    if let Some(root) = i.get("Slideshow", "ImagesRootPath").map(|p| theme_file(file, p)).filter(|p| is_dir(p)) {
        let _g = WALL.lock().unwrap_or_else(|e| e.into_inner());
        let mut w = wall();
        w.slideshow = true;
        w.folder = root;
        w.minutes = i.get("Slideshow", "Interval").and_then(|s| s.parse::<u32>().ok()).map_or(30, |ms| (ms / 60_000).clamp(1, 1440));
        w.shuffle = i.get("Slideshow", "Shuffle") == Some("1");
        save_wall(&w);
        ok &= schedule(&w);
    }
    if vs("AutoColorization") != Some("1") {
        if let Some(c) = t.accent {
            set_accent(c);
        }
    }
    themekit::apply_icons(&i, file);
    themekit::apply_sounds(&i, file);
    if dword(THEMES, "ThemeChangesMousePointers", 1) != 0 && i.0.iter().any(|x| x.0 == r"control panel\cursors") {
        for (_, k, v) in i.0.iter().filter(|x| x.0 == r"control panel\cursors" && !x.1.to_lowercase().starts_with("defaultvalue")) {
            reg_set_string(HKEY_CURRENT_USER, r"Control Panel\Cursors", k, &if v.is_empty() { String::new() } else { theme_file(file, v) });
        }
        if let Some(n) = i.get(r"Control Panel\Cursors", "DefaultValue") {
            reg_set_string(HKEY_CURRENT_USER, r"Control Panel\Cursors", "", n);
        }
        unsafe { SystemParametersInfoW(0x57 /*SPI_SETCURSORS*/, 0, std::ptr::null_mut(), 2) };
    }
    if let Some(s) = i.get("boot", "SCRNSAVE.EXE") {
        reg_set_string(HKEY_CURRENT_USER, DESKTOP, "SCRNSAVE.EXE", &theme_file(file, s));
    }
    reg_set_string(HKEY_CURRENT_USER, THEMES, "CurrentTheme", file);
    colors_changed();
    ok
}
/// Unpack a .themepack / .deskthemepack (a cabinet) into the user's themes; its .theme file.
fn unpack_theme(pack: &str) -> Option<String> {
    let stem = split_ext(file_name(pack)).0.to_string();
    let mut dir = join_path(&my_themes(), &stem);
    let mut n = 2;
    while path_exists(&dir) {
        dir = join_path(&my_themes(), &format!("{stem} ({n})"));
        n += 1;
    }
    std::fs::create_dir_all(&dir).ok()?;
    let _ = std::process::Command::new(expand_env("%WINDIR%\\System32\\expand.exe")).args(["-F:*", pack, &dir]).creation_flags(0x0800_0000).output();
    std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path().display().to_string()).find(|p| ext_of(p) == "theme")
}
/// The top of the Personalization category: the desktop as it is, and the themes to click.
struct Overview {
    hwnd: HWND,
    list: Load<Vec<Theme>>,
}
/// A small window in a theme's mode and accent, in the corner of its picture.
fn draw_mode(p: &Pen, r: &RECT, dark: bool, accent: COLORREF) {
    gfx::round_fill(p.dc, r, p.s(3), if dark { rgb(32, 32, 32) } else { rgb(243, 243, 243) });
    let (w, h) = (gfx::width(r), gfx::height(r));
    gfx::round_fill(p.dc, &gfx::rcw(r.left + w / 4, r.bottom - h * 2 / 5, w / 2, h / 5), p.s(2), accent);
}
impl Overview {
    fn draw(&self, p: &mut Pen) {
        let (top, left, full) = (p.y, p.x, p.w);
        // the desktop now, in a screen
        let (sw, bezel) = (p.s(232), p.s(7));
        let ds = displays();
        let shape = ds.first().map_or((16, 9), |d| (gfx::width(&d.r).max(1), gfx::height(&d.r).max(1)));
        let sh = (sw as i64 * shape.1 as i64 / shape.0 as i64).clamp(p.s(80) as i64, p.s(190) as i64) as i32;
        let screen = gfx::rcw(left, top + p.s(30), sw + 2 * bezel, sh + 2 * bezel);
        gfx::round_fill(p.dc, &screen, p.s(9), rgb(0, 0, 0));
        let view = gfx::inflate(&screen, -bezel, -bezel);
        let (w, now) = (wall(), wallpaper());
        let own = ds.first().filter(|_| Background::kind(&w, &now) == 3).and_then(|d| w.each.iter().find(|e| e.0 == d.device)).map(|e| e.1.clone());
        let now = own.unwrap_or(now);
        if now.is_empty() || !there(&now) {
            gfx::fill(p.dc, &view, background_color());
        } else {
            preview(p, self.hwnd, &now, &view);
        }
        let dark = dword(PERSONALIZE, "AppsUseLightTheme", 1) == 0;
        draw_mode(p, &gfx::rcw(view.right - p.s(98), view.top + p.s(12), p.s(88), p.s(58)), dark, accent());
        // the themes beside it, or under it in a narrow window
        let beside = full - gfx::width(&screen) - p.s(32) >= p.s(250);
        if beside {
            p.x = screen.right + p.s(32);
            p.w = left + full - p.x;
        } else {
            p.y = screen.bottom + p.s(16);
        }
        gfx::label(p.dc, tr!("Select a theme to apply"), &gfx::rcw(p.x, p.y, p.w, p.s(24)), p.t.text, p.f.bold);
        p.y += p.s(30);
        let current = reg_get_string(HKEY_CURRENT_USER, THEMES, "CurrentTheme").unwrap_or_default();
        let (w, h, gap) = (p.s(112), p.s(84), p.s(8));
        let cols = ((p.w + gap) / (w + gap)).max(1);
        if let Some(list) = self.list.get().as_ref() {
            for (i, t) in list.iter().enumerate() {
                let r = gfx::rcw(p.x + i as i32 % cols * (w + gap), p.y + i as i32 / cols * (h + gap), w, h);
                if t.picture.is_empty() {
                    gfx::fill(p.dc, &r, t.color);
                } else {
                    preview(p, self.hwnd, &t.picture, &r);
                }
                draw_mode(p, &gfx::rcw(r.right - p.s(46), r.bottom - p.s(46), p.s(42), p.s(42)), t.dark, t.accent.unwrap_or(0xD47800));
                let hot = Hot::Native(THEME + i as u32, false);
                if same_path(&t.file, &current) || p.hover.as_ref() == Some(&hot) {
                    for d in 0..p.s(2) {
                        gfx::frame(p.dc, &gfx::inflate(&r, d, d), p.t.accent);
                    }
                }
                p.hots.push((r, hot));
            }
            p.y += (list.len() as i32 + cols - 1) / cols * (h + gap);
        }
        (p.x, p.w) = (left, full);
        p.y = p.y.max(screen.bottom) + p.s(18);
    }
}
impl Sheet for Overview {
    fn rows(&self) -> Vec<Row<'_>> {
        vec![Row::draw(|p| self.draw(p))]
    }
    fn hit(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        use_theme(&self.list, id, hwnd);
    }
}
fn use_theme(list: &Load<Vec<Theme>>, id: u32, hwnd: HWND) {
    let file = list.get().as_ref().and_then(|l| l.get(id.wrapping_sub(THEME) as usize).map(|t| t.file.clone()));
    if let Some(f) = file {
        work(hwnd, move || {
            if !apply_theme(&f) {
                note(hwnd, tr!("This theme can't be used."));
            }
        });
    }
}

struct Themes {
    hwnd: HWND,
    list: Load<Vec<Theme>>,
}
const THEME: u32 = 1000;
impl Themes {
    fn draw_themes(&self, p: &mut Pen) {
        let g = self.list.get();
        let Some(list) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        let current = reg_get_string(HKEY_CURRENT_USER, THEMES, "CurrentTheme").unwrap_or_default();
        let gap = p.s(12);
        let cols = (p.w / p.s(190)).max(1);
        let w = (p.w - gap * (cols - 1)) / cols;
        let (ph, h) = (w * 9 / 16, w * 9 / 16 + p.s(34));
        for (i, t) in list.iter().enumerate() {
            let r = gfx::rcw(p.x + (i as i32 % cols) * (w + gap), p.y + (i as i32 / cols) * (h + gap), w, h);
            let hot = Hot::Native(THEME + i as u32, false);
            p.card(&r, p.hover.as_ref() == Some(&hot));
            let pr = gfx::rc(r.left + p.s(1), r.top + p.s(1), r.right - p.s(1), r.top + ph);
            if t.picture.is_empty() {
                gfx::fill(p.dc, &pr, t.color);
            } else {
                preview(p, self.hwnd, &t.picture, &pr);
            }
            // a small window in the theme's mode and accent
            let wr = gfx::rcw(pr.right - p.s(62), pr.bottom - p.s(42), p.s(54), p.s(34));
            gfx::round_fill(p.dc, &wr, p.s(3), if t.dark { rgb(32, 32, 32) } else { rgb(243, 243, 243) });
            gfx::round_fill(p.dc, &gfx::rcw(wr.left + p.s(6), wr.bottom - p.s(12), p.s(20), p.s(6)), p.s(2), t.accent.unwrap_or(0xD47800));
            let on = same_path(&t.file, &current);
            gfx::label(p.dc, &t.name, &gfx::rc(r.left + p.s(10), pr.bottom, r.right - p.s(10), r.bottom), if on { p.t.accent } else { p.t.text }, if on { p.f.bold } else { p.f.ui });
            p.hots.push((r, hot));
        }
        p.y += (list.len() as i32 + cols - 1) / cols * (h + gap) + p.s(4);
    }
}
impl Sheet for Themes {
    fn rows(&self) -> Vec<Row<'_>> {
        let mut v = vec![
            Row::nav(tr!("Background"), "", "PersonalizeBackground2"),
            Row::nav(tr!("Color"), "", "PersonalizeColors2"),
            Row::button(tr!("Sounds"), tr!("The sounds of Windows and its programs"), tr!("Open"), |h| {
                shell_exec_windows(h, "rundll32.exe", "shell32.dll,Control_RunDLL mmsys.cpl,,2", None, None);
            }),
            Row::button(tr!("Mouse cursor"), "", tr!("Open"), |h| {
                shell_exec_windows(h, "rundll32.exe", "shell32.dll,Control_RunDLL main.cpl,,1", None, None);
            }),
            Row::button(tr!("Save this theme"), tr!("Keep the background, colors, sounds, mouse pointers and desktop icons of now as a theme"), tr!("Save"), |h| {
                let Some(name) = dialogs::prompt(h, tr!("Save your theme"), tr!("Name of the theme"), "").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) else { return };
                let file = join_path(&my_themes(), &format!("{}.theme", themekit::safe_name(&name)));
                if path_exists(&file) && !dialogs::confirm(h, tr!("Save your theme"), &tf!("There is already a theme called \"{0}\". Replace it?", name)) {
                    return;
                }
                save(h, themekit::save_theme(&file, &name));
                self.list.again(h, themes);
            }),
            Row::button(tr!("Save this theme for sharing"), tr!("One file with the look of now and its pictures, sounds, mouse pointers and icons"), tr!("Save as"), |h| {
                let Some(f) = pick_save(h, tr!("Save theme for sharing"), (tr!("Desktop theme pack"), "*.deskthemepack"), tr!("My theme"), "deskthemepack") else { return };
                work(h, move || {
                    if let Err(e) = themekit::export(&f, split_ext(file_name(&f)).0) {
                        note(h, &tf!("The theme couldn't be saved: {0}", e));
                    }
                });
            }),
            Row::section(tr!("Select a theme to personalize Windows")),
            Row::draw(|p| self.draw_themes(p)),
            Row::button(tr!("Use a theme file"), tr!("A .theme, .themepack or .deskthemepack file"), tr!("Browse"), |h| {
                let Some(f) = pick_files(h, tr!("Choose a theme"), Some((tr!("Themes"), "*.theme;*.themepack;*.deskthemepack")), false).pop() else { return };
                self.list.again(h, move || {
                    let file = if ext_of(&f) == "theme" { Some(f) } else { unpack_theme(&f) };
                    if !file.is_some_and(|f| apply_theme(&f)) {
                        note(h, tr!("This theme can't be used."));
                    }
                    themes()
                });
            }),
        ];
        if self.list.get().as_ref().is_some_and(|l| l.iter().any(|t| t.mine)) {
            v.push(Row::button(tr!("Delete a theme"), tr!("One you saved or added"), tr!("Choose"), |h| {
                let mine: Vec<(String, String)> = self.list.get().iter().flatten().filter(|t| t.mine).map(|t| (t.name.clone(), t.file.clone())).collect();
                let c = cursor_pos();
                let Some((name, file)) = choose(h, c.x, c.y, &mine.iter().map(|m| m.0.clone()).collect::<Vec<_>>(), None).and_then(|i| mine.get(i)) else { return };
                if dialogs::confirm(h, tr!("Delete theme"), &tf!("Delete the theme \"{0}\"? Its pictures stay.", name)) {
                    save(h, std::fs::remove_file(file).is_ok());
                    self.list.again(h, themes);
                }
            }));
        }
        v.push(Row::new(tr!("Get more themes from Microsoft Store"), "", Kind::Nav(open("ms-windows-store://themes"))));
        v.push(Row::new(tr!("Get more themes online"), "", Kind::Nav(open("https://go.microsoft.com/fwlink/?LinkId=234469"))));
        v.push(Row::section(tr!("Desktop icon settings")));
        v.extend(icon_rows().into_iter().skip(1));
        v.extend(themekit::icon_settings());
        v.push(Row::section(tr!("Related settings")));
        v.push(Row::nav(tr!("Contrast themes"), tr!("Color themes for low vision, light sensitivity"), "EaseOfAccessHighContrast2"));
        v
    }
    fn hit(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        use_theme(&self.list, id, hwnd);
    }
}

// ------------------------------------------------------------------ lock screen
struct LockInfo {
    picture: String,
    samples: Vec<String>,
    /// (file, name)
    savers: Vec<(String, String)>,
}
const IID_LOCKSCREEN: GUID = iid("3ee9d3ad-b607-40ae-b426-7631d9821269");
const IID_STORAGEFILE: GUID = iid("5984c710-daf2-43c8-8bb4-a4d3eacfd03f");
fn lock_info() -> LockInfo {
    // LockScreen.OriginalImageFile: a file:/// address
    let uri = winrt::factory("Windows.System.UserProfile.LockScreen", &IID_LOCKSCREEN).and_then(|f| winrt::get_obj(&f, 6)).map(|u| winrt::get_string(&u, 6)).unwrap_or_default();
    let mut savers: Vec<(String, String)> = std::fs::read_dir(expand_env("%WINDIR%\\System32")).into_iter().flatten().flatten().map(|e| e.path().display().to_string()).filter(|p| ext_of(p) == "scr").map(|p| {
        let stem = split_ext(file_name(&p)).0.to_string();
        let name = match stem.to_lowercase().as_str() {
            "scrnsave" => tr!("Blank"),
            "sstext3d" => "3D Text",
            "photoscreensaver" => tr!("Photos"),
            _ => &stem,
        };
        (p.clone(), name.to_string())
    }).collect();
    savers.sort_by_key(|s| s.1.to_lowercase());
    LockInfo { picture: file_of_uri(&uri), samples: pictures_in(&expand_env("%WINDIR%\\Web\\Screen")), savers }
}
fn file_of_uri(u: &str) -> String {
    let Some(s) = u.strip_prefix("file:///") else { return String::new() };
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(if b[i] == b'/' { b'\\' } else { b[i] }));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).to_string()
}
/// LockScreen.SetImageFileAsync. Waits: on a thread without a window.
fn set_lock_picture(path: &str) -> bool {
    let path = path.to_string();
    std::thread::spawn(move || {
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0 /*multithreaded*/) };
        let name = winrt::HStr::new(&path);
        let file = winrt::factory("Windows.Storage.StorageFile", &IID_STORAGEFILE).and_then(|f| winrt::await_obj(winrt::get_obj_with(&f, 6, name.0), 15_000));
        let (Some(file), Some(lock)) = (file, winrt::factory("Windows.System.UserProfile.LockScreen", &IID_LOCKSCREEN)) else { return false };
        winrt::get_obj_with(&lock, 8, file.0).is_some_and(|op| winrt::wait(&op, 30_000))
    })
    .join()
    .unwrap_or(false)
}
fn logon_picture() -> bool {
    reg_get_dword(HKEY_LOCAL_MACHINE, LOGON_POLICY, "DisableLogonBackgroundImage") != Some(1)
}
fn screen_saver() -> String {
    reg_get_string(HKEY_CURRENT_USER, DESKTOP, "SCRNSAVE.EXE").unwrap_or_default()
}
fn spi_get(what: u32) -> u32 {
    let mut v = 0u32;
    unsafe { SystemParametersInfoW(what, 0, &mut v as *mut u32 as *mut c_void, 0) };
    v
}
fn spi_set(hwnd: HWND, what: u32, v: u32) {
    work(hwnd, move || save(hwnd, unsafe { SystemParametersInfoW(what, v, std::ptr::null_mut(), 3) } != 0));
}

const SUB_VIDEO: GUID = iid("7516b95f-f776-4464-8c53-06167f40cc99");
const VIDEO_IDLE: GUID = iid("3c0bc021-c8a8-4e07-a973-6b14cbcb2b7e");
const MINUTES: [u32; 13] = [1, 2, 3, 5, 10, 15, 20, 25, 30, 45, 60, 120, 0];
fn minutes_text(m: u32) -> String {
    match m {
        0 => tr!("Never").into(),
        1 => "1 minute".into(),
        60 => "1 hour".into(),
        m if m > 60 && m % 60 == 0 => tf!("{0} hours", m / 60),
        m => tf!("{0} minutes", m),
    }
}
fn with_scheme<T>(f: impl FnOnce(&GUID) -> T) -> Option<T> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if PowerGetActiveScheme(0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let g = *p;
        LocalFree(p as isize);
        Some(f(&g))
    }
}
fn screen_timeout(battery: bool) -> Option<u32> {
    with_scheme(|g| unsafe {
        let mut v = 0;
        let r = if battery { PowerReadDCValueIndex(0, g, &SUB_VIDEO, &VIDEO_IDLE, &mut v) } else { PowerReadACValueIndex(0, g, &SUB_VIDEO, &VIDEO_IDLE, &mut v) };
        (r == 0).then_some(v)
    })?
}
fn set_screen_timeout(battery: bool, secs: u32) -> bool {
    with_scheme(|g| unsafe {
        let r = if battery { PowerWriteDCValueIndex(0, g, &SUB_VIDEO, &VIDEO_IDLE, secs) } else { PowerWriteACValueIndex(0, g, &SUB_VIDEO, &VIDEO_IDLE, secs) };
        r == 0 && PowerSetActiveScheme(0, g) == 0
    }) == Some(true)
}
fn timeout_row(name: &'static str, battery: bool) -> Row<'static> {
    let now = screen_timeout(battery);
    let mut opts: Vec<u32> = MINUTES.to_vec();
    if let Some(m) = now.map(|s| s.div_ceil(60)).filter(|m| !opts.contains(m)) {
        opts.insert(0, m);
    }
    let names: Vec<String> = opts.iter().map(|&m| minutes_text(m)).collect();
    let at = now.and_then(|s| opts.iter().position(|&m| m == s.div_ceil(60)));
    Row::new(name, "", Kind::Pick(names, Box::new(move || at), Box::new(move |i, h| {
        let secs = opts[i] * 60;
        work(h, move || save(h, set_screen_timeout(battery, secs)))
    })))
}
fn has_battery() -> bool {
    let mut s: SYSTEM_POWER_STATUS = zeroed();
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.BatteryFlag & 128 == 0 }
}

struct LockScreen {
    hwnd: HWND,
    now: Load<LockInfo>,
}
const LOCK_SAMPLE: u32 = 500;
impl LockScreen {
    fn use_picture(&self, hwnd: HWND, f: String) {
        self.now.again(hwnd, move || {
            set_dword(CDM, "RotatingLockScreenEnabled", 0);
            lockshow::stop();
            if !set_lock_picture(&f) {
                note(hwnd, tr!("Windows didn't take this picture for the lock screen."));
            }
            lock_info()
        });
    }
}
impl Sheet for LockScreen {
    fn rows(&self) -> Vec<Row<'_>> {
        let kind = if dword(CDM, "RotatingLockScreenEnabled", 0) != 0 {
            0
        } else if lockshow::on() {
            2
        } else {
            1
        };
        let mut kinds = vec![tr!("Windows spotlight"), tr!("Picture")];
        if kind == 2 || !lockshow::not_allowed() {
            kinds.push(tr!("Slideshow"));
        }
        let mut v = vec![
            Row::draw(|p| {
                let r = gfx::rcw(p.x, p.y, p.s(320).min(p.w), p.s(180));
                preview(p, self.hwnd, self.now.get().as_ref().map_or("", |n| &n.picture), &r);
                gfx::frame(p.dc, &r, p.t.border);
                let mut st: SYSTEMTIME = zeroed();
                unsafe { GetLocalTime(&mut st) };
                gfx::text(p.dc, &fmt_clock_st(&st, false), &gfx::rc(r.left, r.top + p.s(20), r.right, r.top + p.s(60)), 0xff_ffff, p.f.big, DT_SINGLELINE | DT_CENTER);
                p.y = r.bottom + p.s(14);
            }),
            Row::pick(tr!("Personalize your lock screen"), "", &kinds, move || Some(kind), move |i, h| {
                if i == kind {
                } else if i == 0 {
                    work(h, move || {
                        lockshow::stop();
                        save(h, set_dword(CDM, "RotatingLockScreenEnabled", 1));
                    });
                } else if i == 2 {
                    lockshow::choose_it(h);
                } else {
                    let p = self.now.get().as_ref().and_then(|n| if path_exists(&n.picture) { Some(n.picture.clone()) } else { n.samples.first().cloned() });
                    if let Some(p) = p {
                        self.use_picture(h, p);
                    }
                }
            }),
        ];
        if kind == 1 {
            v.push(Row::draw(|p| {
                if let Some(n) = self.now.get().as_ref() {
                    grid(p, self.hwnd, &n.samples, &n.picture, LOCK_SAMPLE);
                }
            }));
            v.push(Row::button(tr!("Choose a photo"), "", tr!("Browse photos"), |h| {
                if let Some(f) = pick_files(h, tr!("Choose a photo"), Some(IMAGES), false).pop() {
                    self.use_picture(h, f);
                }
            }).sub());
        }
        if kind == 2 {
            v.extend(lockshow::rows());
        }
        v.push(Row::switch(tr!("Get fun facts, tips, tricks, and more on your lock screen"), "", || dword(CDM, "RotatingLockScreenOverlayEnabled", 1) != 0, |on, h| {
            save(h, set_dword(CDM, "RotatingLockScreenOverlayEnabled", on as u32) && set_dword(CDM, "SubscribedContent-338387Enabled", on as u32));
        }).sub());
        v.push(Row::reg(tr!("Lock screen widgets"), tr!("Weather, traffic and more on your lock screen"), LOCK, "LockScreenWidgetsEnabled", 1, ""));
        v.push(Row::switch(tr!("Show the lock screen background picture on the sign-in screen"), tr!("For everyone on this PC; asks for an administrator"), logon_picture, |on, h| {
            work(h, move || save(h, run_elevated("personalization", &["logon-picture", if on { "1" } else { "0" }])))
        }));
        v.push(Row::section(tr!("Screen timeout")));
        let battery = has_battery();
        v.push(timeout_row(if battery { tr!("When plugged in, turn off my screen after") } else { tr!("Turn my screen off after") }, false));
        if battery {
            v.push(timeout_row(tr!("On battery power, turn off my screen after"), true));
        }
        v.push(Row::nav(tr!("Power"), tr!("Sleep, battery usage, battery saver"), "PowerAndBattery"));
        v.push(Row::section(tr!("Screen saver")));
        let savers: Vec<(String, String)> = self.now.get().as_ref().map(|n| n.savers.clone()).unwrap_or_default();
        let now = screen_saver();
        let at = if now.is_empty() { Some(0) } else { savers.iter().position(|s| file_name(&s.0).eq_ignore_ascii_case(file_name(&now))).map(|i| i + 1) };
        let names: Vec<String> = std::iter::once("(None)".to_string()).chain(savers.iter().map(|s| s.1.clone())).collect();
        v.push(Row::new(tr!("Screen saver"), "", Kind::Pick(names, Box::new(move || at), Box::new(move |i, h| {
            if i == 0 {
                reg_delete_value(HKEY_CURRENT_USER, DESKTOP, "SCRNSAVE.EXE");
            } else {
                reg_set_string(HKEY_CURRENT_USER, DESKTOP, "SCRNSAVE.EXE", &savers[i - 1].0);
            }
            spi_set(h, 0x11 /*SPI_SETSCREENSAVEACTIVE*/, u32::from(i != 0));
        }))));
        if !now.is_empty() {
            let secs = spi_get(0x0e /*SPI_GETSCREENSAVETIMEOUT*/);
            v.push(Row::button(tr!("Wait"), "", &minutes_text((secs / 60).max(1)), move |h| {
                if let Some(m) = dialogs::prompt(h, tr!("Screen saver"), tr!("Minutes to wait before it starts"), &(secs / 60).max(1).to_string()).and_then(|s| s.trim().parse::<u32>().ok()) {
                    spi_set(h, 0x0f /*SPI_SETSCREENSAVETIMEOUT*/, m.clamp(1, 9999) * 60);
                }
            }).sub());
            v.push(Row::switch(tr!("On resume, display logon screen"), "", || spi_get(0x76 /*SPI_GETSCREENSAVESECURE*/) != 0, |on, h| spi_set(h, 0x77 /*SPI_SETSCREENSAVESECURE*/, on as u32)).sub());
            let (a, b) = (now.clone(), now);
            v.push(Row::button(tr!("Screen saver settings"), "", tr!("Settings"), move |h| {
                shell_exec_windows(h, &a, &format!("/c:{h}"), Some("open"), None);
            }).sub());
            v.push(Row::button(tr!("Preview"), tr!("Move the mouse to end it"), tr!("Start"), move |h| {
                shell_exec_windows(h, &b, "/s", Some("open"), None);
            }).sub());
        }
        v
    }
    fn hit(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let f = self.now.get().as_ref().and_then(|n| n.samples.get(id.wrapping_sub(LOCK_SAMPLE) as usize).cloned());
        if let Some(f) = f {
            self.use_picture(hwnd, f);
        }
    }
}

// ------------------------------------------------------------------ Start and taskbar
/// Windows' values of what Rusty Explorer's taskbar has too, for when Explorer runs: the ones that
/// follow from what was just changed, so the rest stays as the user has it in Windows.
fn mirror(old: &Config) {
    let values = |c: &Config| {
        let combine = if c.tb_labels { 2 } else { 0 };
        [
            ("TaskbarAl", c.tb_align as u32),
            ("MMTaskbarEnabled", c.tb_all_monitors as u32),
            ("MMTaskbarMode", c.tb_apps_on as u32),
            ("TaskbarGlomLevel", combine),
            ("MMTaskbarGlomLevel", combine),
            ("ShowSecondsInSystemClock", c.clock_seconds as u32),
            ("HideIcons", u32::from(!c.desktop_icons)),
        ]
    };
    let mut changed = false;
    for (was, now) in values(old).iter().zip(values(&config::snapshot())) {
        if was.1 != now.1 {
            changed |= set_dword(ADVANCED, now.0, now.1);
        }
    }
    if changed {
        tell("TraySettings");
    }
}
const TB_SIZES: [i32; 3] = [36, 44, 52];
/// Tray icons Rusty Explorer has a place for: (key, name).
fn tray_icons(c: &Config) -> Vec<(String, String)> {
    let guids = crate::winimport::guid_icons();
    let mut v: Vec<(String, String)> = vec![];
    for k in c.tray_shown.iter().chain(&c.tray_hidden) {
        // "path of the exe*icon number", or a GUID, whose program Windows knows
        let (exe, uid) = match k.rsplit_once('*') {
            Some(x) => x,
            None => match guids.iter().find(|g| g.0 == *k) {
                // (Windows' own icons are others here)
                Some(g) if !g.1.to_ascii_lowercase().ends_with("\\explorer.exe") => (g.1.as_str(), "2"),
                _ => continue,
            },
        };
        if exe.is_empty() || v.iter().any(|x| x.0 == *k) {
            continue;
        }
        let name = split_ext(file_name(exe)).0.to_string();
        let twin = v.iter().any(|x| x.1 == name);
        v.push((k.clone(), if twin { format!("{name} ({uid})") } else { name }));
    }
    v.sort_by_key(|x| x.1.to_lowercase());
    v
}
fn taskbar_rows() -> Vec<Row<'static>> {
    let c = config::snapshot();
    let mut v = vec![
        Row::section(tr!("Taskbar behaviors")),
        Row::cfg_pick(tr!("Taskbar position on screen"), "", &[tr!("Bottom"), tr!("Top"), tr!("Left"), tr!("Right")], |c| c.tb_edge as usize, |c, v| c.tb_edge = v.min(3) as u8),
        Row::cfg_pick(tr!("Taskbar alignment"), "", &[tr!("Left"), tr!("Center")], |c| c.tb_align as usize, |c, v| c.tb_align = v.min(1) as u8),
        Row::cfg_pick(tr!("Taskbar size"), "", &[tr!("Small"), tr!("Medium"), tr!("Large")], |c| TB_SIZES.iter().position(|&h| h >= c.tb_height).unwrap_or(2), |c, v| c.tb_height = TB_SIZES[v.min(2)]),
        Row::cfg(tr!("Automatically hide the taskbar"), tr!("It slides in when the pointer touches the screen edge"), |c| c.tb_autohide, |c, v| c.tb_autohide = v),
        Row::cfg(tr!("Show my taskbar on all displays"), "", |c| c.tb_all_monitors, |c, v| c.tb_all_monitors = v),
    ];
    if c.tb_all_monitors {
        v.push(Row::cfg_pick(tr!("When using multiple displays, show my taskbar apps on"), "", &[tr!("All taskbars"), tr!("Main taskbar and taskbar where window is open"), tr!("Taskbar where window is open")], |c| c.tb_apps_on as usize, |c, v| c.tb_apps_on = v.min(2) as u8).sub());
    }
    v.push(Row::cfg(tr!("Show labels on taskbar buttons"), tr!("Titles of the windows instead of icons only"), |c| c.tb_labels, |c, v| c.tb_labels = v));
    v.push(Row::cfg(tr!("Show window previews"), tr!("Live thumbnails when you hover over a running app"), |c| c.tb_previews, |c, v| c.tb_previews = v));
    v.push(Row::cfg(tr!("Show seconds in system tray clock"), tr!("Uses more power"), |c| c.clock_seconds, |c, v| c.clock_seconds = v));
    v.push(Row::button(tr!("Import the pinned apps from Windows"), tr!("The apps pinned to the Windows taskbar, in their order"), tr!("Import"), crate::winimport::import_pins));
    v.push(Row::section(tr!("System tray icons")));
    v.push(Row::cfg(tr!("Hide new icons"), tr!("Icons of newly installed apps go to the hidden icons menu"), |c| c.tray_new_hidden, |c, v| c.tray_new_hidden = v));
    v.push(Row::button(tr!("Import the icons from Windows"), tr!("Which ones were on the Windows taskbar, which in its hidden icons menu, and their order"), tr!("Import"), crate::winimport::import_tray));
    let icons = tray_icons(&c);
    if !icons.is_empty() {
        v.push(Row::para(tr!("Icons that are off are in the hidden icons menu. You can also drag them between the taskbar and the menu.")));
    }
    for (key, name) in icons {
        let k = key.clone();
        let desc = key.rsplit_once('*').map(|x| x.0.to_string()).unwrap_or_default();
        v.push(Row::switch(&name, &desc, move || config::get().tray_shown.contains(&k), move |on, _| {
            config::update(|c| {
                c.tray_shown.retain(|x| *x != key);
                c.tray_hidden.retain(|x| *x != key);
                if on { &mut c.tray_shown } else { &mut c.tray_hidden }.push(key.clone());
            })
        }).sub());
    }
    v.push(Row::section(tr!("Windows' own taskbar")));
    v.push(Row::para(tr!("Used when Windows Explorer is running instead of Rusty Explorer. Alignment, displays, labels and seconds follow the settings above.")));
    const TRAY: &str = "TraySettings";
    v.push(Row::reg_pick(tr!("Search"), "", r"Software\Microsoft\Windows\CurrentVersion\Search", "SearchboxTaskbarMode", 2, &[(0, "Hide"), (1, "Search icon only"), (3, "Search icon and label"), (2, "Search box")], TRAY));
    v.push(Row::reg(tr!("Task view"), "", ADVANCED, "ShowTaskViewButton", 1, TRAY));
    v.push(Row::reg(tr!("Pen menu"), tr!("Show pen menu icon when pen is in use"), r"Software\Microsoft\Windows\CurrentVersion\PenWorkspace", "PenWorkspaceButtonDesiredVisibility", 0, TRAY));
    v.push(Row::reg(tr!("Touch keyboard"), tr!("Show the touch keyboard icon"), TABTIP, "TipbandDesiredVisibility", 0, TRAY));
    v.push(Row::reg(tr!("Show badges on taskbar apps"), "", ADVANCED, "TaskbarBadges", 1, TRAY));
    v.push(Row::reg(tr!("Show flashing on taskbar apps"), "", ADVANCED, "TaskbarFlashing", 1, TRAY));
    v.push(Row::reg(tr!("Share any window from my taskbar"), "", ADVANCED, "TaskbarSn", 1, TRAY));
    v.push(Row::reg(tr!("Select the far corner of the taskbar to show the desktop"), "", ADVANCED, "TaskbarSd", 1, TRAY));
    v.push(Row::section(tr!("Related settings")));
    v.push(Row::nav("Date & time", "", "TimeRegionDateTime"));
    v.push(Row::nav(tr!("Notifications"), "", "AppsNotifications"));
    v
}

fn start_rows() -> Vec<Row<'static>> {
    let pins = config::get().start_pins.len();
    let mut v = vec![
        Row::section("Rusty Explorer's Start"),
        Row::cfg(tr!("Open Rusty Calculator for Windows' Calculator"), tr!("Its entry in Start, its pins and \"calc\" open ours, and so does the keyboard's calculator key"), |c| c.our_calc, |c, v| c.our_calc = v),
        Row::cfg(tr!("Open Rusty Notepad for Windows' Notepad"), tr!("Its entry in Start, its pins and \"notepad\" open ours"), |c| c.our_notepad, |c, v| c.our_notepad = v),
        Row::cfg(tr!("Open Rusty Snipping Tool for Windows' Snipping Tool"), tr!("Its entry in Start, its pins and \"snippingtool\" open ours"), |c| c.our_snip, |c, v| c.our_snip = v),
    ];
    if pins > 0 {
        v.push(Row::button(tr!("Pinned apps"), &tf!("{0} pinned. Right-click an app in Start to pin or unpin it", pins), tr!("Unpin all"), |h| {
            if dialogs::confirm(h, tr!("Start"), tr!("Unpin every app from Start? The apps stay installed.")) {
                config::update(|c| c.start_pins.clear());
            }
        }));
    } else {
        v.push(Row::new(tr!("Pinned apps"), tr!("Right-click an app in Start to pin it"), Kind::Button(tr!("Open Start folder").into(), Box::new(|_, h| {
            shell_exec(h, &expand_env("%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs"), "", None, None);
        }))));
    }
    v.push(Row::nav(tr!("Taskbar"), tr!("Where the Start button sits"), "Taskbar2"));
    v.push(Row::section(tr!("Windows")));
    v.push(Row::reg(tr!("Show recommended files in Start, recent files in File Explorer, and items in Jump Lists"), tr!("Windows and apps remember what you opened"), ADVANCED, "Start_TrackDocs", 1, ""));
    v.push(Row::section(tr!("Windows' own Start")));
    v.push(Row::para(tr!("Used when Windows Explorer is running instead of Rusty Explorer.")));
    v.push(Row::reg_pick(tr!("Layout"), "", ADVANCED, "Start_Layout", 0, &[(0, "Default"), (1, "More pins"), (2, "More recommendations")], ""));
    v.push(Row::reg(tr!("Show all pins by default"), "", START, "ShowAllPinsList", 0, ""));
    v.push(Row::reg(tr!("Show recently added apps"), "", START, "ShowRecentList", 1, ""));
    v.push(Row::switch(tr!("Show most used apps"), "", || dword(START, "ShowFrequentList", 0) != 0, |on, h| {
        // counted only while Windows may follow which apps are started
        save(h, set_dword(START, "ShowFrequentList", on as u32) && (!on || set_dword(ADVANCED, "Start_TrackProgs", 1)));
    }));
    v.push(Row::reg(tr!("Show recommendations for tips, shortcuts, new apps, and more"), "", ADVANCED, "Start_IrisRecommendations", 1, ""));
    v.push(Row::reg(tr!("Show websites from your browsing history"), "", ADVANCED, "Start_RecoPersonalizedSites", 1, ""));
    v.push(Row::reg(tr!("Show account-related notifications"), "", ADVANCED, "Start_AccountNotifications", 1, ""));
    const PHONE: &str = r"Software\Microsoft\Windows\CurrentVersion\Start\Companions\Microsoft.YourPhone_8wekyb3d8bbwe";
    if dword(PHONE, "IsAvailable", 0) != 0 {
        v.push(Row::reg(tr!("Show mobile device in Start"), "", PHONE, "IsEnabled", 0, ""));
    }
    v.push(Row::nav(tr!("Folders"), tr!("These folders appear on Start next to the Power button"), "StartPlaces2"));
    v
}

const PLACES: [(&str, &str, GUID); 9] = [
    ("Settings", "", iid("52730886-51aa-4243-9f7b-2776584659d4")),
    ("File Explorer", "", iid("148a24bc-d60c-4289-a080-6ed9bba24882")),
    ("Documents", "", iid("2d34d5ce-fa5a-4543-82f2-22e6eaf7773c")),
    ("Downloads", "", iid("e367b32f-89de-4355-bfce-61f37b18a937")),
    ("Music", "", iid("b00b0620-7f51-4c32-aa1e-34cc547f7315")),
    ("Pictures", "", iid("383f07a0-e80a-4c80-b05a-86db845dbc4d")),
    ("Videos", "", iid("42b3a5c5-7d86-42f4-80a4-93faca7a88b5")),
    ("Network", "", iid("fe758144-080d-42ae-8bda-34ed97b66394")),
    ("Personal folder", "Your user folder", iid("74bdb04a-f94a-4f68-8bd6-4398071da8bc")),
];
fn guid_bytes(g: &GUID) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..4].copy_from_slice(&g.data1.to_le_bytes());
    b[4..6].copy_from_slice(&g.data2.to_le_bytes());
    b[6..8].copy_from_slice(&g.data3.to_le_bytes());
    b[8..].copy_from_slice(&g.data4);
    b
}
fn visible_places() -> Vec<u8> {
    reg_get_binary(HKEY_CURRENT_USER, START, "VisiblePlaces").unwrap_or_default()
}
fn places_rows() -> Vec<Row<'static>> {
    let mut v = vec![Row::para(tr!("These folders appear on Windows' own Start, next to the Power button. You can always find them in File Explorer."))];
    for (name, desc, g) in PLACES {
        let id = guid_bytes(&g);
        v.push(Row::switch(name, desc, move || visible_places().chunks_exact(16).any(|c| c == id), move |on, h| {
            let mut b: Vec<u8> = visible_places().chunks_exact(16).filter(|c| *c != id).flatten().copied().collect();
            if on {
                b.extend(id);
            }
            save(h, set_value(HKEY_CURRENT_USER, START, "VisiblePlaces", 3 /*REG_BINARY*/, &b));
        }));
    }
    v
}

// ------------------------------------------------------------------ touch keyboard
/// What the generic rows under it leave out (the input method editor stays there).
const TEXT_INPUT_HIDES: &[&str] = &[
    "SystemSettings_Personalize_TextInput_PreviewControl",
    "SystemSettings_Personalize_TextInput_Theme_Title",
    "SystemSettings_Personalize_TextInput_ThemeList",
    "SystemSettings_Personalize_TextInput_TouchKeyboard_Title",
    "SystemSettings_Personalize_TouchKeyboard_Keyboard_Scale",
    "SystemSettings_Personalize_TouchKeyboard_Enable_KeyBackground",
    "SystemSettings_Personalize_TouchKeyboard_KeyTextSize",
    "SystemSettings_Personalize_TouchKeyboard_Preview_Button",
    "SystemSettings_Personalize_TextInput_TouchKeyboard_ShowTouchKeyboardInTaskbarLink",
    "SystemSettings_Personalize_TextInput_Related_Settings_Keyboard_Link",
    "SystemSettings_Devices_Keyboard_KeyboardPageLink",
    "SystemSettings_Personalize_TextInput_Related_Settings_Typing_Link",
];
fn text_input_rows() -> Vec<Row<'static>> {
    let mut v = keyboard::rows();
    let tip = expand_env("%CommonProgramFiles%\\microsoft shared\\ink\\TabTip.exe");
    if path_exists(&tip) {
        v.push(Row::button(tr!("Open keyboard"), tr!("Changes appear the next time it opens"), tr!("Open"), move |h| {
            shell_exec_windows(h, &tip, "", None, None);
        }));
    }
    v.push(Row::section(tr!("Related settings")));
    v.push(Row::nav(tr!("Typing"), tr!("Suggestions, spell check, autocorrect"), "TimeRegionSpelling2"));
    v.push(Row::nav(tr!("Keyboard"), tr!("Sticky keys, filter keys, toggle keys"), "EaseOfAccessKeyboard"));
    v
}

// ------------------------------------------------------------------ Copilot key, device usage
fn copilot_rows() -> Vec<Row<'static>> {
    let now = reg_get_string(HKEY_CURRENT_USER, BRANDED_KEY, "BrandedKeyChoiceType").unwrap_or_default();
    if now == "AppEnforcedByPolicy" {
        return vec![Row::para(tr!("Your organization chose what the Copilot key opens."))];
    }
    let packages: Vec<String> = Key::open(HKEY_CURRENT_USER, r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages", 0).map(|k| k.subkeys().into_iter().map(|s| s.0.to_lowercase()).collect()).unwrap_or_default();
    let aumid = reg_get_string(HKEY_CURRENT_USER, BRANDED_KEY, "AppAumid").unwrap_or_default();
    // (name, app id; "" = search)
    let mut opts = vec![(tr!("Search").to_string(), String::new())];
    if packages.iter().any(|p| p.starts_with("microsoft.copilot_")) {
        opts.push(("Copilot".into(), "Microsoft.Copilot_8wekyb3d8bbwe!App".into()));
    }
    if !aumid.is_empty() && !opts.iter().any(|o| o.1.eq_ignore_ascii_case(&aumid)) {
        opts.push((aumid.split('_').next().unwrap_or("App").to_string(), aumid.clone()));
    }
    let at = match now.as_str() {
        "Search" => Some(0),
        "App" => opts.iter().position(|o| !o.1.is_empty() && o.1.eq_ignore_ascii_case(&aumid)),
        _ => None,
    };
    let names: Vec<String> = opts.iter().map(|o| o.0.clone()).collect();
    vec![
        Row::new(tr!("Customize Copilot key on keyboard"), tr!("Choose what appears when you press the key. Windows Explorer reads this; under Rusty Explorer the key may do nothing"), Kind::Pick(names, Box::new(move || at), Box::new(move |i, h| {
            let ok = if opts[i].1.is_empty() {
                reg_set_string(HKEY_CURRENT_USER, BRANDED_KEY, "BrandedKeyChoiceType", "Search")
            } else {
                reg_set_string(HKEY_CURRENT_USER, BRANDED_KEY, "AppAumid", &opts[i].1) && reg_set_string(HKEY_CURRENT_USER, BRANDED_KEY, "BrandedKeyChoiceType", "App")
            };
            save(h, ok);
        }))),
        Row::section(tr!("Related settings")),
        Row::nav(tr!("Installed apps"), tr!("Uninstall and manage apps on your PC"), "InstalledApps"),
        Row::nav(tr!("Taskbar"), "", "Taskbar2"),
    ]
}
fn intent_rows() -> Vec<Row<'static>> {
    let mut v = vec![Row::para(tr!("Select all the ways you plan to use your device to get personalized tips, ads, and recommendations within Microsoft experiences."))];
    for (key, name, desc) in [
        ("developer", tr!("Development"), tr!("Tools and settings for writing and testing software")),
        ("gaming", tr!("Gaming"), tr!("Find new games, and services for playing them")),
        ("family", tr!("Family"), tr!("Tools to keep your family safe online")),
        ("creative", tr!("Creativity"), tr!("Bring your ideas to life with photos, videos and drawing")),
        ("schoolwork", tr!("School"), tr!("Tools for taking notes, writing and working together")),
        ("entertainment", tr!("Entertainment"), tr!("Movies, music and shows")),
        ("business", tr!("Business"), tr!("Tools for managing your work and staying productive")),
    ] {
        let path = format!("{INTENT}\\{key}");
        let p = path.clone();
        v.push(Row::switch(name, desc, move || dword(&p, "Intent", 0) != 0, move |on, h| save(h, set_dword(&path, "Intent", on as u32) && set_dword(&path, "Priority", 0))));
    }
    v
}

// ------------------------------------------------------------------ fonts
struct FontFile {
    /// Name of the registry value.
    title: String,
    path: String,
    mine: bool,
}
struct Family {
    name: String,
    files: Vec<FontFile>,
    faces: usize,
}
/// The names in a font file: (family, full name) of each font in it, and whether it is an OpenType (CFF) one.
fn font_names(path: &str) -> Option<(Vec<(String, String)>, bool)> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut at = |pos: u64, n: usize| -> Option<Vec<u8>> {
        if pos + n as u64 > len {
            return None;
        }
        let mut b = vec![0u8; n];
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let u16b = |b: &[u8], i: usize| u16::from_be_bytes([b[i], b[i + 1]]) as usize;
    let u32b = |b: &[u8], i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let head = at(0, 12)?;
    let starts: Vec<u32> = if &head[..4] == b"ttcf" {
        let n = (u32b(&head, 8) as usize).min(64);
        let t = at(12, n * 4)?;
        (0..n).map(|i| u32b(&t, i * 4)).collect()
    } else {
        vec![0]
    };
    let mut out = vec![];
    let mut cff = false;
    for s in starts {
        let h = at(s as u64, 12)?;
        if ![&b"\0\x01\0\0"[..], b"OTTO", b"true"].contains(&&h[..4]) {
            return None;
        }
        cff |= &h[..4] == b"OTTO";
        let n = u16b(&h, 4).min(256);
        let dir = at(s as u64 + 12, n * 16)?;
        let t = dir.chunks_exact(16).find(|t| &t[..4] == b"name")?;
        let (off, size) = (u32b(t, 8) as u64, u32b(t, 12) as usize);
        let b = at(off, size.min(1 << 20))?;
        if b.len() < 6 {
            return None;
        }
        let (count, text) = (u16b(&b, 2), u16b(&b, 4));
        // Windows' names in English, else the first of Windows
        let name = |id: usize| {
            let recs = || (0..count).filter_map(|i| b.get(6 + i * 12..18 + i * 12)).filter(|r| u16b(r, 0) == 3 && u16b(r, 6) == id);
            let r = recs().find(|r| u16b(r, 4) == 0x409).or_else(|| recs().next())?;
            let from = text + u16b(r, 10);
            let raw = b.get(from..from + u16b(r, 8))?;
            Some(String::from_utf16_lossy(&raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())).filter(|s| !s.is_empty())
        };
        let family = name(1)?;
        let full = name(4).unwrap_or_else(|| family.clone());
        out.push((family, full));
    }
    (!out.is_empty()).then_some((out, cff))
}
fn fonts_dir(everyone: bool) -> String {
    expand_env(if everyone { "%WINDIR%\\Fonts" } else { "%LOCALAPPDATA%\\Microsoft\\Windows\\Fonts" })
}
fn font_path(file: &str) -> String {
    if Path::new(file).is_absolute() { file.to_string() } else { join_path(&fonts_dir(true), file) }
}
fn families() -> Vec<Family> {
    let mut v: Vec<Family> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for (root, mine) in [(HKEY_LOCAL_MACHINE, false), (HKEY_CURRENT_USER, true)] {
        for (title, file) in reg_values(root, FONTS, false) {
            let path = font_path(&file);
            // old bitmap fonts have no names in them
            let names = font_names(&path).map(|n| n.0).unwrap_or_else(|| vec![(title.split(" (").next().unwrap_or(&title).to_string(), title.clone())]);
            let mut in_file: Vec<String> = vec![];
            for (family, _) in names {
                let i = *at.entry(family.to_lowercase()).or_insert_with(|| {
                    v.push(Family { name: family.clone(), files: vec![], faces: 0 });
                    v.len() - 1
                });
                v[i].faces += 1;
                if !in_file.contains(&family) {
                    in_file.push(family);
                    v[i].files.push(FontFile { title: title.clone(), path: path.clone(), mine });
                }
            }
        }
    }
    v.sort_by_key(|f| f.name.to_lowercase());
    v
}
fn fonts_changed() {
    unsafe { SendMessageTimeoutW(0xffff, 0x1D /*WM_FONTCHANGE*/, 0, 0, 2, 1000, std::ptr::null_mut()) };
}
/// Install a font for this user, or (elevated) for everyone.
fn install_font(file: &str, everyone: bool) -> Result<(), String> {
    let (names, cff) = font_names(file).ok_or(tr!("it isn't a TrueType or OpenType font"))?;
    let title = format!("{} ({})", names.iter().map(|n| n.1.as_str()).collect::<Vec<_>>().join(" & "), if cff { "OpenType" } else { "TrueType" });
    let root = if everyone { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
    if reg_get_string(root, FONTS, &title).is_some_and(|f| path_exists(&font_path(&f))) {
        return Err(tr!("it is already installed").into());
    }
    let dir = fonts_dir(everyone);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (stem, ext) = split_ext(file_name(file));
    let ext = ext.trim_start_matches('.');
    let mut to = join_path(&dir, &format!("{stem}.{ext}"));
    let mut n = 2;
    while path_exists(&to) {
        to = join_path(&dir, &format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    std::fs::copy(file, &to).map_err(|e| e.to_string())?;
    if !reg_set_string(root, FONTS, &title, if everyone { file_name(&to) } else { &to }) {
        let _ = std::fs::remove_file(&to);
        return Err(tr!("Windows didn't let it be registered").into());
    }
    unsafe { AddFontResourceW(wz(&to).as_ptr()) };
    fonts_changed();
    Ok(())
}
/// Uninstall the font of a registry value. Fonts Windows protects stay.
fn remove_font(title: &str, everyone: bool) -> Result<(), String> {
    let root = if everyone { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
    let path = font_path(&reg_get_string(root, FONTS, title).ok_or(tr!("it isn't installed"))?);
    // a file registered where it was, outside the fonts folder, isn't ours to delete
    let ours = parent_path(&path).is_some_and(|d| same_path(&d, &fonts_dir(everyone)));
    unsafe {
        if ours && path_exists(&path) {
            let h = CreateFileW(wz(&path).as_ptr(), 0x10000 /*DELETE*/, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null_mut(), OPEN_EXISTING, 0, 0);
            if h == INVALID_HANDLE_VALUE {
                if GetLastError() == 5 /*access denied*/ {
                    return Err(tr!("it is part of Windows").into());
                }
            } else {
                CloseHandle(h);
            }
        }
        let p = wz(&path);
        for _ in 0..8 {
            if RemoveFontResourceW(p.as_ptr()) == 0 {
                break;
            }
        }
        if !reg_delete_value(root, FONTS, title) {
            AddFontResourceW(p.as_ptr());
            return Err(tr!("Windows didn't let it be removed").into());
        }
        if ours && DeleteFileW(p.as_ptr()) == 0 {
            // still in use: gone after a restart (needs an administrator; else the file stays, unused)
            MoveFileExW(p.as_ptr(), std::ptr::null(), 4 /*MOVEFILE_DELAY_UNTIL_REBOOT*/);
        }
    }
    fonts_changed();
    Ok(())
}

struct Fonts {
    hwnd: HWND,
    list: Load<Vec<Family>>,
    find: String,
    mine: bool,
}
const FAMILY: u32 = 10_000;
const FIND: u32 = 1;
const ONLY_MINE: u32 = 2;
impl Fonts {
    fn matches(&self, f: &Family) -> bool {
        (self.find.is_empty() || f.name.to_lowercase().contains(&self.find.to_lowercase())) && (!self.mine || f.files.iter().any(|x| x.mine))
    }
    fn install(&self, h: HWND, everyone: bool) {
        let files = pick_files(h, tr!("Choose fonts to install"), Some((tr!("Fonts"), "*.ttf;*.otf;*.ttc;*.otc")), true);
        if files.is_empty() {
            return;
        }
        self.list.again(h, move || {
            if everyone {
                let mut args = vec!["font-install"];
                args.extend(files.iter().map(|f| f.as_str()));
                if !run_elevated("personalization", &args) {
                    note(h, tr!("Some fonts weren't installed: they may be installed already, or not be fonts."));
                }
            } else {
                let bad: Vec<String> = files.iter().filter_map(|f| install_font(f, false).err().map(|e| format!("{}: {e}", file_name(f)))).collect();
                note(h, &bad.join("\n"));
            }
            families()
        });
    }
    fn draw_list(&self, p: &mut Pen) {
        let g = self.list.get();
        let Some(list) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        let n = list.iter().filter(|f| self.matches(f)).count();
        p.para(&tn!(n, "{0} font family", "{0} font families", n), p.t.dim);
        let h = p.s(72);
        for (i, f) in list.iter().enumerate().filter(|x| self.matches(x.1)) {
            let r = gfx::rcw(p.x, p.y, p.w, h);
            p.y += h;
            if r.bottom < p.clip.top || r.top > p.clip.bottom {
                continue;
            }
            let hot = Hot::Native(FAMILY + i as u32, false);
            p.card(&r, p.hover.as_ref() == Some(&hot));
            let info = format!("{}  \u{2022}  {} {}{}", f.name, f.faces, if f.faces == 1 { tr!("font face") } else { tr!("font faces") }, if f.files.iter().any(|x| x.mine) { tr!("  •  Installed for you") } else { "" });
            gfx::label(p.dc, &info, &gfx::rc(r.left + p.s(16), r.top + p.s(6), r.right - p.s(16), r.top + p.s(24)), p.t.dim, p.f.small);
            let font = gfx::mkfont(p.s(22), 400, &f.name);
            gfx::label(p.dc, tr!("The quick brown fox jumps over the lazy dog 0123"), &gfx::rc(r.left + p.s(16), r.top + p.s(26), r.right - p.s(16), r.bottom - p.s(4)), p.t.text, font);
            // it is still selected into the dc
            unsafe {
                SelectObject(p.dc, p.f.ui);
                DeleteObject(font);
            }
            p.hots.push((r, hot));
        }
    }
}
impl Sheet for Fonts {
    fn rows(&self) -> Vec<Row<'_>> {
        let mut v = vec![
            Row::button(tr!("Install fonts"), tr!("TrueType and OpenType files, for you only"), tr!("Browse and install"), |h| self.install(h, false)),
            Row::button(tr!("Install fonts for everyone"), tr!("All the users of this PC; asks for an administrator"), tr!("Browse"), |h| self.install(h, true)),
            Row::new(tr!("Get more fonts in Microsoft Store"), "", Kind::Nav(open("ms-windows-store://fonts"))),
        ];
        for (name, exe) in [(tr!("Adjust ClearType text"), "cttune.exe"), (tr!("Character map"), "charmap.exe")] {
            let f = expand_env(&format!("%WINDIR%\\System32\\{exe}"));
            if path_exists(&f) {
                v.push(Row::button(name, "", tr!("Open"), move |h| {
                    shell_exec_windows(h, &f, "", None, None);
                }));
            }
        }
        v.push(Row::section(tr!("Installed fonts")));
        v.push(Row::draw(|p| {
            let find = if self.find.is_empty() { tr!("All").to_string() } else { self.find.clone() };
            p.native_row(tr!("Search"), tr!("Part of the name of a font"), 0, Ctl::Edit(find), true, FIND);
            p.native_row(tr!("Only fonts installed for me"), "", 0, Ctl::Switch(self.mine), true, ONLY_MINE);
            self.draw_list(p);
        }));
        v
    }
    fn hit(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            FIND => {
                if let Some(s) = dialogs::prompt(hwnd, tr!("Fonts"), tr!("Part of the name of a font (empty for all)"), &self.find) {
                    self.find = s.trim().to_string();
                }
            }
            ONLY_MINE => self.mine = !self.mine,
            _ => {
                let (name, files) = {
                    let g = self.list.get();
                    let Some(f) = g.as_ref().and_then(|l| l.get(id.wrapping_sub(FAMILY) as usize)) else { return };
                    (f.name.clone(), f.files.iter().map(|x| (x.title.clone(), x.path.clone(), x.mine)).collect::<Vec<_>>())
                };
                match choose(hwnd, x, y, &[tr!("Open").to_string(), tr!("Copy name").into(), tr!("Uninstall").into()], None) {
                    Some(0) => {
                        if let Some(f) = files.first() {
                            shell_exec(self.hwnd, &f.1, "", None, None);
                        }
                    }
                    Some(1) => copy_text(hwnd, &name),
                    Some(2) => {
                        let mut titles: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
                        titles.dedup();
                        if !dialogs::confirm(hwnd, tr!("Uninstall font"), &tf!("Uninstall {0}? Apps and documents that use it will show another font.\n\n{1}", name, titles.join("\n"))) {
                            return;
                        }
                        self.list.again(hwnd, move || {
                            let bad: Vec<String> = files.iter().filter(|f| f.2).filter_map(|f| remove_font(&f.0, false).err().map(|e| format!("{}: {e}", f.0))).collect();
                            note(hwnd, &bad.join("\n"));
                            let mut args = vec!["font-remove"];
                            args.extend(files.iter().filter(|f| !f.2).map(|f| f.0.as_str()));
                            if args.len() > 1 && !run_elevated("personalization", &args) {
                                note(hwnd, &tf!("{0} can't be uninstalled: it is part of Windows, or you didn't allow the change.", name));
                            }
                            families()
                        });
                    }
                    _ => {}
                }
            }
        }
    }
}
fn copy_text(hwnd: HWND, s: &str) {
    let v = wz(s);
    unsafe {
        let h = GlobalAlloc(2 /*GMEM_MOVEABLE*/, v.len() * 2);
        let p = GlobalLock(h) as *mut u16;
        if p.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
        GlobalUnlock(h);
        if OpenClipboard(hwnd) != 0 {
            EmptyClipboard();
            SetClipboardData(13 /*CF_UNICODETEXT*/, h as _);
            CloseClipboard();
        }
    }
}
