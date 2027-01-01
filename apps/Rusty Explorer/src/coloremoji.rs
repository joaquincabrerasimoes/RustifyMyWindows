//! Emoji in color wherever text is drawn. GDI only draws them in one color, so a text with an emoji in it is laid out
//! and drawn by DirectWrite instead (with the font, the colors and the DT_ flags it was asked with), on a picture of
//! its own that then goes where the text would. `sys::DrawTextW` and `sys::GetTextExtentPoint32W` come here by
//! themselves; a text without emoji never does. Where DirectWrite can't be used, GDI draws it as before.
//!
//! The boxes the user types in are Windows' own and draw by themselves: `edit` paints the color one over each emoji.
use crate::emoji::{ColorF, Com, Guid, RectF, RenderProps, D2D_FACTORY, DWRITE_FACTORY};
use crate::sys::*;
use crate::util::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ops::Range;
use std::ptr::null_mut;
use std::sync::Mutex;

// ------------------------------------------------------------------ finding them
/// The character at `i`, and how many units it takes.
fn char_at(s: &[u16], i: usize) -> (u32, usize) {
    match (s[i], s.get(i + 1)) {
        (a @ 0xD800..=0xDBFF, Some(&b @ 0xDC00..=0xDFFF)) => (0x10000 + ((a as u32 & 0x3FF) << 10 | (b as u32 & 0x3FF)), 2),
        (a, _) => (a as u32, 1),
    }
}
/// The old characters that are emoji by themselves (Emoji_Presentation in Unicode). The others, like a heart or a
/// telephone, are only with U+FE0F after them.
fn old_emoji(c: u32) -> bool {
    matches!(c, 0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1
        | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705
        | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55)
}
/// Where the emoji that starts at `i` ends; None: there is none.
fn emoji_end(s: &[u16], i: usize) -> Option<usize> {
    let (c, n) = char_at(s, i);
    let next = s.get(i + n).copied().unwrap_or(0);
    let flag = |c: u32| (0x1F1E6..=0x1F1FF).contains(&c);
    let starts = next != 0xFE0E && ((0x1F000..=0x1FBFF).contains(&c) || old_emoji(c) || (next == 0xFE0F && c > 0x20));
    if !starts {
        return None;
    }
    let mut at = i + n;
    if flag(c) {
        // two letters are a flag
        if at < s.len() && flag(char_at(s, at).0) {
            at += 2;
        }
        return Some(at);
    }
    while at < s.len() {
        let (c, n) = char_at(s, at);
        match c {
            // as an emoji, in a key, the tones of the skin, the letters of a regional flag
            0xFE0F | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F => at += n,
            // joined with the next one
            0x200D if at + 1 < s.len() => at += 1 + char_at(s, at + 1).1,
            _ => break,
        }
    }
    Some(at)
}
fn all(s: &[u16]) -> Vec<Range<usize>> {
    let (mut out, mut i) = (vec![], 0);
    while i < s.len() {
        match emoji_end(s, i) {
            Some(end) => {
                out.push(i..end);
                i = end;
            }
            None => i += char_at(s, i).1,
        }
    }
    out
}
/// Is there any? Nearly every text says no at once: this runs for all that is drawn.
pub fn any(s: &[u16]) -> bool {
    s.iter().any(|&u| (0xD83C..=0xD83E).contains(&u) || u == 0xFE0F || (0x231A..=0x2B55).contains(&u)) && (0..s.len()).any(|i| emoji_end(s, i).is_some())
}

// ------------------------------------------------------------------ DirectWrite
#[link(name = "gdi32")]
extern "system" {
    fn GetCurrentObject(dc: HDC, kind: u32) -> HANDLE;
    #[link_name = "GetObjectW"]
    fn object_info(h: HANDLE, n: i32, out: *mut c_void) -> i32;
    fn GetTextColor(dc: HDC) -> u32;
    fn GetBkMode(dc: HDC) -> i32;
    fn SetWindowOrgEx(dc: HDC, x: i32, y: i32, old: *mut POINT) -> BOOL;
    #[link_name = "GetTextMetricsW"]
    fn text_metrics(dc: HDC, out: *mut i32) -> BOOL;
}

