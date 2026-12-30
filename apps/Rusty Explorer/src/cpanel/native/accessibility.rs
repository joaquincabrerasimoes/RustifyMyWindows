//! Accessibility. Each page is a list of rows made and read on a worker thread;
//! changes go to the same thread, in order, and then the page is read again.
use super::*;
use crate::gfx;
use core::ffi::c_void;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{channel, Sender};

#[repr(C)]
struct ChooseColor {
    size: u32,
    owner: HWND,
    inst: HANDLE,
    rgb: u32,
    custom: *mut u32,
    flags: u32,
    data: isize,
    hook: usize,
    template: *const u16,
}
#[repr(C)]
struct OpenFileName {
    size: u32,
    owner: HWND,
    inst: HANDLE,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    title_out: *mut u16,
    max_title: u32,
    dir: *const u16,
    title: *const u16,
    flags: u32,
    offset: u16,
    ext: u16,
    def_ext: *const u16,
    data: isize,
    hook: usize,
    template: *const u16,
    reserved: *mut c_void,
    reserved2: u32,
    flags_ex: u32,
}
#[repr(C)]
struct RawDevice {
    dev: HANDLE,
    ty: u32,
}
#[link(name = "comdlg32", kind = "raw-dylib")]
extern "system" {
    fn ChooseColorW(c: *mut ChooseColor) -> BOOL;
    fn GetOpenFileNameW(o: *mut OpenFileName) -> BOOL;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SetDoubleClickTime(ms: u32) -> BOOL;
    fn GetCaretBlinkTime() -> u32;
    fn SetCaretBlinkTime(ms: u32) -> BOOL;
    fn GetRawInputDeviceList(list: *mut RawDevice, n: *mut u32, size: u32) -> u32;
    fn GetRawInputDeviceInfoW(dev: HANDLE, cmd: u32, data: *mut c_void, size: *mut u32) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn OpenMutexW(access: u32, inherit: BOOL, name: *const u16) -> HANDLE;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoCreateGuid(g: *mut GUID) -> HRESULT;
}

const ACC: &str = r"Software\Microsoft\Accessibility";
const AT_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Accessibility";
const NAR: &str = r"Software\Microsoft\Narrator";
const ROAM: &str = r"Software\Microsoft\Narrator\NoRoam";
const HOME: &str = r"Software\Microsoft\Narrator\NarratorHome";
const MAG: &str = r"Software\Microsoft\ScreenMagnifier";
const FILTER: &str = r"Software\Microsoft\ColorFiltering";
const TINT: &str = r"Software\Microsoft\ScreenTint";
const INDICATOR: &str = r"Software\Microsoft\Accessibility\CursorIndicator";
const CPL: &str = r"Control Panel\Accessibility";
const CURSORS: &str = r"Control Panel\Cursors";
const THEMES: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes";
const CC: &str = r"Software\Microsoft\Windows\CurrentVersion\ClosedCaptioning";
const CAPABILITY: &str = "Accessibility.Braille~~~~0.0.1.0";

// ------------------------------------------------------------------ rows

type Job = Box<dyn FnOnce() + Send>;
type Get = fn() -> i64;
type Set = fn(i64);

