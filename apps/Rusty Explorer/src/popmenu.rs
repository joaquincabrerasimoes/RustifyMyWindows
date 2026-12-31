//! Fluent style popup menus drawn by Rusty Explorer (used by the custom context
//! menu and its editor). Behaves like TrackPopupMenu: `track` runs a modal loop
//! and returns the chosen id. Cascading and lazily built submenus, keyboard
//! navigation (arrows, Home/End, Enter, Esc, mnemonics), mouse wheel scrolling
//! for menus taller than the screen, per-monitor DPI and light/dark themes.
use crate::gfx::{self, g, sc, BackBuf, Fonts, Theme};
use crate::icons;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::cell::Cell;

const DT_HIDEPREFIX: u32 = 0x0010_0000;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWCP_ROUNDSMALL: u32 = 3;
const SPI_GETMENUSHOWDELAY: u32 = 0x006A;
const WM_NCLBUTTONDOWN_: u32 = 0x00A1;
const WM_NCRBUTTONDOWN_: u32 = 0x00A4;
const WM_NCMBUTTONDOWN_: u32 = 0x00A7;
const WM_NCMOUSEMOVE_: u32 = 0x00A0;
const WM_LBUTTONUP_: u32 = 0x0202;
const WM_RBUTTONUP_: u32 = 0x0205;
const WM_MBUTTONUP_: u32 = 0x0208;
const WM_MOUSEMOVE_: u32 = 0x0200;
const WM_LBUTTONDOWN_: u32 = 0x0201;
const WM_KEYDOWN_: u32 = 0x0100;
const WM_SYSKEYUP_: u32 = 0x0105;
const WM_QUIT_: u32 = 0x0012;
const T_OPEN: usize = 1;
const T_WATCH: usize = 2;

#[repr(C)]
struct BITMAP {
    bm_type: i32,
    width: i32,
    height: i32,
    width_bytes: i32,
    planes: u16,
    bits_pixel: u16,
    bits: *mut c_void,
}
#[link(name = "gdi32")]
extern "system" {
    fn GetObjectW(h: HGDIOBJ, n: i32, out: *mut c_void) -> i32;
}

/// What is drawn in the icon column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    None,
    /// Segoe Fluent Icons / MDL2 code point.
    Glyph(char),
    /// Index in the system image list (small icons).
    Sys(i32),
    /// A bitmap owned by somebody else (native menu items). 32 bpp is alpha blended.
    Bitmap(HBITMAP),
    /// An icon owned by somebody else (caches).
    HIcon(HICON),
}

#[derive(Clone, Debug)]
pub enum Sub {
    None,
    Items(Vec<PItem>),
    /// Built on demand by the loader passed to `track` (key).
    Lazy(u32),
}

#[derive(Clone, Debug)]
pub struct PItem {
    pub id: u32,
    /// Text; `&x` marks the mnemonic (`&&` is a literal ampersand).
    pub label: String,
    /// Right aligned text (keyboard shortcut).
    pub hint: String,
    pub icon: Icon,
    pub sub: Sub,
    pub enabled: bool,
    pub checked: bool,
    pub sep: bool,
}
impl PItem {
    pub fn new(id: u32, label: &str, icon: Icon) -> PItem {
        PItem { id, label: crate::i18n::drawn(label).to_string(), hint: String::new(), icon, sub: Sub::None, enabled: true, checked: false, sep: false }
    }
    pub fn sep() -> PItem {
        PItem { sep: true, ..PItem::new(0, "", Icon::None) }
    }
    pub fn hint(mut self, h: &str) -> PItem {
        self.hint = crate::i18n::drawn(h).to_string();
        self
    }
    pub fn sub(mut self, s: Sub) -> PItem {
        self.sub = s;
        self
    }
    pub fn enabled(mut self, e: bool) -> PItem {
        self.enabled = e;
        self
    }
    pub fn checked(mut self, c: bool) -> PItem {
        self.checked = c;
        self
    }
    pub fn has_sub(&self) -> bool {
        !matches!(self.sub, Sub::None)
    }
    fn selectable(&self) -> bool {
        !self.sep && self.enabled
    }
}