/// LOGFONTW, as bytes: what a picture is kept by.
type Font = [u8; 92];

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: Vec<u16>,
    font: Font,
    color: u32,
    flags: u32,
    size: (i32, i32),
}
struct Picture {
    bitmap: HBITMAP,
    used: u64,
}
/// One for the process, behind a lock: a thread that ends must not take it down.
struct Writer {
    dwrite: Com,
    interop: Com,
    target: Com,
    brush: Com,
    dc: HDC,
    kept: HashMap<Key, Picture>,
    bytes: usize,
    now: u64,
}
unsafe impl Send for Writer {}

enum State {
    New,
    Missing,
    There(Writer),
}
static WRITER: Mutex<State> = Mutex::new(State::New);

fn with<T>(f: impl FnOnce(&mut Writer) -> Option<T>) -> Option<T> {
    let mut s = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(*s, State::New) {
        *s = unsafe { Writer::new() }.map_or(State::Missing, State::There);
    }
    match &mut *s {
        State::There(w) => f(w),
        _ => None,
    }
}

type This = *mut c_void;
type Out = *mut *mut c_void;
/// The object a function gives, if it does.
unsafe fn made(f: impl FnOnce(Out) -> i32) -> Option<Com> {
    let mut p = null_mut();
    let hr = f(&mut p);
    (hr >= 0 && !p.is_null()).then(|| Com(p))
}

/// Bitmaps kept at most: about 8 MB.
const MOST: usize = 8 << 20;

/// The words of a text with its font, ready to be drawn.
struct Layout {
    layout: Com,
    line: i32,
}
#[repr(C)]
#[derive(Default)]
struct Metrics {
    left: f32,
    top: f32,
    width: f32,
    with_spaces: f32,
    height: f32,
    layout_w: f32,
    layout_h: f32,
    bidi: u32,
    lines: u32,
}
#[repr(C)]
struct Point2(f32, f32);
#[repr(C)]
struct Span(u32, u32);
#[repr(C)]
struct Trimming(u32, u32, u32);

impl Writer {
    unsafe fn new() -> Option<Writer> {
        let d2d: unsafe extern "system" fn(u32, *const Guid, *const c_void, Out) -> i32 = std::mem::transmute(dynproc("d2d1.dll", b"D2D1CreateFactory\0")?);
        let dw: unsafe extern "system" fn(u32, *const Guid, Out) -> i32 = std::mem::transmute(dynproc("dwrite.dll", b"DWriteCreateFactory\0")?);
        // (1: several threads use it)
        let factory = made(|o| d2d(1, &D2D_FACTORY, std::ptr::null(), o))?;
        let dwrite = made(|o| dw(0, &DWRITE_FACTORY, o))?;
        let interop = made(|o| dwrite.method::<unsafe extern "system" fn(This, Out) -> i32>(17)(dwrite.0, o))?;
        // without the graphics card: these are small pictures, and it would take its memory
        let props = RenderProps { kind: 1, format: 87, alpha: 1, dpi_x: 96.0, dpi_y: 96.0, usage: 0, level: 0 };
        let target = made(|o| factory.method::<unsafe extern "system" fn(This, *const RenderProps, Out) -> i32>(16)(factory.0, &props, o))?;
        let white = ColorF(1.0, 1.0, 1.0, 1.0);
        let brush = made(|o| target.method::<unsafe extern "system" fn(This, *const ColorF, *const c_void, Out) -> i32>(8)(target.0, &white, std::ptr::null(), o))?;
        // the colored edges of ClearType need the background: gray ones
        target.method::<unsafe extern "system" fn(This, u32)>(34)(target.0, 2);
        let dc = CreateCompatibleDC(0);
        (dc != 0).then(|| Writer { dwrite, interop, target, brush, dc, kept: HashMap::new(), bytes: 0, now: 0 })
    }

