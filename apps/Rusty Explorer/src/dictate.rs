//! Dictation (Win+H): a bar that never takes the focus, and a worker that listens and types what it understood into the
//! window in front. Windows' speech recognition first (`winrt.rs`), the old one of the PC (`sapi.rs`) when that one can't
//! start. The language is the keyboard's or one the user chose (`dictate_lang`); what is said never goes to the log.
mod sapi;
mod winrt;
use crate::gfx::{self, sc, Fonts};
use crate::sys::*;
use crate::util::*;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::time::{Duration, Instant};

const CLASS: &str = "RustyDictation";
const WM_EVENT: u32 = WM_APP + 994;
const WM_STOP: u32 = WM_APP + 995;
const WM_OPEN_MENU: u32 = WM_APP + 996;
const WM_WTSSESSION_CHANGE: u32 = 0x02b1;
const CAT: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Speech\\Recognizers";
const USER_CAT: &str = "HKEY_CURRENT_USER\\SOFTWARE\\Microsoft\\Speech\\Recognizers";
const TOKENS: &str = "SOFTWARE\\Microsoft\\Speech\\Recognizers\\Tokens";
const TOKEN_CLSID: GUID = guid(0xef411752, 0x3736, 0x4cb4, [0x9c, 0x8c, 0x8e, 0xf4, 0xcc, 0xb5, 0x8e, 0xfe]);
const CATEGORY_CLSID: GUID = guid(0xa910187f, 0x0c7a, 0x45ac, [0x92, 0xcc, 0x59, 0xed, 0xaf, 0xb7, 0x7b, 0x53]);
const RECO_CLSID: GUID = guid(0x41b89b6b, 0x9399, 0x11d2, [0x96, 0x23, 0x00, 0xc0, 0x4f, 0x8e, 0xe6, 0x28]);
const AUDIO_CLSID: GUID = guid(0xcf3d2e50, 0x53f2, 0x11d2, [0x96, 0x0c, 0x00, 0xc0, 0x4f, 0x8e, 0xe6, 0x28]);
const IID_UNKNOWN: GUID = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_TOKEN: GUID = guid(0x14056589, 0xe16c, 0x11d2, [0xbb, 0x90, 0x00, 0xc0, 0x4f, 0x8e, 0xe6, 0xc0]);
const IID_CATEGORY: GUID = guid(0x2d3d3845, 0x39af, 0x4850, [0xbb, 0xf9, 0x40, 0xb4, 0x97, 0x80, 0x01, 0x1d]);
const IID_RECO: GUID = guid(0xc2b5f241, 0xdaa0, 0x4507, [0x9e, 0x16, 0x5a, 0x1e, 0xaa, 0x2b, 0x7a, 0x5c]);
static BAR: AtomicIsize = AtomicIsize::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static EPOCH: AtomicU64 = AtomicU64::new(0);
thread_local! { static WORK_EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }

#[derive(Clone)]
struct SpeechLang {
    tag: String,
    token: String,
}

#[link(name = "advapi32")]
extern "system" {
    fn RegEnumKeyExW(
        key: HKEY,
        index: u32,
        name: *mut u16,
        len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        time: *mut FILETIME,
    ) -> i32;
}
#[allow(clashing_extern_declarations)]
#[link(name = "user32")]
extern "system" {
    fn GetKeyboardLayout(thread: u32) -> isize;
    fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetLocaleInfoW(lcid: u32, ty: u32, out: *mut u16, n: i32) -> i32;
    fn GetLocaleInfoEx(name: *const u16, ty: u32, out: *mut u16, n: i32) -> i32;
    fn FreeLibrary(module: HMODULE) -> BOOL;
}

#[repr(C)]
struct Keybd {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}
#[repr(C)]
struct Input {
    kind: u32,
    pad: u32,
    key: Keybd,
    tail: u64,
}

