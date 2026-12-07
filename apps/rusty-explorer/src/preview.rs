//! Live window previews shown when hovering a running app on the taskbar.
//! Each window of the app gets a card (icon, title, close button) with a live
//! DWM thumbnail; cards are laid out along the taskbar (side by side for a
//! horizontal bar, stacked for a vertical one).
use crate::config;
use crate::gfx::{self, g, sc, Fonts};
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use std::cell::Cell;
use std::time::Instant;

// ------------------------------------------------------------------ DWM thumbnails

/// DWM_THUMBNAIL_PROPERTIES. dwmapi.h packs its structs to 1 byte, so this
/// must be `packed` (45 bytes). Shared with the Snap Assist tiles.
#[repr(C, packed)]
#[allow(non_snake_case)]
pub(crate) struct DWM_THUMBNAIL_PROPERTIES {
    pub dwFlags: u32,
    pub rcDestination: RECT,
    pub rcSource: RECT,
    pub opacity: u8,
    pub fVisible: BOOL,
    pub fSourceClientAreaOnly: BOOL,
}
pub(crate) const DWM_TNP_RECTDESTINATION: u32 = 0x1;
pub(crate) const DWM_TNP_OPACITY: u32 = 0x4;
pub(crate) const DWM_TNP_VISIBLE: u32 = 0x8;
pub(crate) const DWM_TNP_SOURCECLIENTAREAONLY: u32 = 0x10;

#[link(name = "dwmapi")]
extern "system" {
    pub(crate) fn DwmRegisterThumbnail(dest: HWND, src: HWND, id: *mut isize) -> i32;
    pub(crate) fn DwmUnregisterThumbnail(id: isize) -> i32;
    pub(crate) fn DwmUpdateThumbnailProperties(id: isize, p: *const DWM_THUMBNAIL_PROPERTIES) -> i32;
    pub(crate) fn DwmQueryThumbnailSourceSize(id: isize, size: *mut SIZE) -> i32;
}

// ------------------------------------------------------------------ layout (pure, tested)

/// Fit a `src` (w, h) inside `boxr`, keeping the aspect ratio, centred.
pub fn fit(boxr: &RECT, sw: i32, sh: i32) -> RECT {
    let (bw, bh) = (gfx::width(boxr), gfx::height(boxr));
    if sw <= 0 || sh <= 0 || bw <= 0 || bh <= 0 {
        return *boxr;
    }
    let k = (bw as f64 / sw as f64).min(bh as f64 / sh as f64).min(1.0);
    let (w, h) = (((sw as f64) * k).round() as i32, ((sh as f64) * k).round() as i32);
    let x = boxr.left + (bw - w) / 2;
    let y = boxr.top + (bh - h) / 2;
    gfx::rcw(x, y, w.max(1), h.max(1))
}

/// Card size and count along the stacking axis, scaled down so that `n`
/// cards fit in `avail` pixels. Returns (scale 0.35..=1.0).
pub fn scale_to_fit(n: usize, card_len: i32, spacing: i32, avail: i32) -> f64 {
    if n == 0 || card_len <= 0 {
        return 1.0;
    }
    let need = n as i32 * card_len + (n as i32 - 1) * spacing;
    if need <= avail {
        1.0
    } else {
        ((avail - (n as i32 - 1) * spacing) as f64 / (n as i32 * card_len) as f64).clamp(0.35, 1.0)
    }
}

// ------------------------------------------------------------------ window

struct Card {
    hwnd: HWND,
    title: String,
    icon: HICON,
    thumb: isize,
    src: (i32, i32),
    rect: RECT,
    thumb_box: RECT,
    close: RECT,
}

struct Preview {
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    cards: Vec<Card>,
    hot: Option<usize>,
    hot_close: bool,
    anchor: RECT,
    outside_since: Option<Instant>,
    shown_at: Instant,
}

const T_WATCH: usize = 1;

thread_local! {
    static WND: Cell<HWND> = const { Cell::new(0) };
}