/// Label without mnemonic markers.
pub fn strip_amp(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '&' {
            if it.peek() == Some(&'&') {
                out.push('&');
                it.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}
/// Mnemonic character: the one after a single `&`, else the first letter.
pub fn mnemonic(s: &str) -> Option<char> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '&' {
            if i + 1 < cs.len() && cs[i + 1] != '&' {
                return Some(cs[i + 1].to_ascii_lowercase());
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    strip_amp(s).chars().find(|c| c.is_alphanumeric()).map(|c| c.to_lowercase().next().unwrap_or(c))
}

/// Remove leading, trailing and repeated separators (recursively).
pub fn tidy(items: &mut Vec<PItem>) {
    let mut out: Vec<PItem> = Vec::with_capacity(items.len());
    for it in items.drain(..) {
        if it.sep && out.last().is_none_or(|l| l.sep) {
            continue;
        }
        out.push(it);
    }
    while out.last().is_some_and(|l| l.sep) {
        out.pop();
    }
    for it in out.iter_mut() {
        if let Sub::Items(v) = &mut it.sub {
            tidy(v);
        }
    }
    *items = out;
}

// ------------------------------------------------------------------ look
pub struct Colors {
    pub bg: COLORREF,
    pub hover: COLORREF,
    pub text: COLORREF,
    pub dim: COLORREF,
    pub sep: COLORREF,
    pub border: COLORREF,
}
pub fn colors(t: &Theme) -> Colors {
    if t.dark {
        Colors { bg: gfx::rgb(44, 44, 44), hover: gfx::rgb(61, 61, 61), text: t.text, dim: gfx::rgb(150, 150, 150), sep: gfx::rgb(66, 66, 66), border: gfx::rgb(72, 72, 72) }
    } else {
        Colors { bg: gfx::rgb(249, 249, 249), hover: gfx::rgb(236, 236, 236), text: t.text, dim: gfx::rgb(120, 120, 120), sep: gfx::rgb(226, 226, 226), border: gfx::rgb(208, 208, 208) }
    }
}

fn pad_v(dpi: u32) -> i32 {
    sc(4, dpi)
}
fn row_h(dpi: u32) -> i32 {
    sc(30, dpi)
}
fn sep_h(dpi: u32) -> i32 {
    sc(9, dpi)
}
fn item_h(it: &PItem, dpi: u32) -> i32 {
    if it.sep {
        sep_h(dpi)
    } else {
        row_h(dpi)
    }
}

/// Item tops (content coordinates), content height and menu width.
pub fn layout(items: &[PItem], fonts: &Fonts) -> (Vec<i32>, i32, i32) {
    let dpi = fonts.dpi;
    let mut tops = Vec::with_capacity(items.len());
    let mut y = pad_v(dpi);
    let (mut lw, mut hw) = (0, 0);
    let any_sub = items.iter().any(|i| i.has_sub());
    unsafe {
        let dc = GetDC(0);
        for it in items {
            tops.push(y);
            y += item_h(it, dpi);
            if !it.sep {
                lw = lw.max(gfx::measure(dc, fonts.ui, &strip_amp(&it.label)));
                if !it.hint.is_empty() {
                    hw = hw.max(gfx::measure(dc, fonts.ui, &it.hint));
                }
            }
        }
        ReleaseDC(0, dc);
    }
    let w = sc(44, dpi) + lw + if hw > 0 { sc(28, dpi) + hw } else { 0 } + if any_sub { sc(34, dpi) } else { sc(18, dpi) };
    (tops, y + pad_v(dpi), w.clamp(sc(200, dpi), sc(480, dpi)))
}

pub fn draw_icon(dc: HDC, icon: Icon, r: &RECT, color: COLORREF, fonts: &Fonts) {
    let dpi = fonts.dpi;
    let s = sc(16, dpi);
    let (x, y) = ((r.left + r.right - s) / 2, (r.top + r.bottom - s) / 2);
    unsafe {
        match icon {
            Icon::None => {}
            Icon::Glyph(ch) => gfx::glyph(dc, fonts.icon, ch, r, color),
            Icon::Sys(i) => icons::draw_centered(dc, i, r, icons::Size::Small),
            Icon::HIcon(h) => {
                crate::thumbs::draw_hicon(dc, h, x, y, s);
            }
            Icon::Bitmap(b) => {
                let mut bm: BITMAP = zeroed();
                if b == 0 || GetObjectW(b, std::mem::size_of::<BITMAP>() as i32, &mut bm as *mut BITMAP as *mut c_void) == 0 {
                    return;
                }
                let mdc = CreateCompatibleDC(dc);
                let old = SelectObject(mdc, b);
                let (bw, bh) = (bm.width, bm.height.abs());
                let (dw, dh) = if bw <= s && bh <= s { (bw, bh) } else { (s, s) };
                let (dx, dy) = ((r.left + r.right - dw) / 2, (r.top + r.bottom - dh) / 2);
                if bm.bits_pixel == 32 {
                    AlphaBlend(dc, dx, dy, dw, dh, mdc, 0, 0, bw, bh, BLENDFUNCTION { BlendOp: AC_SRC_OVER, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA });
                } else {
                    SetStretchBltMode(dc, 4);
                    StretchBlt(dc, dx, dy, dw, dh, mdc, 0, 0, bw, bh, SRCCOPY);
                }
                SelectObject(mdc, old);
                DeleteDC(mdc);
            }
        }
    }
}

/// Draw the rows of one menu level into `r` (client coordinates).
#[allow(clippy::too_many_arguments)]
pub fn draw_items(dc: HDC, r: &RECT, items: &[PItem], tops: &[i32], hot: Option<usize>, scroll: i32, fonts: &Fonts, t: &Theme, cues: bool) {
    let dpi = fonts.dpi;
    let c = colors(t);
    gfx::fill(dc, r, c.bg);
    let inset = sc(4, dpi);
    for (i, it) in items.iter().enumerate() {
        let top = r.top + tops[i] - scroll;
        let h = item_h(it, dpi);
        if top + h < r.top || top > r.bottom {
            continue;
        }
        if it.sep {
            gfx::hline(dc, r.left + inset, r.right - inset, top + h / 2, c.sep);
            continue;
        }
        let row = gfx::rc(r.left + inset, top, r.right - inset, top + h);
        if hot == Some(i) {
            gfx::round_fill(dc, &row, sc(4, dpi), c.hover);
        }
        let fg = if it.enabled { c.text } else { c.dim };
        let ir = gfx::rc(row.left + sc(4, dpi), top, row.left + sc(36, dpi), top + h);
        if it.checked && it.icon == Icon::None {
            gfx::glyph(dc, fonts.icon_sm, g::CHECK, &ir, fg);
        } else {
            draw_icon(dc, it.icon, &ir, fg, fonts);
            if it.checked {
                // Small accent dot next to the icon marks the active choice.
                gfx::round_fill(dc, &gfx::rcw(row.left + sc(1, dpi), top + h / 2 - sc(3, dpi), sc(3, dpi), sc(6, dpi)), sc(1, dpi), t.accent);
            }
        }
        let right = row.right - if it.has_sub() { sc(30, dpi) } else { sc(12, dpi) };
        if !it.hint.is_empty() {
            let hr = gfx::rc(ir.right, top, right, top + h);
            gfx::text(dc, &it.hint, &hr, c.dim, fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
        }
        let hint_w = if it.hint.is_empty() { 0 } else { gfx::measure(dc, fonts.ui, &it.hint) + sc(20, dpi) };
        let lr = gfx::rc(ir.right + sc(6, dpi), top, right - hint_w, top + h);
        unsafe {
            SelectObject(dc, fonts.ui);
            SetTextColor(dc, fg);
            SetBkMode(dc, TRANSPARENT);
            let s = w(&it.label);
            let mut rr = lr;
            DrawTextW(dc, s.as_ptr(), s.len() as i32, &mut rr, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | if cues { 0 } else { DT_HIDEPREFIX });
        }
        if it.has_sub() {
            let cr = gfx::rc(row.right - sc(28, dpi), top, row.right - sc(6, dpi), top + h);
            gfx::glyph(dc, fonts.icon_sm, g::CHEVRON_RIGHT, &cr, c.dim);
        }
    }
}

/// Draw a whole closed menu (background, border, rows) at (x, y), as a
/// preview. Returns the rect used.
pub fn draw_preview(dc: HDC, x: i32, y: i32, max_h: i32, items: &[PItem], fonts: &Fonts, t: &Theme) -> RECT {
    let (tops, h, w) = layout(items, fonts);
    let r = gfx::rcw(x, y, w, h.min(max_h));
    let c = colors(t);
    unsafe {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        draw_items(dc, &r, items, &tops, None, 0, fonts, t, false);
        RestoreDC(dc, saved);
    }
    gfx::round_frame(dc, &r, sc(6, fonts.dpi), c.border);
    r
}

// ------------------------------------------------------------------ modal tracking
struct Level {
    hwnd: HWND,
    items: Vec<PItem>,
    tops: Vec<i32>,
    content_h: i32,
    rect: RECT,
    hot: Option<usize>,
    scroll: i32,
    open_child: Option<usize>,
    bb: BackBuf,
    own_border: bool,
}

struct Session<'a> {
    owner: HWND,
    levels: Vec<Level>,
    fonts: Fonts,
    dpi: u32,
    result: Option<u32>,
    done: bool,
    loader: &'a mut dyn FnMut(u32) -> Vec<PItem>,
    /// Delayed hover action: close levels deeper than .0, then open .1's submenu.
    pending: Option<(usize, Option<usize>)>,
    cues: bool,
    watch_fg: bool,
    fg: HWND,
    delay: u32,
    closing: bool,
    /// Opened on the taskbar.
    on_bar: bool,
}

thread_local! {
    static CUR: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
}

fn with_session(f: impl FnOnce(&mut Session)) -> bool {
    let p = CUR.with(|c| c.get());
    if p.is_null() {
        return false;
    }
    unsafe { f(&mut *(p as *mut Session)) };
    true
}

/// Is one of our menus open on this thread?
pub fn active() -> bool {
    CUR.with(|c| !c.get().is_null())
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            if !with_session(|s| s.paint(hwnd)) {
                let mut ps: PAINTSTRUCT = zeroed();
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_TIMER => {
            with_session(|s| s.timer(wp));
            0
        }
        WM_CAPTURECHANGED => {
            with_session(|s| {
                if !s.closing && s.watch_fg && !s.levels.iter().any(|l| l.hwnd == lp) {
                    s.cancel();
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn register() {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| unsafe {
        let cls = wz("BS_PopMenu");
        let mut wc: WNDCLASSEXW = zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_DROPSHADOW;
        wc.lpfnWndProc = Some(menu_proc);
        wc.hInstance = hinst();
        wc.hCursor = LoadCursorW(0, IDC_ARROW);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassExW(&wc);
    });
}

/// Where a menu may be. One opened on the taskbar (`on_bar`) may cover it: it belongs to it, so it is always above.
fn area_at(p: POINT, on_bar: bool) -> RECT {
    let mi = monitor_info_at(p);
    if on_bar {
        mi.rcMonitor
    } else {
        mi.rcWork
    }
}

impl Session<'_> {
    fn cancel(&mut self) {
        self.result = None;
        self.done = true;
    }
    fn paint(&mut self, hwnd: HWND) {
        let t = gfx::theme();
        let fonts = &self.fonts;
        let cues = self.cues;
        let Some(l) = self.levels.iter_mut().find(|l| l.hwnd == hwnd) else {
            unsafe {
                let mut ps: PAINTSTRUCT = zeroed();
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
            }
            return;
        };
        let (items, tops, hot, scroll, own_border) = (&l.items, &l.tops, l.hot, l.scroll, l.own_border);
        let content_h = l.content_h;
        gfx::paint(hwnd, &mut l.bb, |dc, rc| {
            draw_items(dc, &rc, items, tops, hot, scroll, fonts, &t, cues);
            let c = colors(&t);
            let dpi = fonts.dpi;
            if content_h > gfx::height(&rc) {
                // Scroll indicators.
                if scroll > 0 {
                    let a = gfx::rc(rc.left, rc.top, rc.right, rc.top + sc(12, dpi));
                    gfx::fill(dc, &a, c.bg);
                    gfx::glyph(dc, fonts.icon_sm, g::CHEVRON_UP, &a, c.dim);
                }
                if scroll < content_h - gfx::height(&rc) {
                    let a = gfx::rc(rc.left, rc.bottom - sc(12, dpi), rc.right, rc.bottom);
                    gfx::fill(dc, &a, c.bg);
                    gfx::glyph(dc, fonts.icon_sm, g::CHEVRON_DOWN, &a, c.dim);
                }
            }
            if own_border {
                gfx::frame(dc, &rc, c.border);
            }
        });
    }
    fn timer(&mut self, id: usize) {
        match id {
            T_OPEN => {
                unsafe { KillTimer(self.levels[0].hwnd, T_OPEN) };
                if let Some((li, item)) = self.pending.take() {
                    if li < self.levels.len() {
                        self.close_from(li + 1);
                        if let Some(ii) = item {
                            if self.levels[li].hot == Some(ii) {
                                self.open_sub(li, ii, false);
                            }
                        }
                    }
                }
            }
            T_WATCH => {
                if unsafe { IsWindow(self.owner) } == 0 || (self.watch_fg && unsafe { GetForegroundWindow() } != self.fg) {
                    self.cancel();
                }
            }
            _ => {}
        }
    }
    fn schedule(&mut self, li: usize, item: Option<usize>) {
        self.pending = Some((li, item));
        unsafe { SetTimer(self.levels[0].hwnd, T_OPEN, self.delay, std::ptr::null()) };
    }
    fn unschedule(&mut self) {
        self.pending = None;
        unsafe { KillTimer(self.levels[0].hwnd, T_OPEN) };
    }

    fn create_level(&mut self, items: Vec<PItem>, anchor: Option<RECT>, at: POINT) {
        let (tops, content_h, w) = layout(&items, &self.fonts);
        let p = anchor.map(|a| POINT { x: a.right, y: a.top }).unwrap_or(at);
        let wa = area_at(p, self.on_bar);
        let h = content_h.min(wa.bottom - wa.top);
        let (x, y) = match anchor {
            None => {
                let mut x = at.x;
                if x + w > wa.right {
                    x = at.x - w;
                }
                let mut y = at.y;
                if y + h > wa.bottom {
                    y = if at.y - h >= wa.top { at.y - h } else { wa.bottom - h };
                }
                (x.clamp(wa.left, (wa.right - w).max(wa.left)), y.max(wa.top))
            }
            Some(a) => {
                let parent = self.levels.last().map(|l| l.rect).unwrap_or(a);
                let mut x = parent.right - sc(3, self.dpi);
                if x + w > wa.right {
                    x = parent.left - w + sc(3, self.dpi);
                }
                let y = (a.top - pad_v(self.dpi)).min(wa.bottom - h).max(wa.top);
                (x.clamp(wa.left, (wa.right - w).max(wa.left)), y)
            }
        };
        let rect = gfx::rcw(x, y, w, h);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                wz("BS_PopMenu").as_ptr(),
                wz("").as_ptr(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                self.owner,
                0,
                hinst(),
                std::ptr::null_mut(),
            )
        };
        let mut own_border = true;
        unsafe {
            let pref: u32 = DWMWCP_ROUNDSMALL;
            if DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &pref as *const u32 as *const c_void, 4) == 0 {
                own_border = false;
                let bc: u32 = colors(&gfx::theme()).border;
                DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &bc as *const u32 as *const c_void, 4);
            }
        }
        self.levels.push(Level { hwnd, items, tops, content_h, rect, hot: None, scroll: 0, open_child: None, bb: BackBuf::default(), own_border });
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
        }
    }
    fn close_from(&mut self, li: usize) {
        while self.levels.len() > li.max(1) {
            let l = self.levels.pop().unwrap();
            unsafe { DestroyWindow(l.hwnd) };
        }
        if let Some(l) = self.levels.get_mut(li.max(1) - 1) {
            if l.open_child.take().is_some() {
                invalidate(l.hwnd);
            }
        }
    }
    fn item_screen_rect(&self, li: usize, ii: usize) -> RECT {
        let l = &self.levels[li];
        let top = l.rect.top + l.tops[ii] - l.scroll;
        gfx::rc(l.rect.left, top, l.rect.right, top + item_h(&l.items[ii], self.dpi))
    }
    fn open_sub(&mut self, li: usize, ii: usize, select_first: bool) {
        if self.levels[li].open_child == Some(ii) && self.levels.len() > li + 1 {
            if select_first {
                let c = li + 1;
                let first = self.levels[c].items.iter().position(|i| i.selectable());
                self.set_hot(c, first);
            }
            return;
        }
        self.close_from(li + 1);
        if let Sub::Lazy(key) = self.levels[li].items[ii].sub {
            unsafe { SetCursor(LoadCursorW(0, IDC_WAIT)) };
            let mut v = (self.loader)(key);
            tidy(&mut v);
            unsafe { SetCursor(LoadCursorW(0, IDC_ARROW)) };
            if self.done || li >= self.levels.len() {
                return;
            }
            self.levels[li].items[ii].sub = Sub::Items(v);
        }
        let Sub::Items(children) = &self.levels[li].items[ii].sub else { return };
        let mut children = children.clone();
        if children.is_empty() {
            children.push(PItem::new(0, "(empty)", Icon::None).enabled(false));
        }
        let anchor = self.item_screen_rect(li, ii);
        self.levels[li].open_child = Some(ii);
        self.create_level(children, Some(anchor), POINT::default());
        if select_first {
            let c = self.levels.len() - 1;
            let first = self.levels[c].items.iter().position(|i| i.selectable());
            self.set_hot(c, first);
        }
    }
    fn set_hot(&mut self, li: usize, hot: Option<usize>) {
        let l = &mut self.levels[li];
        if l.hot != hot {
            l.hot = hot;
            if let Some(i) = hot {
                // Keep it visible.
                let vh = gfx::height(&l.rect);
                let top = l.tops[i];
                let bottom = top + item_h(&l.items[i], self.dpi);
                if top - pad_v(self.dpi) < l.scroll {
                    l.scroll = (top - pad_v(self.dpi)).max(0);
                } else if bottom + pad_v(self.dpi) > l.scroll + vh {
                    l.scroll = (bottom + pad_v(self.dpi) - vh).min(l.content_h - vh).max(0);
                }
            }
            invalidate(l.hwnd);
        }
    }
    /// Deepest level containing the point, and the item under it.
    fn hit(&self, p: POINT) -> Option<(usize, Option<usize>)> {
        for li in (0..self.levels.len()).rev() {
            let l = &self.levels[li];
            if gfx::hit(&l.rect, p.x, p.y) {
                let y = p.y - l.rect.top + l.scroll;
                let item = (0..l.items.len()).find(|&i| y >= l.tops[i] && y < l.tops[i] + item_h(&l.items[i], self.dpi));
                return Some((li, item.filter(|&i| !l.items[i].sep)));
            }
        }
        None
    }
    fn on_move(&mut self, p: POINT) {
        match self.hit(p) {
            Some((li, Some(ii))) => {
                // Parent chain stays highlighted.
                if self.levels[li].hot != Some(ii) {
                    self.set_hot(li, Some(ii));
                    let it = &self.levels[li].items[ii];
                    let (sub, enabled) = (it.has_sub(), it.enabled);
                    if self.levels[li].open_child == Some(ii) {
                        self.unschedule();
                    } else if sub && enabled {
                        self.schedule(li, Some(ii));
                    } else if self.levels.len() > li + 1 {
                        self.schedule(li, None);
                    } else {
                        self.unschedule();
                    }
                }
            }
            Some((li, None)) => {
                if li == self.levels.len() - 1 {
                    self.set_hot(li, None);
                }
            }
            None => {
                let li = self.levels.len() - 1;
                if self.levels[li].open_child.is_none() {
                    self.set_hot(li, None);
                }
                // Returning to the item with the open submenu keeps it.
                if let Some((pl, _)) = self.pending {
                    if self.levels[pl].open_child.is_some() {
                        let oc = self.levels[pl].open_child;
                        self.levels[pl].hot = oc;
                        invalidate(self.levels[pl].hwnd);
                    }
                    self.unschedule();
                }
            }
        }
    }
    fn on_down(&mut self, p: POINT) {
        match self.hit(p) {
            None => self.cancel(),
            Some((li, Some(ii))) => {
                let it = &self.levels[li].items[ii];
                if it.has_sub() && it.enabled {
                    self.unschedule();
                    self.set_hot(li, Some(ii));
                    self.open_sub(li, ii, false);
                }
            }
            _ => {}
        }
    }
    fn on_up(&mut self, p: POINT) {
        if let Some((li, Some(ii))) = self.hit(p) {
            let it = &self.levels[li].items[ii];
            if it.enabled && !it.has_sub() && !it.sep {
                self.result = Some(it.id);
                self.done = true;
            }
        }
    }
    fn on_wheel(&mut self, p: POINT, delta: i32) {
        let li = self.hit(p).map(|h| h.0).unwrap_or(self.levels.len() - 1);
        let l = &mut self.levels[li];
        let vh = gfx::height(&l.rect);
        if l.content_h <= vh {
            return;
        }
        let step = row_h(self.dpi) * 3 * delta.signum();
        let ns = (l.scroll - step).clamp(0, l.content_h - vh);
        if ns != l.scroll {
            l.scroll = ns;
            self.close_from(li + 1);
            invalidate(self.levels[li].hwnd);
        }
    }
    fn activate(&mut self, li: usize, ii: usize) {
        let it = &self.levels[li].items[ii];
        if !it.enabled || it.sep {
            return;
        }
        if it.has_sub() {
            self.open_sub(li, ii, true);
        } else {
            self.result = Some(it.id);
            self.done = true;
        }
    }
    fn on_key(&mut self, vk: u32) {
        let li = self.levels.len() - 1;
        let n = self.levels[li].items.len();
        let step = |s: &Session, from: Option<usize>, fwd: bool| -> Option<usize> {
            let items = &s.levels[li].items;
            if n == 0 {
                return None;
            }
            let mut i = from.unwrap_or(if fwd { n - 1 } else { 0 });
            for _ in 0..n {
                i = if fwd { (i + 1) % n } else { (i + n - 1) % n };
                if items[i].selectable() {
                    return Some(i);
                }
            }
            None
        };
        if !self.cues {
            self.cues = true;
            for l in &self.levels {
                invalidate(l.hwnd);
            }
        }
        match vk {
            VK_DOWN => {
                let h = step(self, self.levels[li].hot, true);
                self.set_hot(li, h);
            }
            VK_UP => {
                let h = step(self, self.levels[li].hot, false);
                self.set_hot(li, h);
            }
            VK_HOME => {
                let h = step(self, None, true);
                self.set_hot(li, h);
            }
            VK_END => {
                let h = step(self, None, false);
                self.set_hot(li, h);
            }
            VK_RIGHT => {
                if let Some(h) = self.levels[li].hot {
                    let it = &self.levels[li].items[h];
                    if it.has_sub() && it.enabled {
                        self.open_sub(li, h, true);
                    }
                }
            }
            VK_LEFT => {
                if li > 0 {
                    self.close_from(li);
                }
            }
            VK_ESCAPE => {
                if li > 0 {
                    self.close_from(li);
                } else {
                    self.cancel();
                }
            }
            VK_RETURN | VK_SPACE => {
                if let Some(h) = self.levels[li].hot {
                    self.activate(li, h);
                }
            }
            VK_TAB => {}
            vk if vk == VK_MENU as u32 || vk == 0x79 /* F10 */ || vk == VK_APPS => self.cancel(),
            _ => {}
        }
    }
    fn on_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        let li = self.levels.len() - 1;
        let lc = ch.to_lowercase().next().unwrap_or(ch);
        let matches: Vec<usize> = self.levels[li].items.iter().enumerate().filter(|(_, it)| it.selectable() && mnemonic(&it.label) == Some(lc)).map(|(i, _)| i).collect();
        match matches.len() {
            0 => {}
            1 => {
                self.set_hot(li, Some(matches[0]));
                self.activate(li, matches[0]);
            }
            _ => {
                let cur = self.levels[li].hot;
                let next = matches.iter().copied().find(|&i| Some(i) > cur).unwrap_or(matches[0]);
                self.set_hot(li, Some(next));
            }
        }
    }
}

/// Show a menu at screen point (x, y), owned by `owner`, and return the chosen
/// item id. `loader` builds `Sub::Lazy` submenus when they are first opened.
/// `keyboard`: opened from the keyboard (shows mnemonics).
pub fn track(owner: HWND, x: i32, y: i32, items: Vec<PItem>, loader: &mut dyn FnMut(u32) -> Vec<PItem>, keyboard: bool) -> Option<u32> {
    track_scaled(owner, x, y, items, loader, keyboard, 100)
}
/// The same with everything in it larger: a short menu of big choices.
pub fn track_large(owner: HWND, x: i32, y: i32, items: Vec<PItem>) -> Option<u32> {
    track_scaled(owner, x, y, items, &mut |_| vec![], false, 130)
}
/// `percent`: the size of the text, icons and rows.
fn track_scaled(owner: HWND, x: i32, y: i32, items: Vec<PItem>, loader: &mut dyn FnMut(u32) -> Vec<PItem>, keyboard: bool, percent: u32) -> Option<u32> {
    if active() {
        return None;
    }
    let t0 = std::time::Instant::now();
    register();
    let mut items = items;
    tidy(&mut items);
    if items.is_empty() {
        return None;
    }
    let p = POINT { x, y };
    let dpi = unsafe {
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(m, 0, &mut dx, &mut dy) == 0 {
            dx
        } else {
            dpi_of(owner)
        }
    } * percent / 100;
    let mut delay: u32 = 400;
    unsafe {
        SystemParametersInfoW(SPI_GETMENUSHOWDELAY, 0, &mut delay as *mut u32 as *mut c_void, 0);
        if owner != 0 {
            SetForegroundWindow(owner);
        }
    }
    let test = std::env::var_os("BS_CTXMENU_TEST").is_some();
    let mut s = Session {
        owner,
        levels: vec![],
        fonts: Fonts::new(dpi),
        dpi,
        result: None,
        done: false,
        loader,
        pending: None,
        cues: keyboard,
        watch_fg: !test,
        fg: unsafe { GetForegroundWindow() },
        delay: delay.clamp(50, 600),
        closing: false,
        on_bar: owner != 0 && gfx::hit(&window_rect(owner), x, y) && class_name(owner).ends_with("TrayWnd"),
    };
    let sp0 = &mut s as *mut Session;
    CUR.with(|c| c.set(sp0 as *mut c_void));
    let root = unsafe {
        (*sp0).create_level(items, None, p);
        (&(*sp0).levels)[0].hwnd
    };
    if test {
        debug!("popmenu: root menu created and painted in {:.2} ms", t0.elapsed().as_secs_f64() * 1000.0);
    }
    unsafe {
        SetCapture(root);
        SetTimer(root, T_WATCH, 100, std::ptr::null());
        let mut msg: MSG = zeroed();
        loop {
            let sp = CUR.with(|c| c.get()) as *mut Session;
            if (*sp).done {
                break;
            }
            let r = GetMessageW(&mut msg, 0, 0, 0);
            if r <= 0 {
                PostQuitMessage(msg.wParam as i32);
                (*sp).cancel();
                break;
            }
            let ses = &mut *sp;
            match msg.message {
                WM_MOUSEMOVE_ | WM_NCMOUSEMOVE_ => ses.on_move(msg.pt),
                WM_LBUTTONDOWN_ | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_NCLBUTTONDOWN_ | WM_NCRBUTTONDOWN_ | WM_NCMBUTTONDOWN_ => ses.on_down(msg.pt),
                WM_LBUTTONUP_ | WM_RBUTTONUP_ => ses.on_up(msg.pt),
                WM_MBUTTONUP_ => {}
                WM_MOUSEWHEEL => ses.on_wheel(msg.pt, (msg.wParam >> 16) as u16 as i16 as i32),
                WM_KEYDOWN_ | WM_SYSKEYDOWN => {
                    TranslateMessage(&msg);
                    ses.on_key(msg.wParam as u32);
                }
                WM_CHAR | WM_SYSCHAR => {
                    if let Some(ch) = char::from_u32(msg.wParam as u32) {
                        ses.on_char(ch);
                    }
                }
                WM_KEYUP | WM_SYSKEYUP_ => {}
                WM_QUIT_ => {}
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        let ses = &mut *(CUR.with(|c| c.get()) as *mut Session);
        ses.closing = true;
        KillTimer(root, T_WATCH);
        KillTimer(root, T_OPEN);
        if GetCapture() == root {
            ReleaseCapture();
        }
        for l in ses.levels.iter().rev() {
            DestroyWindow(l.hwnd);
        }
        ses.levels.clear();
        CUR.with(|c| c.set(std::ptr::null_mut()));
        if owner != 0 {
            PostMessageW(owner, WM_NULL, 0, 0);
        }
    }
    s.result
}