fn subkeys(root: HKEY, path: &str) -> Vec<String> {
    let mut key = 0;
    if unsafe { RegOpenKeyExW(root, wz(path).as_ptr(), 0, 0x20019, &mut key) } != 0 {
        return vec![];
    }
    let mut out = vec![];
    for i in 0..256 {
        let mut name = [0u16; 256];
        let mut n = name.len() as u32;
        if unsafe { RegEnumKeyExW(key, i, name.as_mut_ptr(), &mut n, null_mut(), null_mut(), null_mut(), null_mut()) } != 0 {
            break;
        }
        out.push(String::from_utf16_lossy(&name[..n as usize]));
    }
    unsafe { RegCloseKey(key) };
    out
}
fn locale(lcid: u32) -> String {
    let mut b = [0u16; 85];
    let n = unsafe { GetLocaleInfoW(lcid, 0x5c, b.as_mut_ptr(), b.len() as i32) };
    if n > 1 {
        String::from_utf16_lossy(&b[..n as usize - 1])
    } else {
        String::new()
    }
}
fn discover() -> Vec<SpeechLang> {
    let mut out = vec![];
    for (root, cat) in [(HKEY_CURRENT_USER, USER_CAT), (HKEY_LOCAL_MACHINE, CAT)] {
        for token in subkeys(root, TOKENS) {
            let path = format!("{TOKENS}\\{token}\\Attributes");
            let Some(raw) = reg_get_string(root, &path, "Language") else {
                continue;
            };
            for hex in raw.split(';') {
                let Ok(id) = u32::from_str_radix(hex.trim(), 16) else { continue };
                let tag = locale(id);
                if !tag.is_empty() && !out.iter().any(|v: &SpeechLang| v.tag.eq_ignore_ascii_case(&tag)) {
                    out.push(SpeechLang {
                        tag,
                        token: format!("{cat}\\Tokens\\{token}"),
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| a.tag.cmp(&b.tag));
    out
}
fn discover_all() -> Vec<SpeechLang> {
    let mut all = winrt::languages();
    for l in discover() {
        if let Some(existing) = all.iter_mut().find(|v| v.tag.eq_ignore_ascii_case(&l.tag)) { existing.token = l.token; }
        else { all.push(l); }
    }
    all.sort_by(|a, b| display_name(&a.tag).cmp(&display_name(&b.tag)));
    all
}
fn display_name(tag: &str) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetLocaleInfoEx(wz(tag).as_ptr(), 0x00000002, b.as_mut_ptr(), b.len() as i32) }; // LOCALE_SLOCALIZEDDISPLAYNAME
    if n > 1 { String::from_utf16_lossy(&b[..n as usize - 1]) } else { tag.to_string() }
}
pub fn language_label(value: &str) -> String {
    if value.is_empty() { tr!("Use the language of the keyboard").into() } else { display_name(value) }
}
pub fn language_options() -> Vec<(String, String)> {
    let hr = unsafe { CoInitializeEx(null_mut(), 0) };
    let all = if hr >= 0 { discover_all() } else { discover() };
    if hr >= 0 { unsafe { CoUninitialize() }; }
    std::iter::once((String::new(), tr!("Use the language of the keyboard").to_string()))
        .chain(all.into_iter().map(|l| { let name = display_name(&l.tag); (l.tag, name) })).collect()
}
pub fn print_languages() {
    for (_, name) in language_options().into_iter().skip(1) { println!("{name}"); }
}

/// The page of our Control Panel with the language of voice typing.
const TOOLS: &str = "Tools";
/// The languages Microsoft has speech recognition for (the Windows capabilities Language.Speech). Of those with
/// several, the first is for the countries that have none of their own.
const SPEECH: [&str; 17] = ["en-US", "en-GB", "en-AU", "en-CA", "en-IN", "es-MX", "es-ES", "fr-FR", "fr-CA", "de-DE", "it-IT", "pt-BR", "ja-JP", "da-DK", "zh-CN", "zh-TW", "zh-HK"];
/// The one to install to dictate in this language.
fn downloadable(tag: &str) -> Option<&'static str> {
    let base = |t: &str| t.split('-').next().unwrap_or("").to_ascii_lowercase();
    SPEECH.iter().find(|s| s.eq_ignore_ascii_case(tag)).or_else(|| SPEECH.iter().find(|s| base(s) == base(tag))).copied()
}

fn choose(want: &str, fallback: &str, list: &[SpeechLang]) -> Option<SpeechLang> {
    let exact = |s: &str| list.iter().find(|l| l.tag.eq_ignore_ascii_case(s));
    let near = |s: &str| {
        list.iter().find(|l| {
            l.tag
                .split('-')
                .next()
                .unwrap_or("")
                .eq_ignore_ascii_case(s.split('-').next().unwrap_or(""))
        })
    };
    exact(want)
        .or_else(|| near(want))
        .or_else(|| exact(fallback))
        .or_else(|| near(fallback))
        .or_else(|| list.first())
        .cloned()
}
fn keyboard_language(target: HWND) -> String {
    let thread = unsafe { GetWindowThreadProcessId(target, null_mut()) };
    locale((unsafe { GetKeyboardLayout(thread) } as u32) & 0xffff)
}

pub fn toggle() {
    if BAR.load(Ordering::SeqCst) != 0 {
        stop();
        return;
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    let target = unsafe { GetForegroundWindow() };
    let epoch = EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
    if std::thread::Builder::new()
        .name("dictation bar".into())
        .spawn(move || bar_thread(target, epoch))
        .is_err()
    {
        RUNNING.store(false, Ordering::SeqCst);
    }
}
pub fn stop() {
    Engine::stop();
    let h = BAR.load(Ordering::SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h, WM_STOP, 0, 0) };
    }
}
pub fn escape() -> bool {
    if BAR.load(Ordering::SeqCst) == 0 {
        false
    } else {
        stop();
        true
    }
}
pub fn show_menu() {
    let h = BAR.load(Ordering::SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h, WM_OPEN_MENU, 0, 0) };
    }
}