pub fn is_open() -> bool {
    let h = WND.with(|w| w.get());
    h != 0 && unsafe { IsWindow(h) } != 0
}

/// Hide the previews. The window is destroyed asynchronously (posted
/// WM_CLOSE) because this is also called from inside its own handler, where
/// destroying it synchronously would free the state still in use.
pub fn hide() {
    let h = WND.with(|w| w.replace(0));
    if h != 0 {
        unsafe {
            ShowWindow(h, SW_HIDE);
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
    }
}

/// Show previews of `windows` for the taskbar item at `anchor` (screen rect).
pub fn show(monitor: HMONITOR, anchor: RECT, windows: Vec<HWND>) {
    let windows: Vec<HWND> = windows.into_iter().filter(|&h| unsafe { IsWindow(h) } != 0).collect();
    // Same app already shown for the same button: keep it.
    if is_open() {
        let h = WND.with(|w| w.get());
        let same = with_state(h, |p| p.anchor == anchor && p.cards.iter().map(|c| c.hwnd).eq(windows.iter().copied())).unwrap_or(false);
        if same {
            return;
        }
    }
    hide();
    if windows.is_empty() {
        return;
    }
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Preview>("BS_Preview", CS_DBLCLKS, IDC_ARROW));
    let dpi = taskbar::monitor_dpi(monitor);
    let info: Vec<(HWND, String, HICON)> = taskbar::with(|s| {
        windows
            .iter()
            .map(|&h| {
                let t = s.tasks.iter().find(|t| t.hwnd == h);
                (h, t.map(|t| t.title.clone()).unwrap_or_default(), t.map(|t| t.icon).unwrap_or(0))
            })
            .collect()
    })
    .unwrap_or_default();
    let cards: Vec<Card> = info
        .into_iter()
        .map(|(hwnd, title, icon)| Card { hwnd, title, icon, thumb: 0, src: (0, 0), rect: RECT::default(), thumb_box: RECT::default(), close: RECT::default() })
        .collect();
    let st = Preview { dpi, fonts: Fonts::new(dpi), bb: Default::default(), cards, hot: None, hot_close: false, anchor, outside_since: None, shown_at: Instant::now() };
    let h = create_window(st, "BS_Preview", "", WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, 1, 1, 0);
    if h == 0 {
        return;
    }
    WND.with(|w| w.set(h));
    with_state(h, |p| p.build(h, monitor));
}

fn with_state<R>(h: HWND, f: impl FnOnce(&mut Preview) -> R) -> Option<R> {
    let p = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *mut Preview;
    if p.is_null() {
        None
    } else {
        Some(f(unsafe { &mut *p }))
    }
}