    /// The font of a DC in DirectWrite, with the lines of GDI.
    unsafe fn format(&self, dc: HDC, font: &Font) -> Option<(Com, i32)> {
        let mut tm = [0i32; 20];
        if text_metrics(dc, tm.as_mut_ptr()) == 0 || tm[0] <= 0 {
            return None;
        }
        // tmHeight, tmAscent, tmDescent, tmInternalLeading
        let (line, ascent, leading) = (tm[0], tm[1], tm[3]);
        let f = made(|o| self.interop.method::<unsafe extern "system" fn(This, *const u8, Out) -> i32>(3)(self.interop.0, font.as_ptr(), o))?;
        let family = made(|o| f.method::<unsafe extern "system" fn(This, Out) -> i32>(3)(f.0, o))?;
        let names = made(|o| family.method::<unsafe extern "system" fn(This, Out) -> i32>(6)(family.0, o))?;
        let mut name = [0u16; 128];
        if names.method::<unsafe extern "system" fn(This, u32, *mut u16, u32) -> i32>(8)(names.0, 0, name.as_mut_ptr(), name.len() as u32) < 0 {
            return None;
        }
        let of = |slot: usize| f.method::<unsafe extern "system" fn(This) -> u32>(slot)(f.0);
        let (weight, stretch, style) = (of(4), of(5), of(6));
        let size = (line - leading).max(1) as f32;
        let format = made(|o| {
            self.dwrite.method::<unsafe extern "system" fn(This, *const u16, This, u32, u32, u32, f32, *const u16, Out) -> i32>(15)(self.dwrite.0, name.as_ptr(), null_mut(), weight, style, stretch, size, wz("en-US").as_ptr(), o)
        })?;
        // every line as high as in GDI, whatever the font of the emoji says
        format.method::<unsafe extern "system" fn(This, u32, f32, f32) -> i32>(10)(format.0, 1, line as f32, ascent as f32);
        Some((format, line))
    }

    unsafe fn layout(&self, dc: HDC, font: &Font, text: &[u16], flags: u32, w: i32, h: i32) -> Option<Layout> {
        let (format, line) = self.format(dc, font)?;
        let (text, cue) = plain(text, flags);
        let set = |slot: usize, v: u32| format.method::<unsafe extern "system" fn(This, u32) -> i32>(slot)(format.0, v);
        set(3, if flags & DT_CENTER != 0 { 2 } else if flags & DT_RIGHT != 0 { 1 } else { 0 });
        if flags & DT_SINGLELINE != 0 {
            set(4, if flags & DT_VCENTER != 0 { 2 } else if flags & DT_BOTTOM != 0 { 1 } else { 0 });
        }
        set(5, (flags & DT_SINGLELINE != 0 || flags & DT_WORDBREAK == 0) as u32);
        if flags & (DT_END_ELLIPSIS | DT_WORD_ELLIPSIS | DT_PATH_ELLIPSIS) != 0 {
            if let Some(dots) = made(|o| self.dwrite.method::<unsafe extern "system" fn(This, This, Out) -> i32>(20)(self.dwrite.0, format.0, o)) {
                format.method::<unsafe extern "system" fn(This, *const Trimming, This) -> i32>(9)(format.0, &Trimming(1, 0, 0), dots.0);
            }
        }
        // as wide as GDI makes it
        let layout = made(|o| {
            self.dwrite.method::<unsafe extern "system" fn(This, *const u16, u32, This, f32, f32, f32, *const c_void, BOOL, Out) -> i32>(19)(self.dwrite.0, text.as_ptr(), text.len() as u32, format.0, w as f32, h as f32, 1.0, std::ptr::null(), 0, o)
        })?;
        if let Some(at) = cue {
            layout.method::<unsafe extern "system" fn(This, BOOL, Span) -> i32>(36)(layout.0, 1, Span(at as u32, 1));
        }
        Some(Layout { layout, line })
    }