fn bar_thread(target: HWND, epoch: u64) {
    register_class::<Bar>(CLASS, 0, IDC_ARROW);
    // (on the display of the window it writes in)
    let tr_ = window_rect(target);
    let point = if target != 0 { POINT { x: (tr_.left + tr_.right) / 2, y: (tr_.top + tr_.bottom) / 2 } } else { cursor_pos() };
    let m = monitor_info_at(point).rcWork;
    let dpi = crate::taskbar::monitor_dpi(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) });
    let fonts = Fonts::new(dpi);
    let dc = unsafe { GetDC(0) };
    let heading = gfx::measure(dc, fonts.bold, tr!("Listening…")).max(gfx::measure(dc, fonts.bold, tr!("Voice typing")));
    let setting = gfx::measure(dc, fonts.ui, tr!("Settings"));
    unsafe { ReleaseDC(0, dc) };
    let w = (heading + setting + sc(210, dpi)).max(sc(530, dpi)).min(m.right - m.left - sc(24, dpi));
    let h = sc(118, dpi);
    let x = m.left + (m.right - m.left - w) / 2;
    let y = m.bottom - h - sc(18, dpi);
    let bar = Bar {
        target,
        epoch,
        dpi,
        settings_width: setting + sc(24, dpi),
        fonts,
        bb: gfx::BackBuf::plain(),
        status: tr!("Starting dictation…").into(),
        partial: String::new(),
        lang: String::new(),
        listening: false,
        level: 0,
        last: Instant::now(),
        typed: false,
        sentence_start: true,
        space_between: true,
        worker_active: true,
        restart: None,
        menu_open: false,
        settings_uri: "ms-settings:privacy-speech".into(),
        notice: String::new(),
        hover: 0,
        shown_y: y,
        anim: Instant::now(),
        closing: false,
    };
    let hwnd = create_window(
        bar,
        CLASS,
        tr!("Voice typing"),
        WS_POPUP,
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        x,
        y,
        w,
        h,
        0,
    );
    if hwnd != 0 {
        BAR.store(hwnd, Ordering::SeqCst);
        crate::taskbar::keep_above(hwnd);
        let wts = unsafe { LoadLibraryW(wz("wtsapi32.dll").as_ptr()) };
        if wts != 0 {
            let p = unsafe { GetProcAddress(wts, b"WTSRegisterSessionNotification\0".as_ptr()) };
            if !p.is_null() {
                let register: unsafe extern "system" fn(HWND, u32) -> BOOL = unsafe { std::mem::transmute(p) };
                unsafe { register(hwnd, 0) };
            }
        }
        unsafe {
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, dpi), sc(16, dpi));
            if region != 0 && SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
            }
            if animations() { SetLayeredWindowAttributes(hwnd, 0, 0, 2); SetWindowPos(hwnd, 0, x, y + sc(12, dpi), 0, 0, SWP_NOSIZE | SWP_NOZORDER); }
            else { SetLayeredWindowAttributes(hwnd, 0, 255, 2); }
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(hwnd, 1, if animations() { 16 } else { 200 }, null());
        }
        let fixed = crate::config::snapshot().dictate_lang;
        std::thread::spawn(move || worker(hwnd, target, fixed, epoch));
        message_loop();
        if wts != 0 {
            unsafe { FreeLibrary(wts) };
        }
        BAR.store(0, Ordering::SeqCst);
    }
    RUNNING.store(false, Ordering::SeqCst);
}

