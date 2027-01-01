//! The panel of emoji, kaomoji and special characters (Win+. and Win+;), beside the caret of the window in front.
//! That window keeps the focus: the keyboard hook hands us the keys while the panel is open (`key`), and what is chosen
//! is typed into it with SendInput. What is typed here never goes to the log.
//! The names come from `emoji.txt` (Unicode CLDR), read on a thread.
use crate::gfx::{self, g, sc, BackBuf, Fonts};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

const CLASS: &str = "BS_Emoji";
const READY: u32 = WM_APP + 170;
/// A key from the hook: wp = its number, lp = its scan code, with the bits below.
const KEY: u32 = WM_APP + 171;
const SHIFT: isize = 1 << 16;
const CAPS: isize = 1 << 17;
const ALTGR: isize = 1 << 18;
const W: i32 = 434;
const H: i32 = 430;
const PAD: i32 = 13;
const TOP: i32 = 124;
const FOOT: i32 = 46;
const GROUPS: usize = 12;
const KAOMOJI: usize = 10;
const SPECIAL: usize = 11;
const TONES: [COLORREF; 6] = [gfx::rgb(255, 200, 61), gfx::rgb(247, 222, 206), gfx::rgb(243, 210, 162), gfx::rgb(213, 171, 136), gfx::rgb(175, 126, 87), gfx::rgb(124, 83, 62)];
thread_local! { static COLOR: RefCell<ColorCache> = RefCell::new(ColorCache::default()); }
static DATA: OnceLock<Arc<Vec<Item>>> = OnceLock::new();
/// The open panel.
static OPEN: AtomicIsize = AtomicIsize::new(0);
static RECENT_TX: OnceLock<std::sync::mpsc::Sender<String>> = OnceLock::new();

struct Item {
    value: String,
    /// In the seven languages: what it is called, and every word it is found by.
    title: [String; 7],
    words: [String; 7],
    group: usize,
    tone: bool,
}