/// Where a row's value is.
#[derive(Clone)]
enum Src {
    None,
    /// HKCU key, value (DWORD), default
    Dw(&'static str, &'static str, i64),
    /// HKCU key, value (text), its choices, default choice
    Txt(&'static str, &'static str, Vec<String>, i64),
    Fn(Get, Set),
    /// an assistive program: on while it runs
    At(&'static At),
    /// starts after sign-in (false) or before it (true)
    Auto(&'static str, bool),
    /// a part of the caption style (index in CAP)
    Cap(usize),
}
struct At {
    name: &'static str,
    exe: &'static str,
    mutex: &'static str,
    /// starts at sign-in for as long as it is on
    keep: bool,
}
static NARRATOR: At = At { name: "Narrator", exe: "Narrator.exe", mutex: "NarratorRunning", keep: false };
static MAGNIFIER: At = At { name: "magnifierpane", exe: "Magnify.exe", mutex: "MSScreenMagnifierAlreadyExistsMutex", keep: false };
static KEYBOARD: At = At { name: "osk", exe: "osk.exe", mutex: "OSKRunning", keep: false };
static CURSOR: At = At { name: "cursorindicator", exe: "EoaExperiences.exe", mutex: "CursorIndicatorRunning", keep: true };
static VOICE: At = At { name: "voiceaccess", exe: "VoiceAccess.exe", mutex: "voiceaccess", keep: false };
static CAPTIONS: At = At { name: "livecaptions", exe: "LiveCaptions.exe", mutex: "livecaptions", keep: false };

#[derive(Clone)]
enum Kind {
    Section,
    Para,
    Warn,
    Switch,
    Pick(Vec<(String, i64)>),
    /// lowest, highest, step
    Slide(i64, i64, i64),
    /// a button; what it returns runs on the worker
    Button(String, fn(HWND, i32, i32) -> Option<Job>),
    Nav(Hot),
    /// a list to pick from, each with some of its colours
    Radio(Vec<(String, i64, Vec<u32>)>),
    /// colours (name, value, color) and the custom color, picked in the color dialog
    Palette(Vec<(String, i64, u32)>, u32),
    TextPreview,
    CaptionPreview([u32; 9]),
    Bars,
    ContrastPreview([u32; 8]),
}
#[derive(Clone)]
struct Row {
    name: String,
    desc: String,
    level: i32,
    kind: Kind,
    src: Src,
    /// name of the row that must be on for this one
    needs: &'static str,
    after: Option<fn()>,
}
impl Row {
    fn new(name: &str, desc: &str, kind: Kind, src: Src) -> Row {
        Row { name: name.into(), desc: desc.into(), level: 0, kind, src, needs: "", after: None }
    }
    /// A sub-row, usable while row `needs` is on ("" = always).
    fn sub(mut self, needs: &'static str) -> Row {
        self.level = 1;
        self.needs = needs;
        self
    }
    fn after(mut self, f: fn()) -> Row {
        self.after = Some(f);
        self
    }
}
fn sec(s: &str) -> Row {
    Row::new(s, "", Kind::Section, Src::None)
}
fn para(s: &str) -> Row {
    Row::new(s, "", Kind::Para, Src::None)
}
fn sw(name: &str, desc: &str, src: Src) -> Row {
    Row::new(name, desc, Kind::Switch, src)
}
fn slide(name: &str, desc: &str, src: Src, lo: i64, hi: i64, step: i64) -> Row {
    Row::new(name, desc, Kind::Slide(lo, hi, step), src)
}
fn pick(name: &str, desc: &str, src: Src, opts: &[(&str, i64)]) -> Row {
    Row::new(name, desc, Kind::Pick(opts.iter().map(|o| (o.0.to_string(), o.1)).collect()), src)
}
fn words(name: &str, desc: &str, key: &'static str, value: &'static str, opts: &[(&str, &str)], def: i64) -> Row {
    let src = Src::Txt(key, value, opts.iter().map(|o| o.1.to_string()).collect(), def);
    Row::new(name, desc, Kind::Pick(opts.iter().enumerate().map(|(i, o)| (o.0.to_string(), i as i64)).collect()), src)
}
fn button(name: &str, desc: &str, text: &str, f: fn(HWND, i32, i32) -> Option<Job>) -> Row {
    Row::new(name, desc, Kind::Button(text.into(), f), Src::None)
}
fn nav(name: &str, desc: &str, key: &str) -> Row {
    Row::new(name, desc, Kind::Nav(go(key)), Src::None)
}
fn web(name: &str, uri: &str) -> Row {
    Row::new(name, "", Kind::Nav(open(uri)), Src::None)
}

impl Src {
    fn get(&self) -> i64 {
        match self {
            Src::None => 0,
            Src::Dw(k, v, def) => dword(k, v, *def),
            Src::Txt(k, v, all, def) => reg_get_string(HKEY_CURRENT_USER, k, v).and_then(|s| all.iter().position(|a| a.eq_ignore_ascii_case(&s))).map_or(*def, |i| i as i64),
            Src::Fn(get, _) => get(),
            Src::At(a) => running(a.mutex) as i64,
            Src::Auto(name, before) => auto_has(if *before { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER }, name) as i64,
            Src::Cap(i) => dword(CC, CAP[*i].0, 0),
        }
    }
    fn set(&self, v: i64) {
        match self {
            Src::None => {}
            Src::Dw(k, n, _) => put(k, n, v),
            Src::Txt(k, n, all, _) => {
                if let Some(s) = all.get(v as usize) {
                    reg_set_string(HKEY_CURRENT_USER, k, n, s);
                }
            }
            Src::Fn(_, set) => set(v),
            Src::At(a) => a.switch(v != 0),
            Src::Auto(name, false) => {
                auto_set(HKEY_CURRENT_USER, name, v != 0);
            }
            Src::Auto(name, true) => {
                if !run_elevated("accessibility", &["signin", name, if v != 0 { "1" } else { "0" }]) {
                    note(tr!("This wasn't changed: it needs administrator rights."));
                }
            }
            Src::Cap(i) => {
                put(CC, CAP[*i].0, v);
                if let Some(k) = own_caption_key() {
                    put(&k, CAP[*i].1, v);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ the page

struct View {
    rows: Vec<Row>,
    vals: Vec<i64>,
    note: String,
}
struct A11y {
    key: String,
    view: Arc<Mutex<Option<View>>>,
    tx: Sender<Job>,
}
/// Rows have ids this far apart; what is between is a choice of the row.
const STEP: u32 = 1000;
const CUSTOM: u32 = 999;
/// What went wrong with the last change, shown at the top.
static NOTE: Mutex<String> = Mutex::new(String::new());

fn note(s: &str) {
    if let Ok(mut n) = NOTE.lock() {
        *n = s.into();
    }
}
fn load(key: &str) -> View {
    let rows = rows(key);
    let vals = rows.iter().map(|r| r.src.get()).collect();
    View { rows, vals, note: NOTE.lock().map(|n| n.clone()).unwrap_or_default() }
}

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    if !KEYS.contains(&key) {
        return None;
    }
    note("");
    PENDING.store(0, Ordering::Relaxed);
    set_draft(None);
    let view = Arc::new(Mutex::new(None));
    let (tx, rx) = channel::<Job>();
    let (out, k) = (view.clone(), key.to_string());
    std::thread::spawn(move || {
        // multithreaded: it waits here without a message loop
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        loop {
            let v = load(&k);
            if let Ok(mut o) = out.lock() {
                *o = Some(v);
            }
            invalidate(hwnd);
            let Ok(job) = rx.recv() else { break };
            job();
            while let Ok(job) = rx.try_recv() {
                job();
            }
        }
    });
    Some(Box::new(A11y { key: key.into(), view, tx }))
}

impl A11y {
    fn send(&self, job: Job) {
        note("");
        let _ = self.tx.send(job);
    }
    /// Set a row's value: shown at once, done on the worker.
    fn put(&self, i: usize, v: i64) {
        let mut g = self.view.lock().unwrap_or_else(|e| e.into_inner());
        let Some(view) = g.as_mut() else { return };
        let Some(r) = view.rows.get(i).cloned() else { return };
        view.vals[i] = v;
        drop(g);
        self.send(Box::new(move || {
            r.src.set(v);
            if let Some(f) = r.after {
                f();
            }
        }));
    }
    fn row(&self, i: usize) -> Option<(Row, i64)> {
        let g = self.view.lock().unwrap_or_else(|e| e.into_inner());
        let v = g.as_ref()?;
        Some((v.rows.get(i)?.clone(), *v.vals.get(i)?))
    }
}

impl Native for A11y {
    fn draw(&self, p: &mut Pen) {
        let g = self.view.lock().unwrap_or_else(|e| e.into_inner());
        let Some(v) = g.as_ref() else {
            p.para(tr!("Loading..."), p.t.dim);
            return;
        };
        if !v.note.is_empty() {
            p.para(&v.note, p.t.danger);
        }
        for (i, r) in v.rows.iter().enumerate() {
            let on = r.needs.is_empty() || v.rows.iter().position(|x| x.name == r.needs).is_none_or(|n| v.vals[n] != 0);
            r.draw(p, i as u32 * STEP, v.vals[i], on);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let (i, k) = ((id / STEP) as usize, id % STEP);
        let Some((r, v)) = self.row(i) else { return };
        match &r.kind {
            Kind::Switch => self.put(i, (v == 0) as i64),
            Kind::Pick(o) => {
                let names: Vec<String> = o.iter().map(|o| o.0.clone()).collect();
                if let Some(n) = choose(hwnd, x, y, &names, o.iter().position(|o| o.1 == v)) {
                    self.put(i, o[n].1);
                }
            }
            Kind::Radio(o) => {
                if let Some(o) = o.get(k as usize).filter(|o| o.1 != v) {
                    self.put(i, o.1);
                }
            }
            Kind::Palette(_, custom) if k == CUSTOM => {
                if let Some(c) = pick_color(hwnd, *custom) {
                    self.put(i, custom_color(c));
                }
            }
            Kind::Palette(o, _) => {
                if let Some(o) = o.get(k as usize) {
                    self.put(i, o.1);
                }
            }
            Kind::Button(_, f) => {
                if let Some(job) = f(hwnd, x, y) {
                    self.send(job);
                }
            }
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, f: f64, _hwnd: HWND) {
        let i = (id / STEP) as usize;
        if let Some((Row { kind: Kind::Slide(lo, hi, step), .. }, _)) = self.row(i) {
            let v = lo + ((f * (hi - lo) as f64 / step as f64).round() as i64) * step;
            self.put(i, v.clamp(lo, hi));
        }
    }
    fn replaces(&self) -> bool {
        !self.key.is_empty()
    }
}

/// A palette's own color is told from its numbered choices by this bit.
const OWN: i64 = 1 << 32;
fn custom_color(c: u32) -> i64 {
    OWN | c as i64
}

impl Row {
    fn draw(&self, p: &mut Pen, id: u32, v: i64, on: bool) {
        let ctl = match &self.kind {
            Kind::Section => return p.section(&self.name),
            Kind::Para => return p.para(&self.name, p.t.dim),
            Kind::Warn => return p.para(&self.name, p.t.warn),
            Kind::Nav(h) => return p.nav_row(&self.name, &self.desc, self.level, h.clone()),
            Kind::Radio(o) => return radio(p, id, o, v, on),
            Kind::Palette(o, custom) => return palette(p, id, &self.name, o, *custom, v, on),
            Kind::TextPreview => return text_preview(p),
            Kind::CaptionPreview(c) => return caption_preview(p, c),
            Kind::Bars => return bars(p),
            Kind::ContrastPreview(c) => return contrast_preview(p, c),
            Kind::Switch => Ctl::Switch(v != 0),
            Kind::Pick(o) => Ctl::Combo(o.iter().find(|o| o.1 == v).map_or(tr!("Choose"), |o| &o.0).to_string()),
            Kind::Slide(lo, hi, _) => Ctl::Slider(v as f64, *lo as f64, *hi as f64),
            Kind::Button(t, _) => Ctl::Button(t.clone()),
        };
        p.native_row(&self.name, &self.desc, self.level, ctl, on, id);
    }
}

fn radio(p: &mut Pen, id: u32, opts: &[(String, i64, Vec<u32>)], v: i64, on: bool) {
    for (k, (name, val, colors)) in opts.iter().enumerate() {
        let hot = Hot::Native(id + k as u32, false);
        let r = gfx::rcw(p.x, p.y, p.w, p.s(44));
        p.card(&r, on && p.hover.as_ref() == Some(&hot));
        let (cy, d) = ((r.top + r.bottom) / 2, p.s(18));
        let c = gfx::rcw(r.left + p.s(16), cy - d / 2, d, d);
        if *val == v {
            gfx::round_fill(p.dc, &c, d / 2, if on { p.t.accent } else { p.t.dim });
            gfx::round_fill(p.dc, &gfx::inflate(&c, -p.s(5), -p.s(5)), p.s(4), p.t.accent_text);
        } else {
            gfx::round_frame(p.dc, &c, d / 2, p.t.dim);
        }
        let sw = p.s(24);
        let left = r.right - p.s(12) - sw * colors.len() as i32;
        for (n, col) in colors.iter().enumerate() {
            let b = gfx::rcw(left + sw * n as i32, cy - p.s(12), sw, p.s(24));
            gfx::fill(p.dc, &b, *col);
            gfx::frame(p.dc, &b, p.t.border);
        }
        gfx::label(p.dc, name, &gfx::rc(c.right + p.s(12), r.top, left - p.s(8), r.bottom), if on { p.t.text } else { p.t.dim }, p.f.ui);
        if on {
            p.hots.push((r, hot));
        }
        p.y = r.bottom;
    }
}

fn palette(p: &mut Pen, id: u32, title: &str, opts: &[(String, i64, u32)], custom: u32, v: i64, on: bool) {
    let (d, step) = (p.s(36), p.s(44));
    let per = ((p.w - p.s(32)) / step).max(1);
    // the last one is the custom color
    let n = opts.len() as i32 + 1;
    let lines = (n + per - 1) / per;
    let r = gfx::rcw(p.x, p.y, p.w, p.s(44) + lines * step);
    p.card(&r, false);
    let picked = opts.iter().find(|o| o.1 == v).map(|o| o.0.as_str()).unwrap_or(if v == 0 { "" } else { tr!("Custom") });
    let head = if picked.is_empty() { title.to_string() } else { format!("{title}: {picked}") };
    gfx::label(p.dc, &head, &gfx::rcw(r.left + p.s(16), r.top + p.s(4), p.w - p.s(32), p.s(28)), if on { p.t.text } else { p.t.dim }, p.f.ui);
    for k in 0..n {
        let b = gfx::rcw(r.left + p.s(16) + (k % per) * step, r.top + p.s(36) + (k / per) * step, d, d);
        let own = k as usize == opts.len();
        let (color, sel) = if own { (custom, !opts.iter().any(|o| o.1 == v) && v != 0) } else { (opts[k as usize].2, opts[k as usize].1 == v) };
        gfx::round_fill(p.dc, &b, p.s(6), color);
        gfx::round_frame(p.dc, &b, p.s(6), if sel { p.t.accent } else { p.t.border });
        if sel {
            gfx::round_frame(p.dc, &gfx::inflate(&b, p.s(3), p.s(3)), p.s(8), p.t.accent);
        }
        if own {
            gfx::glyph(p.dc, p.f.icon_sm, '\u{E70F}', &b, if bright(color) { 0 } else { 0xFFFFFF });
        }
        if on {
            p.hots.push((b, Hot::Native(id + if own { CUSTOM } else { k as u32 }, false)));
        }
    }
    p.y = r.bottom;
}

fn text_preview(p: &mut Pen) {
    let v = text_scale() as i32;
    let r = gfx::rcw(p.x, p.y, p.w, p.s(110));
    p.card(&r, false);
    let face = "Segoe UI";
    let (big, small) = (gfx::mkfont(p.s(16) * v / 100, 600, face), gfx::mkfont(p.s(12) * v / 100, 400, face));
    let half = r.top + gfx::height(&r) / 2;
    gfx::label(p.dc, tr!("Preview"), &gfx::rc(r.left + p.s(16), r.top, r.right - p.s(16), half), p.t.text, big);
    gfx::label(p.dc, tr!("This is how text will look."), &gfx::rc(r.left + p.s(16), half, r.right - p.s(16), r.bottom - p.s(8)), p.t.text, small);
    unsafe {
        DeleteObject(big as _);
        DeleteObject(small as _);
    }
    p.y = r.bottom;
}

/// The colors people with color blindness mix up, to judge a filter by.
fn bars(p: &mut Pen) {
    const C: [u32; 12] = [0x2A2ADC, 0x007FFF, 0x00D7FF, 0x32CD9A, 0x3C8C28, 0x9B9B00, 0xE6B400, 0xD26428, 0x8C2850, 0xB43CB4, 0xAA78FF, 0x3C5A8C];
    let w = p.w / C.len() as i32;
    for (i, c) in C.iter().enumerate() {
        gfx::fill(p.dc, &gfx::rcw(p.x + w * i as i32, p.y, w, p.s(48)), *c);
    }
    p.y += p.s(56);
}

fn caption_preview(p: &mut Pen, c: &[u32; 9]) {
    let [color, opacity, size, style, edge, bg, bg_opacity, win, win_opacity] = *c;
    let r = gfx::rcw(p.x, p.y, p.w, p.s(150));
    let scene = 0x8A6A4A;
    gfx::fill(p.dc, &r, scene);
    let col = |i: u32, def: u32| [def, 0xFFFFFF, 0, 0x0000FF, 0x00FF00, 0xFF0000, 0x00FFFF, 0xFF00FF, 0xFFFF00].get(i as usize).copied().unwrap_or(def);
    let alpha = |o: u32, def: u32| match if o == 0 { def } else { o } {
        1 => 1.0,
        2 => 0.75,
        3 => 0.25,
        _ => 0.0,
    };
    let face = match style {
        1 => tr!("Courier New"),
        2 => tr!("Times New Roman"),
        3 => "Consolas",
        5 => tr!("Comic Sans MS"),
        6 => "Segoe Script",
        _ => "Segoe UI",
    };
    let px = p.s(22) * [100, 50, 100, 150, 200].get(size as usize).copied().unwrap_or(100) / 100;
    let font = gfx::mkfont(px, 400, face);
    let s = if style == 7 { tr!("CAPTIONS LOOK LIKE THIS") } else { tr!("Captions look like this") };
    let (tw, th) = (gfx::measure(p.dc, font, s).min(p.w - p.s(40)), px * 3 / 2);
    let b = gfx::rcw(r.left + (p.w - tw) / 2 - p.s(6), r.bottom - th - p.s(24), tw + p.s(12), th);
    let behind = gfx::blend(col(win, 0), scene, alpha(win_opacity, 4));
    gfx::fill(p.dc, &gfx::inflate(&b, p.s(12), p.s(10)), behind);
    let back = gfx::blend(col(bg, 0), behind, alpha(bg_opacity, 2));
    gfx::fill(p.dc, &b, back);
    let fg = gfx::blend(col(color, 0xFFFFFF), back, alpha(opacity, 1));
    let shade = if bright(fg) { 0 } else { 0xFFFFFF };
    let around: &[(i32, i32)] = match edge {
        2 => &[(1, 1)],
        3 => &[(-1, -1)],
        4 => &[(-1, 0), (1, 0), (0, -1), (0, 1)],
        5 => &[(2, 2)],
        _ => &[],
    };
    let at = |dx: i32, dy: i32| gfx::rc(b.left + dx, b.top + dy, b.right + dx, b.bottom + dy);
    for (dx, dy) in around {
        gfx::text(p.dc, s, &at(*dx, *dy), shade, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
    gfx::text(p.dc, s, &at(0, 0), fg, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    unsafe { DeleteObject(font as _) };
    p.y = r.bottom;
}

// ------------------------------------------------------------------ registry, system parameters

fn dword(key: &str, value: &str, def: i64) -> i64 {
    reg_get_dword(HKEY_CURRENT_USER, key, value).map_or(def, |v| v as i64)
}
fn reg_put(key: &str, value: &str, ty: u32, data: &[u8]) {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(HKEY_CURRENT_USER, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) == 0 {
            RegSetValueExW(k, wz(value).as_ptr(), 0, ty, data.as_ptr(), data.len() as u32);
            RegCloseKey(k);
        }
    }
}
fn put(key: &str, value: &str, v: i64) {
    reg_put(key, value, REG_DWORD, &(v as u32).to_le_bytes());
}

fn spi(action: u32, param: u32, pv: usize) {
    unsafe { SystemParametersInfoW(action, param, pv as *mut c_void, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
}
/// A DWORD or BOOL parameter.
fn spi_dw(action: u32) -> i64 {
    let mut v = 0u32;
    unsafe { SystemParametersInfoW(action, 0, &mut v as *mut u32 as *mut c_void, 0) };
    v as i64
}
/// A structure of DWORDs that starts with its size.
fn spi_get<const N: usize>(action: u32) -> Option<[u32; N]> {
    let mut v = [0u32; N];
    v[0] = N as u32 * 4;
    (unsafe { SystemParametersInfoW(action, v[0], v.as_mut_ptr() as *mut c_void, 0) } != 0).then_some(v)
}
fn spi_set<const N: usize>(action: u32, mut v: [u32; N]) {
    v[0] = N as u32 * 4;
    spi(action, v[0], v.as_mut_ptr() as usize);
}
fn with(v: u32, bit: u32, on: bool) -> u32 {
    if on {
        v | bit
    } else {
        v & !bit
    }
}

const STICKY: u32 = 0x3A;
const TOGGLE: u32 = 0x34;
const FILTERKEYS: u32 = 0x32;
const MOUSEKEYS: u32 = 0x36;
fn flag<const N: usize>(action: u32, bit: u32) -> i64 {
    spi_get::<N>(action).is_some_and(|v| v[1] & bit != 0) as i64
}
/// The set action is always the get action + 1.
fn set_flag<const N: usize>(action: u32, bit: u32, on: bool) {
    if let Some(mut v) = spi_get::<N>(action) {
        // the high word only says which keys are down now
        v[1] = with(v[1] & 0xFFFF, bit, on);
        spi_set(action + 1, v);
    }
}
macro_rules! bit {
    ($n:literal, $a:expr, $b:expr) => {
        Src::Fn(|| flag::<$n>($a, $b), |v| set_flag::<$n>($a, $b, v != 0))
    };
}
/// Parameters whose new value goes in pvParam.
macro_rules! pv {
    ($get:literal) => {
        Src::Fn(|| spi_dw($get), |v| spi($get + 1, 0, v as usize))
    };
}
fn filter_field(i: usize) -> i64 {
    spi_get::<6>(FILTERKEYS).map_or(0, |v| v[i] as i64)
}
/// Fields: 2 wait, 3 delay, 4 repeat, 5 bounce. Windows takes bounce keys or the others, not both.
fn set_filter(changes: &[(usize, i64)]) {
    let Some(mut v) = spi_get::<6>(FILTERKEYS) else { return };
    for (i, n) in changes {
        v[*i] = *n as u32;
        if *n != 0 {
            if *i == 5 {
                v[2..5].fill(0);
            } else {
                v[5] = 0;
            }
        }
    }
    spi_set(FILTERKEYS + 1, v);
}
fn mouse_field(i: usize) -> i64 {
    spi_get::<7>(MOUSEKEYS).map_or(0, |v| v[i] as i64)
}
fn set_mouse_field(i: usize, n: i64) {
    if let Some(mut v) = spi_get::<7>(MOUSEKEYS) {
        v[i] = n as u32;
        spi_set(MOUSEKEYS + 1, v);
    }
}

#[repr(C)]
struct SoundSentry {
    size: u32,
    flags: u32,
    text: [u32; 3],
    graf: [u32; 3],
    effect: u32,
    msec: u32,
    dll: *const u16,
    ordinal: u32,
}
fn sentry(effect: Option<i64>) -> i64 {
    unsafe {
        let mut s: SoundSentry = std::mem::zeroed();
        s.size = std::mem::size_of::<SoundSentry>() as u32;
        if SystemParametersInfoW(0x40, s.size, &mut s as *mut _ as *mut c_void, 0) == 0 {
            return 0;
        }
        if let Some(e) = effect {
            s.flags = with(s.flags, 1, e != 0);
            s.effect = e as u32;
            spi(0x41, s.size, &mut s as *mut _ as usize);
        }
        if s.flags & 1 != 0 {
            s.effect as i64
        } else {
            0
        }
    }
}

#[repr(C)]
struct HighContrast {
    size: u32,
    flags: u32,
    scheme: *mut u16,
}
fn contrast(change: Option<(u32, bool)>) -> u32 {
    unsafe {
        let mut h: HighContrast = std::mem::zeroed();
        h.size = std::mem::size_of::<HighContrast>() as u32;
        if SystemParametersInfoW(0x42, h.size, &mut h as *mut _ as *mut c_void, 0) == 0 {
            return 0;
        }
        if let Some((bits, on)) = change {
            h.flags = with(h.flags, bits, on);
            spi(0x43, h.size, &mut h as *mut _ as usize);
        }
        h.flags
    }
}

fn set_sentry(v: i64) {
    sentry(Some(v));
}
fn set_contrast_flag(bit: u32, v: i64) {
    contrast(Some((bit, v != 0)));
}

// ------------------------------------------------------------------ assistive programs

fn sys32(exe: &str) -> String {
    expand_env(&format!(r"%SystemRoot%\System32\{exe}"))
}
fn have(exe: &str) -> bool {
    path_exists(&sys32(exe))
}
fn running(mutex: &str) -> bool {
    let h = unsafe { OpenMutexW(0x0010_0000 /*SYNCHRONIZE*/, 0, wz(mutex).as_ptr()) };
    if h != 0 {
        unsafe { CloseHandle(h) };
    }
    h != 0
}
fn nap(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}
/// Wait up to 4 seconds for something to be so.
fn until(f: impl Fn() -> bool) {
    for _ in 0..40 {
        if f() {
            return;
        }
        nap(100);
    }
}
impl At {
    fn switch(&self, on: bool) {
        if self.keep {
            auto_set(HKEY_CURRENT_USER, self.name, on);
        }
        if running(self.mutex) == on {
            return;
        }
        // run again with this, it ends the one that runs
        shell_exec_windows(0, &sys32(self.exe), if on { "" } else { "/hardwarebuttonlaunch" }, None, None);
        until(|| running(self.mutex) == on);
    }
}
fn auto_list(root: HKEY) -> Vec<String> {
    let s = reg_get_string(root, AT_KEY, "Configuration").unwrap_or_default();
    s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}
fn auto_has(root: HKEY, name: &str) -> bool {
    auto_list(root).iter().any(|x| x.eq_ignore_ascii_case(name))
}
fn auto_set(root: HKEY, name: &str, on: bool) -> bool {
    let mut l = auto_list(root);
    l.retain(|x| !x.eq_ignore_ascii_case(name));
    if on {
        l.push(name.into());
    }
    reg_set_string(root, AT_KEY, "Configuration", &l.join(","))
}

fn speech_exe() -> String {
    expand_env(r"%SystemRoot%\Speech\Common\sapisvr.exe")
}
fn set_speech(v: i64) {
    shell_exec_windows(0, &speech_exe(), if v != 0 { "-SpeechUX" } else { "-Shutdown" }, None, None);
    until(|| running("speechreco") == (v != 0));
}

/// The part that needs administrator rights.
pub fn elevated(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match a[..] {
        ["signin", name, on] if [NARRATOR.name, MAGNIFIER.name, VOICE.name].contains(&name) => !auto_set(HKEY_LOCAL_MACHINE, name, on == "1") as i32,
        ["braille"] => {
            use std::os::windows::process::CommandExt;
            let cap = format!("/CapabilityName:{CAPABILITY}");
            let r = std::process::Command::new(sys32("dism.exe")).args(["/Online", "/Add-Capability", &cap, "/NoRestart", "/Quiet"]).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).status();
            // 3010: done, after a restart
            !r.is_ok_and(|s| matches!(s.code(), Some(0 | 3010))) as i32
        }
        _ => 2,
    }
}

/// Windows.UI.ViewManagement.Core.UISettingsController: tells the running apps too.
fn ui_controller() -> Option<Com> {
    use crate::quick::winrt::{await_obj, factory, get_obj, iid};
    let f = factory("Windows.UI.ViewManagement.Core.UISettingsController", &iid("eb3c68cc-c220-578c-8119-7db324ed26a6"))?;
    let c = await_obj(get_obj(&f, 6), 3000)?;
    unsafe { c.query(&iid("78a51ac4-15c0-5a1b-a75b-acbf9cb8bb9e")) }
}

// ------------------------------------------------------------------ text size, visual effects

/// The text size chosen but not applied yet (0 = none).
static PENDING: AtomicI64 = AtomicI64::new(0);
/// The one in use, for the preview, which is drawn on every paint.
static IN_USE: AtomicI64 = AtomicI64::new(100);

fn text_scale() -> i64 {
    match PENDING.load(Ordering::Relaxed) {
        0 => IN_USE.load(Ordering::Relaxed),
        v => v,
    }
}
fn read_scale() -> i64 {
    IN_USE.store(dword(ACC, "TextScaleFactor", 100).clamp(100, 225), Ordering::Relaxed);
    text_scale()
}
fn apply_scale(_: HWND, _: i32, _: i32) -> Option<Job> {
    let v = text_scale();
    Some(Box::new(move || {
        if let Some(c) = ui_controller() {
            let f: unsafe extern "system" fn(*mut c_void, f64) -> HRESULT = unsafe { c.f(10) };
            unsafe { f(c.0, v as f64 / 100.0) };
        }
        put(ACC, "TextScaleFactor", v);
        PENDING.store(0, Ordering::Relaxed);
        announce(tr!("Accessibility"));
    }))
}
fn set_scrollbars(v: i64) {
    if let Some(c) = ui_controller() {
        let f: unsafe extern "system" fn(*mut c_void, u8) -> HRESULT = unsafe { c.f(8) };
        unsafe { f(c.0, (v == 0) as u8) };
    }
    put(CPL, "DynamicScrollbars", (v == 0) as i64);
    announce(tr!("Accessibility"));
}

// ------------------------------------------------------------------ mouse pointer

/// Order of the files in a scheme of the registry.
const POINTERS: [(&str, &str); 17] = [
    ("Arrow", "Normal select"),
    ("Help", "Help select"),
    ("AppStarting", "Working in background"),
    ("Wait", "Busy"),
    ("Crosshair", "Precision select"),
    ("IBeam", "Text select"),
    ("NWPen", "Handwriting"),
    ("No", "Unavailable"),
    ("SizeNS", "Vertical resize"),
    ("SizeWE", "Horizontal resize"),
    ("SizeNWSE", "Diagonal resize 1"),
    ("SizeNESW", "Diagonal resize 2"),
    ("SizeAll", "Move"),
    ("UpArrow", "Alternate select"),
    ("Hand", "Link select"),
    ("Pin", "Location select"),
    ("Person", "Person select"),
];
fn bright(c: u32) -> bool {
    (c & 255) * 299 + (c >> 8 & 255) * 587 + (c >> 16 & 255) * 114 > 128_000
}
fn scheme(name: &str) -> Vec<String> {
    let s = reg_get_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Control Panel\Cursors\Schemes", name).unwrap_or_default();
    s.split(',').map(|f| expand_env(f.trim().trim_matches('"'))).collect()
}
fn reload_cursors() {
    spi(0x57, 0, 0);
}
fn use_scheme(name: &str, files: &[String]) {
    for (i, (value, _)) in POINTERS.iter().enumerate() {
        reg_set_string(HKEY_CURRENT_USER, CURSORS, value, files.get(i).map_or("", |f| f));
    }
    reg_set_string(HKEY_CURRENT_USER, CURSORS, "", name);
    put(CURSORS, tr!("Scheme Source"), 2);
    reload_cursors();
}
/// CursorType: 0 to 2 white, black, inverted; 3 to 5 the same at another size; 6 a color.
fn pointer_style() -> i64 {
    match dword(ACC, "CursorType", 0) {
        t @ 0..=5 => t % 3,
        _ => 6,
    }
}
fn pointer_size() -> i64 {
    dword(ACC, "CursorSize", 1).clamp(1, 15)
}
fn set_pointer_style(v: i64) {
    if v == 6 {
        return set_pointer_color(custom_color(dword(ACC, "CursorColor", 0xFF00BF) as u32));
    }
    let name = [tr!("Windows Aero"), tr!("Windows Black"), tr!("Windows Inverted")][(v % 3) as usize];
    let files = scheme(name);
    if files.len() < 15 {
        return note(tr!("This Windows doesn't have these pointers."));
    }
    use_scheme(if v == 0 { "Windows Default" } else { name }, &files);
    put(ACC, "CursorType", v % 3 + if pointer_size() > 1 { 3 } else { 0 });
}
fn pointer_color() -> i64 {
    if pointer_style() == 6 {
        custom_color(dword(ACC, "CursorColor", 0xFF00BF) as u32)
    } else {
        0
    }
}
/// Copies of the white pointers in this color, kept where Windows keeps its own.
fn set_pointer_color(v: i64) {
    let color = v as u32 & 0xFFFFFF;
    let dir = expand_env(r"%LOCALAPPDATA%\Microsoft\Windows\Cursors");
    let mut files = scheme("Windows Aero");
    if files.len() < 15 || std::fs::create_dir_all(&dir).is_err() {
        return note(tr!("The pointers couldn't be made."));
    }
    for (i, f) in files.iter_mut().enumerate().take(POINTERS.len()) {
        let own = match POINTERS[i].0 {
            "IBeam" => Some(draw_pointer(true, color)),
            "Crosshair" => Some(draw_pointer(false, color)),
            _ => std::fs::read(&*f).ok().map(|mut b| {
                recolor(&mut b, color);
                b
            }),
        };
        let ext = if f.to_ascii_lowercase().ends_with(".ani") { "ani" } else { "cur" };
        let to = format!(r"{dir}\{}_eoa.{ext}", POINTERS[i].0.to_ascii_lowercase());
        if own.is_some_and(|b| std::fs::write(&to, b).is_ok()) {
            *f = to;
        }
    }
    use_scheme("", &files);
    put(ACC, "CursorColor", color as i64);
    put(ACC, "CursorType", 6);
}
fn set_pointer_size(v: i64) {
    let t = dword(ACC, "CursorType", 0);
    let px = 32 + (v - 1) * 16;
    put(ACC, "CursorSize", v);
    put(CURSORS, "CursorBaseSize", px);
    if t < 6 {
        put(ACC, "CursorType", t % 3 + if v > 1 { 3 } else { 0 });
    }
    // not in the headers; it is what Windows' Settings calls
    unsafe { SystemParametersInfoW(0x2029, 0, px as usize as *mut c_void, SPIF_UPDATEINIFILE) };
}
/// Paint the white of a .cur or .ani in a color, and its outline in what shows on it.
fn recolor(b: &mut [u8], color: u32) {
    if b.starts_with(b"RIFF") {
        let mut i = 12;
        while i + 14 < b.len() {
            if b[i..].starts_with(b"icon") && b[i + 8..i + 12] == [0, 0, 2, 0] {
                let n = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
                let end = i.saturating_add(8).saturating_add(n).min(b.len());
                recolor_images(&mut b[i + 8..end], color);
                i = end;
            } else {
                i += 1;
            }
        }
    } else {
        recolor_images(b, color);
    }
}
fn recolor_images(b: &mut [u8], color: u32) {
    let rd = |b: &[u8], at: usize| b.get(at..at + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let edge = if bright(color) { 0 } else { 0xFFFFFF };
    for e in 0..(rd(b, 4) & 0xFFFF) as usize {
        let at = rd(b, 6 + e * 16 + 12) as usize;
        // an uncompressed 32-bit picture, twice as high for its mask
        if at == 0 || at + 40 > b.len() || rd(b, at) != 40 || rd(b, at + 12) >> 16 != 32 {
            continue;
        }
        let n = rd(b, at + 4) as usize * (rd(b, at + 8) as usize / 2);
        for px in b[at + 40..].chunks_exact_mut(4).take(n) {
            if px[3] == 0 {
                continue;
            }
            let light = (px[0] as u32 + px[1] as u32 + px[2] as u32) as f32 / 765.0;
            let c = gfx::blend(color, edge, light);
            px[..3].copy_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
        }
    }
}
/// The text pointer or the cross, which Windows only has as black and white pictures.
fn draw_pointer(beam: bool, color: u32) -> Vec<u8> {
    const SIZES: [usize; 5] = [32, 48, 64, 96, 128];
    let edge = if bright(color) { 0 } else { 0xFFFFFF };
    // on a 32 x 32 grid, `o` wider all around
    let inside = |x: f32, y: f32, o: f32| {
        let (dx, dy) = ((x - 16.0).abs(), (y - 16.0).abs());
        if beam {
            (dx < 1.0 + o && dy < 10.0 + o) || (dx < 4.0 + o && (dy - 9.0).abs() < 1.0 + o)
        } else {
            (dx < 1.0 + o && dy < 11.0 + o) || (dy < 1.0 + o && dx < 11.0 + o)
        }
    };
    let (mut head, mut body) = (vec![0, 0, 2, 0, SIZES.len() as u8, 0], Vec::new());
    for s in SIZES {
        let at = 6 + SIZES.len() * 16 + body.len();
        let mask = s.div_ceil(32) * 4 * s;
        head.extend([s as u8, s as u8, 0, 0, (s / 2) as u8, 0, (s / 2) as u8, 0]);
        head.extend((40 + (s * s * 4 + mask) as u32).to_le_bytes());
        head.extend((at as u32).to_le_bytes());
        for v in [40, s as u32, s as u32 * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            body.extend(v.to_le_bytes());
        }
        for y in 0..s {
            for x in 0..s {
                let (fx, fy) = ((x as f32 + 0.5) * 32.0 / s as f32, (y as f32 + 0.5) * 32.0 / s as f32);
                let c = if inside(fx, fy, 0.0) { Some(color) } else { inside(fx, fy, 1.0).then_some(edge) };
                body.extend(c.map_or([0; 4], |c| [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]));
            }
        }
        body.extend(std::iter::repeat_n(0u8, mask));
    }
    head.extend(body);
    head
}
fn pick_color(hwnd: HWND, now: u32) -> Option<u32> {
    static MINE: Mutex<[u32; 16]> = Mutex::new([0xFFFFFF; 16]);
    let mut mine = MINE.lock().map(|m| *m).unwrap_or([0xFFFFFF; 16]);
    unsafe {
        let mut c: ChooseColor = std::mem::zeroed();
        c.size = std::mem::size_of::<ChooseColor>() as u32;
        c.owner = hwnd;
        c.rgb = now & 0xFFFFFF;
        c.custom = mine.as_mut_ptr();
        c.flags = 1 | 2; // CC_RGBINIT | CC_FULLOPEN
        let ok = ChooseColorW(&mut c) != 0;
        if let Ok(mut m) = MINE.lock() {
            *m = mine;
        }
        ok.then_some(c.rgb)
    }
}
fn pick_pointer(hwnd: HWND, x: i32, y: i32) -> Option<Job> {
    let names: Vec<String> = POINTERS.iter().map(|p| p.1.to_string()).collect();
    let value = POINTERS[choose(hwnd, x, y, &names, None)?].0;
    let filter: Vec<u16> = "Cursors (*.ani, *.cur)\0*.ani;*.cur\0All files\0*.*\0\0".encode_utf16().collect();
    let (dir, title) = (wz(&expand_env(r"%SystemRoot%\Cursors")), wz(tr!("Choose a pointer")));
    let mut file = [0u16; 1024];
    unsafe {
        let mut o: OpenFileName = std::mem::zeroed();
        o.size = std::mem::size_of::<OpenFileName>() as u32;
        o.owner = hwnd;
        o.filter = filter.as_ptr();
        o.filter_index = 1;
        o.file = file.as_mut_ptr();
        o.max_file = file.len() as u32;
        o.dir = dir.as_ptr();
        o.title = title.as_ptr();
        o.flags = 0x1000 | 0x0800 | 8 | 4; // must exist, keep the current folder, no read-only box
        if GetOpenFileNameW(&mut o) == 0 {
            return None;
        }
    }
    let path = from_wz(&file);
    Some(Box::new(move || {
        reg_set_string(HKEY_CURRENT_USER, CURSORS, value, &path);
        reload_cursors();
    }))
}
fn reset_pointers(hwnd: HWND, _: i32, _: i32) -> Option<Job> {
    crate::dialogs::confirm(hwnd, tr!("Mouse pointer"), tr!("Go back to Windows' own white pointers at their normal size? The pointers you chose are replaced.")).then(|| {
        Box::new(|| {
            set_pointer_size(1);
            set_pointer_style(0);
        }) as Job
    })
}

// ------------------------------------------------------------------ color filters, screen tint

/// Have Windows apply what the registry says.
fn start_at(key: &str, name: &str, on: bool) {
    // leftovers of a transfer from the sign-in screen, read before the real values
    reg_delete_tree(HKEY_CURRENT_USER, &format!(r"{AT_KEY}\ATConfig\{key}"));
    auto_set(HKEY_CURRENT_USER, key, on);
    shell_exec_windows(0, &sys32("AtBroker.exe"), &format!("/start {name}"), None, None);
}
fn apply_filter() {
    let on = dword(FILTER, "Active", 0) != 0;
    if on && dword(TINT, "Active", 0) != 0 {
        put(TINT, "Active", 0);
        start_at("screentint", "ScreenTint", false);
    }
    start_at("colorfiltering", "ColorFiltering", on);
}
fn apply_tint() {
    let on = dword(TINT, "Active", 0) != 0;
    if on && dword(FILTER, "Active", 0) != 0 {
        put(FILTER, "Active", 0);
        start_at("colorfiltering", "ColorFiltering", false);
    }
    start_at("screentint", "ScreenTint", on);
}
fn reset_filter(_: HWND, _: i32, _: i32) -> Option<Job> {
    Some(Box::new(|| {
        put(FILTER, "Intensity", 100);
        put(FILTER, "Gain", 70);
        apply_filter();
    }))
}
fn tint() -> i64 {
    match dword(TINT, "TintType", 1) {
        7 => custom_color(dword(TINT, "CustomTintColor", 0xA1CFF2) as u32),
        t => t.max(1),
    }
}
fn set_tint(v: i64) {
    if v & OWN != 0 {
        put(TINT, "CustomTintColor", v & 0xFFFFFF);
        put(TINT, "TintType", 7);
    } else {
        put(TINT, "TintType", v);
    }
}

// ------------------------------------------------------------------ contrast themes

const PARTS: [(&str, &[&str]); 8] = [
    ("Background", &["Window", "Background", "ActiveTitle", "Menu", "MenuBar", "Scrollbar", "InfoWindow", "AppWorkspace"]),
    ("Text", &["WindowText", "TitleText", "MenuText", "InfoText", "WindowFrame"]),
    ("Hyperlink", &["HotTrackingColor"]),
    ("Inactive text", &["GrayText"]),
    ("Selected text", &["HilightText"]),
    ("Selected text background", &["Hilight"]),
    ("Button text", &["ButtonText"]),
    ("Button background", &["ButtonFace"]),
];
fn read_text(path: &str) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    Some(if b.starts_with(&[0xFF, 0xFE]) { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(&b).into_owned() })
}
fn ini<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim())
}
fn theme_color(text: &str, key: &str) -> u32 {
    let v: Vec<u32> = ini(text, key).unwrap_or("").split_whitespace().filter_map(|n| n.parse().ok()).collect();
    match v[..] {
        [r, g, b] => (r & 255) | (g & 255) << 8 | (b & 255) << 16,
        _ => 0,
    }
}
fn themes_dir() -> String {
    expand_env(r"%LOCALAPPDATA%\Microsoft\Windows\Themes")
}
/// (name, file, text): Windows' four, then the user's own.
fn contrast_themes() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (name, file) in [(tr!("Aquatic"), "hcblack"), (tr!("Desert"), "hcwhite"), (tr!("Dusk"), "hc1"), (tr!("Night sky"), "hc2")] {
        let path = expand_env(&format!(r"%SystemRoot%\Resources\Ease of Access Themes\{file}.theme"));
        if let Some(t) = read_text(&path) {
            out.push((name.to_string(), path, t));
        }
    }
    let mut own = Vec::new();
    for e in std::fs::read_dir(themes_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // Custom.theme is Windows' copy of the theme in use
        let Some(stem) = name.strip_suffix(".theme").filter(|s| !s.eq_ignore_ascii_case("Custom")) else { continue };
        let path = e.path().display().to_string();
        let Some(t) = read_text(&path) else { continue };
        if ini(&t, "HighContrast").is_some_and(|v| v != "0") {
            own.push((stem.to_string(), path, t));
        }
    }
    own.sort();
    out.extend(own);
    out
}
fn contrast_now() -> i64 {
    if contrast(None) & 1 == 0 {
        return 0;
    }
    let last = expand_env(&reg_get_string(HKEY_CURRENT_USER, THEMES, "LastHighContrastTheme").unwrap_or_default());
    contrast_themes().iter().position(|t| t.1.eq_ignore_ascii_case(&last)).map_or(-1, |i| i as i64 + 1)
}
fn set_contrast(v: i64) {
    let file = contrast_themes().into_iter().nth(v.max(1) as usize - 1).map(|t| t.1);
    if v != 0 && file.is_none() {
        return;
    }
    if contrast(None) & 1 != 0 {
        contrast(Some((1, false)));
        until(|| contrast(None) & 1 == 0);
        if v != 0 {
            // let the old theme come back before the next change
            nap(1500);
        }
    }
    if let Some(f) = file.filter(|_| v != 0) {
        let b: Vec<u8> = wz(&f).iter().flat_map(|c| c.to_le_bytes()).collect();
        reg_put(THEMES, "LastHighContrastTheme", 2 /*REG_EXPAND_SZ*/, &b);
        contrast(Some((1, true)));
        until(|| contrast(None) & 1 != 0);
    }
}
/// The contrast theme being edited on the page.
#[derive(Clone)]
struct Draft {
    name: String,
    /// Its file; None for one that is still to be saved (made from one of Windows').
    file: Option<String>,
    text: String,
    colors: [u32; 8],
}
static DRAFT: Mutex<Option<Draft>> = Mutex::new(None);
fn draft() -> Option<Draft> {
    DRAFT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
fn set_draft(d: Option<Draft>) -> Option<Job> {
    *DRAFT.lock().unwrap_or_else(|e| e.into_inner()) = d;
    // the page is read again after a job
    Some(Box::new(|| {}))
}
fn own_theme(file: &str) -> bool {
    file.to_lowercase().starts_with(&themes_dir().to_lowercase())
}
fn edit_contrast(hwnd: HWND, x: i32, y: i32) -> Option<Job> {
    let all = contrast_themes();
    let names: Vec<String> = all.iter().map(|t| if own_theme(&t.1) { t.0.clone() } else { tf!("New, from {0}", t.0) }).collect();
    let (name, file, text) = all.get(choose(hwnd, x, y, &names, None)?)?.clone();
    let colors = PARTS.map(|p| theme_color(&text, p.1[0]));
    let own = own_theme(&file);
    set_draft(Some(Draft { name: if own { name } else { format!("My {name}") }, file: own.then_some(file), text, colors }))
}
fn edit_part<const I: usize>(hwnd: HWND, _x: i32, _y: i32) -> Option<Job> {
    let mut d = draft()?;
    d.colors[I] = pick_color(hwnd, d.colors[I])?;
    set_draft(Some(d))
}
const EDIT_PART: [fn(HWND, i32, i32) -> Option<Job>; 8] = [edit_part::<0>, edit_part::<1>, edit_part::<2>, edit_part::<3>, edit_part::<4>, edit_part::<5>, edit_part::<6>, edit_part::<7>];
/// The theme file with its colors and name changed.
fn with_colors(text: &str, name: &str, colors: &[u32; 8]) -> String {
    let mut out = String::new();
    for l in text.lines() {
        let key = l.split('=').next().unwrap_or("").trim();
        let part = PARTS.iter().position(|p| p.1.iter().any(|k| k.eq_ignore_ascii_case(key)));
        match part.filter(|_| l.contains('=')) {
            Some(i) => out += &format!("{key}={} {} {}\r\n", colors[i] & 255, colors[i] >> 8 & 255, colors[i] >> 16 & 255),
            None if key.eq_ignore_ascii_case("DisplayName") => out += &format!("DisplayName={name}\r\n"),
            None => out += &format!("{l}\r\n"),
        }
    }
    out
}
/// Ask for a name and a file for it.
fn name_contrast(hwnd: HWND, start: &str) -> Option<(String, String)> {
    let mut start = start.to_string();
    loop {
        let new = crate::dialogs::prompt(hwnd, tr!("Contrast theme"), tr!("Name of the theme:"), &start)?;
        let new: String = new.trim().chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).collect();
        let path = format!(r"{}\{new}.theme", themes_dir());
        if new.is_empty() || new.eq_ignore_ascii_case("Custom") {
            crate::dialogs::error(hwnd, tr!("Choose another name for the theme."));
        } else if path_exists(&path) {
            crate::dialogs::error(hwnd, tr!("There is already a theme with that name."));
        } else {
            return Some((new, path));
        }
        start = new;
    }
}
fn save_draft(d: Draft, name: String, file: String, apply: bool) -> Option<Job> {
    Some(Box::new(move || {
        let b: Vec<u8> = std::iter::once(0xFEFF).chain(with_colors(&d.text, &name, &d.colors).encode_utf16()).flat_map(|c| c.to_le_bytes()).collect();
        let _ = std::fs::create_dir_all(themes_dir());
        if std::fs::write(&file, b).is_err() {
            note(tr!("The theme couldn't be saved."));
            return;
        }
        let was = contrast_now();
        set_draft(None);
        let at = contrast_themes().iter().position(|t| t.1.eq_ignore_ascii_case(&file)).map_or(0, |i| i as i64 + 1);
        // the one in use is put on again to show its new colors
        if at > 0 && (apply || was == at) {
            set_contrast(at);
        }
    }))
}
fn save_contrast(hwnd: HWND, apply: bool) -> Option<Job> {
    let d = draft()?;
    let (name, file) = match d.file.clone() {
        Some(f) => (d.name.clone(), f),
        None => name_contrast(hwnd, &d.name)?,
    };
    save_draft(d, name, file, apply)
}
fn save_contrast_as(hwnd: HWND, _x: i32, _y: i32) -> Option<Job> {
    let d = draft()?;
    let (name, file) = name_contrast(hwnd, &format!("{} 2", d.name))?;
    save_draft(d, name, file, false)
}
fn delete_contrast(hwnd: HWND, _x: i32, _y: i32) -> Option<Job> {
    let d = draft()?;
    let file = d.file?;
    if !crate::dialogs::confirm(hwnd, tr!("Delete contrast theme"), &tf!("Delete the contrast theme \"{0}\"?", d.name)) {
        return None;
    }
    Some(Box::new(move || {
        let now = contrast_now();
        if now > 0 && contrast_themes().get(now as usize - 1).is_some_and(|t| t.1.eq_ignore_ascii_case(&file)) {
            set_contrast(0);
        }
        if std::fs::remove_file(&file).is_err() {
            note(tr!("The theme couldn't be deleted."));
        }
        set_draft(None);
    }))
}
fn draft_rows(d: &Draft) -> Vec<Row> {
    let mut v = vec![sec(&if d.file.is_some() { tf!("Edit {0}", d.name) } else { tr!("New contrast theme").into() }), Row::new("", "", Kind::ContrastPreview(d.colors), Src::None)];
    for (i, (p, c)) in PARTS.iter().zip(d.colors).enumerate() {
        v.push(button(p.0, &format!("#{:02X}{:02X}{:02X}", c & 255, c >> 8 & 255, c >> 16 & 255), tr!("Change"), EDIT_PART[i]));
    }
    v.push(button(tr!("Save and apply"), tr!("The screen may go dark for a moment"), tr!("Apply"), |h, _, _| save_contrast(h, true)));
    v.push(button(tr!("Save"), "", tr!("Save"), |h, _, _| save_contrast(h, false)));
    if d.file.is_some() {
        v.push(button(tr!("Save as another theme"), "", tr!("Save as"), save_contrast_as));
        v.push(button(tr!("Delete this theme"), "", tr!("Delete"), delete_contrast));
    }
    v.push(button(tr!("Leave without saving"), "", tr!("Cancel"), |_, _, _| set_draft(None)));
    v
}
/// Text, a link and the rest in the colors of a contrast theme.
fn contrast_preview(p: &mut Pen, c: &[u32; 8]) {
    let r = gfx::rcw(p.x, p.y, p.w, p.s(96));
    gfx::fill(p.dc, &r, c[0]);
    gfx::frame(p.dc, &r, c[1]);
    let (w, h) = (p.w / 3, p.s(48));
    for (i, (name, text, back)) in [(tr!("Text"), c[1], c[0]), (tr!("Hyperlink"), c[2], c[0]), (tr!("Inactive text"), c[3], c[0]), (tr!("Selected text"), c[4], c[5]), (tr!("Button"), c[6], c[7])].into_iter().enumerate() {
        let cell = gfx::rcw(r.left + (i as i32 % 3) * w, r.top + (i as i32 / 3) * h, w, h);
        let b = gfx::rc(cell.left + p.s(12), cell.top + p.s(9), cell.right - p.s(12), cell.bottom - p.s(9));
        gfx::fill(p.dc, &b, back);
        if i == 4 {
            gfx::frame(p.dc, &b, text);
        }
        gfx::label(p.dc, name, &gfx::rc(b.left + p.s(8), b.top, b.right, b.bottom), text, p.f.ui);
    }
    p.y = r.bottom + p.s(10);
}

// ------------------------------------------------------------------ captions

/// The style in use, and the names of the same things in a saved style.
const CAP: [(&str, &str); 9] = [
    ("CaptionColor", "CaptionColor"),
    ("CaptionOpacity", "CaptionTransparency"),
    ("CaptionSize", "CaptionSize"),
    ("CaptionFontStyle", "CaptionStyle"),
    ("CaptionEdgeEffect", "CaptionEffects"),
    ("BackgroundColor", "BackgroundColor"),
    ("BackgroundOpacity", "BackgroundTransparency"),
    ("RegionColor", "WindowColor"),
    ("RegionOpacity", "WindowTransparency"),
];
const DEFAULT_STYLE: &str = "{642F4BD2-475F-4802-9B13-95261896CB1C}";
/// (name, id, is the user's own)
fn caption_styles() -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for (name, id) in [(tr!("White on black"), DEFAULT_STYLE), (tr!("Small caps"), "{BA209C4E-1A6C-49A2-8AE2-A02476F598BF}"), (tr!("Large text"), "{C9FC6A2C-D04B-41BB-BC5A-B764515C29FD}"), (tr!("Yellow on blue"), "{DF834234-A0EF-4E2A-BB87-C40E5D1CFC8C}")] {
        if reg_get_dword(HKEY_LOCAL_MACHINE, &format!(r"{CC}\Theme\{id}"), "CaptionColor").is_some() {
            out.push((name.to_string(), id.to_string(), false));
        }
    }
    if let Some(k) = crate::cpanel::sysdata::Key::open(HKEY_CURRENT_USER, &format!(r"{CC}\Theme"), 0) {
        for (id, _) in k.subkeys() {
            let name = reg_get_string(HKEY_CURRENT_USER, &format!(r"{CC}\Theme\{id}"), "ThemeName");
            out.push((name.filter(|n| !n.is_empty()).unwrap_or_else(|| tr!("Custom").into()), id, true));
        }
    }
    out
}
fn caption_id() -> String {
    reg_get_string(HKEY_CURRENT_USER, CC, "CurrentSelectedTheme").unwrap_or_else(|| DEFAULT_STYLE.into())
}
fn own_caption_key() -> Option<String> {
    let id = caption_id();
    caption_styles().into_iter().find(|s| s.2 && s.1.eq_ignore_ascii_case(&id)).map(|s| format!(r"{CC}\Theme\{}", s.1))
}
fn caption_style() -> i64 {
    let id = caption_id();
    caption_styles().iter().position(|s| s.1.eq_ignore_ascii_case(&id)).map_or(-1, |i| i as i64)
}
fn set_caption_style(v: i64) {
    let Some((_, id, own)) = caption_styles().into_iter().nth(v as usize) else { return };
    let (root, key) = (if own { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE }, format!(r"{CC}\Theme\{id}"));
    for (live, saved) in CAP {
        put(CC, live, reg_get_dword(root, &key, saved).unwrap_or(0) as i64);
    }
    reg_set_string(HKEY_CURRENT_USER, CC, "CurrentSelectedTheme", &id);
}
fn new_caption_style(hwnd: HWND, _: i32, _: i32) -> Option<Job> {
    let name = crate::dialogs::prompt(hwnd, tr!("Caption style"), tr!("Name of the style:"), tr!("My style"))?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let mut g: GUID = unsafe { std::mem::zeroed() };
    if unsafe { CoCreateGuid(&mut g) } != 0 {
        return None;
    }
    let b: [u8; 16] = unsafe { std::mem::transmute(g) };
    let id = format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{}}}",
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        b[8],
        b[9],
        b[10..].iter().map(|x| format!("{x:02X}")).collect::<String>()
    );
    Some(Box::new(move || {
        let key = format!(r"{CC}\Theme\{id}");
        reg_set_string(HKEY_CURRENT_USER, &key, "ThemeName", &name);
        for (live, saved) in CAP {
            put(&key, saved, dword(CC, live, 0));
        }
        reg_set_string(HKEY_CURRENT_USER, CC, "CurrentSelectedTheme", &id);
    }))
}
fn delete_caption_style(hwnd: HWND, _: i32, _: i32) -> Option<Job> {
    let key = own_caption_key()?;
    let name = reg_get_string(HKEY_CURRENT_USER, &key, "ThemeName").unwrap_or_default();
    crate::dialogs::confirm(hwnd, tr!("Caption style"), &tf!("Delete the caption style \"{0}\"?", name)).then(|| {
        Box::new(move || {
            set_caption_style(0);
            reg_delete_tree(HKEY_CURRENT_USER, &key);
        }) as Job
    })
}

// ------------------------------------------------------------------ other values

fn voices() -> Vec<String> {
    let base = r"SOFTWARE\Microsoft\Speech_OneCore\Voices\Tokens";
    let Some(k) = crate::cpanel::sysdata::Key::open(HKEY_LOCAL_MACHINE, base, 0) else { return vec![] };
    k.subkeys().iter().filter_map(|(s, _)| reg_get_string(HKEY_LOCAL_MACHINE, &format!(r"{base}\{s}"), "")).filter(|s| !s.is_empty()).collect()
}
fn caret_blink() -> i64 {
    match unsafe { GetCaretBlinkTime() } {
        u32::MAX | 0 => 0,
        v => v as i64,
    }
}
fn set_caret_blink(v: i64) {
    unsafe { SetCaretBlinkTime(if v == 0 { u32::MAX } else { v as u32 }) };
    reg_set_string(HKEY_CURRENT_USER, r"Control Panel\Desktop", "CursorBlinkRate", &if v == 0 { "-1".into() } else { v.to_string() });
}
fn set_double_click(v: i64) {
    unsafe { SetDoubleClickTime(v as u32) };
    reg_set_string(HKEY_CURRENT_USER, r"Control Panel\Mouse", "DoubleClickSpeed", &v.to_string());
}
/// The warnings and sounds of the shortcuts of sticky, toggle and filter keys.
fn set_shortcut_notice(value: &str, bit: u32, v: i64) {
    put(CPL, value, v);
    set_flag::<2>(STICKY, bit, v != 0);
    set_flag::<2>(TOGGLE, bit, v != 0);
    set_flag::<6>(FILTERKEYS, bit, v != 0);
}
/// An eye tracker is a HID device with usage page 0x12.
fn eye_tracker() -> bool {
    unsafe {
        let mut n = 0u32;
        let each = std::mem::size_of::<RawDevice>() as u32;
        GetRawInputDeviceList(std::ptr::null_mut(), &mut n, each);
        let mut l: Vec<RawDevice> = (0..n).map(|_| RawDevice { dev: 0, ty: 0 }).collect();
        let got = GetRawInputDeviceList(l.as_mut_ptr(), &mut n, each);
        if got == u32::MAX {
            return false;
        }
        l.iter().take(got as usize).filter(|d| d.ty == 2 /*RIM_TYPEHID*/).any(|d| {
            // RID_DEVICE_INFO: size, type, vendor, product, version, usage page and usage
            let mut info = [32u32, 0, 0, 0, 0, 0, 0, 0];
            let mut size = 32u32;
            let r = GetRawInputDeviceInfoW(d.dev, 0x2000_000B /*RIDI_DEVICEINFO*/, info.as_mut_ptr() as *mut c_void, &mut size);
            r != u32::MAX && r != 0 && info[5] & 0xFFFF == 0x12
        })
    }
}
fn install_braille(_: HWND, _: i32, _: i32) -> Option<Job> {
    Some(Box::new(|| {
        note(if run_elevated("accessibility", &["braille"]) { tr!("Braille support was installed. Restart Narrator to use it.") } else { tr!("Braille support wasn't installed. It is downloaded from Windows Update and needs administrator rights.") });
    }))
}
fn open_sounds(hwnd: HWND, _: i32, _: i32) -> Option<Job> {
    shell_exec_windows(hwnd, &sys32("rundll32.exe"), "shell32.dll,Control_RunDLL mmsys.cpl,,2", None, None);
    None
}
fn math_changed() {
    for v in ["MathReadingEnabled", "MathReadingSpeechStyle", "MathReadingVerbosity", "MathReadingSpeechRate", "MathReadingPauseFactor", "MathNavigationMode", "MathNavigationVerbosity", "MathAutoZoomOut"] {
        announce(v);
    }
}

// ------------------------------------------------------------------ the pages

const KEYS: [&str; 22] = [
    "EaseOfAccessTextSize",
    "EaseOfAccessVisualEffects",
    "EaseOfAccessMousePointer2",
    "EaseOfAccessCursor2",
    "EaseOfAccessMagnifier2",
    "Magnifier2",
    "EaseOfAccessColorFilter",
    "EaseOfAccessScreenTint",
    "EaseOfAccessHighContrast2",
    "EaseOfAccessNarrator2",
    "EaseOfAccessNarratorNS",
    "EaseOfAccessNarratorBraille",
    "EaseOfAccessNarratorMathReading",
    "EaseOfAccessAudio",
    "EaseOfAccessHearingAids",
    "EaseOfAccessCaptioning",
    "EaseOfAccessSpeechRecognitionPageVA",
    "EaseOfAccessKeyboard",
    "EaseOfAccessKeyboardStickyKeys",
    "EaseOfAccessKeyboardFilterKeys",
    "EaseOfAccessMouse2",
    "EaseOfAccessEyeGaze",
];
const LEVELS: [(&str, i64); 5] = [("Level 1", 1), ("Level 2", 2), ("Level 3", 3), ("Level 4", 4), ("Level 5", 5)];
const COLORS: [(&str, u32); 8] = [("Yellow", 0x00FFFF), ("Orange", 0x008CFF), ("Red", 0x2311E8), ("Pink", 0x8C00E3), ("Purple", 0xFF00BF), ("Blue", 0xFFBF00), ("Turquoise", 0xC3B700), ("Green", 0x00FF80)];

fn colors() -> Vec<(String, i64, u32)> {
    COLORS.iter().map(|c| (c.0.to_string(), custom_color(c.1), c.1)).collect()
}
fn missing(what: &str) -> Vec<Row> {
    vec![para(&tf!("{0} isn't part of this Windows.", what))]
}

fn rows(key: &str) -> Vec<Row> {
    match key {
        "EaseOfAccessTextSize" => vec![
            Row::new("", "", Kind::TextPreview, Src::None),
            slide(tr!("Text size"), tr!("Makes text bigger in Windows and in apps that follow this setting (percent)"), Src::Fn(read_scale, |v| PENDING.store(v, Ordering::Relaxed)), 100, 225, 1),
            button(tr!("Apply the text size"), "", tr!("Apply"), apply_scale),
            sec(tr!("Related settings")),
            nav(tr!("Display"), tr!("Scale, resolution, brightness"), "PCSystemDisplay2"),
        ],
        "EaseOfAccessVisualEffects" => vec![
            sw(tr!("Always show scrollbars"), "", Src::Fn(|| (dword(CPL, "DynamicScrollbars", 1) == 0) as i64, set_scrollbars)),
            sw(tr!("Transparency effects"), tr!("Make some windows and surfaces appear slightly transparent"), Src::Dw(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency", 1)).after(|| announce("ImmersiveColorSet")),
            sw(tr!("Animation effects"), "", pv!(0x1042)),
            pick(tr!("Dismiss notifications after this amount of time"), "", pv!(0x2016), &[("5 seconds", 5), ("7 seconds", 7), ("15 seconds", 15), ("30 seconds", 30), ("1 minute", 60), ("5 minutes", 300)]),
            sec(tr!("Related settings")),
            nav(tr!("Display"), tr!("Scale, resolution, brightness"), "PCSystemDisplay2"),
            nav(tr!("Notifications"), tr!("Alerts from apps and system"), "AppsNotifications"),
        ],
        "EaseOfAccessMousePointer2" => pointer_rows(),
        "EaseOfAccessCursor2" => {
            let mut r = Vec::new();
            if have(CURSOR.exe) {
                r.push(sw(tr!("Text cursor indicator"), tr!("Marks the text cursor so it is easier to find"), Src::At(&CURSOR)));
                r.push(slide(tr!("Size"), "", Src::Dw(INDICATOR, "IndicatorType", 1), 1, 5, 1).sub(tr!("Text cursor indicator")));
                let now = dword(INDICATOR, "IndicatorColor", 0xFF00BF) as u32;
                let src = Src::Fn(|| custom_color(dword(INDICATOR, "IndicatorColor", 0xFF00BF) as u32), |v| put(INDICATOR, "IndicatorColor", v & 0xFFFFFF));
                r.push(Row::new(tr!("Color"), "", Kind::Palette(colors(), now), src).sub(tr!("Text cursor indicator")));
            }
            r.extend([
                slide(tr!("Text cursor thickness"), "", pv!(0x2006), 1, 20, 1),
                pick(tr!("Text cursor blink rate"), "", Src::Fn(caret_blink, set_caret_blink), &[("Doesn't blink", 0), (tr!("Slowest"), 1200), (tr!("Slow"), 900), (tr!("Normal"), 530), (tr!("Fast"), 400), (tr!("Fastest"), 200)]),
                sec(tr!("Related settings")),
                nav(tr!("Mouse pointer and touch"), tr!("Pointer color, size"), "EaseOfAccessMousePointer2"),
            ]);
            r
        }
        "EaseOfAccessMagnifier2" | "Magnifier2" if !have(MAGNIFIER.exe) => missing(tr!("Magnifier")),
        "EaseOfAccessMagnifier2" => vec![
            sw(tr!("Magnifier"), tr!("Windows logo key + Plus turns it on, Windows logo key + Esc turns it off"), Src::At(&MAGNIFIER)),
            sw(tr!("Start Magnifier before sign-in"), tr!("For everyone who uses this PC"), Src::Auto(MAGNIFIER.name, true)).sub(""),
            sw(tr!("Start Magnifier after sign-in"), "", Src::Auto(MAGNIFIER.name, false)).sub(""),
            slide(tr!("Zoom level"), tr!("Percent"), Src::Dw(MAG, "Magnification", 200), 100, 1600, 25),
            pick(tr!("Zoom increment"), "", Src::Dw(MAG, "ZoomIncrement", 100), &[("5%", 5), ("10%", 10), ("25%", 25), ("50%", 50), ("100%", 100), ("150%", 150), ("200%", 200), ("400%", 400)]),
            nav(tr!("View"), tr!("Full screen, lens or docked, and what Magnifier follows"), "Magnifier2"),
            sec(tr!("Appearance")),
            sw(tr!("Invert colors"), "", Src::Dw(MAG, "Invert", 0)),
            sw(tr!("Smooth edges of images and text"), "", Src::Dw(MAG, "UseBitmapSmoothing", 1)),
            sec(tr!("Reading")),
            pick(tr!("Reading shortcut modifier key"), tr!("With Enter it starts and stops reading; with H and K it reads the sentence before and after"), Src::Dw(MAG, "ModifierKey", 1), &[("Ctrl + Alt", 1), (tr!("Caps lock"), 2), (tr!("Insert"), 4), (tr!("Caps lock or Insert"), 6)]),
            sec(tr!("Related settings")),
            nav(tr!("Text size"), tr!("Text size that appears throughout Windows and your apps"), "EaseOfAccessTextSize"),
            nav(tr!("Display"), tr!("Scale, resolution, brightness"), "PCSystemDisplay2"),
        ],
        "Magnifier2" => {
            let edges = [(tr!("Within the edges of the screen"), 0), (tr!("Centered on the screen"), 1)];
            vec![
                pick(tr!("View"), "", Src::Dw(MAG, "MagnificationMode", 2), &[(tr!("Docked"), 1), (tr!("Full screen"), 2), (tr!("Lens"), 3)]),
                slide(tr!("Lens width"), tr!("Percent of the screen"), Src::Dw(MAG, "LensWidth", 30), 10, 100, 5),
                slide(tr!("Lens height"), tr!("Percent of the screen"), Src::Dw(MAG, "LensHeight", 30), 10, 100, 5),
                sec(tr!("Have Magnifier follow my")),
                sw(tr!("Mouse pointer"), "", Src::Dw(MAG, "FollowMouse", 1)),
                sw(tr!("Keyboard focus"), "", Src::Dw(MAG, "FollowFocus", 1)),
                sw(tr!("Text cursor"), "", Src::Dw(MAG, "FollowCaret", 1)),
                sw(tr!("Narrator cursor"), "", Src::Dw(MAG, "FollowNarrator", 1)),
                sec(tr!("Position")),
                pick(tr!("Keep the mouse pointer"), "", Src::Dw(MAG, "FullScreenTrackingMode", 0), &edges),
                pick(tr!("Keep the text cursor"), "", Src::Dw(MAG, "CenterTextInsertionPoint", 1), &edges),
            ]
        }
        "EaseOfAccessColorFilter" => vec![
            para(tr!("If it's hard to see what's on the screen, apply a color filter to change the color palette. It can help distinguish between things that differ only by color.")),
            Row::new("", "", Kind::Bars, Src::None),
            sw(tr!("Color filters"), "", Src::Dw(FILTER, "Active", 0)).after(apply_filter),
            Row::new(
                tr!("Filter"),
                "",
                Kind::Radio([(tr!("Red-green (green weak, deuteranopia)"), 3), (tr!("Red-green (red weak, protanopia)"), 4), (tr!("Blue-yellow (tritanopia)"), 5), (tr!("Grayscale"), 0), (tr!("Grayscale inverted"), 2), (tr!("Inverted"), 1)].map(|o| (o.0.to_string(), o.1, vec![])).to_vec()),
                Src::Dw(FILTER, "FilterType", 0),
            )
            .sub(tr!("Color filters"))
            .after(apply_filter),
            slide(tr!("Intensity"), tr!("For the red-green and blue-yellow filters"), Src::Dw(FILTER, "Intensity", 100), 0, 100, 1).sub(tr!("Color filters")).after(apply_filter),
            slide(tr!("Color boost"), tr!("For the red-green and blue-yellow filters"), Src::Dw(FILTER, "Gain", 70), 0, 100, 1).sub(tr!("Color filters")).after(apply_filter),
            button(tr!("Intensity and color boost"), tr!("Go back to the default values"), tr!("Reset"), reset_filter).sub(tr!("Color filters")),
            sw(tr!("Keyboard shortcut for color filters"), tr!("Press Windows logo key + Ctrl + C to turn color filters on or off"), Src::Dw(FILTER, "HotkeyEnabled", 0)),
            sec(tr!("Related settings")),
            nav(tr!("Colors"), tr!("Accent color, transparency effects, color theme"), "PersonalizeColors2"),
            nav(tr!("Themes"), tr!("Install, create, manage"), "PersonalizeThemes"),
        ],
        "EaseOfAccessScreenTint" => {
            if !reg_exists(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Accessibility\ATs\ScreenTint") {
                return missing(tr!("Screen tint"));
            }
            let own = dword(TINT, "CustomTintColor", 0xA1CFF2) as u32;
            let tints = [(tr!("Amber"), 0xA1CFF2), (tr!("Rose"), 0xC8B3E7), (tr!("Yellow"), 0xB0F2FF), (tr!("Blue"), 0xFFE7CF), (tr!("Green"), 0xD6E8C6), (tr!("Gray"), 0xDADADA)];
            let list = tints.iter().enumerate().map(|(i, t)| (t.0.to_string(), i as i64 + 1, t.1)).collect();
            let mut r = Vec::new();
            if dword(FILTER, "Active", 0) != 0 {
                r.push(Row::new(tr!("Turning on the screen tint turns color filters off."), "", Kind::Warn, Src::None));
            }
            r.extend([
                sw(tr!("Screen tint"), tr!("Puts a color over the whole screen, which can make it easier on the eyes"), Src::Dw(TINT, "Active", 0)).after(apply_tint),
                Row::new(tr!("Tint"), "", Kind::Palette(list, own), Src::Fn(tint, set_tint)).sub(tr!("Screen tint")).after(apply_tint),
                slide(tr!("Strength"), "", Src::Dw(TINT, "Intensity", 50), 0, 100, 1).sub(tr!("Screen tint")).after(apply_tint),
            ]);
            r
        }
        "EaseOfAccessHighContrast2" => {
            let mut list = vec![(tr!("None").to_string(), 0, vec![])];
            for (i, (name, _, text)) in contrast_themes().iter().enumerate() {
                list.push((name.clone(), i as i64 + 1, PARTS.iter().map(|p| theme_color(text, p.1[0])).collect()));
            }
            let mut v = vec![
                para(tr!("Contrast themes make things easier to see with more distinct colors. The screen may go dark for a moment while the theme changes.")),
                Row::new(tr!("Contrast theme"), "", Kind::Radio(list), Src::Fn(contrast_now, set_contrast)),
            ];
            match draft() {
                Some(d) => v.extend(draft_rows(&d)),
                None => v.push(button(tr!("Edit a contrast theme"), tr!("Change one of your own, or make one from Windows'"), tr!("Edit"), edit_contrast)),
            }
            v.extend([
                sec(tr!("Keyboard shortcut")),
                sw(tr!("Keyboard shortcut for contrast themes"), tr!("Press Left Alt + Left Shift + Print Screen to turn the contrast theme on or off"), Src::Fn(|| (contrast(None) & 4 != 0) as i64, |v| set_contrast_flag(4, v))),
                sw(tr!("Ask before turning it on with the shortcut"), "", Src::Fn(|| (contrast(None) & 8 != 0) as i64, |v| set_contrast_flag(8, v))).sub(tr!("Keyboard shortcut for contrast themes")),
                sw(tr!("Make a sound when it's turned on or off with the shortcut"), "", Src::Fn(|| (contrast(None) & 16 != 0) as i64, |v| set_contrast_flag(16, v))).sub(tr!("Keyboard shortcut for contrast themes")),
                sec(tr!("Related settings")),
                nav(tr!("Themes"), tr!("Install, create, manage"), "PersonalizeThemes"),
            ]);
            v
        }
        "EaseOfAccessNarrator2" | "EaseOfAccessNarratorNS" | "EaseOfAccessNarratorBraille" | "EaseOfAccessNarratorMathReading" if !have(NARRATOR.exe) => missing(tr!("Narrator")),
        "EaseOfAccessNarrator2" | "EaseOfAccessNarratorNS" => narrator_rows(),
        "EaseOfAccessNarratorBraille" => {
            let there = have("brltty") || path_exists(&expand_env(r"%SystemRoot%\brltty"));
            let mut r = vec![para(tr!("Narrator can send what it reads to a braille display."))];
            if !there {
                r.push(button(tr!("Braille support"), tr!("An optional feature, downloaded from Windows Update"), tr!("Install"), install_braille));
            }
            r.extend([
                sw(tr!("Use a braille display with Narrator"), "", Src::Dw(ROAM, "BrailleEnabled", 0)),
                sw(tr!("Blink the braille cursor"), "", Src::Dw(ROAM, "BrailleBlinkingCursor", 0)).sub(tr!("Use a braille display with Narrator")),
                web(tr!("Set up a braille display"), "https://support.microsoft.com/search/results?query=narrator+braille"),
            ]);
            r
        }
        "EaseOfAccessNarratorMathReading" => {
            let amount = [(tr!("Terse"), tr!("Terse")), (tr!("Medium"), tr!("Medium")), (tr!("Verbose"), tr!("Verbose"))];
            vec![
                para(tr!("How Narrator reads math and moves through it.")),
                sw(tr!("Read math"), "", Src::Dw(NAR, "MathReadingEnabled", 1)).after(math_changed),
                sec(tr!("Speech")),
                words(tr!("Speech style"), "", NAR, "MathReadingSpeechStyle", &[("ClearSpeak", "ClearSpeak"), ("SimpleSpeak", "SimpleSpeak"), ("LiteralSpeak", "LiteralSpeak")], 0).sub(tr!("Read math")).after(math_changed),
                words(tr!("Amount of detail"), "", NAR, "MathReadingVerbosity", &amount, 1).sub(tr!("Read math")).after(math_changed),
                slide(tr!("Speech rate"), "", Src::Dw(NAR, "MathReadingSpeechRate", 50), 0, 100, 10).sub(tr!("Read math")).after(math_changed),
                slide(tr!("Pauses"), "", Src::Dw(NAR, "MathReadingPauseFactor", 50), 0, 100, 10).sub(tr!("Read math")).after(math_changed),
                sec(tr!("Navigation")),
                words(tr!("Move by"), "", NAR, "MathNavigationMode", &[(tr!("Mathematical parts (enhanced)"), "EnhancedMode"), (tr!("Simple parts"), "SimpleMode"), (tr!("Characters"), "CharacterMode")], 0).sub(tr!("Read math")).after(math_changed),
                words(tr!("Amount of detail while moving"), "", NAR, "MathNavigationVerbosity", &amount, 1).sub(tr!("Read math")).after(math_changed),
                sw(tr!("Zoom out by itself at the end of a part"), "", Src::Dw(NAR, "MathAutoZoomOut", 1)).sub(tr!("Read math")).after(math_changed),
            ]
        }
        "EaseOfAccessAudio" => vec![
            para(tr!("Make your device easier to hear, or use it without sound.")),
            sw(tr!("Mono audio"), tr!("Combine the left and right audio channels into one"), Src::Dw(r"Software\Microsoft\Multimedia\Audio", "AccessibilityMonoMixState", 0)),
            pick(tr!("Flash my screen during audio notifications"), "", Src::Fn(|| sentry(None), set_sentry), &[(tr!("Never"), 0), (tr!("Flash the title bar of the active window"), 1), (tr!("Flash the active window"), 2), (tr!("Flash the entire screen"), 3)]),
            sec(tr!("Related settings")),
            nav(tr!("Sound"), tr!("Volume levels, output, input, sound devices"), "Audio2"),
            button(tr!("Change system sounds"), tr!("Sounds for notifications and other events"), tr!("Open"), open_sounds),
        ],
        "EaseOfAccessHearingAids" => vec![
            para(tr!("Hearing aids and cochlear implants that use Bluetooth are paired like any other Bluetooth device. Put them in pairing mode first.")),
            nav(tr!("Add a device"), "Bluetooth", "PCSystemBluetooth"),
            web(tr!("Get help with hearing devices"), "https://support.microsoft.com/search/results?query=hearing+devices+windows"),
            sec(tr!("Related settings")),
            nav(tr!("Sound"), tr!("Volume levels, output, input, sound devices"), "Audio2"),
            nav(tr!("Audio"), tr!("Mono audio, audio notifications"), "EaseOfAccessAudio"),
        ],
        "EaseOfAccessCaptioning" => caption_rows(),
        "EaseOfAccessSpeechRecognitionPageVA" => {
            let mut r = Vec::new();
            if have(VOICE.exe) {
                r.extend([
                    sw(tr!("Voice access"), tr!("Control your PC and write text with your voice"), Src::At(&VOICE)),
                    sw(tr!("Start voice access before you sign in"), tr!("For everyone who uses this PC"), Src::Auto(VOICE.name, true)).sub(""),
                    sw(tr!("Start voice access after you sign in"), "", Src::Auto(VOICE.name, false)).sub(""),
                ]);
            }
            if path_exists(&speech_exe()) {
                r.push(sw(tr!("Windows Speech Recognition"), tr!("The older way to dictate and control your PC"), Src::Fn(|| running("speechreco") as i64, set_speech)));
            }
            r.extend([
                sec(tr!("Voice typing")),
                para(tr!("Press Windows logo key + H where you can write, to write with your voice.")),
                sec(tr!("Related settings")),
                nav(tr!("Sound"), tr!("Volume levels, output, input, sound devices"), "Audio2"),
                nav(tr!("Speech"), tr!("Speech language, voices, microphone"), tr!("Speech")),
            ]);
            r
        }
        "EaseOfAccessKeyboard" => {
            let mut r = vec![
                sw(tr!("Sticky keys"), tr!("Press one key at a time for keyboard shortcuts"), bit!(2, STICKY, 1)),
                nav(tr!("Sticky keys settings"), "", "EaseOfAccessKeyboardStickyKeys").sub(""),
                sw(tr!("Filter keys"), tr!("Ignore brief or repeated keystrokes and change the repeat rate"), bit!(6, FILTERKEYS, 1)),
                nav(tr!("Filter keys settings"), "", "EaseOfAccessKeyboardFilterKeys").sub(""),
                sw(tr!("Toggle keys"), tr!("Play a sound when you press Caps lock, Num lock or Scroll lock"), bit!(2, TOGGLE, 1)),
                sw(tr!("Keyboard shortcut for toggle keys"), tr!("Hold Num lock for 5 seconds to turn toggle keys on or off"), bit!(2, TOGGLE, 4)).sub(""),
                sec(tr!("When sticky, toggle or filter keys are turned on with the keyboard")),
                sw(tr!("Show a warning message"), "", Src::Fn(|| dword(CPL, "Warning Sounds", 1), |v| set_shortcut_notice("Warning Sounds", 8, v))),
                sw(tr!("Make a sound"), "", Src::Fn(|| dword(CPL, "Sound on Activation", 1), |v| set_shortcut_notice("Sound on Activation", 16, v))),
                sec(tr!("Other")),
            ];
            if have(KEYBOARD.exe) {
                r.push(sw(tr!("On-screen keyboard"), tr!("Press Windows logo key + Ctrl + O to turn it on or off"), Src::At(&KEYBOARD)));
            }
            r.extend([
                sw(tr!("Underline access keys"), tr!("Even when the Alt key isn't pressed"), pv!(0x100A)),
                sec(tr!("Related settings")),
                nav(tr!("Keyboard"), tr!("Text suggestions, typing"), "DevicesKeyboard"),
                nav("Language & region", tr!("Windows and app languages, regional format"), "TimeRegionLanguage"),
            ]);
            r
        }
        "EaseOfAccessKeyboardStickyKeys" => vec![
            para(tr!("Press shortcuts one key at a time: Shift, Ctrl, Alt and the Windows logo key stay pressed until you press another key.")),
            sw(tr!("Sticky keys"), "", bit!(2, STICKY, 1)),
            sw(tr!("Keyboard shortcut for sticky keys"), tr!("Press Shift five times to turn sticky keys on or off"), bit!(2, STICKY, 4)),
            sw(tr!("Show the sticky keys icon on the taskbar"), "", bit!(2, STICKY, 0x20)),
            sw(tr!("Lock shortcut keys when pressed twice in a row"), "", bit!(2, STICKY, 0x80)),
            sw(tr!("Turn off sticky keys when two keys are pressed at the same time"), "", bit!(2, STICKY, 0x100)),
            sw(tr!("Play a sound when shortcut keys are pressed and released"), "", bit!(2, STICKY, 0x40)),
        ],
        "EaseOfAccessKeyboardFilterKeys" => {
            const FIRST: [(&str, i64); 6] = [("0.3 seconds", 300), ("0.5 seconds", 500), ("0.7 seconds", 700), ("1 second", 1000), ("1.5 seconds", 1500), ("2 seconds", 2000)];
            const LONG: [(&str, i64); 9] = [("0.3 seconds", 300), ("0.5 seconds", 500), ("0.7 seconds", 700), ("1 second", 1000), ("1.4 seconds", 1400), ("2 seconds", 2000), ("5 seconds", 5000), ("10 seconds", 10000), ("20 seconds", 20000)];
            vec![
                para(tr!("Bounce keys can't be used together with slow keys or repeat keys: turning one on turns the others off.")),
                sw(tr!("Filter keys"), "", bit!(6, FILTERKEYS, 1)),
                sw(tr!("Keyboard shortcut for filter keys"), tr!("Hold the right Shift key for 8 seconds to turn filter keys on or off"), bit!(6, FILTERKEYS, 4)),
                sw(tr!("Show the filter keys icon on the taskbar"), "", bit!(6, FILTERKEYS, 0x20)),
                sw(tr!("Beep when keys are pressed or accepted"), "", bit!(6, FILTERKEYS, 0x40)),
                sw(tr!("Slow keys"), tr!("A key must be held for a while to be taken"), Src::Fn(|| (filter_field(2) != 0) as i64, |v| set_filter(&[(2, v * 1000)]))),
                pick(tr!("Hold a key for"), "", Src::Fn(|| filter_field(2), |v| set_filter(&[(2, v)])), &LONG).sub(tr!("Slow keys")),
                sw(tr!("Bounce keys"), tr!("Pressing the same key again too soon is ignored"), Src::Fn(|| (filter_field(5) != 0) as i64, |v| set_filter(&[(5, v * 500)]))),
                pick(tr!("Wait before the same key again"), "", Src::Fn(|| filter_field(5), |v| set_filter(&[(5, v)])), &FIRST).sub(tr!("Bounce keys")),
                sw(tr!("Repeat keys"), tr!("A key that is held down repeats"), Src::Fn(|| (filter_field(3) != 0) as i64, |v| set_filter(&[(3, v * 1000), (4, v * 500)]))),
                pick(tr!("Wait before the first repeat"), "", Src::Fn(|| filter_field(3), |v| set_filter(&[(3, v)])), &FIRST).sub(tr!("Repeat keys")),
                pick(tr!("Wait between repeats"), "", Src::Fn(|| filter_field(4), |v| set_filter(&[(4, v)])), &FIRST).sub(tr!("Repeat keys")),
            ]
        }
        "EaseOfAccessMouse2" => vec![
            sw(tr!("Mouse keys"), tr!("Use the numeric keypad to move the mouse pointer"), bit!(7, MOUSEKEYS, 1)),
            sw(tr!("Only use mouse keys when Num lock is on"), "", bit!(7, MOUSEKEYS, 0x80)).sub(tr!("Mouse keys")),
            sw(tr!("Show the mouse keys icon on the taskbar"), "", bit!(7, MOUSEKEYS, 0x20)).sub(tr!("Mouse keys")),
            sw(tr!("Hold Ctrl to speed up and Shift to slow down"), "", bit!(7, MOUSEKEYS, 0x40)).sub(tr!("Mouse keys")),
            sw(tr!("Keyboard shortcut for mouse keys"), tr!("Press Left Alt + Left Shift + Num lock to turn mouse keys on or off"), bit!(7, MOUSEKEYS, 4)).sub(""),
            slide(tr!("Mouse keys speed"), tr!("Pixels per second"), Src::Fn(|| mouse_field(2), |v| set_mouse_field(2, v)), 10, 360, 10).sub(tr!("Mouse keys")),
            slide(tr!("Mouse keys acceleration"), tr!("Milliseconds until the pointer is at full speed"), Src::Fn(|| mouse_field(3), |v| set_mouse_field(3, v)), 1000, 5000, 100).sub(tr!("Mouse keys")),
            sec(tr!("Pointer and buttons")),
            sw(tr!("Snap to the default button in a dialog"), "", Src::Fn(|| spi_dw(0x5F), |v| spi(0x60, v as u32, 0))),
            sw(tr!("Hide the pointer while typing"), "", pv!(0x1020)),
            slide(tr!("Double-click speed"), tr!("Milliseconds between the two clicks"), Src::Fn(|| unsafe { GetDoubleClickTime() } as i64, set_double_click), 200, 900, 10),
            sw("ClickLock", tr!("Drag or select without holding the mouse button"), pv!(0x101E)),
            slide(tr!("Hold the button before it locks"), tr!("Milliseconds"), pv!(0x2008), 200, 2200, 100).sub("ClickLock"),
            sw(tr!("Activate a window by hovering over it with the mouse"), "", pv!(0x1000)),
            slide(tr!("Wait before activating it"), tr!("Milliseconds"), pv!(0x2002), 0, 2000, 100).sub(tr!("Activate a window by hovering over it with the mouse")),
            sw(tr!("Bring it to the front"), "", pv!(0x100C)).sub(tr!("Activate a window by hovering over it with the mouse")),
            sec(tr!("Related settings")),
            nav(tr!("Mouse pointer and touch"), tr!("Pointer color, size"), "EaseOfAccessMousePointer2"),
            nav(tr!("Mouse"), tr!("Buttons, mouse pointer speed, scrolling"), "PCSystemDeviceSettings2"),
        ],
        "EaseOfAccessEyeGaze" => vec![
            para(tr!("With an eye tracker you can use your eyes to control the mouse, type on the on-screen keyboard and talk to people with text to speech.")),
            para(if eye_tracker() { tr!("An eye tracker is connected. Eye control itself is a closed part of Windows and can't be turned on from here.") } else { tr!("No eye tracker is connected.") }),
            nav(tr!("Eye tracker privacy"), tr!("Which apps can use the eye tracker"), "PrivacyGaze2"),
            web(tr!("Set up eye control"), "https://support.microsoft.com/search/results?query=eye+control+windows"),
        ],
        _ => vec![],
    }
}

fn reg_exists(key: &str) -> bool {
    crate::cpanel::sysdata::Key::open(HKEY_LOCAL_MACHINE, key, 0).is_some()
}

fn pointer_rows() -> Vec<Row> {
    let own = dword(ACC, "CursorColor", 0xFF00BF) as u32;
    let styles = [(tr!("White"), 0, vec![0xFFFFFF, 0]), (tr!("Black"), 1, vec![0, 0xFFFFFF]), (tr!("Inverted"), 2, vec![0, 0xFFFFFF, 0]), (tr!("Custom color"), 6, vec![own])];
    vec![
        sec(tr!("Mouse pointer style")),
        Row::new(tr!("Mouse pointer style"), "", Kind::Radio(styles.map(|s| (s.0.to_string(), s.1, s.2)).to_vec()), Src::Fn(pointer_style, set_pointer_style)),
        Row::new(tr!("Color"), "", Kind::Palette(colors(), own), Src::Fn(pointer_color, set_pointer_color)),
        slide(tr!("Size"), "", Src::Fn(pointer_size, set_pointer_size), 1, 15, 1),
        button(tr!("Change a pointer"), tr!("Choose your own file for one of the pointers"), tr!("Choose..."), pick_pointer),
        button(tr!("Go back to Windows' own pointers"), "", tr!("Reset"), reset_pointers),
        sec(tr!("Pointer effects")),
        sw(tr!("Show the pointer location when I press Ctrl"), "", pv!(0x101C)),
        sw(tr!("Mouse pointer trails"), "", Src::Fn(|| (spi_dw(0x5E) > 1) as i64, |v| spi(0x5D, if v != 0 { 7 } else { 0 }, 0))),
        slide(tr!("Length of the trails"), "", Src::Fn(|| spi_dw(0x5E).max(2), |v| spi(0x5D, v as u32, 0)), 2, 7, 1).sub(tr!("Mouse pointer trails")),
        sw(tr!("Mouse pointer shadow"), "", pv!(0x101A)),
        sec(tr!("Touch")),
        sw(tr!("Touch indicator"), tr!("Show a circle where you touch the screen"), Src::Fn(|| (spi_dw(0x2018) != 0) as i64, set_touch)),
        sw(tr!("Make the circle darker and larger"), "", Src::Fn(|| (spi_dw(0x2018) == 2) as i64, |v| spi(0x2019, 0, 1 + v as usize))).sub(tr!("Touch indicator")),
        sec(tr!("Related settings")),
        nav(tr!("Mouse"), tr!("Buttons, mouse pointer speed, scrolling"), "PCSystemDeviceSettings2"),
        nav(tr!("Text cursor"), tr!("Appearance and thickness, text cursor indicator"), "EaseOfAccessCursor2"),
        nav(tr!("Touchpad"), tr!("Taps, gestures, scrolling, zooming"), "DevicesTouchpad2"),
        nav(tr!("Themes"), tr!("Install, create, manage"), "PersonalizeThemes"),
    ]
}
fn set_touch(v: i64) {
    spi(0x2019, 0, v as usize);
    spi(0x201B, 0, if v != 0 { 0x1F } else { 0x18 });
}

fn caption_rows() -> Vec<Row> {
    let styles = caption_styles();
    let mut r = vec![para(tr!("Captions show the words spoken in audio as text.")), Row::new("", "", Kind::CaptionPreview(CAP.map(|c| dword(CC, c.0, 0) as u32)), Src::None)];
    if have(CAPTIONS.exe) {
        r.push(sw(tr!("Live captions"), tr!("Captions for any audio on this PC. Press Windows logo key + Ctrl + L to turn them on or off"), Src::At(&CAPTIONS)));
    }
    let list = styles.iter().enumerate().map(|(i, s)| (s.0.clone(), i as i64)).collect();
    r.push(Row::new(tr!("Caption style"), "", Kind::Pick(list), Src::Fn(caption_style, set_caption_style)));
    r.push(button(tr!("New caption style"), tr!("Starts as a copy of the one in use"), tr!("Create"), new_caption_style));
    if own_caption_key().is_none() {
        r.push(para(tr!("To change the text and colors, create a style of your own.")));
        return r;
    }
    const COLOR: [(&str, i64); 9] = [("Default", 0), ("White", 1), ("Black", 2), ("Red", 3), ("Green", 4), ("Blue", 5), ("Yellow", 6), ("Magenta", 7), ("Cyan", 8)];
    const OPACITY: [(&str, i64); 5] = [("Default", 0), ("Opaque", 1), ("Translucent", 2), ("Semitransparent", 3), ("Transparent", 4)];
    const SIZE: [(&str, i64); 5] = [("Default", 0), ("50%", 1), ("100%", 2), ("150%", 3), ("200%", 4)];
    const FONT: [(&str, i64); 8] = [("Default", 0), ("Mono serif", 1), ("Proportional serif", 2), ("Mono sans serif", 3), ("Proportional sans serif", 4), ("Casual", 5), ("Cursive", 6), ("Small caps", 7)];
    const EDGE: [(&str, i64); 6] = [("Default", 0), ("None", 1), ("Raised", 2), ("Depressed", 3), ("Uniform", 4), ("Drop shadow", 5)];
    r.extend([
        button(tr!("Delete this caption style"), "", tr!("Delete"), delete_caption_style),
        sec(tr!("Text")),
        pick(tr!("Color"), "", Src::Cap(0), &COLOR),
        pick(tr!("Opacity"), "", Src::Cap(1), &OPACITY),
        pick(tr!("Size"), "", Src::Cap(2), &SIZE),
        pick(tr!("Font"), "", Src::Cap(3), &FONT),
        pick(tr!("Effects"), "", Src::Cap(4), &EDGE),
        sec(tr!("Caption background")),
        pick(tr!("Color"), "", Src::Cap(5), &COLOR),
        pick(tr!("Opacity"), "", Src::Cap(6), &OPACITY),
        sec(tr!("Window")),
        pick(tr!("Color"), "", Src::Cap(7), &COLOR),
        pick(tr!("Opacity"), "", Src::Cap(8), &OPACITY),
    ]);
    r
}

fn narrator_rows() -> Vec<Row> {
    let mut r = vec![
        sw(tr!("Narrator"), tr!("Reads and interacts with what is on the screen"), Src::At(&NARRATOR)),
        sw(tr!("Start Narrator before sign-in"), tr!("For everyone who uses this PC"), Src::Auto(NARRATOR.name, true)).sub(""),
        sw(tr!("Start Narrator after sign-in"), "", Src::Auto(NARRATOR.name, false)).sub(""),
        sw(tr!("Keyboard shortcut for Narrator"), tr!("Press Windows logo key + Ctrl + Enter to turn Narrator on or off"), Src::Dw(ROAM, "WinEnterLaunchEnabled", 1)),
        sw(tr!("Show Narrator home when Narrator starts"), "", Src::Dw(HOME, "AutoStart", 1)),
        web(tr!("Complete guide to Narrator"), "https://support.microsoft.com/search/results?query=complete+guide+to+narrator"),
        sec("Narrator's voice"),
    ];
    let v = voices();
    if !v.is_empty() {
        let list = v.iter().enumerate().map(|(i, n)| (n.clone(), i as i64)).collect();
        r.push(Row::new(tr!("Voice"), "", Kind::Pick(list), Src::Txt(ROAM, "SpeechVoice", v, -1)));
    }
    r.extend([
        slide(tr!("Speed"), "", Src::Dw(NAR, "SpeechSpeed", 10), 0, 20, 1),
        slide(tr!("Pitch"), "", Src::Dw(NAR, "SpeechPitch", 10), 0, 20, 1),
        slide(tr!("Volume"), "", Src::Dw(NAR, "SpeechVolume", 100), 0, 100, 1),
        sw(tr!("Lower the volume of other apps when Narrator is speaking"), "", Src::Dw(ROAM, "DuckAudio", 1)),
        sec(tr!("Verbosity")),
        pick(tr!("Verbosity level"), tr!("How much Narrator says about text and controls"), Src::Dw(ROAM, "UserVerbosityLevel", 3), &LEVELS),
        sw(tr!("Read by phrase with emphasis on formatted text"), "", Src::Dw(ROAM, "ReadingWithIntent", 0)),
        sw(tr!("Read characters phonetically"), "", Src::Dw(ROAM, "ReadCharactersPhonetically", 0)),
        sw(tr!("Pause at punctuation while reading"), "", Src::Dw(NAR, "IntonationPause", 1)),
        sw(tr!("Read advanced details about controls"), "", Src::Dw(NAR, "AutoreadAdvancedInfo", 0)),
        pick(tr!("Capital letters"), "", Src::Dw(ROAM, "CapitalizationReading", 0), &[("Don't announce", 0), (tr!("Increase pitch"), 1), (tr!("Say cap"), 2)]),
        pick(tr!("Context level for buttons and controls"), "", Src::Dw(ROAM, "ContextVerbosityLevelV2", 3), &LEVELS),
        pick(tr!("Read the context"), "", Src::Dw(ROAM, "RenderContextBeforeElement", 1), &[(tr!("Before the control"), 1), (tr!("After the control"), 0)]),
        sw(tr!("Give hints about controls"), "", Src::Dw(NAR, "ReadHints", 1)),
        sw(tr!("Say why an action couldn't be done"), "", Src::Dw(NAR, "ErrorNotificationType", 1)),
        sw(tr!("Only play sounds for common actions"), "", Src::Dw(NAR, "HearOnlySoundsForCommonActions", 0)),
        sec(tr!("When typing, say")),
        sw(tr!("Letters, numbers and punctuation"), "", Src::Dw(NAR, "EchoChars", 1)),
        sw(tr!("Words"), "", Src::Dw(NAR, "EchoWords", 1)),
        sw(tr!("Function keys"), "", Src::Dw(ROAM, "EchoFunctionKeys", 0)),
        sw(tr!("Arrow, Tab and other navigation keys"), "", Src::Dw(ROAM, "EchoNavigationKeys", 0)),
        sw(tr!("Caps lock and Num lock"), "", Src::Dw(ROAM, "EchoToggleKeys", 1)),
        sw(tr!("Shift, Alt and other modifier keys"), "", Src::Dw(ROAM, "EchoModifierKeys", 0)),
        sec(tr!("Mouse and keyboard")),
        pick(tr!("Narrator key"), "", Src::Dw(ROAM, "NarratorModifiers", 3), &[(tr!("Caps lock"), 1), (tr!("Insert"), 2), (tr!("Caps lock or Insert"), 3)]),
        sw(tr!("Lock the Narrator key"), tr!("So you don't have to press it for each command"), Src::Dw(NAR, "LockNarratorKeys", 0)),
        sw(tr!("Touch keyboard: activate keys when I lift my finger"), "", Src::Dw(NAR, "FastKeyEntryEnabled", 0)),
        sw(tr!("Read and interact with the screen using the mouse"), "", Src::Dw(NAR, "InteractionMouse", 0)),
        sw(tr!("Have the Narrator cursor follow the mouse"), "", Src::Dw(NAR, "CoupleNarratorCursorMouse", 0)).sub(tr!("Read and interact with the screen using the mouse")),
        pick(tr!("Keyboard layout"), "", Src::Dw(NAR, "KeyboardLayout", 1), &[(tr!("Standard"), 1), (tr!("Legacy"), 0)]),
        sec(tr!("Narrator cursor")),
        sw(tr!("Show the Narrator cursor"), "", Src::Dw(NAR, "NarratorCursorHighlight", 1)),
        sw(tr!("Move my text cursor with the Narrator cursor"), "", Src::Dw(NAR, "FollowInsertionPoint", 0)),
        sw(tr!("Move the Narrator cursor and the keyboard focus together"), "", Src::Dw(NAR, "CoupleNarratorCursorKeyboard", 1)),
        pick(tr!("Narrator cursor movement mode"), "", Src::Dw(ROAM, "NarratorCursorMode", 2), &[(tr!("Normal"), 2), (tr!("Advanced"), 1)]),
        sec(tr!("More")),
        nav(tr!("Math"), tr!("How Narrator reads math"), "EaseOfAccessNarratorMathReading"),
        nav(tr!("Braille"), tr!("Use a braille display with Narrator"), "EaseOfAccessNarratorBraille"),
        sw(tr!("Get image descriptions, page titles and popular links"), tr!("Sends them to Microsoft"), Src::Dw(ROAM, "OnlineServicesEnabled", 0)),
        sw(tr!("Diagnostics logging"), tr!("Keeps details of what Narrator does, to send with feedback"), Src::Dw(ROAM, "DetailedFeedback", 0)),
        nav(tr!("Mouse keys"), tr!("Use the numeric keypad to move the mouse pointer"), "EaseOfAccessMouse2"),
    ]);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contrast_theme_colors() {
        let t = "[Theme]\nDisplayName=@x,-1\n[Control Panel\\Colors]\nWindow=0 0 0\nHilight=1 2 3\n; note\n";
        let out = with_colors(t, "Mine", &[0x030201, 0, 0, 0, 0, 0xFF, 0, 0]);
        assert_eq!(out, "[Theme]\r\nDisplayName=Mine\r\n[Control Panel\\Colors]\r\nWindow=1 2 3\r\nHilight=255 0 0\r\n; note\r\n");
        assert_eq!(theme_color(&out, "Window"), 0x030201);
    }
}