impl Preview {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    /// Register thumbnails, lay out the cards, size and place the window.
    fn build(&mut self, hwnd: HWND, monitor: HMONITOR) {
        for c in &mut self.cards {
            // Minimized windows have no live image; they show their icon.
            if unsafe { IsIconic(c.hwnd) } != 0 {
                continue;
            }
            let mut id = 0isize;
            if unsafe { DwmRegisterThumbnail(hwnd, c.hwnd, &mut id) } == 0 {
                c.thumb = id;
                let mut sz = SIZE::default();
                unsafe { DwmQueryThumbnailSourceSize(id, &mut sz) };
                c.src = (sz.cx, sz.cy);
            }
        }
        let vert = matches!(taskbar::edge(), config::EDGE_LEFT | config::EDGE_RIGHT);
        let pad = self.s(8);
        let header = self.s(30);
        let spacing = self.s(4);
        let (mut tw, mut thh) = (self.s(224), self.s(132));
        let card = |tw: i32, thh: i32| (tw + 2 * pad, header + thh + pad);
        // Scale down when the cards don't fit along the bar.
        let wa = taskbar::usable_area(monitor);
        let avail = if vert { gfx::height(&wa) } else { gfx::width(&wa) } - 2 * self.s(12);
        let (cw, ch) = card(tw, thh);
        let k = scale_to_fit(self.cards.len(), if vert { ch } else { cw }, spacing, avail);
        if k < 1.0 {
            tw = (tw as f64 * k) as i32;
            thh = (thh as f64 * k) as i32;
        }
        let (cw, ch) = card(tw, thh);
        let outer = self.s(6);
        let mut pos = outer;
        for c in &mut self.cards {
            c.rect = if vert { gfx::rcw(outer, pos, cw, ch) } else { gfx::rcw(pos, outer, cw, ch) };
            pos += if vert { ch } else { cw } + spacing;
            c.thumb_box = gfx::rc(c.rect.left + pad, c.rect.top + header, c.rect.right - pad, c.rect.bottom - pad);
            c.close = gfx::rcw(c.rect.right - pad / 2 - sc(28, self.dpi), c.rect.top + sc(2, self.dpi), sc(28, self.dpi), sc(26, self.dpi));
        }
        let n = self.cards.len() as i32;
        let (w, h) = if vert { (cw + 2 * outer, n * ch + (n - 1) * spacing + 2 * outer) } else { (n * cw + (n - 1) * spacing + 2 * outer, ch + 2 * outer) };
        let (x, y) = taskbar::popup_origin(&self.anchor, w, h, self.s(8));
        unsafe {
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, self.s(14), self.s(14));
            SetWindowRgn(hwnd, rgn, 0);
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetTimer(hwnd, T_WATCH, 100, std::ptr::null());
        }
        self.update_thumbs();
    }

    fn update_thumbs(&self) {
        for c in &self.cards {
            if c.thumb == 0 {
                continue;
            }
            let dest = fit(&c.thumb_box, c.src.0, c.src.1);
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: dest,
                rcSource: RECT::default(),
                opacity: 255,
                fVisible: 1,
                fSourceClientAreaOnly: 0,
            };
            unsafe { DwmUpdateThumbnailProperties(c.thumb, &props) };
        }
    }

    fn unregister(&mut self) {
        for c in &mut self.cards {
            if c.thumb != 0 {
                unsafe { DwmUnregisterThumbnail(c.thumb) };
                c.thumb = 0;
            }
        }
    }

    fn paint(&mut self, hwnd: HWND) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let wdc = BeginPaint(hwnd, &mut ps);
            let r = client_rect(hwnd);
            let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
            let t = gfx::theme();
            gfx::fill(dc, &r, t.flyout);
            gfx::round_frame(dc, &gfx::rc(0, 0, r.right, r.bottom), self.s(14), t.border);
            for (i, c) in self.cards.iter().enumerate() {
                let hot = self.hot == Some(i);
                if hot {
                    gfx::round_fill(dc, &c.rect, self.s(8), t.hover);
                }
                let ip = self.s(16);
                let hy = c.rect.top + (self.s(30) - ip) / 2;
                if c.icon != 0 {
                    DrawIconEx(dc, c.rect.left + self.s(8), hy, c.icon, ip, ip, 0, 0, DI_NORMAL);
                }
                let title = if c.title.is_empty() { "(untitled)" } else { &c.title };
                let tr = gfx::rc(c.rect.left + self.s(32), c.rect.top, if hot { c.close.left } else { c.rect.right - self.s(8) }, c.rect.top + self.s(30));
                gfx::label(dc, title, &tr, t.text, self.fonts.ui);
                if hot {
                    if self.hot_close {
                        gfx::round_fill(dc, &c.close, self.s(4), t.danger);
                    }
                    gfx::glyph(dc, self.fonts.icon_sm, g::CLOSE, &c.close, if self.hot_close { rgb_white() } else { t.text });
                }
                if c.thumb == 0 {
                    // minimized or no DWM image: the app icon on a soft panel
                    gfx::round_fill(dc, &c.thumb_box, self.s(6), t.surface);
                    let big = self.s(48);
                    let bx = (c.thumb_box.left + c.thumb_box.right - big) / 2;
                    let by = (c.thumb_box.top + c.thumb_box.bottom - big) / 2;
                    if c.icon != 0 {
                        DrawIconEx(dc, bx, by, c.icon, big, big, 0, 0, DI_NORMAL);
                    }
                }
            }
            self.bb.present(wdc, &ps.rcPaint);
            EndPaint(hwnd, &ps);
        }
    }

    fn hit(&self, x: i32, y: i32) -> (Option<usize>, bool) {
        for (i, c) in self.cards.iter().enumerate() {
            if gfx::hit(&c.rect, x, y) {
                return (Some(i), gfx::hit(&c.close, x, y));
            }
        }
        (None, false)
    }

    /// Hide once the cursor has been away from both the popup and the
    /// taskbar button for a moment.
    fn watch(&mut self, hwnd: HWND) {
        // Side-by-side test mode is driven by window messages, not a real
        // mouse, so keep the previews until something else closes them.
        if crate::app::test_mode() {
            return;
        }
        let p = cursor_pos();
        let inside = gfx::hit(&window_rect(hwnd), p.x, p.y) || gfx::hit(&self.anchor, p.x, p.y);
        if inside {
            self.outside_since = None;
            return;
        }
        let since = *self.outside_since.get_or_insert_with(Instant::now);
        if since.elapsed().as_millis() > 350 && self.shown_at.elapsed().as_millis() > 200 {
            hide();
        }
    }

    fn remove(&mut self, hwnd: HWND, i: usize) {
        if i >= self.cards.len() {
            return;
        }
        let w = self.cards[i].hwnd;
        taskbar::close_window(w);
        let rest: Vec<HWND> = self.cards.iter().map(|c| c.hwnd).filter(|&h| h != w).collect();
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        // Rebuild with the remaining windows once this handler has returned.
        PENDING.with(|p| p.set(Some((monitor, self.anchor))));
        PENDING_LIST.with(|p| *p.borrow_mut() = rest);
        unsafe { PostMessageW(hwnd, WM_APP + 1, 0, 0) };
    }
}