/// Which emoji the installed font has: newer ones would be empty boxes, or two pictures side by side.
fn newest() -> f32 {
    match reg_get_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|s| s.parse::<u32>().ok()).unwrap_or(0) {
        0..=21999 => 12.1,
        22000..=22620 => 13.1,
        22621..=26099 => 15.0,
        _ => 15.1,
    }
}
fn parse(newest: f32) -> Vec<Item> {
    let mut out = Vec::new();
    let mut group = 1;
    for line in include_str!("emoji.txt").lines() {
        // (the keycap # has tabs)
        if line.starts_with('#') && !line.contains('\t') {
            let names = ["#Smileys & Emotion", "#People & Body", "#Animals & Nature", "#Food & Drink", "#Travel & Places", "#Activities", "#Objects", "#Symbols", "#Flags"];
            group = names.iter().position(|n| *n == line).map_or(group, |i| i + 1);
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 10 || f[1].strip_prefix('E').and_then(|s| s.parse::<f32>().ok()).is_none_or(|v| v > newest) {
            continue;
        }
        // Windows' font has no flags of countries: it writes two letters
        if f[0].chars().any(|c| matches!(c as u32, 0x1F1E6..=0x1F1FF | 0xE0020..=0xE007F)) {
            continue;
        }
        let name = |i: usize| f[3 + i];
        out.push(Item { value: f[0].into(), title: std::array::from_fn(|i| name(i).split('|').next().unwrap_or("").into()), words: std::array::from_fn(|i| fold(name(i))), group, tone: f[2] == "t" });
    }
    let now = lang(crate::i18n::code());
    let mut more = |group: usize, value: String, english: &str, here: &str| {
        let title = if group == SPECIAL { format!("{here}  U+{:04X}", value.chars().next().unwrap_or(' ') as u32) } else { here.to_string() };
        out.push(Item { value, title: std::array::from_fn(|_| title.clone()), words: std::array::from_fn(|i| fold(if i == now { here } else { english })), group, tone: false });
    };
    for (english, here, list) in kaomoji() {
        for v in list.split('\n') {
            more(KAOMOJI, v.into(), english, here);
        }
    }
    for (english, here, list) in special() {
        for c in list.chars() {
            more(SPECIAL, c.into(), english, here);
        }
    }
    out
}
/// (the word in English, in the app's language, and one in each line)
fn kaomoji() -> [(&'static str, &'static str, &'static str); 7] {
    [
        ("Happy", tr!("Happy"), "(^_^)\n(◕‿◕)\n(＾▽＾)\n(｡◕‿◕｡)\n(ᵔᴥᵔ)\n(•‿•)\n(¬‿¬)\n(⌐■_■)\nヽ(•‿•)ノ\n\\(^o^)/\n(~‾▿‾)~\n♪(´▽｀)"),
        ("Love", tr!("Love"), "(♥‿♥)\n(づ｡◕‿‿◕｡)づ\n(っ˘з(˘⌣˘)\n( ˘ ³˘)♥\n(´∀｀)♡\n(つ≧▽≦)つ\n♡(˃͈ દ ˂͈ ༶ )"),
        ("Sad", tr!("Sad"), "(T_T)\n(ಥ_ಥ)\n(╥﹏╥)\n(._.)\n(っ˘̩╭╮˘̩)っ\n(ノ_<。)\n(´；ω；｀)\n(｡•́︿•̀｡)"),
        ("Angry", tr!("Angry"), "(╯°□°)╯︵ ┻━┻\nಠ_ಠ\n(ಠ益ಠ)\n(>_<)\n(¬_¬)\n(ง'̀-'́)ง\n┬─┬ノ( º _ ºノ)\n(҂◡_◡)"),
        ("Surprised", tr!("Surprised"), "(o_O)\n(⊙_⊙)\n(°ロ°)\n(ʘᗩʘ')\n\\(〇_o)/\n(・о・)\n(O_O;)"),
        ("Shrug", tr!("Shrug"), "¯\\_(ツ)_/¯\n┐(´∀｀)┌\n╮(╯_╰)╭\n┐( ˘_˘)┌\n(・・?)\n(－‸ლ)"),
        ("Animals", tr!("Animals"), "(=^･ω･^=)\nʕ•ᴥ•ʔ\n(ᵔ◡ᵔ)\n૮ ˶ᵔ ᵕ ᵔ˶ ა\n(・⊝・)\n><(((º>\n/ᐠ｡ꞈ｡ᐟ\\\n(\\_/)"),
    ]
}
fn special() -> [(&'static str, &'static str, &'static str); 7] {
    [
        ("Punctuation", tr!("Punctuation"), "¿¡–—…•·«»‹›“”„‘’‚†‡§¶©®™°ªº¹²³№‰′″"),
        ("Currency", tr!("Currency"), "€£¥¢₩₹₽₺₴₱₫₪₿₡₲฿ƒ¤"),
        ("Math", tr!("Math"), "±×÷≠≈≤≥∞√∑∏∫∂∆∇∈∉∩∪⊂⊃∧∨¬∀∃∅½⅓⅔¼¾⅛µ∝∠"),
        ("Arrows", tr!("Arrows"), "←↑→↓↔↕↖↗↘↙⇐⇑⇒⇓⇔↩↪↵⟵⟶"),
        ("Shapes", tr!("Shapes"), "■□▪▫▲△▶▷▼▽◀◁◆◇○●◎★☆♠♣♥♦♪♫✓✗"),
        ("Latin letters", tr!("Latin letters"), "áàâäãåæāăąçćčđďéèêëēėęěğíìîïīįıłľñńňóòôöõøœōőřśšşșßťţțúùûüūůűųýÿźžżðþÁÀÂÄÃÅÆÇĆČÉÈÊËÍÌÎÏŁÑÓÒÔÖÕØŒŘŚŠÚÙÛÜÝŹŽŻÐÞ"),
        ("Greek letters", tr!("Greek letters"), "αβγδεζηθικλμνξοπρσςτυφχψωΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩ"),
    ]
}

fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .flat_map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => vec!['a'],
            'é' | 'è' | 'ê' | 'ë' => vec!['e'],
            'í' | 'ì' | 'î' | 'ï' => vec!['i'],
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => vec!['o'],
            'ú' | 'ù' | 'û' | 'ü' => vec!['u'],
            'ñ' => vec!['n'],
            'ç' => vec!['c'],
            '\u{fe0f}' => vec![],
            'ß' => vec!['s', 's'],
            'œ' => vec!['o', 'e'],
            _ => vec![c],
        })
        .collect()
}
/// How well it answers what was typed (folded, in words); smaller is better. Every word has to begin one of its own.
fn score(item: &Item, words: &[&str], langs: [usize; 3]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (order, l) in langs.into_iter().enumerate() {
        let all = &item.words[l];
        let begins = |s: &str, w: &str| s.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(w));
        // (Chinese has no spaces between words)
        if !words.iter().all(|w| begins(all, w) || !w.is_ascii() && all.contains(w)) {
            continue;
        }
        let name = all.split('|').next().unwrap_or("");
        let rank = if name == words.join(" ") { 0 } else if name.starts_with(words[0]) { 1 } else if words.iter().all(|w| begins(name, w)) { 2 } else { 3 };
        let n = rank * 3 + order;
        best = Some(best.map_or(n, |b| b.min(n)));
    }
    best
}
fn lang(s: &str) -> usize {
    ["en", "es", "pt", "fr", "de", "it", "zh"].iter().position(|l| s.starts_with(l)).unwrap_or(0)
}
/// The language of the keyboard of that window.
fn keyboard_lang(layout: isize) -> usize {
    match layout as u16 & 0x3ff {
        0x0a => 1,
        0x16 => 2,
        0x0c => 3,
        0x07 => 4,
        0x10 => 5,
        0x04 => 6,
        _ => 0,
    }
}
fn category(i: usize) -> &'static str {
    match i {
        0 => tr!("Recent"),
        1 => tr!("Smileys"),
        2 => tr!("People"),
        3 => tr!("Animals & nature"),
        4 => tr!("Food & drink"),
        5 => tr!("Travel & places"),
        6 => tr!("Activities"),
        7 => tr!("Objects"),
        8 => tr!("Symbols"),
        9 => tr!("Flags"),
        KAOMOJI => tr!("Kaomoji"),
        _ => tr!("Special characters"),
    }
}
/// With a skin tone: it goes behind the first character, in the place of the mark that asks for a picture.
fn skin(value: &str, tone: usize) -> String {
    let mut chars = value.chars();
    let (Some(first), true) = (chars.next(), (1..=5).contains(&tone)) else { return value.into() };
    let rest = chars.as_str();
    format!("{first}{}{}", ["🏻", "🏼", "🏽", "🏾", "🏿"][tone - 1], rest.strip_prefix('\u{fe0f}').unwrap_or(rest))
}
fn is_it(item: &Item, value: &str) -> bool {
    item.value == value || item.tone && (1..=5).any(|t| skin(&item.value, t) == value)
}
fn encode_recent(value: &str) -> String {
    value.replace('%', "%25").replace(' ', "%20")
}
fn decode_recent(value: &str) -> String {
    value.replace("%20", " ").replace("%25", "%")
}
fn save_recent(value: String) {
    let tx = RECENT_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for value in rx {
                crate::config::update(|c| c.emoji_recent = value);
            }
        });
        tx
    });
    let _ = tx.send(value);
}

