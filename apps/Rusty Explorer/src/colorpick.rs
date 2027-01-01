//! The Color Picker (Win+Shift+C).
use crate::capture::media::{self, Dib};
use crate::gfx::{self, sc, Fonts};
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

/// The formats: what each is called in the config, and on the screen (`NAMES`, in the same order).
pub const IDS: [&str; 16] = ["hex", "rgb", "hsl", "hsv", "cmyk", "hsb", "hsi", "hwb", "ncol", "xyz", "lab", "oklab", "oklch", "vec4", "decimal", "hexint"];
pub const NAMES: [&str; 16] = ["HEX", "RGB", "HSL", "HSV", "CMYK", "HSB", "HSI", "HWB", "NCol", "CIEXYZ", "CIELAB", "Oklab", "Oklch", "VEC4", "Decimal", "HEX Int"];

const EDIT_CLASS: &str = "BS_ColorPickerEditor";
const OVERLAY_CLASS: &str = "BS_ColorPickerOverlay";
const IDC_CROSS: usize = 32515;
const WM_COLOR: u32 = WM_APP + 970;
const WM_PICK_AGAIN: u32 = WM_APP + 971;
const CARD_PIXELS: i32 = 15;
static RUNNING: AtomicBool = AtomicBool::new(false);
static EDITOR: AtomicIsize = AtomicIsize::new(0);

#[link(name = "user32")]
extern "system" {
    fn SetCursorPos(x: i32, y: i32) -> BOOL;
}

fn id_of(name: &str) -> usize {
    IDS.iter().position(|id| *id == name).unwrap_or(0)
}
/// The formats of the window, in the order of the table.
fn listed(names: &[String]) -> Vec<usize> {
    let v: Vec<usize> = (0..IDS.len()).filter(|&i| names.iter().any(|n| n == IDS[i])).collect();
    if v.is_empty() { vec![0, 1, 2] } else { v }
}
fn recent(list: &[String]) -> Vec<u32> {
    list.iter().filter_map(|s| parse_hex(s)).take(20).collect()
}
fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    u32::from_str_radix(s, 16).ok()
}
fn save_recent(colors: Vec<u32>) {
    // Config writes can touch the disk; keep them off the window thread.
    std::thread::spawn(move || crate::config::update(|c| c.pick_recent = colors.iter().map(|c| format!("{c:06x}")).collect()));
}