enum Event {
    Ready(String, String),
    Error(String),
    /// Windows has no speech recognition for this language yet.
    AddLanguage(String),
    MicPermission,
    Online(bool),
    Partial(String),
    Final(String),
    Level(u8),
    Choices(Vec<(String, String)>),
    Done,
}
fn post(h: HWND, ev: Event) { post_epoch(h, WORK_EPOCH.with(|e| e.get()), ev); }
fn post_epoch(h: HWND, epoch: u64, ev: Event) {
    if EPOCH.load(Ordering::SeqCst) != epoch {
        return;
    }
    let p = Box::into_raw(Box::new(ev));
    if unsafe { PostMessageW(h, WM_EVENT, 0, p as isize) } == 0 {
        unsafe { drop(Box::from_raw(p)) };
    }
}

enum Engine { Windows, Sapi }
impl Engine {
    fn start(self, h: HWND, target: HWND, epoch: u64, tag: &str) -> Result<(), i32> {
        match self {
            Self::Windows => winrt::run(h, epoch, tag),
            Self::Sapi => { sapi::recognize(h, target, tag); Ok(()) }
        }
    }
    fn stop() { STOP.store(true, Ordering::SeqCst); }
}

fn worker(h: HWND, target: HWND, fixed: String, epoch: u64) {
    WORK_EPOCH.with(|e| e.set(epoch));
    let hr = unsafe { CoInitializeEx(null_mut(), 0) };
    if hr < 0 { post(h, Event::Error(tr!("Speech recognition is unavailable.").into())); post(h, Event::Done); return; }
    let result = std::panic::catch_unwind(|| {
        let all = discover_all();
        let keyboard = keyboard_language(target);
        let desired = if fixed.is_empty() { keyboard.as_str() } else { fixed.as_str() };
        let system = sapi::system_speech_language(&all);
        let Some(lang) = choose(desired, &system, &all) else { post(h, Event::AddLanguage(desired.to_string())); return; };
        if STOP.load(Ordering::SeqCst) { return; }
        let modern = winrt::languages();
        let modern_lang = modern.iter().find(|v| v.tag.eq_ignore_ascii_case(&lang.tag));
        let failed = modern_lang.map(|chosen| Engine::Windows.start(h, target, epoch, &chosen.tag).err()).unwrap_or(Some(-1));
        if let Some(code) = failed {
            if STOP.load(Ordering::SeqCst) { return; }
            let sapi = discover();
            if code == 0x80045509u32 as i32 { post(h, Event::Online(sapi.iter().any(|v| v.tag.eq_ignore_ascii_case(&lang.tag)))); }
            if choose(&lang.tag, desired, &sapi).is_some() { let _ = Engine::Sapi.start(h, target, epoch, &lang.tag); }
            else if code == 0x80070005u32 as i32 { post(h, Event::MicPermission); }
            else if code != 0x80045509u32 as i32 {
                warn!("dictation didn't start: {code:#x}");
                let there = crate::cpanel::has_speech(&lang.tag);
                post(h, if there { Event::Error(tr!("Speech recognition is unavailable.").into()) } else { Event::AddLanguage(lang.tag.clone()) });
            }
        }
    });
    if result.is_err() { post(h, Event::Error(tr!("Speech recognition stopped.").into())); }
    unsafe { CoUninitialize() };
    post(h, Event::Done);
}