    /// Width and height.
    unsafe fn measure(&self, dc: HDC, font: &Font, text: &[u16], flags: u32, w: i32) -> Option<(i32, i32)> {
        // (alignment and dots don't change how large it is)
        let l = self.layout(dc, font, text, flags & (DT_WORDBREAK | DT_SINGLELINE | DT_NOPREFIX | HIDEPREFIX), w, 100_000)?;
        let mut m = Metrics::default();
        if l.layout.method::<unsafe extern "system" fn(This, *mut Metrics) -> i32>(60)(l.layout.0, &mut m) < 0 {
            return None;
        }
        Some((m.with_spaces.ceil() as i32, m.lines.max(1) as i32 * l.line))
    }

    /// The text as a picture of `size` and `pad` around it.
    unsafe fn paint(&mut self, dc: HDC, key: &Key, pad: i32) -> Option<HBITMAP> {
        self.now += 1;
        if let Some(p) = self.kept.get_mut(key) {
            p.used = self.now;
            return Some(p.bitmap);
        }
        let (w, h) = (key.size.0 + 2 * pad, key.size.1 + 2 * pad);
        let l = self.layout(dc, &key.font, &key.text, key.flags, key.size.0, key.size.1)?;
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        (bi.bmiHeader.biWidth, bi.bmiHeader.biHeight) = (w, -h);
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(self.dc, &bi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bitmap == 0 {
            return None;
        }
        let old = SelectObject(self.dc, bitmap);
        let t = &self.target;
        let all = RECT { left: 0, top: 0, right: w, bottom: h };
        let mut ok = t.method::<unsafe extern "system" fn(This, HDC, *const RECT) -> i32>(57)(t.0, self.dc, &all) >= 0;
        if ok {
            let part = |n: u32| (key.color >> n & 255) as f32 / 255.0;
            self.brush.method::<unsafe extern "system" fn(This, *const ColorF)>(8)(self.brush.0, &ColorF(part(0), part(8), part(16), 1.0));
            t.method::<unsafe extern "system" fn(This)>(48)(t.0);
            t.method::<unsafe extern "system" fn(This, *const ColorF)>(47)(t.0, &ColorF(0.0, 0.0, 0.0, 0.0));
            // GDI leaves out a last line that is cut
            let whole = if key.flags & DT_EDITCONTROL != 0 && key.flags & DT_SINGLELINE == 0 { (key.size.1 / l.line).max(1) * l.line } else { h };
            t.method::<unsafe extern "system" fn(This, *const RectF, u32)>(45)(t.0, &RectF(0.0, 0.0, w as f32, whole.min(h) as f32), 0);
            // 4: the layers of a font with colors
            t.method::<unsafe extern "system" fn(This, Point2, This, This, u32)>(28)(t.0, Point2(pad as f32, pad as f32), l.layout.0, self.brush.0, 4);
            t.method::<unsafe extern "system" fn(This)>(46)(t.0);
            ok = t.method::<unsafe extern "system" fn(This, *mut u64, *mut u64) -> i32>(49)(t.0, null_mut(), null_mut()) >= 0;
        }
        GdiFlush();
        SelectObject(self.dc, old);
        if !ok {
            DeleteObject(bitmap);
            return None;
        }
        self.bytes += (w * h * 4) as usize;
        self.kept.insert(key.clone(), Picture { bitmap, used: self.now });
        while self.bytes > MOST && self.kept.len() > 1 {
            let Some(k) = self.kept.iter().min_by_key(|(_, p)| p.used).map(|(k, _)| k.clone()) else { break };
            if let Some(p) = self.kept.remove(&k) {
                let pad = pad_of(k.flags);
                self.bytes = self.bytes.saturating_sub(((k.size.0 + 2 * pad) * (k.size.1 + 2 * pad) * 4) as usize);
                DeleteObject(p.bitmap);
            }
        }
        Some(bitmap)
    }
}
const HIDEPREFIX: u32 = 0x100000;

fn pad_of(flags: u32) -> i32 {
    if flags & DT_NOCLIP != 0 { 4 } else { 0 }
}
/// The text without the & of the shortcuts, and which letter is underlined.
fn plain(s: &[u16], flags: u32) -> (Vec<u16>, Option<usize>) {
    let (mut out, mut cue) = (Vec::with_capacity(s.len()), None);
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'&' as u16 && flags & DT_NOPREFIX == 0 && i + 1 < s.len() {
            i += 1;
            if s[i] != b'&' as u16 {
                cue = Some(out.len());
            }
        }
        // one line has no breaks
        out.push(if flags & DT_SINGLELINE != 0 && matches!(s[i], 10 | 13) { 32 } else { s[i] });
        i += 1;
    }
    (out, cue.filter(|_| flags & HIDEPREFIX == 0))
}
unsafe fn font_of(dc: HDC) -> Option<Font> {
    let mut font: Font = [0; 92];
    (object_info(GetCurrentObject(dc, 6 /*OBJ_FONT*/), 92, font.as_mut_ptr() as *mut c_void) != 0).then_some(font)
}