#[repr(C)]
#[derive(Default)]
struct GuiThreadInfo {
    size: u32,
    flags: u32,
    active: HWND,
    focus: HWND,
    capture: HWND,
    menu: HWND,
    move_size: HWND,
    caret_window: HWND,
    caret: RECT,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Input {
    kind: u32,
    data: InputData,
}
#[repr(C)]
#[derive(Clone, Copy)]
union InputData {
    keyboard: KeybdInput,
    mouse: MouseInput,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct KeybdInput {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct MouseInput {
    x: i32,
    y: i32,
    wheel: u32,
    flags: u32,
    time: u32,
    extra: usize,
}
fn key_input(scan: u16, up: u32) -> Input {
    Input {
        kind: 1,
        data: InputData {
            keyboard: KeybdInput {
                vk: 0,
                scan,
                flags: 4 | up,
                time: 0,
                extra: crate::shell::OWN_INPUT,
            },
        },
    }
}

/// From the keyboard hook, which must never wait: true = the key is ours (it goes to the panel as a message).
pub fn key(vk: u32, scan: u32, down: bool) -> bool {
    static TAKEN: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];
    let (at, bit) = ((vk as usize >> 5) & 7, 1u32 << (vk & 31));
    if !down {
        // (also when the panel closed meanwhile; and the release of a key pressed before it opened isn't ours)
        return TAKEN[at].fetch_and(!bit, Ordering::SeqCst) & bit != 0;
    }
    let hwnd = OPEN.load(Ordering::SeqCst);
    let ours = matches!(vk, 0x08 | 0x09 | 0x0D | 0x1B | 0x20..=0x28 | 0x2E | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2);
    if hwnd == 0 || !ours {
        return false;
    }
    let on = |k: i32| unsafe { GetAsyncKeyState(k) } < 0;
    let (ctrl, alt) = (on(VK_CONTROL), on(VK_MENU));
    if on(VK_LWIN as i32) || on(VK_RWIN as i32) || ctrl != alt {
        return false; // a shortcut of the program in front
    }
    TAKEN[at].fetch_or(bit, Ordering::SeqCst);
    let caps = unsafe { GetKeyState(0x14 /*VK_CAPITAL*/) } & 1 != 0;
    let bits = if on(VK_SHIFT) { SHIFT } else { 0 } | if caps { CAPS } else { 0 } | if ctrl { ALTGR } else { 0 };
    unsafe { PostMessageW(hwnd, KEY, vk as usize, scan as isize & 0xffff | bits) };
    true
}

pub fn toggle(mon: HMONITOR) {
    let old = OPEN.load(Ordering::SeqCst);
    if old != 0 {
        unsafe { DestroyWindow(old) };
        return;
    }
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Panel>(CLASS, 0, IDC_ARROW));
    let target = unsafe { GetForegroundWindow() };
    let tid = unsafe { GetWindowThreadProcessId(target, std::ptr::null_mut()) };
    let mut info = GuiThreadInfo { size: std::mem::size_of::<GuiThreadInfo>() as u32, ..Default::default() };
    let caret = unsafe { GetGUIThreadInfo(tid, &mut info as *mut _ as *mut c_void) != 0 && info.caret_window != 0 && info.caret.bottom > info.caret.top };
    let mut pt = POINT { x: info.caret.left, y: info.caret.bottom };
    unsafe {
        if caret { ClientToScreen(info.caret_window, &mut pt); } else { GetCursorPos(&mut pt); }
    }
    let m = unsafe {
        if caret { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) } else if target != 0 { MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST) } else { mon }
    };
    let dpi = crate::taskbar::monitor_dpi(m);
    let (w, h) = (sc(W, dpi), sc(H, dpi));
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(m, &mut mi) };
    let work = mi.rcWork;
    let gap = sc(8, dpi);
    if !caret && unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) } != m {
        pt = POINT { x: (work.left + work.right - w) / 2, y: work.bottom - h - gap };
    }
    let line = if caret { sc(info.caret.bottom - info.caret.top, 96) } else { 0 };
    let below = pt.y + gap + h <= work.bottom;
    let at = POINT {
        x: pt.x.min(work.right - w - gap).max(work.left + gap),
        y: if below { pt.y + gap } else { pt.y - line - gap - h }.min(work.bottom - h - gap).max(work.top + gap),
    };
    let (mut recent, mut tone) = (Vec::new(), 0);
    for v in crate::config::snapshot().emoji_recent.split_whitespace() {
        match v.strip_prefix("tone:") {
            Some(t) => tone = t.parse().unwrap_or(0).min(5),
            None => recent.push(decode_recent(v)),
        }
    }
    let layout = unsafe { GetKeyboardLayout(tid) };
    let mut panel = Panel::new(dpi, recent, tone, [lang(crate::i18n::code()), keyboard_lang(layout), 0]);
    (panel.target, panel.layout, panel.at, panel.below) = (target, layout, at, below);
    panel.data = DATA.get().cloned();
    panel.list();
    let moves = animations();
    let hwnd = create_window(panel, CLASS, tr!("Emoji and symbols"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED, at.x, at.y, w, h, 0);
    if hwnd == 0 {
        return;
    }
    crate::taskbar::keep_above(hwnd);
    OPEN.store(hwnd, Ordering::SeqCst);
    unsafe {
        let (round, line): (u32, u32) = (2, gfx::theme().border);
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const u32 as *const c_void, 4);
        DwmSetWindowAttribute(hwnd, 34 /*DWMWA_BORDER_COLOR*/, &line as *const u32 as *const c_void, 4);
        SetLayeredWindowAttributes(hwnd, 0, if moves { 0 } else { 255 }, 2);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        // (what was clicked until now doesn't count)
        GetAsyncKeyState(VK_LBUTTON);
        GetAsyncKeyState(VK_RBUTTON);
        SetTimer(hwnd, WATCH, 100, std::ptr::null());
        if moves {
            SetTimer(hwnd, MOVE, 10, std::ptr::null());
        }
    }
    static READING: AtomicBool = AtomicBool::new(false);
    if DATA.get().is_none() && !READING.swap(true, Ordering::SeqCst) {
        std::thread::spawn(|| {
            let _ = DATA.set(Arc::new(parse(newest())));
            let h = OPEN.load(Ordering::SeqCst);
            if h != 0 {
                unsafe { PostMessageW(h, READY, 0, 0) };
            }
        });
    }
}

const VK_LBUTTON: i32 = 1;
const VK_RBUTTON: i32 = 2;
const WATCH: usize = 1;
const MOVE: usize = 2;