fn prepare_phrase(phrase: &str, separator: bool, sentence_start: bool) -> String {
    let s = phrase.trim();
    if s.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    if separator && !matches!(s.chars().next(), Some('.' | ',' | '!' | '?' | ':' | ';')) {
        out.push(' ');
    }
    if sentence_start {
        let mut chars = s.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.extend(chars);
        }
    } else {
        out.push_str(s);
    }
    out
}
fn type_final(target: HWND, phrase: &str, separator: bool, sentence_start: bool) -> bool {
    if target == 0 || unsafe { GetForegroundWindow() } != target {
        return false;
    }
    let s = prepare_phrase(phrase, separator, sentence_start);
    if s.is_empty() {
        return false;
    }
    let mut inputs = Vec::new();
    for ch in s.encode_utf16() {
        for flags in [0x0004, 0x0004 | 0x0002] {
            inputs.push(Input {
                kind: 1,
                pad: 0,
                key: Keybd {
                    vk: 0,
                    scan: ch,
                    flags,
                    time: 0,
                    extra: crate::shell::OWN_INPUT,
                },
                tail: 0,
            });
        }
    }
    (unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<Input>() as i32) }) == inputs.len() as u32
}

struct Bar {
    target: HWND,
    epoch: u64,
    dpi: u32,
    settings_width: i32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    status: String,
    partial: String,
    lang: String,
    listening: bool,
    level: u8,
    last: Instant,
    typed: bool,
    sentence_start: bool,
    space_between: bool,
    worker_active: bool,
    restart: Option<String>,
    menu_open: bool,
    /// Where Settings leads: an `ms-settings:` address, or the key of a page of ours.
    settings_uri: String,
    notice: String,
    hover: u8,
    shown_y: i32,
    anim: Instant,
    closing: bool,
}
fn draw_bar(dc: HDC, r: RECT, d: u32, fonts: &Fonts, t: &gfx::Theme, p: &crate::quick::Pal,
    hover: u8, listening: bool, lang: &str, partial: &str, status: &str, notice: &str, level: u8) {
    gfx::round_fill(dc, &r, sc(8, d), p.card);
    gfx::round_frame(dc, &gfx::rc(0, 0, r.right - 1, r.bottom - 1), sc(8, d), p.tile_border);
    let mic = gfx::rc(sc(12, d), sc(12, d), sc(56, d), sc(56, d));
    gfx::round_fill(dc, &mic, sc(8, d), if listening { p.on } else if hover == 1 { p.button } else { p.card });
    gfx::glyph(dc, fonts.icon, '\u{E720}', &mic, if listening { p.on_text } else { t.text });
    let settings_width = gfx::measure(dc, fonts.ui, tr!("Settings")) + sc(24, d);
    let title_right = r.right - sc(50, d) - settings_width;
    gfx::text(dc, if listening { tr!("Listening…") } else { tr!("Voice typing") },
        &gfx::rc(sc(69, d), sc(10, d), title_right, sc(34, d)), t.text, fonts.bold, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    gfx::text(dc, lang, &gfx::rc(sc(69, d), sc(33, d), title_right, sc(57, d)), t.dim, fonts.ui, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    let settings = gfx::rc(title_right, sc(17, d), r.right - sc(50, d), sc(49, d));
    let close = gfx::rc(r.right - sc(48, d), sc(17, d), r.right - sc(10, d), sc(49, d));
    if hover == 3 { gfx::round_fill(dc, &settings, sc(6, d), p.button); }
    if hover == 4 { gfx::round_fill(dc, &close, sc(6, d), p.button); }
    gfx::text(dc, tr!("Settings"), &settings, t.text, fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    gfx::glyph(dc, fonts.icon_sm, crate::gfx::g::CLOSE, &close, t.text);
    let shown = if partial.is_empty() { status } else { partial };
    gfx::text(dc, shown, &gfx::rc(sc(16, d), sc(70, d), r.right - sc(16, d), sc(110, d)),
        t.text, fonts.ui, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
    if !notice.is_empty() { gfx::text(dc, notice, &gfx::rc(sc(16, d), sc(111, d), r.right - sc(16, d), r.bottom - sc(6, d)),
        t.dim, fonts.small, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS); }
    if listening { gfx::round_fill(dc, &gfx::rc(sc(12, d), sc(59, d), sc(12 + 44 * level as i32 / 100, d), sc(63, d)), sc(2, d), p.on); }
}

impl Bar {
    fn start_worker(&mut self, h: HWND, fixed: String) {
        STOP.store(false, Ordering::SeqCst);
        self.worker_active = true;
        self.listening = false;
        self.partial.clear();
        self.status = tr!("Starting dictation…").into();
        let target = self.target;
        let epoch = self.epoch;
        std::thread::spawn(move || worker(h, target, fixed, epoch));
    }
    fn part(&self, x: i32, width: i32) -> u8 {
        if x < sc(62, self.dpi) { 1 }
        else if x < width - sc(50, self.dpi) - self.settings_width { 2 }
        else if x < width - sc(49, self.dpi) { 3 }
        else { 4 }
    }
    fn paint(&mut self, h: HWND) {
        let t = gfx::theme();
        let p = crate::quick::pal(&t);
        let d = self.dpi;
        let fonts = &self.fonts;
        let hover = self.hover;
        let listening = self.listening;
        let lang = &self.lang;
        let partial = &self.partial;
        let status = &self.status;
        let notice = &self.notice;
        let level = self.level;
        gfx::paint(h, &mut self.bb, |dc, r| {
            draw_bar(dc, r, d, fonts, &t, &p, hover, listening, lang, partial, status, notice, level);
        });
    }
    fn begin_close(&mut self, h: HWND) {
        STOP.store(true, Ordering::SeqCst);
        if self.closing { return; }
        self.closing = true;
        self.anim = Instant::now();
        if animations() { unsafe { SetTimer(h, 1, 16, null()) }; } else { unsafe { DestroyWindow(h) }; }
    }
    fn animate(&mut self, h: HWND) {
        if !animations() { return; }
        let amount = (self.anim.elapsed().as_secs_f32() / 0.16).min(1.0);
        let alpha = if self.closing { 1.0 - amount } else { amount };
        let y = self.shown_y + (sc(12, self.dpi) as f32 * (1.0 - alpha)) as i32;
        unsafe { SetLayeredWindowAttributes(h, 0, (255.0 * alpha) as u8, 2); SetWindowPos(h, 0, window_rect(h).left, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER); }
        if amount >= 1.0 {
            // (from here on the timer only looks whether the window in front changed)
            unsafe { if self.closing { DestroyWindow(h); } else { SetTimer(h, 1, 200, null()); } }
        }
    }
    fn request_menu(&self, h: HWND) {
        let epoch = self.epoch;
        std::thread::spawn(move || post_epoch(h, epoch, Event::Choices(language_options())));
    }
    fn menu(&mut self, h: HWND, options: Vec<(String, String)>) {
        use crate::popmenu::{track, Icon, PItem};
        let fixed = crate::config::snapshot().dictate_lang;
        let items = options.iter().enumerate().map(|(i, (tag, label))|
            PItem::new(i as u32 + 1, &label.replace('&', "&&"), Icon::None).checked(fixed.eq_ignore_ascii_case(tag))).collect();
        let r = window_rect(h);
        self.menu_open = true;
        if let Some(n) = track(h, r.left + sc(55, self.dpi), r.bottom, items, &mut |_| vec![], false) {
            let value = options[(n - 1) as usize].0.clone();
            let new = value.clone();
            std::thread::spawn(move || crate::config::update(|c| c.dictate_lang = new));
            if self.worker_active { self.restart = Some(value); STOP.store(true, Ordering::SeqCst); }
            else { self.start_worker(h, value); }
        }
        self.menu_open = false;
        unsafe { SetForegroundWindow(self.target); }
    }
}
impl Wnd for Bar {
    fn handle(&mut self, h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_MOUSEACTIVATE => Some(3),
            WM_OPEN_MENU => {
                self.request_menu(h);
                Some(0)
            }
            WM_WTSSESSION_CHANGE if wp == 7 => {
                stop();
                Some(0)
            }
            WM_PAINT => {
                self.paint(h);
                Some(0)
            }
            WM_STOP | WM_CLOSE => { self.begin_close(h); Some(0) }
            WM_EVENT => {
                let ev = unsafe { *Box::from_raw(lp as *mut Event) };
                match ev {
                    Event::Ready(s, language) => {
                        self.status = tr!("What you say is typed where the cursor is.").into();
                        self.lang = s;
                        self.space_between = !["zh", "ja", "ko", "th"].iter().any(|prefix| language.starts_with(prefix));
                        self.listening = true;
                        self.last = Instant::now();
                    }
                    Event::Error(s) => {
                        self.status = s;
                        self.partial.clear();
                        self.listening = false;
                    }
                    Event::AddLanguage(tag) => {
                        if let Some(tag) = downloadable(&tag) {
                            self.status = tf!("Speech recognition for {0} isn't installed. Settings can add it.", display_name(tag));
                            self.settings_uri = crate::cpanel::language_page(tag);
                        } else {
                            self.status = tf!("Windows has no speech recognition for {0}. Settings can choose another language.", display_name(&tag));
                            self.settings_uri = TOOLS.into();
                        }
                        self.listening = false;
                    }
                    Event::Online(has_sapi) => {
                        if self.notice.is_empty() {
                            let r = window_rect(h);
                            let new_h = sc(148, self.dpi);
                            let new_y = r.bottom - new_h;
                            unsafe {
                                SetWindowPos(h, 0, r.left, new_y, r.right - r.left, new_h, SWP_NOZORDER);
                                let region = CreateRoundRectRgn(0, 0, r.right - r.left + 1, new_h + 1, sc(16, self.dpi), sc(16, self.dpi));
                                if region != 0 && SetWindowRgn(h, region, 1) == 0 { DeleteObject(region); }
                            }
                            self.shown_y = new_y;
                        }
                        if !has_sapi { self.status = tr!("No offline speech language is available.").into(); }
                        self.notice = tr!("Better recognition needs online speech. Audio goes to Microsoft.").into();
                        self.settings_uri = "ms-settings:privacy-speech".into();
                    }
                    Event::MicPermission => {
                        self.status = tr!("The microphone is turned off for apps. Settings can allow it.").into();
                        self.settings_uri = "ms-settings:privacy-microphone".into();
                        self.listening = false;
                    }
                    Event::Partial(s) => {
                        self.partial = s;
                        self.last = Instant::now();
                    }
                    Event::Final(s) => {
                        self.partial.clear();
                        if type_final(self.target, &s, self.typed && self.space_between, self.sentence_start) {
                            self.typed = true;
                            self.sentence_start = s
                                .trim_end()
                                .chars()
                                .last()
                                .is_some_and(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？'));
                        }
                        self.last = Instant::now();
                    }
                    Event::Level(n) => self.level = n,
                    Event::Choices(options) => self.menu(h, options),
                    Event::Done => {
                        self.listening = false;
                        self.worker_active = false;
                        if let Some(fixed) = self.restart.take() {
                            self.start_worker(h, fixed);
                        } else if STOP.load(Ordering::SeqCst) { self.begin_close(h); }
                    }
                }
                invalidate(h);
                Some(0)
            }
            WM_TIMER => {
                if self.closing || self.anim.elapsed() < Duration::from_millis(400) { self.animate(h); }
                if !self.menu_open && !self.closing
                    && (unsafe { GetForegroundWindow() } != self.target
                        || (self.listening && self.last.elapsed() > Duration::from_secs(30)))
                {
                    stop();
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(h);
                let part = self.part(lp as i16 as i32, client_rect(h).right);
                if part != self.hover { self.hover = part; invalidate(h); }
                Some(0)
            }
            WM_MOUSELEAVE => { self.hover = 0; invalidate(h); Some(0) }
            WM_LBUTTONUP => {
                let x = lp as i16 as i32;
                let part = self.part(x, client_rect(h).right);
                if part == 1 {
                    if self.worker_active {
                        stop();
                    } else {
                        self.start_worker(h, crate::config::snapshot().dictate_lang);
                    }
                } else if part == 2 {
                    self.request_menu(h);
                } else if part == 3 {
                    // (our own pages: Windows' Settings may not even start)
                    match self.settings_uri.as_str() {
                        TOOLS => crate::cpanel::open_own(TOOLS),
                        u if u.starts_with("ms-settings:") => { crate::cpanel::open_uri(u); }
                        page => crate::cpanel::open_page(page),
                    }
                } else {
                    stop();
                }
                Some(0)
            }
            WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
                stop();
                Some(0)
            }
            WM_DESTROY => {
                STOP.store(true, Ordering::SeqCst);
                let wts = unsafe { GetModuleHandleW(wz("wtsapi32.dll").as_ptr()) };
                if wts != 0 {
                    let p = unsafe { GetProcAddress(wts, b"WTSUnRegisterSessionNotification\0".as_ptr()) };
                    if !p.is_null() {
                        let unregister: unsafe extern "system" fn(HWND) -> BOOL = unsafe { std::mem::transmute(p) };
                        unsafe { unregister(h) };
                    }
                }
                unsafe {
                    KillTimer(h, 1);
                    PostQuitMessage(0)
                };
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn l(s: &str) -> SpeechLang {
        SpeechLang {
            tag: s.into(),
            token: String::new(),
        }
    }
    #[test]
    fn language_fallback() {
        let all = [l("en-US"), l("pt-PT"), l("fr-FR")];
        assert_eq!(choose("pt-BR", "en-US", &all).unwrap().tag, "pt-PT");
        assert_eq!(choose("de-DE", "fr-FR", &all).unwrap().tag, "fr-FR");
        assert_eq!(choose("de-DE", "xx-XX", &all).unwrap().tag, "en-US");
    }
    #[test]
    fn phrase_spacing_and_input_layout() {
        assert_eq!(prepare_phrase("hello", false, true), "Hello");
        assert_eq!(prepare_phrase("world.", true, false), " world.");
        assert_eq!(prepare_phrase("!", true, false), "!");
        assert_eq!(std::mem::size_of::<Input>(), 40);
    }
    #[test]
    #[ignore]
    fn bar_pngs() {
        let hr = unsafe { CoInitializeEx(null_mut(), 0) };
        assert!(hr >= 0);
        for dark in [true, false] {
            for listening in [true, false] {
                let mut t = gfx::theme();
                t.dark = dark;
                if !dark { t.text = gfx::rgb(28, 28, 28); t.dim = gfx::rgb(85, 85, 85); t.accent = gfx::rgb(0, 100, 190); t.accent_text = gfx::rgb(255, 255, 255); }
                let p = crate::quick::pal(&t);
                let fonts = Fonts::new(96);
                let status = if listening { "What you say is typed where the cursor is." } else { "The microphone is turned off for apps. Settings can allow it." };
                let path = format!("dictate-bar-{}-{}.png", if dark { "dark" } else { "light" }, if listening { "listening" } else { "error" });
                gfx::draw_to_png(&path, 580, 118, |dc, r| draw_bar(dc, r, 96, &fonts, &t, &p, 0, listening, if listening { "Listening in Deutsch (Deutschland)" } else { "" }, "", status, "", 48));
                assert!(std::path::Path::new(&path).exists());
            }
            let mut t = gfx::theme();
            t.dark = dark;
            if !dark { t.text = gfx::rgb(28, 28, 28); t.dim = gfx::rgb(85, 85, 85); t.accent = gfx::rgb(0, 100, 190); t.accent_text = gfx::rgb(255, 255, 255); }
            let p = crate::quick::pal(&t);
            let fonts = Fonts::new(96);
            let path = format!("dictate-bar-{}-online.png", if dark { "dark" } else { "light" });
            gfx::draw_to_png(&path, 580, 148, |dc, r| draw_bar(dc, r, 96, &fonts, &t, &p, 0, true, "Using Deutsch (Deutschland) instead", "", "What you say is typed where the cursor is.", "Better recognition needs online speech. Audio goes to Microsoft.", 42));
            assert!(std::path::Path::new(&path).exists());
        }
        unsafe { CoUninitialize() };
    }

}