/// DrawTextW for a text with emoji: the height of the text. None: GDI has to do it.
pub unsafe fn draw(dc: HDC, s: &[u16], r: &mut RECT, flags: u32) -> Option<i32> {
    let font = font_of(dc)?;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if flags & DT_CALCRECT != 0 {
        let wrap = flags & DT_WORDBREAK != 0 && flags & DT_SINGLELINE == 0;
        let (tw, th) = with(|x| x.measure(dc, &font, s, flags, if wrap { w.max(1) } else { 100_000 }))?;
        (r.right, r.bottom) = (r.left + tw, r.top + th);
        return Some(th);
    }
    if GetBkMode(dc) != 1 || w <= 0 || h <= 0 || w as i64 * h as i64 > 4_000_000 {
        return None;
    }
    let pad = pad_of(flags);
    let key = Key { text: s.to_vec(), font, color: GetTextColor(dc) & 0xFF_FFFF, flags, size: (w, h) };
    with(|x| {
        let bitmap = x.paint(dc, &key, pad)?;
        let (bw, bh) = (w + 2 * pad, h + 2 * pad);
        let old = SelectObject(x.dc, bitmap);
        let ok = AlphaBlend(dc, r.left - pad, r.top - pad, bw, bh, x.dc, 0, 0, bw, bh, BLENDFUNCTION { BlendOp: AC_SRC_OVER, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA }) != 0;
        SelectObject(x.dc, old);
        ok.then_some(h)
    })
}
/// How wide and high it is on one line. None: ask GDI.
pub unsafe fn extent(dc: HDC, s: &[u16]) -> Option<(i32, i32)> {
    let font = font_of(dc)?;
    with(|x| x.measure(dc, &font, s, DT_SINGLELINE | DT_NOPREFIX, 100_000))
}

