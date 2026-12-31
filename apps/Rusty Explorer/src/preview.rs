//! Live window previews shown when hovering a running app on the taskbar.
//! Each window of the app gets a card (icon, title, close button) with a live
//! DWM thumbnail; cards are laid out along the taskbar (side by side for a
//! horizontal bar, stacked for a vertical one).
use crate::config;
use crate::gfx::{self, g, sc, Fonts};
use crate::sys::*;
use crate::taskband::{self, Tool};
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
const DWM_TNP_RECTSOURCE: u32 = 0x2;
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

/// The live picture of `src` in the window `dest`, and its size. Of a minimized window Windows keeps the last one,
/// and for one that was never drawn it makes one with its icon. `None`: there is none, we show the icon.
pub(crate) fn picture_of(dest: HWND, src: HWND) -> Option<(isize, (i32, i32))> {
    let mut id = 0isize;
    if unsafe { DwmRegisterThumbnail(dest, src, &mut id) } != 0 {
        return None;
    }
    let mut sz = SIZE::default();
    unsafe { DwmQueryThumbnailSourceSize(id, &mut sz) };
    if unsafe { IsIconic(src) } != 0 && (sz.cx <= 0 || sz.cy <= 0) {
        unsafe { DwmUnregisterThumbnail(id) };
        return None;
    }
    Some((id, (sz.cx, sz.cy)))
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
    /// The window, or the one that stands for a tab of it.
    hwnd: HWND,
    /// The app's window: the same one, or the one with the tab.
    app: HWND,
    /// The window in the picture.
    pictured: HWND,
    tools: Vec<(RECT, Tool)>,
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
    hot_tool: Option<u32>,
    /// The cards have a row for buttons.
    row: bool,
    anchor: RECT,
    outside_since: Option<Instant>,
    shown_at: Instant,
}

const T_WATCH: usize = 1;
/// The row of an app's buttons under the pictures (96-dpi units).
const TOOL_ROW: i32 = 32;

thread_local! {
    static WND: Cell<HWND> = const { Cell::new(0) };
    /// Where the mouse was in the last moments (`TRAIL_MS`).
    static TRAIL: std::cell::RefCell<Vec<(Instant, POINT)>> = const { std::cell::RefCell::new(Vec::new()) };
}
const TRAIL_MS: u128 = 150;