thread_local! {
    static PENDING: Cell<Option<(HMONITOR, RECT)>> = const { Cell::new(None) };
    static PENDING_LIST: std::cell::RefCell<Vec<HWND>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn rgb_white() -> COLORREF {
    gfx::rgb(255, 255, 255)
}

impl Wnd for Preview {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                self.paint(hwnd);
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let (h, c) = self.hit(x_of(lp), y_of(lp));
                if (h, c) != (self.hot, self.hot_close) {
                    self.hot = h;
                    self.hot_close = c;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = None;
                self.hot_close = false;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                let (h, c) = self.hit(x_of(lp), y_of(lp));
                if let Some(i) = h {
                    if c {
                        self.remove(hwnd, i);
                    } else {
                        let w = self.cards[i].hwnd;
                        hide();
                        taskbar::activate_window(w);
                    }
                }
                Some(0)
            }
            WM_MBUTTONUP => {
                // middle click closes the window, like Windows
                if let (Some(i), _) = self.hit(x_of(lp), y_of(lp)) {
                    self.remove(hwnd, i);
                }
                Some(0)
            }
            WM_TIMER if wp == T_WATCH => {
                self.watch(hwnd);
                Some(0)
            }
            m if m == WM_APP + 1 => {
                let target = PENDING.with(|p| p.take());
                let list = PENDING_LIST.with(|p| std::mem::take(&mut *p.borrow_mut()));
                hide();
                if let Some((monitor, anchor)) = target {
                    if !list.is_empty() {
                        show(monitor, anchor, list);
                    }
                }
                Some(0)
            }
            WM_DESTROY => {
                self.unregister();
                WND.with(|w| {
                    if w.get() == hwnd {
                        w.set(0)
                    }
                });
                Some(0)
            }
            _ => None,
        }
    }
}