// ------------------------------------------------------------------ the boxes the user types in
/// Emoji in color in an EDIT. (A box for a password is left alone.)
pub fn edit(h: HWND) {
    unsafe {
        if h != 0 && GetWindowLongPtrW(h, GWL_STYLE) as u32 & ES_PASSWORD == 0 {
            SetWindowSubclass(h, edit_proc, 0x7F, 0);
        }
    }
}
unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    let r = DefSubclassProc(h, msg, wp, lp);
    // it also draws outside of WM_PAINT, right when something changes
    let draws = match msg {
        WM_PAINT | WM_CHAR | WM_KEYDOWN | WM_SETTEXT | WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | WM_TIMER | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEWHEEL => true,
        // selecting with the mouse: MK_LBUTTON
        WM_MOUSEMOVE => wp & 1 != 0,
        // EM_SETSEL to EM_REPLACESEL; cut, paste, delete and undo; WM_IME_COMPOSITION; WM_HSCROLL, WM_VSCROLL
        0xB1..=0xC2 | 0xC7 => matches!(msg, 0xB1 | 0xB3..=0xB7 | 0xC2 | 0xC7),
        0x300 | 0x302..=0x304 | 0x10F | 0x114 | 0x115 => true,
        _ => false,
    };
    if draws && IsWindow(h) != 0 && IsWindowVisible(h) != 0 {
        #[link(name = "user32")]
        extern "system" {
            fn HideCaret(h: HWND) -> BOOL;
            fn ShowCaret(h: HWND) -> BOOL;
        }
        let text = content(h);
        if any(&text) {
            let hidden = HideCaret(h) != 0;
            let dc = GetDC(h);
            paint_edit(h, dc, &text);
            ReleaseDC(h, dc);
            if hidden {
                ShowCaret(h);
            }
        }
    }
    r
}
unsafe fn content(h: HWND) -> Vec<u16> {
    let n = GetWindowTextLengthW(h);
    // a long text takes too long to look at on every key
    if n <= 0 || n > 20_000 {
        return vec![];
    }
    let mut b = vec![0u16; n as usize + 1];
    let got = GetWindowTextW(h, b.as_mut_ptr(), n + 1).max(0) as usize;
    b.truncate(got);
    b
}
/// The color emoji of an EDIT over the ones it drew.
unsafe fn paint_edit(h: HWND, dc: HDC, text: &[u16]) {
    const WM_GETFONT: u32 = 0x31;
    const EM_GETSEL: u32 = 0xB0;
    const EM_GETRECT: u32 = 0xB2;
    const EM_POSFROMCHAR: u32 = 0xD6;
    let place = |i: usize| match SendMessageW(h, EM_POSFROMCHAR, i, 0) {
        -1 => None,
        p => Some((p as i16 as i32, (p >> 16) as i16 as i32)),
    };
    let saved = SaveDC(dc);
    let mut inside = RECT::default();
    SendMessageW(h, EM_GETRECT, 0, &mut inside as *mut RECT as isize);
    IntersectClipRect(dc, inside.left, inside.top, inside.right, inside.bottom);
    let (mut from, mut to) = (0u32, 0u32);
    SendMessageW(h, EM_GETSEL, &mut from as *mut u32 as usize, &mut to as *mut u32 as isize);
    let selected = GetFocus() == h;
    SelectObject(dc, SendMessageW(h, WM_GETFONT, 0, 0));
    // (the parent also sets the colors of the text)
    let back = SendMessageW(GetParent(h), if IsWindowEnabled(h) != 0 { WM_CTLCOLOREDIT } else { WM_CTLCOLORSTATIC }, dc as usize, h);
    SetBkMode(dc, TRANSPARENT);
    let mut tm = [0i32; 20];
    text_metrics(dc, tm.as_mut_ptr());
    for e in all(text) {
        let Some((x, y)) = place(e.start) else { continue };
        if x > inside.right || y > inside.bottom || y + tm[0] < inside.top {
            continue;
        }
        // where the next one starts; the last one, or one at the end of its line, as wide as Windows drew it
        let end = place(e.end).filter(|p| p.1 == y && p.0 > x).map(|p| p.0).unwrap_or_else(|| {
            let mut sz = SIZE::default();
            raw_extent(dc, text[e.clone()].as_ptr(), e.len() as i32, &mut sz);
            x + sz.cx
        });
        let mut r = RECT { left: x, top: y, right: end, bottom: y + tm[0] };
        if selected && (from as usize) <= e.start && e.end <= to as usize {
            FillRect(dc, &r, 14 /*COLOR_HIGHLIGHT + 1*/);
        } else if back != 0 {
            FillRect(dc, &r, back);
        } else {
            FillRect(dc, &r, 6 /*COLOR_WINDOW + 1*/);
        }
        draw(dc, &text[e], &mut r, DT_SINGLELINE | DT_CENTER | DT_NOPREFIX | DT_NOCLIP);
    }
    RestoreDC(dc, saved);
}