/// Pick a color on the screen, on a thread of its own.
pub fn start() {
    let h = EDITOR.load(Ordering::SeqCst);
    if h != 0 && unsafe { IsWindow(h) } != 0 {
        unsafe { PostMessageW(h, WM_PICK_AGAIN, 0, 0) };
        return;
    }
    if RUNNING.swap(true, Ordering::SeqCst) { return; }
    crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    let spawned = std::thread::Builder::new().name("color-picker".into()).spawn(|| {
        static REG: std::sync::Once = std::sync::Once::new();
        REG.call_once(|| {
            register_class::<Editor>(EDIT_CLASS, 0, IDC_ARROW);
            register_class::<Overlay>(OVERLAY_CLASS, 0, IDC_CROSS);
        });
        let dpi = unsafe { GetDpiForSystem() }.max(96);
        let mon = monitor_info_at(cursor_pos()).rcWork;
        let w = sc(470, dpi);
        let h = sc(780, dpi).min(mon.bottom - mon.top - sc(24, dpi)).max(sc(420, dpi));
        let x = mon.left + (mon.right - mon.left - w) / 2;
        let y = mon.top + (mon.bottom - mon.top - h) / 2;
        let hwnd = create_window(Editor::new(dpi), EDIT_CLASS, tr!("Color Picker"), WS_OVERLAPPEDWINDOW,
            0, x, y, w, h, 0);
        if hwnd != 0 {
            EDITOR.store(hwnd, Ordering::SeqCst);
            if open_overlay(hwnd) { message_loop(); }
            else { unsafe { DestroyWindow(hwnd) }; }
            EDITOR.store(0, Ordering::SeqCst);
        }
        RUNNING.store(false, Ordering::SeqCst);
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn open_overlay(editor: HWND) -> bool {
    if unsafe { IsWindowVisible(editor) } != 0 {
        unsafe { ShowWindow(editor, SW_HIDE) };
        // until it has faded away, or it would be in the picture
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let vs = media::virtual_screen();
    let Some(shot) = media::grab(&vs) else { return false };
    let p = cursor_pos();
    let dpi = crate::taskbar::monitor_dpi(unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) });
    let c = crate::config::snapshot();
    let ov = Overlay {
        vs, shot, editor, point: p, card: RECT::default(), dpi, format: id_of(&c.pick_format), name: c.pick_name,
        fonts: Fonts::new(dpi), bb: gfx::BackBuf::plain(), zoom: 8,
    };
    let h = create_window(ov, OVERLAY_CLASS, tr!("Pick a color"), WS_POPUP,
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW, vs.left, vs.top,
        gfx::width(&vs), gfx::height(&vs), 0);
    if h == 0 { return false; }
    unsafe {
        SetWindowPos(h, HWND_TOPMOST, vs.left, vs.top, gfx::width(&vs), gfx::height(&vs), SWP_SHOWWINDOW);
        PostMessageW(h, WM_MOUSEMOVE, 0, 0);
    }
    force_foreground(h);
    true
}

fn copy_text(h: HWND, text: &str) {
    crate::fileops::set_clipboard_text(h, text);
}

fn channel(c: u32, shift: u32) -> f64 { ((c >> shift) & 255) as f64 / 255.0 }
fn pct(v: f64) -> i32 { (v * 100.0).round() as i32 }
fn hue(r: f64, g: f64, b: f64, max: f64, delta: f64) -> f64 {
    if delta == 0.0 { return 0.0; }
    let h = if max == r { ((g - b) / delta).rem_euclid(6.0) }
        else if max == g { (b - r) / delta + 2.0 }
        else { (r - g) / delta + 4.0 };
    h * 60.0
}
fn srgb(v: f64) -> f64 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn xyz(c: u32) -> (f64, f64, f64) {
    let (r, g, b) = (srgb(channel(c, 16)), srgb(channel(c, 8)), srgb(channel(c, 0)));
    (0.4124564 * r + 0.3575761 * g + 0.1804375 * b,
     0.2126729 * r + 0.7151522 * g + 0.0721750 * b,
     0.0193339 * r + 0.1191920 * g + 0.9503041 * b)
}
fn lab(c: u32) -> (f64, f64, f64) {
    let (x, y, z) = xyz(c);
    let f = |t: f64| if t > 216.0 / 24389.0 { t.cbrt() } else { t * 24389.0 / 2700.0 + 16.0 / 116.0 };
    let (x, y, z) = (f(x / 0.95047), f(y), f(z / 1.08883));
    (116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z))
}
fn oklab(c: u32) -> (f64, f64, f64) {
    let (r, g, b) = (srgb(channel(c, 16)), srgb(channel(c, 8)), srgb(channel(c, 0)));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
     1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
     0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s)
}
fn short(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    match s.trim_end_matches('0').trim_end_matches('.') {
        "-0" => "0".into(),
        s => s.to_string(),
    }
}
fn value(id: usize, c: u32) -> String {
    let (r, g, b) = (channel(c, 16), channel(c, 8), channel(c, 0));
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = hi - lo;
    let h = hue(r, g, b, hi, d);
    let hv = h.round() as i32 % 360;
    let sv = if hi == 0.0 { 0.0 } else { d / hi };
    let light = (hi + lo) / 2.0;
    let sl = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * light - 1.0).abs()) };
    let (x, y, z) = xyz(c);
    let (ll, aa, bb) = lab(c);
    let (ol, oa, ob) = oklab(c);
    let chroma = oa.hypot(ob);
    // (a gray has none)
    let angle = if chroma < 0.0005 { 0.0 } else { ob.atan2(oa).to_degrees().rem_euclid(360.0) };
    match id {
        0 => format!("{c:06x}"),
        1 => format!("rgb({}, {}, {})", c >> 16 & 255, c >> 8 & 255, c & 255),
        2 => format!("hsl({hv}, {}%, {}%)", pct(sl), pct(light)),
        3 => format!("hsv({hv}, {}%, {}%)", pct(sv), pct(hi)),
        4 => {
            let k = 1.0 - hi;
            let (cc, mm, yy) = if hi == 0.0 { (0.0, 0.0, 0.0) }
                else { ((hi - r) / hi, (hi - g) / hi, (hi - b) / hi) };
            format!("cmyk({}%, {}%, {}%, {}%)", pct(cc), pct(mm), pct(yy), pct(k))
        }
        5 => format!("hsb({hv}, {}%, {}%)", pct(sv), pct(hi)),
        6 => {
            let intensity = (r + g + b) / 3.0;
            let sat = if intensity == 0.0 { 0.0 } else { 1.0 - lo / intensity };
            format!("hsi({hv}, {}%, {}%)", pct(sat), pct(intensity))
        }
        7 => format!("hwb({hv}, {}%, {}%)", pct(lo), pct(1.0 - hi)),
        8 => {
            let sector = (h / 60.0).floor() as usize % 6;
            let letter = ["R", "Y", "G", "C", "B", "M"][sector];
            let step = ((h % 60.0) * 100.0 / 60.0).floor() as i32;
            format!("{letter}{step}, {}%, {}%", pct(lo), pct(1.0 - hi))
        }
        9 => format!("XYZ({}, {}, {})", pct(x), pct(y), pct(z)),
        10 => format!("CIELab({}, {}, {})", ll.round() as i32, aa.round() as i32, bb.round() as i32),
        11 => format!("oklab({}, {}, {})", short(ol, 2), short(oa, 2), short(ob, 2)),
        12 => format!("oklch({}, {}, {})", short(ol, 2), short(chroma, 2), short(angle, 2)),
        13 => format!("({}f, {}f, {}f, 1f)", short(r, 3), short(g, 3), short(b, 3)),
        14 => c.to_string(),
        _ => format!("0xFF{c:06X}"),
    }
}