#[derive(Clone, Copy, PartialEq)]
enum Hot {
    Cell(usize),
    Group(usize),
    Tone(usize),
}
struct Panel {
    dpi: u32,
    target: HWND,
    layout: isize,
    at: POINT,
    /// Below the caret (it comes from there), or above it.
    below: bool,
    born: std::time::Instant,
    arrived: bool,
    fonts: Fonts,
    emoji_font: HFONT,
    big: HFONT,
    bb: BackBuf,
    data: Option<Arc<Vec<Item>>>,
    visible: Vec<usize>,
    recent: Vec<String>,
    query: String,
    group: usize,
    /// Where the list is, and where it is going.
    scroll: f32,
    goal: i32,
    selected: usize,
    hot: Option<Hot>,
    tone: usize,
    langs: [usize; 3],
    /// It went to the clipboard: programs run as administrator take nothing typed by us.
    copied: bool,
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.emoji_font);
            DeleteObject(self.big);
        }
    }
}
impl Panel {
    fn new(dpi: u32, recent: Vec<String>, tone: usize, langs: [usize; 3]) -> Panel {
        Panel {
            dpi, target: 0, layout: 0, at: POINT::default(), below: true, born: std::time::Instant::now(), arrived: false, fonts: Fonts::new(dpi),
            emoji_font: gfx::mkfont(sc(24, dpi), 400, "Segoe UI Emoji"), big: gfx::mkfont(sc(20, dpi), 400, "Segoe UI"), bb: BackBuf::plain(), data: None, visible: Vec::new(),
            group: if recent.is_empty() { 1 } else { 0 }, recent, query: String::new(), scroll: 0.0, goal: 0, selected: 0, hot: None, tone, langs, copied: false,
        }
    }
    fn s(&self, n: i32) -> i32 {
        sc(n, self.dpi)
    }
    fn grid(&self) -> RECT {
        gfx::rc(self.s(PAD), self.s(TOP), self.s(W - PAD), self.s(H - FOOT))
    }
    /// Kaomoji are as wide as three emoji (so they are only searched among themselves).
    fn cols(&self) -> usize {
        if self.group == KAOMOJI { 3 } else { 9 }
    }
    fn row_h(&self) -> i32 {
        self.s(44)
    }
    fn most(&self) -> i32 {
        (self.visible.len().div_ceil(self.cols()) as i32 * self.row_h() + self.s(6) - gfx::height(&self.grid())).max(0)
    }
    fn cell(&self, i: usize) -> RECT {
        let (r, n) = (self.grid(), self.cols());
        let x = |c: usize| r.left + gfx::width(&r) * c as i32 / n as i32;
        let y = r.top + (i / n) as i32 * self.row_h() - self.scroll.round() as i32;
        gfx::rc(x(i % n), y, x(i % n + 1), y + self.row_h())
    }
    fn group_rect(&self, i: usize) -> RECT {
        let x = |c: usize| self.s(PAD) + self.s(W - 2 * PAD) * c as i32 / GROUPS as i32;
        gfx::rc(x(i), self.s(56), x(i + 1), self.s(92))
    }
    fn tone_rect(&self, i: usize) -> RECT {
        let x = W - PAD - (6 - i as i32) * 24;
        gfx::rc(self.s(x), self.s(H - FOOT + 11), self.s(x + 24), self.s(H - FOOT + 35))
    }
    fn hit(&self, x: i32, y: i32) -> Option<Hot> {
        if gfx::hit(&self.grid(), x, y) {
            return (0..self.visible.len()).find(|&i| gfx::hit(&self.cell(i), x, y)).map(Hot::Cell);
        }
        let group = (0..GROUPS).find(|&i| gfx::hit(&self.group_rect(i), x, y)).map(Hot::Group);
        group.or_else(|| (0..6).find(|&i| gfx::hit(&self.tone_rect(i), x, y)).map(Hot::Tone))
    }
    fn value(&self, item: &Item) -> String {
        if self.group == 0 && self.query.is_empty() {
            // as it was used
            if let Some(v) = self.recent.iter().find(|r| is_it(item, r)) {
                return v.clone();
            }
        }
        if item.tone { skin(&item.value, self.tone) } else { item.value.clone() }
    }
    fn list(&mut self) {
        let Some(data) = self.data.clone() else { return };
        let q = fold(self.query.trim());
        let words: Vec<&str> = q.split_whitespace().collect();
        self.visible = if !words.is_empty() {
            let mut found: Vec<(usize, usize)> = data.iter().enumerate().filter(|(_, i)| (i.group == KAOMOJI) == (self.group == KAOMOJI)).filter_map(|(i, item)| score(item, &words, self.langs).map(|n| (n, i))).collect();
            found.sort_unstable();
            found.into_iter().map(|x| x.1).collect()
        } else if self.group == 0 {
            self.recent.iter().filter_map(|r| data.iter().position(|i| is_it(i, r))).collect()
        } else {
            (0..data.len()).filter(|&i| data[i].group == self.group).collect()
        };
        (self.scroll, self.goal, self.selected, self.hot, self.copied) = (0.0, 0, 0, None, false);
    }
    fn open_group(&mut self, i: usize) {
        self.group = i;
        self.query.clear();
        self.list();
    }
    fn go_to(&mut self, hwnd: HWND, y: i32) {
        self.goal = y.clamp(0, self.most());
        if animations() {
            unsafe { SetTimer(hwnd, MOVE, 10, std::ptr::null()) };
        } else {
            self.scroll = self.goal as f32;
        }
    }
    fn step(&mut self, hwnd: HWND, by: isize) {
        self.selected = self.selected.saturating_add_signed(by).min(self.visible.len().saturating_sub(1));
        self.hot = None;
        let (y, rh, h) = ((self.selected / self.cols()) as i32 * self.row_h(), self.row_h(), gfx::height(&self.grid()));
        if y < self.goal { self.go_to(hwnd, y); } else if y + rh > self.goal + h { self.go_to(hwnd, y + rh - h + self.s(6)); }
    }
    fn key(&mut self, hwnd: HWND, vk: u32, lp: LPARAM) {
        let (n, page) = (self.cols() as isize, self.cols() as isize * 5);
        match vk {
            VK_ESCAPE if !self.query.is_empty() => self.open_group(self.group),
            VK_ESCAPE => {
                unsafe { DestroyWindow(hwnd) };
                return;
            }
            VK_RETURN => self.choose(hwnd),
            VK_LEFT => self.step(hwnd, -1),
            VK_RIGHT => self.step(hwnd, 1),
            VK_UP => self.step(hwnd, -n),
            VK_DOWN => self.step(hwnd, n),
            VK_PRIOR => self.step(hwnd, -page),
            VK_NEXT => self.step(hwnd, page),
            VK_HOME => self.step(hwnd, isize::MIN / 2),
            VK_END => self.step(hwnd, isize::MAX / 2),
            VK_TAB => self.open_group((self.group + if lp & SHIFT != 0 { GROUPS - 1 } else { 1 }) % GROUPS),
            VK_BACK => {
                self.query.pop();
                self.list();
            }
            _ => {
                let mut state = [0u8; 256];
                for (bit, keys) in [(SHIFT, &[0x10usize][..]), (ALTGR, &[0x11, 0x12])] {
                    if lp & bit != 0 {
                        keys.iter().for_each(|&k| state[k] = 0x80);
                    }
                }
                state[0x14] = (lp & CAPS != 0) as u8;
                let mut out = [0u16; 8];
                // (4: without touching the dead key the program may be waiting with)
                let n = unsafe { ToUnicodeEx(vk, lp as u32 & 0xffff, state.as_ptr(), out.as_mut_ptr(), 8, 4, self.layout) };
                let typed: String = String::from_utf16_lossy(&out[..n.clamp(0, 8) as usize]).chars().filter(|c| !c.is_control()).collect();
                if typed.is_empty() || self.query.is_empty() && typed == " " || self.query.len() > 60 {
                    return;
                }
                self.query.push_str(&typed);
                self.list();
            }
        }
        invalidate(hwnd);
    }
    fn choose(&mut self, hwnd: HWND) {
        let Some(data) = self.data.clone() else { return };
        let Some(item) = self.visible.get(self.selected).map(|&i| &data[i]) else { return };
        let value = self.value(item);
        if crate::snap::blocked_by_uipi(self.target) {
            crate::fileops::set_clipboard_text(hwnd, &value);
            self.copied = true;
        } else {
            let inputs: Vec<Input> = value.encode_utf16().flat_map(|u| [key_input(u, 0), key_input(u, 2)]).collect();
            unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<Input>() as i32) };
        }
        // (the list of recent ones stays as it is until it is opened again, or it would move under the pointer)
        self.recent.retain(|s| !is_it(item, s));
        self.recent.insert(0, value);
        self.recent.truncate(45);
        self.save();
    }
    fn save(&self) {
        let list: Vec<String> = self.recent.iter().map(|r| encode_recent(r)).collect();
        save_recent(format!("tone:{} {}", self.tone, list.join(" ")));
    }
    fn draw(&mut self, dc: HDC, r: &RECT, t: &gfx::Theme) {
        let p = crate::quick::pal(t);
        gfx::fill(dc, r, p.card);
        let search = gfx::rc(self.s(PAD), self.s(12), self.s(W - PAD), self.s(46));
        gfx::round_fill(dc, &search, self.s(6), p.tile);
        gfx::round_frame(dc, &search, self.s(6), p.tile_border);
        gfx::glyph(dc, self.fonts.icon_sm, g::SEARCH, &gfx::rc(search.left, search.top, search.left + self.s(34), search.bottom), t.dim);
        let tr_ = gfx::rc(search.left + self.s(34), search.top, search.right - self.s(10), search.bottom);
        let (what, color) = if self.query.is_empty() { (tr!("Search emoji and symbols"), t.dim) } else { (self.query.as_str(), t.text) };
        gfx::text(dc, what, &tr_, color, self.fonts.ui, DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        if !self.query.is_empty() {
            let x = (tr_.left + gfx::measure(dc, self.fonts.ui, &self.query) + self.s(1)).min(tr_.right);
            gfx::fill(dc, &gfx::rc(x, search.top + self.s(9), x + self.s(1).max(1), search.bottom - self.s(9)), t.accent);
        }
        for i in 0..GROUPS {
            let rr = self.group_rect(i);
            let on = i == self.group && self.query.is_empty();
            if on || self.hot == Some(Hot::Group(i)) {
                gfx::round_fill(dc, &gfx::inflate(&rr, -self.s(1), -self.s(1)), self.s(6), if on { p.tile } else { p.tile_hover });
            }
            if on {
                let c = (rr.left + rr.right) / 2;
                gfx::round_fill(dc, &gfx::rc(c - self.s(8), rr.bottom - self.s(4), c + self.s(8), rr.bottom - self.s(1)), self.s(1), t.accent);
            }
            match i {
                0 => gfx::glyph(dc, self.fonts.icon, '\u{E823}', &rr, t.text),
                KAOMOJI => gfx::text(dc, ";-)", &rr, t.text, self.fonts.bold, DT_CENTER | DT_VCENTER | DT_SINGLELINE),
                SPECIAL => gfx::text(dc, "Ω", &rr, t.text, self.big, DT_CENTER | DT_VCENTER | DT_SINGLELINE),
                _ => self.picture(dc, ["🙂", "🧑", "🐻", "🍔", "🚗", "⚽", "💡", "❤️", "🚩"][i - 1], &rr, 20, t.text),
            }
        }
        let title = match self.hot {
            Some(Hot::Group(i)) => category(i),
            _ if !self.query.is_empty() => tr!("Results"),
            _ => category(self.group),
        };
        gfx::text(dc, title, &gfx::rc(self.s(PAD + 5), self.s(96), self.s(W - PAD), self.s(TOP - 4)), t.dim, self.fonts.small, DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        let grid = self.grid();
        if let Some(data) = self.data.clone() {
            unsafe {
                SaveDC(dc);
                IntersectClipRect(dc, grid.left, grid.top, grid.right, grid.bottom);
            }
            for i in 0..self.visible.len() {
                let rr = self.cell(i);
                if rr.bottom <= grid.top || rr.top >= grid.bottom {
                    continue;
                }
                let back = gfx::inflate(&rr, -self.s(1), -self.s(1));
                if self.hot == Some(Hot::Cell(i)) {
                    gfx::round_fill(dc, &back, self.s(6), p.tile_hover);
                }
                if i == self.selected {
                    gfx::round_frame(dc, &back, self.s(6), t.accent);
                }
                let item = &data[self.visible[i]];
                let value = self.value(item);
                match item.group {
                    KAOMOJI => gfx::text(dc, &value, &gfx::inflate(&rr, -self.s(4), 0), t.text, self.fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS),
                    SPECIAL => gfx::text(dc, &value, &rr, t.text, self.big, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX),
                    _ => self.picture(dc, &value, &rr, 30, t.text),
                }
            }
            unsafe { RestoreDC(dc, -1) };
            let most = self.most();
            if most > 0 {
                let h = gfx::height(&grid);
                let bar = (h * h / (h + most)).max(self.s(24));
                let y = grid.top + ((h - bar) as f32 * self.scroll / most as f32) as i32;
                gfx::round_fill(dc, &gfx::rc(self.s(W - 7), y, self.s(W - 4), y + bar), self.s(1), t.dim);
            }
            if self.visible.is_empty() {
                let what = if self.query.is_empty() { tr!("The ones you use will be here.") } else { tr!("No emoji was found.") };
                gfx::text(dc, what, &grid, t.dim, self.fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
        }
        let foot = gfx::rc(0, self.s(H - FOOT), self.s(W), self.s(H));
        gfx::fill(dc, &foot, p.footer);
        let text_at = gfx::rc(self.s(PAD + 5), foot.top, self.tone_rect(0).left - self.s(8), foot.bottom);
        if self.copied {
            gfx::text(dc, tr!("This app runs as administrator: paste it with Ctrl+V."), &text_at, t.text, self.fonts.small, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
        } else if let Some(data) = &self.data {
            let i = match self.hot { Some(Hot::Cell(i)) => i, _ => self.selected };
            if let Some(&n) = self.visible.get(i) {
                gfx::text(dc, &data[n].title[self.langs[0]], &text_at, t.text, self.fonts.ui, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
        }
        for (i, &c) in TONES.iter().enumerate() {
            let rr = self.tone_rect(i);
            if i == self.tone || self.hot == Some(Hot::Tone(i)) {
                gfx::round_frame(dc, &gfx::inflate(&rr, -self.s(1), -self.s(1)), self.s(11), if i == self.tone { t.accent } else { t.dim });
            }
            gfx::round_fill(dc, &gfx::inflate(&rr, -self.s(5), -self.s(5)), self.s(7), c);
        }
    }
    /// An emoji in color, in the middle of its place.
    fn picture(&self, dc: HDC, value: &str, r: &RECT, size: i32, c: COLORREF) {
        let n = self.s(size + 6);
        let (x, y) = ((r.left + r.right - n) / 2, (r.top + r.bottom - n) / 2);
        if !COLOR.with(|cache| cache.borrow_mut().draw(dc, value, x, y, n)) {
            gfx::text(dc, value, r, c, self.emoji_font, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }
    }
}
impl Wnd for Panel {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            READY => {
                self.data = DATA.get().cloned();
                self.list();
                invalidate(hwnd);
            }
            KEY => self.key(hwnd, wp as u32, lp),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                let t = gfx::theme();
                gfx::paint(hwnd, &mut bb, |dc, rc| self.draw(dc, &rc, &t));
                self.bb = bb;
            }
            WM_ERASEBKGND => return Some(1),
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE),
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let hot = self.hit(x_of(lp), y_of(lp));
                if hot != self.hot {
                    self.hot = hot;
                    invalidate(hwnd);
                }
            }
            WM_MOUSELEAVE => {
                self.hot = None;
                invalidate(hwnd);
            }
            WM_LBUTTONDOWN => {
                match self.hit(x_of(lp), y_of(lp)) {
                    Some(Hot::Cell(i)) => {
                        self.selected = i;
                        self.choose(hwnd);
                    }
                    Some(Hot::Group(i)) => self.open_group(i),
                    Some(Hot::Tone(i)) => {
                        self.tone = i;
                        self.save();
                    }
                    None => {}
                }
                invalidate(hwnd);
            }
            WM_MOUSEWHEEL => {
                let by = (wp >> 16) as u16 as i16 as i32;
                self.go_to(hwnd, self.goal - by * self.row_h() * 2 / 120);
                invalidate(hwnd);
            }
            WM_TIMER if wp == MOVE => {
                if !self.arrived {
                    let part = (self.born.elapsed().as_millis() as f32 / 160.0).min(1.0);
                    let left = (1.0 - part).powi(3);
                    let y = self.at.y + (self.s(12) as f32 * left) as i32 * if self.below { -1 } else { 1 };
                    unsafe {
                        SetLayeredWindowAttributes(hwnd, 0, (255.0 * (1.0 - left)) as u8, 2);
                        SetWindowPos(hwnd, 0, self.at.x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                    self.arrived = part >= 1.0;
                }
                let way = self.goal as f32 - self.scroll;
                if way != 0.0 {
                    self.scroll = if way.abs() < 1.0 { self.goal as f32 } else { self.scroll + way * 0.28 };
                    invalidate(hwnd);
                }
                if self.arrived && self.scroll == self.goal as f32 {
                    unsafe { KillTimer(hwnd, MOVE) };
                }
            }
            WM_TIMER => {
                // another window came to the front, or somebody clicked beside the panel
                let (mut p, r) = (POINT::default(), window_rect(hwnd));
                let gone = unsafe {
                    GetCursorPos(&mut p);
                    let clicked = GetAsyncKeyState(VK_LBUTTON) != 0 || GetAsyncKeyState(VK_RBUTTON) != 0;
                    GetForegroundWindow() != self.target || clicked && !gfx::hit(&r, p.x, p.y)
                };
                if gone {
                    unsafe { DestroyWindow(hwnd) };
                }
            }
            WM_DESTROY => {
                let _ = OPEN.compare_exchange(hwnd, 0, Ordering::SeqCst, Ordering::SeqCst);
            }
            _ => return None,
        }
        Some(0)
    }
}
/// Draws it to PNGs (`--emoji-shot <folder>`).
pub fn screenshots(dir: &str) {
    let data = Arc::new(parse(newest()));
    for (name, dark, group, query, dpi) in [("dark", true, 1, "", 96), ("light", false, 2, "", 144), ("search", true, 1, "gat", 96), ("kaomoji", false, KAOMOJI, "", 96), ("special", true, SPECIAL, "", 96)] {
        let mut p = Panel::new(dpi, Vec::new(), 0, [0, 1, 0]);
        (p.data, p.group, p.query) = (Some(data.clone()), group, query.into());
        p.list();
        let mut t = gfx::theme();
        t.dark = dark;
        (t.text, t.dim) = if dark { (gfx::rgb(240, 240, 240), gfx::rgb(160, 160, 160)) } else { (gfx::rgb(26, 26, 26), gfx::rgb(96, 96, 96)) };
        gfx::draw_to_png(&format!("{dir}\\emoji_{name}.png"), sc(W, dpi), sc(H, dpi), |dc, r| p.draw(dc, &r, &t));
    }
    COLOR.with(|cache| *cache.borrow_mut() = ColorCache::default());
}

// A DC render target uses DirectWrite's color font layers. Bitmaps live for this UI thread;
// they are reused while scrolling and after the panel is opened again.
#[repr(C)]
pub(crate) struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);
pub(crate) const D2D_FACTORY: Guid = Guid(0x06152247, 0x6f50, 0x465a, [0x92, 0x45, 0x11, 0x8b, 0xfd, 0x3b, 0x60, 0x07]);
pub(crate) const DWRITE_FACTORY: Guid = Guid(0xb859ee5a, 0xd838, 0x4b5b, [0xa2, 0xe8, 0x1a, 0xdc, 0x7d, 0x93, 0xdb, 0x48]);
#[repr(C)]
pub(crate) struct RenderProps {
    pub kind: u32,
    pub format: u32,
    pub alpha: u32,
    pub dpi_x: f32,
    pub dpi_y: f32,
    pub usage: u32,
    pub level: u32,
}
#[repr(C)]
pub(crate) struct ColorF(pub f32, pub f32, pub f32, pub f32);
#[repr(C)]
pub(crate) struct RectF(pub f32, pub f32, pub f32, pub f32);

pub(crate) struct Com(pub *mut c_void);
impl Com {
    pub(crate) unsafe fn method<F: Copy>(&self, slot: usize) -> F {
        let table = *(self.0 as *const *const usize);
        let p = *table.add(slot);
        std::mem::transmute_copy(&p)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                self.method::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0);
            }
        }
    }
}
struct Glyph {
    bitmap: HBITMAP,
    size: i32,
}
impl Drop for Glyph {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.bitmap);
        }
    }
}
#[derive(Default)]
struct ColorCache {
    dc: HDC,
    target: Option<Com>,
    dw_factory: Option<Com>,
    format: Option<Com>,
    format_size: i32,
    brush: Option<Com>,
    glyphs: HashMap<(String, i32), Glyph>,
    tried: bool,
}
impl Drop for ColorCache {
    fn drop(&mut self) {
        self.brush.take();
        self.format.take();
        self.target.take();
        self.dw_factory.take();
        if self.dc != 0 {
            unsafe {
                DeleteDC(self.dc);
            }
        }
    }
}
impl ColorCache {
    fn ready(&mut self, size: i32) -> bool {
        if self.tried {
            return self.target.is_some() && self.make_format(size);
        }
        self.tried = true;
        unsafe {
            let Some(d2d) = dynproc("d2d1.dll", b"D2D1CreateFactory\0") else {
                return false;
            };
            let Some(dwrite) = dynproc("dwrite.dll", b"DWriteCreateFactory\0") else {
                return false;
            };
            let create_d2d: unsafe extern "system" fn(u32, *const Guid, *const c_void, *mut *mut c_void) -> i32 = std::mem::transmute(d2d);
            let create_dw: unsafe extern "system" fn(u32, *const Guid, *mut *mut c_void) -> i32 = std::mem::transmute(dwrite);
            let mut factory = std::ptr::null_mut();
            let mut dw_factory = std::ptr::null_mut();
            if create_d2d(0, &D2D_FACTORY, std::ptr::null(), &mut factory) < 0 || factory.is_null() {
                return false;
            }
            let factory = Com(factory);
            if create_dw(0, &DWRITE_FACTORY, &mut dw_factory) < 0 || dw_factory.is_null() {
                return false;
            }
            let dw_factory = Com(dw_factory);
            let props = RenderProps {
                kind: 0,
                format: 87,
                alpha: 1,
                dpi_x: 96.0,
                dpi_y: 96.0,
                usage: 0,
                level: 0,
            };
            let mut target = std::ptr::null_mut();
            let create_target: unsafe extern "system" fn(*mut c_void, *const RenderProps, *mut *mut c_void) -> i32 = factory.method(16);
            if create_target(factory.0, &props, &mut target) < 0 || target.is_null() {
                return false;
            }
            let target = Com(target);
            let color = ColorF(1.0, 1.0, 1.0, 1.0);
            let mut brush = std::ptr::null_mut();
            let create_brush: unsafe extern "system" fn(*mut c_void, *const ColorF, *const c_void, *mut *mut c_void) -> i32 =
                target.method(8);
            if create_brush(target.0, &color, std::ptr::null(), &mut brush) < 0 || brush.is_null() {
                return false;
            }
            self.target = Some(target);
            self.dw_factory = Some(dw_factory);
            self.brush = Some(Com(brush));
            self.make_format(size)
        }
    }
    fn make_format(&mut self, size: i32) -> bool {
        if self.format_size == size && self.format.is_some() {
            return true;
        }
        let Some(factory) = &self.dw_factory else {
            return false;
        };
        unsafe {
            let create: unsafe extern "system" fn(
                *mut c_void,
                *const u16,
                *mut c_void,
                u32,
                u32,
                u32,
                f32,
                *const u16,
                *mut *mut c_void,
            ) -> i32 = factory.method(15);
            let mut format = std::ptr::null_mut();
            if create(
                factory.0,
                wz("Segoe UI Emoji").as_ptr(),
                std::ptr::null_mut(),
                400,
                0,
                5,
                size as f32 * 0.80,
                wz("en-US").as_ptr(),
                &mut format,
            ) < 0
                || format.is_null()
            {
                return false;
            }
            self.format = Some(Com(format));
            self.format_size = size;
            true
        }
    }
    fn draw(&mut self, dc: HDC, text: &str, x: i32, y: i32, size: i32) -> bool {
        if !self.ready(size) {
            return false;
        }
        let key = (text.to_owned(), size);
        if !self.glyphs.contains_key(&key) {
            let Some(g) = self.render(text, size) else {
                return false;
            };
            self.glyphs.insert(key.clone(), g);
        }
        let glyph = &self.glyphs[&key];
        unsafe {
            let src = CreateCompatibleDC(dc);
            if src == 0 {
                return false;
            }
            let old = SelectObject(src, glyph.bitmap);
            let ok = AlphaBlend(
                dc,
                x,
                y,
                glyph.size,
                glyph.size,
                src,
                0,
                0,
                glyph.size,
                glyph.size,
                BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA,
                },
            ) != 0;
            SelectObject(src, old);
            DeleteDC(src);
            ok
        }
    }
    fn render(&mut self, text: &str, size: i32) -> Option<Glyph> {
        unsafe {
            let target = self.target.as_ref()?;
            let format = self.format.as_ref()?;
            let brush = self.brush.as_ref()?;
            if self.dc == 0 {
                self.dc = CreateCompatibleDC(0);
            }
            let dc = self.dc;
            if dc == 0 {
                return None;
            }
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = size;
            bi.bmiHeader.biHeight = -size;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, 0, 0);
            if bmp == 0 || bits.is_null() {
                return None;
            }
            let old = SelectObject(dc, bmp);
            let rc = RECT {
                left: 0,
                top: 0,
                right: size,
                bottom: size,
            };
            let bind: unsafe extern "system" fn(*mut c_void, HDC, *const RECT) -> i32 = target.method(57);
            let success = if bind(target.0, dc, &rc) >= 0 {
                let begin: unsafe extern "system" fn(*mut c_void) = target.method(48);
                let clear: unsafe extern "system" fn(*mut c_void, *const ColorF) = target.method(47);
                let draw: unsafe extern "system" fn(*mut c_void, *const u16, u32, *mut c_void, *const RectF, *mut c_void, u32, u32) =
                    target.method(27);
                let end: unsafe extern "system" fn(*mut c_void, *mut u64, *mut u64) -> i32 = target.method(49);
                begin(target.0);
                clear(target.0, &ColorF(0.0, 0.0, 0.0, 0.0));
                let w: Vec<u16> = text.encode_utf16().collect();
                draw(
                    target.0,
                    w.as_ptr(),
                    w.len() as u32,
                    format.0,
                    &RectF(1.0, 0.0, size as f32, size as f32),
                    brush.0,
                    4,
                    0,
                );
                end(target.0, std::ptr::null_mut(), std::ptr::null_mut()) >= 0
            } else {
                false
            };
            SelectObject(dc, old);
            if success {
                Some(Glyph { bitmap: bmp, size })
            } else {
                DeleteObject(bmp);
                None
            }
        }
    }
}
// (other modules declare SendInput with types of their own)
#[allow(clashing_extern_declarations)]
#[link(name = "user32")]
extern "system" {
    fn GetKeyboardLayout(thread: u32) -> isize;
    fn SendInput(n: u32, inputs: *const Input, size: i32) -> u32;
    fn ToUnicodeEx(vk: u32, scan: u32, state: *const u8, out: *mut u16, n: i32, flags: u32, layout: isize) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;
    fn find(data: &[Item], q: &str, langs: [usize; 3]) -> String {
        let q = fold(q);
        let words: Vec<&str> = q.split_whitespace().collect();
        data.iter().enumerate().filter_map(|(i, x)| score(x, &words, langs).map(|n| (n, i))).min().map(|(_, i)| data[i].value.clone()).unwrap_or_default()
    }
    #[test]
    fn emoji_are_found() {
        let data = parse(15.0);
        assert!(data.len() > 1400);
        assert!(data.iter().any(|i| i.value == "#️⃣" && i.group == 8));
        assert!((1..GROUPS).all(|g| data.iter().any(|i| i.group == g)));
        assert_eq!(find(&data, "pizza", [0, 0, 0]), "🍕");
        assert_eq!(find(&data, "leon", [1, 1, 0]), "🦁");
        assert_eq!(find(&data, "lion", [1, 1, 0]), "🦁");
        assert_eq!(find(&data, "zzzz", [1, 1, 0]), "");
    }
    #[test]
    fn emoji_tones_and_recent() {
        assert_eq!(skin("👋", 3), "👋🏽");
        assert_eq!(skin("☝️", 1), "☝🏻");
        assert_eq!(skin("☝️", 0), "☝️");
        assert_eq!(skin("🧑‍💻", 5), "🧑🏿‍💻");
        assert_eq!(decode_recent(&encode_recent("( ͡° ͜ʖ ͡°) 100%")), "( ͡° ͜ʖ ͡°) 100%");
        assert_eq!((std::mem::size_of::<Input>(), std::mem::size_of::<GuiThreadInfo>()), (40, 72));
    }
}