/// Texts with emoji on dark and light, and a box to type in, as a picture (`--emoji-shot`).
pub fn screenshot(path: &str) {
    use crate::gfx;
    gfx::draw_to_png(path, 560, 420, |dc, r| unsafe {
        let f = gfx::Fonts::new(96);
        for (i, (back, ink)) in [(gfx::rgb(32, 32, 32), gfx::rgb(240, 240, 240)), (gfx::rgb(250, 250, 250), gfx::rgb(26, 26, 26))].into_iter().enumerate() {
            let x = i as i32 * 280;
            gfx::fill(dc, &gfx::rc(x, 0, x + 280, r.bottom), back);
            for (n, s) in ["Plain text gjpq", "Run \"\u{1F604}\" gjpq", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} family \u{1F44D}\u{1F3FD} \u{1F1FA}\u{1F1FE} \u{2764}\u{FE0F} 1\u{FE0F}\u{20E3} \u{2615}", "A long name that is cut \u{1F389}\u{1F389}\u{1F389}\u{1F389}.txt"].into_iter().enumerate() {
                let y = 8 + n as i32 * 28;
                gfx::label(dc, s, &gfx::rc(x + 12, y, x + 232, y + 24), ink, f.ui);
            }
            gfx::text(dc, "Wrapped \u{1F680} over several lines, as in a notification \u{1F514} with what somebody wrote \u{1F602}", &gfx::rc(x + 12, 126, x + 232, 200), ink, f.ui, DT_WORDBREAK | DT_EDITCONTROL);
            gfx::text(dc, "centered \u{1F31E}", &gfx::rc(x + 12, 206, x + 268, 236), ink, f.title, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        }
        // not shown: painted into the picture
        let h = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("Typed \u{1F604} here \u{1F44D}").as_ptr(), WS_POPUP | ES_AUTOHSCROLL, 0, 0, 240, 24, 0, 0, hinst(), null_mut());
        if h != 0 {
            SendMessageW(h, WM_SETFONT, f.ui as usize, 0);
            let saved = SaveDC(dc);
            SetWindowOrgEx(dc, -12, -260, null_mut());
            // WM_PRINTCLIENT, PRF_CLIENT | PRF_ERASEBKGND
            SendMessageW(h, 0x318, dc as usize, 12);
            paint_edit(h, dc, &content(h));
            RestoreDC(dc, saved);
            DestroyWindow(h);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(s: &str) -> Vec<String> {
        let w = w(s);
        assert_eq!(any(&w), !all(&w).is_empty(), "{s}");
        all(&w).into_iter().map(|r| String::from_utf16_lossy(&w[r])).collect()
    }
    #[test]
    fn emoji_in_a_text() {
        for s in ["", "plain", "año 1#2*", "\u{2764} text", "\u{E700}\u{F6FA}", "\u{1F604}\u{FE0E}", "\u{2192} \u{2026} \u{25CF}", "\u{20BB7}"] {
            assert!(found(s).is_empty(), "{s}");
        }
        assert_eq!(found("a\u{1F604}b\u{2615}"), ["\u{1F604}", "\u{2615}"]);
        for one in ["\u{1F44D}\u{1F3FD}", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", "\u{2764}\u{FE0F}", "1\u{FE0F}\u{20E3}", "\u{1F1FA}\u{1F1FE}", "\u{1F3F4}\u{E0067}\u{E0062}\u{E007F}"] {
            assert_eq!(found(&format!("x{one}y")), [one]);
        }
        assert_eq!(found("\u{1F1FA}\u{1F1FE}\u{1F1E6}\u{1F1F7}").len(), 2);
    }
}