/// The names of CSS, which are the same in every language. One spelling for each; alternate gray/grey spellings share a color.
const CSS: &[(&str, u32)] = &[
    ("Alice Blue", 0xF0F8FF), ("Antique White", 0xFAEBD7), ("Aqua", 0x00FFFF),
    ("Aquamarine", 0x7FFFD4), ("Azure", 0xF0FFFF), ("Beige", 0xF5F5DC),
    ("Bisque", 0xFFE4C4), ("Black", 0x000000), ("Blanched Almond", 0xFFEBCD),
    ("Blue", 0x0000FF), ("Blue Violet", 0x8A2BE2), ("Brown", 0xA52A2A),
    ("Burly Wood", 0xDEB887), ("Cadet Blue", 0x5F9EA0), ("Chartreuse", 0x7FFF00),
    ("Chocolate", 0xD2691E), ("Coral", 0xFF7F50), ("Cornflower Blue", 0x6495ED),
    ("Cornsilk", 0xFFF8DC), ("Crimson", 0xDC143C), ("Cyan", 0x00FFFF),
    ("Dark Blue", 0x00008B), ("Dark Cyan", 0x008B8B), ("Dark Goldenrod", 0xB8860B),
    ("Dark Gray", 0xA9A9A9), ("Dark Green", 0x006400), ("Dark Khaki", 0xBDB76B),
    ("Dark Magenta", 0x8B008B), ("Dark Olive Green", 0x556B2F),
    ("Dark Orange", 0xFF8C00), ("Dark Orchid", 0x9932CC), ("Dark Red", 0x8B0000),
    ("Dark Salmon", 0xE9967A), ("Dark Sea Green", 0x8FBC8F),
    ("Dark Slate Blue", 0x483D8B), ("Dark Slate Gray", 0x2F4F4F),
    ("Dark Turquoise", 0x00CED1), ("Dark Violet", 0x9400D3),
    ("Deep Pink", 0xFF1493), ("Deep Sky Blue", 0x00BFFF), ("Dim Gray", 0x696969),
    ("Dodger Blue", 0x1E90FF), ("Firebrick", 0xB22222), ("Floral White", 0xFFFAF0),
    ("Forest Green", 0x228B22), ("Fuchsia", 0xFF00FF), ("Gainsboro", 0xDCDCDC),
    ("Ghost White", 0xF8F8FF), ("Gold", 0xFFD700), ("Goldenrod", 0xDAA520),
    ("Gray", 0x808080), ("Green", 0x008000), ("Green Yellow", 0xADFF2F),
    ("Honeydew", 0xF0FFF0), ("Hot Pink", 0xFF69B4), ("Indian Red", 0xCD5C5C),
    ("Indigo", 0x4B0082), ("Ivory", 0xFFFFF0), ("Khaki", 0xF0E68C),
    ("Lavender", 0xE6E6FA), ("Lavender Blush", 0xFFF0F5), ("Lawn Green", 0x7CFC00),
    ("Lemon Chiffon", 0xFFFACD), ("Light Blue", 0xADD8E6),
    ("Light Coral", 0xF08080), ("Light Cyan", 0xE0FFFF),
    ("Light Goldenrod Yellow", 0xFAFAD2), ("Light Gray", 0xD3D3D3),
    ("Light Green", 0x90EE90), ("Light Pink", 0xFFB6C1),
    ("Light Salmon", 0xFFA07A), ("Light Sea Green", 0x20B2AA),
    ("Light Sky Blue", 0x87CEFA), ("Light Slate Gray", 0x778899),
    ("Light Steel Blue", 0xB0C4DE), ("Light Yellow", 0xFFFFE0),
    ("Lime", 0x00FF00), ("Lime Green", 0x32CD32), ("Linen", 0xFAF0E6),
    ("Magenta", 0xFF00FF), ("Maroon", 0x800000),
    ("Medium Aquamarine", 0x66CDAA), ("Medium Blue", 0x0000CD),
    ("Medium Orchid", 0xBA55D3), ("Medium Purple", 0x9370DB),
    ("Medium Sea Green", 0x3CB371), ("Medium Slate Blue", 0x7B68EE),
    ("Medium Spring Green", 0x00FA9A), ("Medium Turquoise", 0x48D1CC),
    ("Medium Violet Red", 0xC71585), ("Midnight Blue", 0x191970),
    ("Mint Cream", 0xF5FFFA), ("Misty Rose", 0xFFE4E1), ("Moccasin", 0xFFE4B5),
    ("Navajo White", 0xFFDEAD), ("Navy", 0x000080), ("Old Lace", 0xFDF5E6),
    ("Olive", 0x808000), ("Olive Drab", 0x6B8E23), ("Orange", 0xFFA500),
    ("Orange Red", 0xFF4500), ("Orchid", 0xDA70D6), ("Pale Goldenrod", 0xEEE8AA),
    ("Pale Green", 0x98FB98), ("Pale Turquoise", 0xAFEEEE),
    ("Pale Violet Red", 0xDB7093), ("Papaya Whip", 0xFFEFD5),
    ("Peach Puff", 0xFFDAB9), ("Peru", 0xCD853F), ("Pink", 0xFFC0CB),
    ("Plum", 0xDDA0DD), ("Powder Blue", 0xB0E0E6), ("Purple", 0x800080),
    ("Rebecca Purple", 0x663399), ("Red", 0xFF0000), ("Rosy Brown", 0xBC8F8F),
    ("Royal Blue", 0x4169E1), ("Saddle Brown", 0x8B4513),
    ("Salmon", 0xFA8072), ("Sandy Brown", 0xF4A460), ("Sea Green", 0x2E8B57),
    ("Seashell", 0xFFF5EE), ("Sienna", 0xA0522D), ("Silver", 0xC0C0C0),
    ("Sky Blue", 0x87CEEB), ("Slate Blue", 0x6A5ACD),
    ("Slate Gray", 0x708090), ("Snow", 0xFFFAFA), ("Spring Green", 0x00FF7F),
    ("Steel Blue", 0x4682B4), ("Tan", 0xD2B48C), ("Teal", 0x008080),
    ("Thistle", 0xD8BFD8), ("Tomato", 0xFF6347), ("Turquoise", 0x40E0D0),
    ("Violet", 0xEE82EE), ("Wheat", 0xF5DEB3), ("White", 0xFFFFFF),
    ("White Smoke", 0xF5F5F5), ("Yellow", 0xFFFF00), ("Yellow Green", 0x9ACD32),
];
fn nearest_name(c: u32) -> &'static str {
    let (l, a, b) = lab(c);
    CSS.iter().min_by(|x, y| {
        let distance = |v: &(&str, u32)| {
            let (ll, aa, bb) = lab(v.1);
            (l - ll).powi(2) + (a - aa).powi(2) + (b - bb).powi(2)
        };
        distance(x).total_cmp(&distance(y))
    }).map_or("Black", |entry| entry.0)
}
fn colorref(c: u32) -> COLORREF {
    gfx::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
fn readable(c: u32) -> COLORREF {
    if (c >> 16 & 255) * 299 + (c >> 8 & 255) * 587 + (c & 255) * 114 > 140_000 {
        gfx::rgb(0, 0, 0)
    } else {
        gfx::rgb(255, 255, 255)
    }
}
fn shade(c: u32, n: i32) -> u32 {
    let f = |shift: u32| -> u32 {
        let v = (c >> shift & 255) as i32;
        if n >= 0 { (v + (255 - v) * n / 100) as u32 }
        else { (v * (100 + n) / 100) as u32 }
    };
    f(16) << 16 | f(8) << 8 | f(0)
}

struct Overlay {
    vs: RECT,
    shot: Dib,
    editor: HWND,
    point: POINT,
    card: RECT,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    zoom: i32,
    format: usize,
    /// Show what the color is called.
    name: bool,
}
impl Overlay {
    fn sampled(&self) -> u32 {
        let x = (self.point.x - self.vs.left).clamp(0, self.shot.w - 1) as usize;
        let y = (self.point.y - self.vs.top).clamp(0, self.shot.h - 1) as usize;
        let p = self.shot.pixels();
        let i = (y * self.shot.w as usize + x) * 4;
        (p[i + 2] as u32) << 16 | (p[i + 1] as u32) << 8 | p[i] as u32
    }
    fn layout(&self, p: POINT) -> RECT {
        let mon = monitor_info_at(p).rcMonitor;
        let size = CARD_PIXELS * self.cell();
        let w = sc(238, self.dpi).max(size + sc(20, self.dpi));
        let h = size + sc(if self.name { 82 } else { 56 }, self.dpi);
        let gap = sc(24, self.dpi);
        let x = if p.x + gap + w <= mon.right { p.x + gap } else { p.x - gap - w };
        let y = if p.y + gap + h <= mon.bottom { p.y + gap } else { p.y - gap - h };
        gfx::rcw(x - self.vs.left, y - self.vs.top, w, h)
    }
    /// A pixel in the magnifier.
    fn cell(&self) -> i32 {
        (self.zoom * self.dpi as i32 / 96).max(3)
    }
    fn moved(&mut self, hwnd: HWND, p: POINT) {
        if p == self.point && self.card != RECT::default() { return; }
        let old = self.card;
        self.point = p;
        let hm = unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) };
        let dpi = crate::taskbar::monitor_dpi(hm);
        if dpi != self.dpi {
            self.dpi = dpi;
            self.fonts = Fonts::new(dpi);
        }
        self.place(hwnd, old);
    }
    fn place(&mut self, hwnd: HWND, old: RECT) {
        self.card = self.layout(self.point);
        unsafe {
            if old != RECT::default() { InvalidateRect(hwnd, &gfx::inflate(&old, 2, 2), 0); }
            InvalidateRect(hwnd, &gfx::inflate(&self.card, 2, 2), 0);
        }
    }
    fn paint(&mut self, hwnd: HWND) {
        let card = self.card;
        let dpi = self.dpi;
        let cell = self.cell();
        let point = self.point;
        let vs = self.vs;
        let fonts = &self.fonts;
        let shot = &self.shot;
        let (fmt, show_name) = (self.format, self.name);
        let color = self.sampled();
        let t = gfx::theme();
        let mut bb = std::mem::replace(&mut self.bb, gfx::BackBuf::plain());
        gfx::paint(hwnd, &mut bb, |dc, rc| {
            unsafe { BitBlt(dc, 0, 0, rc.right, rc.bottom, shot.dc, 0, 0, SRCCOPY) };
            if card == RECT::default() { return; }
            let s = |v| sc(v, dpi);
            gfx::round_fill(dc, &card, s(8), t.flyout);
            gfx::round_frame(dc, &card, s(8), t.border);
            let size = CARD_PIXELS * cell;
            let left = card.left + (gfx::width(&card) - size) / 2;
            let top = card.top + s(10);
            let px = shot.pixels();
            for dy in -7..=7 {
                for dx in -7..=7 {
                    let x = point.x - vs.left + dx;
                    let y = point.y - vs.top + dy;
                    let col = if x >= 0 && x < shot.w && y >= 0 && y < shot.h {
                        let i = (y as usize * shot.w as usize + x as usize) * 4;
                        gfx::rgb(px[i + 2], px[i + 1], px[i])
                    } else { t.border };
                    gfx::fill(dc, &gfx::rcw(left + (dx + 7) * cell, top + (dy + 7) * cell, cell, cell), col);
                }
            }
            gfx::frame(dc, &gfx::rcw(left + 7 * cell - 1, top + 7 * cell - 1, cell + 2, cell + 2), readable(color));
            let line = top + size + s(8);
            let sw = gfx::rcw(card.left + s(12), line, s(28), s(28));
            gfx::fill(dc, &sw, colorref(color));
            gfx::frame(dc, &sw, t.border);
            gfx::label(dc, &value(fmt, color), &gfx::rc(sw.right + s(8), line, card.right - s(10), line + s(28)), t.text, fonts.bold);
            if show_name {
                gfx::label(dc, nearest_name(color), &gfx::rc(card.left + s(12), line + s(31), card.right - s(12), card.bottom - s(7)), t.dim, fonts.small);
            }
        });
        self.bb = bb;
    }
    fn finish(&mut self, hwnd: HWND, editor: bool) {
        let (color, window) = (self.sampled(), self.editor);
        copy_text(hwnd, &value(self.format, color));
        // (`self` ends with the window)
        unsafe { DestroyWindow(hwnd) };
        if editor {
            post_box(window, WM_COLOR, 0, color);
        } else {
            unsafe { DestroyWindow(window) };
        }
    }
    /// No color: back to the window, if it was open.
    fn cancel(&mut self, hwnd: HWND) {
        let window = self.editor;
        unsafe {
            DestroyWindow(hwnd);
            if SendMessageW(window, WM_COLOR, 1, 0) != 0 {
                ShowWindow(window, SW_SHOWNORMAL);
                force_foreground(window);
            } else {
                DestroyWindow(window);
            }
        }
    }
}
impl Wnd for Overlay {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => { self.paint(hwnd); Some(0) }
            WM_ERASEBKGND => Some(1),
            WM_DPICHANGED => Some(0),
            WM_SETCURSOR => {
                unsafe { SetCursor(LoadCursorW(0, IDC_CROSS)) };
                Some(1)
            }
            WM_MOUSEMOVE => {
                self.moved(hwnd, cursor_pos());
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = hiword(wp) as i16;
                self.zoom = (self.zoom + if d > 0 { 1 } else { -1 }).clamp(4, 16);
                self.place(hwnd, self.card);
                Some(0)
            }
            WM_LBUTTONDOWN => { self.finish(hwnd, true); Some(0) }
            WM_MBUTTONDOWN => { self.finish(hwnd, false); Some(0) }
            WM_RBUTTONDOWN | WM_CLOSE => {
                self.cancel(hwnd);
                Some(0)
            }
            WM_KEYDOWN => {
                match wp as u32 {
                    VK_RETURN | VK_SPACE => self.finish(hwnd, true),
                    VK_ESCAPE => self.cancel(hwnd),
                    VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                        let step = if key_down(VK_SHIFT) { 10 } else { 1 };
                        let (dx, dy) = match wp as u32 {
                            VK_LEFT => (-step, 0), VK_RIGHT => (step, 0),
                            VK_UP => (0, -step), _ => (0, step),
                        };
                        let x = (self.point.x + dx).clamp(self.vs.left, self.vs.right - 1);
                        let y = (self.point.y + dy).clamp(self.vs.top, self.vs.bottom - 1);
                        unsafe { SetCursorPos(x, y) };
                        self.moved(hwnd, POINT { x, y });
                    }
                    _ => {}
                }
                Some(0)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Shade(i32),
    Recent(usize),
    Format(usize),
    Pick,
    Settings,
}
struct Editor {
    color: Option<u32>,
    recent: Vec<u32>,
    formats: Vec<usize>,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    caption: crate::titlebar::Caption,
    hits: Vec<(RECT, Action)>,
    focus: usize,
    /// What is chosen is shown once a key moved it.
    keys: bool,
    /// The list of formats was drawn here.
    list: RECT,
    scroll: gfx::VScroll,
    copied: Option<usize>,
    copied_until: u64,
}
impl Editor {
    fn new(dpi: u32) -> Self {
        let cfg = crate::config::snapshot();
        Self {
            color: None, recent: recent(&cfg.pick_recent),
            formats: listed(&cfg.pick_formats),
            dpi, fonts: Fonts::new(dpi), bb: gfx::BackBuf::plain(),
            caption: crate::titlebar::Caption::new(), hits: Vec::new(),
            focus: 0, keys: false, list: RECT::default(), scroll: gfx::VScroll::default(), copied: None, copied_until: 0,
        }
    }
    fn s(&self, n: i32) -> i32 { sc(n, self.dpi) }
    /// The next one, or the one before; a format out of sight is scrolled to.
    fn step(&mut self, hwnd: HWND, by: usize) {
        if self.hits.is_empty() {
            return;
        }
        self.focus = if self.keys { (self.focus + by) % self.hits.len() } else { self.focus.min(self.hits.len() - 1) };
        self.keys = true;
        if let Some(Action::Format(id)) = self.hits.get(self.focus).map(|h| h.1) {
            let (row, n) = (self.s(39), self.formats.iter().position(|f| *f == id).unwrap_or(0) as i32);
            let (top, bottom) = (n * row - self.scroll.pos, (n + 1) * row - self.scroll.pos);
            if top < 0 {
                self.scroll.by(top);
            } else if bottom > gfx::height(&self.list) {
                self.scroll.by(bottom - gfx::height(&self.list));
            }
        }
        invalidate(hwnd);
    }
    fn remember(&mut self, c: u32) {
        self.color = Some(c);
        self.recent.retain(|x| *x != c);
        self.recent.insert(0, c);
        self.recent.truncate(20);
        save_recent(self.recent.clone());
    }
    fn copy(&mut self, hwnd: HWND, id: usize) {
        if let Some(c) = self.color {
            copy_text(hwnd, &value(id, c));
            self.copied = Some(id);
            self.copied_until = unsafe { GetTickCount64() } + 1100;
            unsafe { SetTimer(hwnd, 1, 1100, std::ptr::null()) };
            invalidate(hwnd);
        }
    }
    fn act(&mut self, hwnd: HWND, a: Action) {
        match a {
            Action::Shade(n) => if let Some(c) = self.color { self.remember(shade(c, n)); },
            Action::Recent(i) => if let Some(c) = self.recent.get(i).copied() { self.color = Some(c); },
            Action::Format(i) => self.copy(hwnd, i),
            Action::Pick => {
                if !open_overlay(hwnd) {
                    unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
                }
            }
            Action::Settings => crate::cpanel::open_own("Tools"),
        }
        invalidate(hwnd);
    }
    fn draw(&mut self, dc: HDC, rc: RECT) {
        let t = gfx::theme();
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        self.hits.clear();
        gfx::fill(dc, &rc, t.bg);
        let head = gfx::rc(0, 0, rc.right, s(42));
        gfx::fill(dc, &head, t.sidebar);
        gfx::label(dc, tr!("Color Picker"), &gfx::rc(s(16), 0, rc.right - crate::titlebar::Caption::width(self.dpi), head.bottom), t.text, self.fonts.title);
        self.caption.layout(&head, self.dpi);
        self.caption.draw(dc, &t, false);
        gfx::hline(dc, 0, rc.right, head.bottom - 1, t.border);
        let Some(color) = self.color else { return };
        let sw = gfx::rc(s(16), head.bottom + s(14), rc.right - s(16), head.bottom + s(106));
        gfx::round_fill(dc, &sw, s(8), colorref(color));
        gfx::label(dc, nearest_name(color), &gfx::rc(sw.left + s(14), sw.top + s(8), sw.right - s(14), sw.bottom - s(8)), readable(color), self.fonts.title);
        let shades = [-40, -25, -12, 0, 12, 25, 40];
        let gap = s(4);
        let cell = (gfx::width(&sw) - gap * 6) / 7;
        let sy = sw.bottom + s(8);
        for (i, n) in shades.into_iter().enumerate() {
            let r = gfx::rcw(sw.left + i as i32 * (cell + gap), sy, cell, s(32));
            gfx::round_fill(dc, &r, s(4), colorref(shade(color, n)));
            self.hits.push((r, Action::Shade(n)));
        }
        let ry = sy + s(46);
        gfx::label(dc, tr!("Recent colors"), &gfx::rc(s(16), ry, rc.right - s(16), ry + s(22)), t.text, self.fonts.bold);
        let rw = (rc.right - s(32) - 9 * s(5)) / 10;
        for (i, c) in self.recent.iter().copied().enumerate() {
            let x = s(16) + (i % 10) as i32 * (rw + s(5));
            let y = ry + s(25) + (i / 10) as i32 * s(29);
            let r = gfx::rcw(x, y, rw, s(24));
            gfx::round_fill(dc, &r, s(4), colorref(c));
            if c == color { gfx::round_frame(dc, &r, s(4), t.accent); }
            self.hits.push((r, Action::Recent(i)));
        }
        let list_top = ry + s(90);
        let foot = rc.bottom - s(58);
        let list = gfx::rc(s(12), list_top, rc.right - s(12), foot);
        self.list = list;
        let rowh = s(39);
        self.scroll.set(self.formats.len() as i32 * rowh, gfx::height(&list));
        let saved = unsafe { SaveDC(dc) };
        unsafe { IntersectClipRect(dc, list.left, list.top, list.right, list.bottom) };
        for (n, id) in self.formats.iter().copied().enumerate() {
            let y = list.top + n as i32 * rowh - self.scroll.pos;
            let r = gfx::rc(list.left, y, list.right, y + rowh - s(3));
            // (the ones out of sight too, for the keys)
            let seen = gfx::rc(r.left, r.top.clamp(list.top, list.bottom), r.right, r.bottom.clamp(list.top, list.bottom));
            let chosen = self.keys && self.hits.len() == self.focus;
            self.hits.push((seen, Action::Format(id)));
            if r.bottom <= list.top || r.top >= list.bottom { continue; }
            gfx::round_fill(dc, &r, s(5), if chosen { t.sel } else { t.surface });
            gfx::label(dc, NAMES[id], &gfx::rc(r.left + s(10), r.top, r.left + s(85), r.bottom), t.dim, self.fonts.small);
            gfx::label(dc, &value(id, color), &gfx::rc(r.left + s(88), r.top, r.right - s(76), r.bottom), t.text, self.fonts.ui);
            let copied = self.copied == Some(id) && unsafe { GetTickCount64() } < self.copied_until;
            gfx::label(dc, if copied { tr!("Copied") } else { tr!("Copy") }, &gfx::rc(r.right - s(72), r.top, r.right - s(8), r.bottom), t.accent, self.fonts.small);
        }
        unsafe { RestoreDC(dc, saved) };
        self.scroll.draw(dc, &gfx::rc(list.right - s(8), list.top, list.right, list.bottom), &t, self.dpi);
        gfx::hline(dc, 0, rc.right, foot, t.border);
        let bw = (rc.right - s(44)) / 2;
        for (i, (a, label)) in [(Action::Pick, tr!("Pick another")), (Action::Settings, tr!("Settings"))].into_iter().enumerate() {
            let r = gfx::rcw(s(16) + i as i32 * (bw + s(12)), foot + s(10), bw, s(36));
            gfx::round_fill(dc, &r, s(5), if i == 0 { t.accent } else { t.surface });
            gfx::text(dc, label, &r, if i == 0 { t.accent_text } else { t.text }, self.fonts.bold, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            self.hits.push((r, a));
        }
        if let Some((r, _)) = self.hits.get(self.focus).filter(|_| self.keys) {
            gfx::frame(dc, &gfx::inflate(r, 2, 2), t.accent);
        }
    }
    fn action_at(&self, x: i32, y: i32) -> Option<Action> {
        self.hits.iter().rev().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, a)| *a)
    }
}
impl Wnd for Editor {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                crate::app::register(hwnd);
                set_window_icon(hwnd, ICON_APP);
                set_dark_titlebar(hwnd, gfx::theme().dark);
                let dpi = dpi_of(hwnd);
                if dpi != self.dpi { self.dpi = dpi; self.fonts = Fonts::new(dpi); }
                Some(0)
            }
            crate::titlebar::WM_NCCALCSIZE => Some(unsafe { crate::titlebar::calc_size(hwnd, wp, lp) }),
            WM_NCHITTEST => {
                let r = unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
                if r != crate::titlebar::HTCLIENT { return Some(r); }
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                if p.y < self.s(42) {
                    let button = self.caption.hit(p.x, p.y);
                    Some(if button == crate::titlebar::Btn::None { crate::titlebar::HTCAPTION } else { button.ht() })
                } else { Some(r) }
            }
            crate::titlebar::WM_NCMOUSEMOVE => {
                let hot = crate::titlebar::Btn::from_ht(wp);
                if hot != self.caption.hover {
                    self.caption.hover = hot;
                    invalidate(hwnd);
                }
                crate::titlebar::Caption::track(hwnd);
                None
            }
            crate::titlebar::WM_NCMOUSELEAVE => {
                self.caption.hover = crate::titlebar::Btn::None;
                invalidate(hwnd);
                None
            }
            WM_PAINT => {
                let mut bb = std::mem::replace(&mut self.bb, gfx::BackBuf::plain());
                gfx::paint(hwnd, &mut bb, |dc, rc| self.draw(dc, rc));
                self.bb = bb;
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_COLOR if wp == 1 => Some(self.color.is_some() as isize),
            WM_COLOR => {
                let c = *unsafe { take_box::<u32>(lp) };
                self.remember(c);
                unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) };
                force_foreground(hwnd);
                invalidate(hwnd);
                Some(0)
            }
            WM_PICK_AGAIN => {
                if unsafe { IsWindowVisible(hwnd) } != 0 {
                    if !open_overlay(hwnd) { unsafe { ShowWindow(hwnd, SW_SHOWNORMAL) }; }
                }
                Some(0)
            }
            WM_TIMER if wp == 1 => {
                unsafe { KillTimer(hwnd, 1) };
                self.copied = None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                if let Some(a) = self.action_at(x_of(lp), y_of(lp)) { self.act(hwnd, a); }
                Some(0)
            }
            WM_RBUTTONDOWN => {
                if let Some(Action::Recent(i)) = self.action_at(x_of(lp), y_of(lp)) {
                    if i < self.recent.len() {
                        self.recent.remove(i);
                        save_recent(self.recent.clone());
                        invalidate(hwnd);
                    }
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                self.scroll.by(-((hiword(wp) as i16 as i32) * self.s(96) / 120));
                invalidate(hwnd);
                Some(0)
            }
            WM_KEYDOWN => {
                match wp as u32 {
                    VK_ESCAPE => unsafe { DestroyWindow(hwnd); },
                    VK_TAB | VK_RIGHT | VK_DOWN => {
                        let back = wp as u32 == VK_TAB && key_down(VK_SHIFT);
                        self.step(hwnd, if back { self.hits.len().max(1) - 1 } else { 1 });
                    }
                    VK_LEFT | VK_UP => self.step(hwnd, self.hits.len().max(1) - 1),
                    VK_RETURN | VK_SPACE if self.keys => {
                        if let Some((_, a)) = self.hits.get(self.focus).copied() { self.act(hwnd, a); }
                    }
                    0x43 if key_down(VK_CONTROL) => {
                        if let Some(id) = self.formats.first().copied() { self.copy(hwnd, id); }
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, gfx::width(r), gfx::height(r), SWP_NOZORDER | SWP_NOACTIVATE) };
                invalidate(hwnd);
                Some(0)
            }
            crate::app::WM_APP_CONFIG => {
                let c = crate::config::snapshot();
                self.formats = listed(&c.pick_formats);
                self.recent = recent(&c.pick_recent);
                self.focus = self.focus.min(self.hits.len().saturating_sub(1));
                invalidate(hwnd);
                Some(0)
            }
            crate::app::WM_APP_THEME => {
                set_dark_titlebar(hwnd, gfx::theme().dark);
                invalidate(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn color_formats() {
        let c = 0xffe4b5;
        assert_eq!(value(0, c), "ffe4b5");
        assert_eq!(value(1, c), "rgb(255, 228, 181)");
        assert_eq!(value(2, c), "hsl(38, 100%, 85%)");
        assert_eq!(value(3, c), "hsv(38, 29%, 100%)");
        assert_eq!(value(4, c), "cmyk(0%, 11%, 29%, 0%)");
        assert_eq!(value(5, c), "hsb(38, 29%, 100%)");
        for id in 6..13 { assert!(!value(id, c).is_empty()); }
        assert_eq!(value(13, c), "(1f, 0.894f, 0.71f, 1f)");
        assert_eq!(value(14, c), "16770229");
        assert_eq!(value(15, c), "0xFFFFE4B5");
    }
    #[test]
    fn endpoints_and_name() {
        assert_eq!(value(0, 0), "000000");
        assert_eq!(value(0, 0xffffff), "ffffff");
        assert_eq!(value(1, 0x808080), "rgb(128, 128, 128)");
        assert_eq!(value(1, 0x0000ff), "rgb(0, 0, 255)");
        assert_eq!(nearest_name(0xffe4b5), "Moccasin");
    }
}