/// The mouse is on its way to the previews that are open. The way there from a button often goes over the
/// button beside it, which must not put its own in their place. Call it with every move over the taskbar.
pub fn heading() -> bool {
    let to = cursor_pos();
    let from = TRAIL.with(|t| {
        let mut t = t.borrow_mut();
        t.retain(|x| x.0.elapsed().as_millis() <= TRAIL_MS);
        let from = t.first().map(|x| x.1);
        t.push((Instant::now(), to));
        from
    });
    let h = WND.with(|w| w.get());
    let Some(from) = from.filter(|_| h != 0 && !crate::app::test_mode()) else { return false };
    let r = window_rect(h);
    // along the taskbar, and how far from the side of the previews that is next to it
    let (side, a, b) = match taskbar::edge() {
        config::EDGE_LEFT => ((r.top, r.bottom), (from.y, r.left - from.x), (to.y, r.left - to.x)),
        config::EDGE_RIGHT => ((r.top, r.bottom), (from.y, from.x - r.right), (to.y, to.x - r.right)),
        config::EDGE_TOP => ((r.left, r.right), (from.x, r.top - from.y), (to.x, r.top - to.y)),
        _ => ((r.left, r.right), (from.x, from.y - r.bottom), (to.x, to.y - r.bottom)),
    };
    reaches(side, a, b)
}
/// Going on from `a` to `b` (place along the side, distance from it) ends on the side.
fn reaches(side: (i32, i32), a: (i32, i32), b: (i32, i32)) -> bool {
    let nearer = a.1 - b.1;
    if a.1 <= 0 || nearer < 2 {
        return false;
    }
    let end = a.0 as i64 + (b.0 - a.0) as i64 * a.1 as i64 / nearer as i64;
    (side.0 as i64..=side.1 as i64).contains(&end)
}
/// The room between the previews and their button.
fn gap(r: &RECT, anchor: &RECT) -> RECT {
    match taskbar::edge() {
        config::EDGE_LEFT => gfx::rc(anchor.right, r.top, r.left, r.bottom),
        config::EDGE_RIGHT => gfx::rc(r.right, r.top, anchor.left, r.bottom),
        config::EDGE_TOP => gfx::rc(r.left, anchor.bottom, r.right, r.top),
        _ => gfx::rc(r.left, r.bottom, r.right, anchor.top),
    }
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

/// The app changed what the preview of its window has (taskband.rs).
pub fn renew(app: HWND) {
    let h = WND.with(|w| w.get());
    if h == 0 {
        return;
    }
    let again = with_state(h, |p| {
        if !p.cards.iter().any(|c| c.app == app || c.hwnd == app) {
            return None;
        }
        if p.row != p.wants_row() {
            return Some((p.anchor, p.apps()));
        }
        p.place_tools();
        p.update_thumbs();
        invalidate(h);
        None
    });
    if let Some(Some((anchor, apps))) = again {
        rebuild(h, anchor, apps, 0);
    }
}
/// Show it again with these windows, once the handler that is running has returned.
fn rebuild(hwnd: HWND, anchor: RECT, apps: Vec<HWND>, without: HWND) {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    PENDING.with(|p| p.set(Some((monitor, anchor, without))));
    PENDING_LIST.with(|p| *p.borrow_mut() = apps);
    unsafe { PostMessageW(hwnd, WM_APP + 1, 0, 0) };
}

/// Show previews of `windows` for the taskbar item at `anchor` (screen rect).
pub fn show(monitor: HMONITOR, anchor: RECT, windows: Vec<HWND>) {
    show_but(monitor, anchor, windows, 0);
}
/// The same, `without` one that is being closed.
fn show_but(monitor: HMONITOR, anchor: RECT, apps: Vec<HWND>, without: HWND) {
    // the app of each, what it shows and its picture: an app can have a preview for each of its tabs
    let mut all: Vec<(HWND, HWND, HWND)> = vec![];
    for app in apps.into_iter().filter(|&h| unsafe { IsWindow(h) } != 0) {
        let tabs = taskband::tabs(app);
        if tabs.is_empty() {
            all.push((app, app, app));
        }
        all.extend(tabs.into_iter().map(|t| (app, t.hwnd, if t.shows_app { app } else { t.hwnd })));
    }
    all.retain(|x| x.1 != without);
    let windows: Vec<HWND> = all.iter().map(|x| x.1).collect();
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
        all.iter()
            .map(|&(app, h, _)| {
                let t = s.tasks.iter().find(|t| t.hwnd == app);
                let title = if h == app { t.map(|t| t.title.clone()).unwrap_or_default() } else { window_text(h) };
                (h, title, t.map(|t| t.icon).unwrap_or(0))
            })
            .collect()
    })
    .unwrap_or_default();
    let cards: Vec<Card> = info
        .into_iter()
        .zip(&all)
        .map(|((hwnd, title, icon), &(app, _, pictured))| Card { hwnd, app, pictured, tools: vec![], title, icon, thumb: 0, src: (0, 0), rect: RECT::default(), thumb_box: RECT::default(), close: RECT::default() })
        .collect();
    let st = Preview { dpi, fonts: Fonts::new(dpi), bb: Default::default(), cards, hot: None, hot_close: false, hot_tool: None, row: false, anchor, outside_since: None, shown_at: Instant::now() };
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
            if let Some((id, size)) = picture_of(hwnd, c.pictured) {
                (c.thumb, c.src) = (id, size);
            }
        }
        let vert = matches!(taskbar::edge(), config::EDGE_LEFT | config::EDGE_RIGHT);
        let pad = self.s(8);
        let header = self.s(30);
        let spacing = self.s(4);
        let (mut tw, mut thh) = (self.s(224), self.s(132));
        self.row = self.wants_row();
        let row = if self.row { self.s(TOOL_ROW) } else { 0 };
        let card = |tw: i32, thh: i32| (tw + 2 * pad, header + thh + pad + row);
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
            c.thumb_box = gfx::rc(c.rect.left + pad, c.rect.top + header, c.rect.right - pad, c.rect.bottom - pad - row);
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
        self.place_tools();
        self.update_thumbs();
    }

    fn apps(&self) -> Vec<HWND> {
        let mut v: Vec<HWND> = self.cards.iter().map(|c| c.app).collect();
        v.dedup();
        v
    }
    fn wants_row(&self) -> bool {
        self.cards.iter().any(|c| !taskband::tools(c.hwnd).is_empty())
    }
    /// The buttons the app gave each window, in the middle under its picture.
    fn place_tools(&mut self) {
        let (row, dpi) = (self.row, self.dpi);
        for c in &mut self.cards {
            let tools = if row { taskband::tools(c.hwnd) } else { vec![] };
            let n = tools.len().max(1) as i32;
            let w = sc(34, dpi).min(gfx::width(&c.thumb_box) / n);
            let x = (c.thumb_box.left + c.thumb_box.right - n * w) / 2;
            let y = c.thumb_box.bottom + sc(5, dpi);
            c.tools = tools.into_iter().enumerate().map(|(i, t)| (gfx::rcw(x + i as i32 * w, y, w, sc(28, dpi)), t)).collect();
        }
    }
    /// The picture of a tab only has a size once its app has drawn it.
    fn late_pictures(&mut self, hwnd: HWND) {
        let mut new = false;
        for c in self.cards.iter_mut().filter(|c| c.thumb != 0 && c.src.0 <= 0) {
            let mut sz = SIZE::default();
            unsafe { DwmQueryThumbnailSourceSize(c.thumb, &mut sz) };
            c.src = (sz.cx, sz.cy);
            new |= sz.cx > 0;
        }
        if new {
            self.update_thumbs();
            invalidate(hwnd);
        }
    }

    fn update_thumbs(&self) {
        for c in &self.cards {
            if c.thumb == 0 {
                continue;
            }
            // the app may want only a part of its window to be seen
            let clip = taskband::clip(c.hwnd).filter(|_| c.pictured == c.hwnd);
            let (sw, sh) = clip.map_or(c.src, |r| (gfx::width(&r), gfx::height(&r)));
            let dest = fit(&c.thumb_box, sw, sh);
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY | if clip.is_some() { DWM_TNP_RECTSOURCE } else { 0 },
                rcDestination: dest,
                rcSource: clip.unwrap_or_default(),
                opacity: 255,
                fVisible: 1,
                fSourceClientAreaOnly: clip.is_some() as BOOL,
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
                    crate::thumbs::draw_hicon(dc, c.icon, c.rect.left + self.s(8), hy, ip);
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
                for (tr, tool) in &c.tools {
                    let on = tool.flags & (taskband::TOOL_DISABLED | taskband::TOOL_PASSIVE) == 0;
                    if on && hot && self.hot_tool == Some(tool.id) {
                        gfx::round_fill(dc, tr, self.s(4), t.press);
                    }
                    let px = self.s(16);
                    let (x, y) = ((tr.left + tr.right - px) / 2, (tr.top + tr.bottom - px) / 2);
                    if tool.flags & taskband::TOOL_DISABLED != 0 {
                        crate::thumbs::draw_hicon_in(dc, tool.icon, x, y, px, gfx::blend(t.dim, t.flyout, 0.5));
                    } else {
                        crate::thumbs::draw_hicon(dc, tool.icon, x, y, px);
                    }
                }
                if c.thumb == 0 || c.src.0 <= 0 {
                    // no DWM image: the app icon on a soft panel
                    gfx::round_fill(dc, &c.thumb_box, self.s(6), t.surface);
                    let big = self.s(48);
                    let bx = (c.thumb_box.left + c.thumb_box.right - big) / 2;
                    let by = (c.thumb_box.top + c.thumb_box.bottom - big) / 2;
                    if c.icon != 0 {
                        crate::thumbs::draw_hicon(dc, c.icon, bx, by, big);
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

    /// The button of a card at a point.
    fn hit_tool(&self, x: i32, y: i32) -> Option<(HWND, &Tool)> {
        self.cards.iter().find_map(|c| c.tools.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, t)| (c.hwnd, t)))
    }
    /// The tip of what is under the mouse: a button's, or the one the app gave the preview.
    fn show_tip(&self, hwnd: HWND) {
        let p = self.hot.and_then(|i| self.cards.get(i)).map(|c| {
            let tool = c.tools.iter().find(|(_, t)| Some(t.id) == self.hot_tool);
            match tool {
                Some((r, t)) => (t.tip.clone(), *r),
                None => (taskband::tip(c.hwnd), c.rect),
            }
        });
        match p.filter(|(s, _)| !s.is_empty()) {
            Some((text, r)) => {
                let w = window_rect(hwnd);
                crate::tooltip::show(&text, w.left + (r.left + r.right) / 2, w.top + r.top, true);
            }
            None => crate::tooltip::hide(),
        }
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
        let r = window_rect(hwnd);
        // (always asked: it keeps where the mouse was)
        let coming = heading();
        let inside = coming || [r, self.anchor, gap(&r, &self.anchor)].iter().any(|r| gfx::hit(r, p.x, p.y));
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
        // (the window of a tab passes it on to its app)
        let w = self.cards[i].hwnd;
        taskbar::close_window(w);
        let rest: Vec<HWND> = self.apps().into_iter().filter(|&h| h != w).collect();
        rebuild(hwnd, self.anchor, rest, w);
    }
}

thread_local! {
    static PENDING: Cell<Option<(HMONITOR, RECT, HWND)>> = const { Cell::new(None) };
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
                let tool = self.hit_tool(x_of(lp), y_of(lp)).map(|(_, t)| t.id);
                if (h, c, tool) != (self.hot, self.hot_close, self.hot_tool) {
                    self.hot = h;
                    self.hot_close = c;
                    self.hot_tool = tool;
                    self.show_tip(hwnd);
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = None;
                self.hot_close = false;
                self.hot_tool = None;
                crate::tooltip::hide();
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                if let Some((app, tool)) = self.hit_tool(x_of(lp), y_of(lp)).map(|(h, t)| (h, t.clone())) {
                    if tool.flags & (taskband::TOOL_DISABLED | taskband::TOOL_PASSIVE) == 0 {
                        taskband::press(app, tool.id);
                        if tool.flags & taskband::TOOL_CLOSES != 0 {
                            hide();
                        }
                    }
                    return Some(0);
                }
                let (h, c) = self.hit(x_of(lp), y_of(lp));
                if let Some(i) = h {
                    if c {
                        self.remove(hwnd, i);
                    } else {
                        let (w, app) = (self.cards[i].hwnd, self.cards[i].app);
                        hide();
                        taskbar::activate_window(app);
                        if w != app {
                            // the app goes to the tab when the window that stands for it is activated
                            const WA_ACTIVE: WPARAM = 1;
                            unsafe { PostMessageW(w, WM_ACTIVATE, WA_ACTIVE, 0) };
                        }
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
                self.late_pictures(hwnd);
                self.watch(hwnd);
                Some(0)
            }
            m if m == WM_APP + 1 => {
                let target = PENDING.with(|p| p.take());
                let list = PENDING_LIST.with(|p| std::mem::take(&mut *p.borrow_mut()));
                hide();
                if let Some((monitor, anchor, without)) = target {
                    if !list.is_empty() {
                        show_but(monitor, anchor, list, without);
                    }
                }
                Some(0)
            }
            WM_DESTROY => {
                crate::tooltip::hide();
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

#[cfg(test)]
mod way_tests {
    use super::reaches;

    #[test]
    fn the_way_to_the_previews() {
        let side = (100, 600);
        // up and to the left, over the button beside it
        assert!(reaches(side, (350, 40), (320, 30)));
        // straight up
        assert!(reaches(side, (350, 40), (350, 30)));
        // along the taskbar, also when it isn't quite straight
        assert!(!reaches(side, (350, 40), (300, 40)));
        assert!(!reaches(side, (350, 40), (300, 36)));
        // away from them, and past their end
        assert!(!reaches(side, (350, 30), (350, 40)));
        assert!(!reaches(side, (650, 40), (660, 30)));
    }
}
