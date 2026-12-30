//! Immediate-mode drawing on a GDI back buffer. Solid fills use the DC brush/pen (no object
//! churn); antialiased graphs use the GDI+ flat API. No third-party rendering libraries.
use crate::ffi::*;
use crate::gpu;
use crate::util::*;
use std::cell::RefCell;
use std::collections::HashMap;

pub type Rect = RECT;

pub fn rc(l: i32, t: i32, r: i32, b: i32) -> Rect {
    RECT { left: l, top: t, right: r, bottom: b }
}
pub fn rwh(x: i32, y: i32, w: i32, h: i32) -> Rect {
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}
fn sides(r: &Rect) -> gpu::Rc {
    [r.left, r.top, r.right, r.bottom]
}
pub trait RectExt {
    fn w(&self) -> i32;
    fn h(&self) -> i32;
    fn contains(&self, x: i32, y: i32) -> bool;
    fn inset(&self, dx: i32, dy: i32) -> Rect;
    fn is_empty_rect(&self) -> bool;
}
impl RectExt for Rect {
    fn w(&self) -> i32 {
        self.right - self.left
    }
    fn h(&self) -> i32 {
        self.bottom - self.top
    }
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    fn inset(&self, dx: i32, dy: i32) -> Rect {
        rc(self.left + dx, self.top + dy, self.right - dx, self.bottom - dy)
    }
    fn is_empty_rect(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Family {
    Ui,
    Display,
    Icons,
    Mono,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Font {
    pub size: i32,
    pub weight: i32,
    pub family: Family,
}
pub const fn font(size: i32, weight: i32, family: Family) -> Font {
    Font { size, weight, family }
}
pub const F_UI: Font = font(12, 400, Family::Ui);
pub const F_UI_SEMI: Font = font(12, 600, Family::Ui);
pub const F_SMALL: Font = font(11, 400, Family::Ui);
pub const F_TITLE: Font = font(14, 600, Family::Ui);
pub const F_SECTION: Font = font(15, 400, Family::Ui);
pub const F_BIG: Font = font(28, 300, Family::Display);
pub const F_STAT: Font = font(20, 400, Family::Display);
pub const F_HEAD_PCT: Font = font(15, 400, Family::Ui);
pub const F_ICON: Font = font(16, 400, Family::Icons);
pub const F_ICON_SMALL: Font = font(10, 400, Family::Icons);

pub struct FontNames {
    pub ui: String,
    pub display: String,
    pub icons: String,
    pub mono: String,
}

pub fn detect_fonts() -> FontNames {
    unsafe extern "system" fn cb(lf: *const LOGFONTW, _: *const std::ffi::c_void, _: u32, l: LPARAM) -> i32 {
        let set = &mut *(l as *mut Vec<String>);
        set.push(from_wide(&(*lf).lfFaceName));
        1
    }
    let mut names: Vec<String> = Vec::new();
    unsafe {
        let dc = GetDC(0);
        let mut lf: LOGFONTW = std::mem::zeroed();
        lf.lfCharSet = 1; // DEFAULT_CHARSET
        EnumFontFamiliesExW(dc, &lf, cb, &mut names as *mut _ as LPARAM, 0);
        ReleaseDC(0, dc);
    }
    let has = |n: &str| names.iter().any(|x| x == n);
    FontNames {
        ui: if has("Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" }.into(),
        display: if has("Segoe UI Variable Display") { "Segoe UI Variable Display" } else { "Segoe UI" }.into(),
        icons: if has("Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" }.into(),
        mono: "Consolas".into(),
    }
}

pub struct Gfx {
    pub dc: HDC,
    pub scale: f32,
    fonts: RefCell<HashMap<Font, HFONT>>,
    names: FontNames,
    wbuf: RefCell<Vec<u16>>,
    pub smooth: bool,
    gdip_ok: bool,
    cur_font: RefCell<HFONT>,
}

pub const AL_LEFT: u32 = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
pub const AL_RIGHT: u32 = DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
pub const AL_CENTER: u32 = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;

impl Gfx {
    pub fn new(names: FontNames) -> Gfx {
        let mut token = 0usize;
        let input = GdiplusStartupInput { GdiplusVersion: 1, DebugEventCallback: std::ptr::null_mut(), SuppressBackgroundThread: 0, SuppressExternalCodecs: 1 };
        let ok = unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) } == 0;
        Gfx {
            dc: 0,
            scale: 1.0,
            fonts: RefCell::new(HashMap::new()),
            names,
            wbuf: RefCell::new(Vec::with_capacity(512)),
            smooth: true,
            gdip_ok: ok,
            cur_font: RefCell::new(0),
        }
    }

    #[inline]
    pub fn s(&self, v: i32) -> i32 {
        (v as f32 * self.scale).round() as i32
    }
    #[inline]
    pub fn sf(&self, v: f32) -> f32 {
        v * self.scale
    }

    pub fn set_scale(&mut self, scale: f32) {
        if (scale - self.scale).abs() > 0.001 {
            self.scale = scale;
            self.clear_fonts();
        }
    }

    pub fn clear_fonts(&mut self) {
        for (_, f) in self.fonts.borrow_mut().drain() {
            unsafe { DeleteObject(f) };
        }
        *self.cur_font.borrow_mut() = 0;
    }

    pub fn hfont(&self, f: Font) -> HFONT {
        if let Some(&h) = self.fonts.borrow().get(&f) {
            return h;
        }
        let mut lf: LOGFONTW = unsafe { std::mem::zeroed() };
        lf.lfHeight = -((f.size as f32 * self.scale).round() as i32);
        lf.lfWeight = f.weight;
        lf.lfCharSet = 1;
        lf.lfQuality = CLEARTYPE_QUALITY;
        let name = match f.family {
            Family::Ui => &self.names.ui,
            Family::Display => &self.names.display,
            Family::Icons => &self.names.icons,
            Family::Mono => &self.names.mono,
        };
        for (i, c) in name.encode_utf16().take(31).enumerate() {
            lf.lfFaceName[i] = c;
        }
        let h = unsafe { CreateFontIndirectW(&lf) };
        self.fonts.borrow_mut().insert(f, h);
        h
    }

    fn select_font(&self, f: Font) {
        let h = self.hfont(f);
        let mut cur = self.cur_font.borrow_mut();
        if *cur != h {
            unsafe { SelectObject(self.dc, h) };
            *cur = h;
        }
    }

    /// The window is drawn with the graphics card. (Its clips are always rectangles: `gpu` can do everything.)
    #[inline]
    fn on(&self) -> bool {
        gpu::on(self.dc)
    }

    pub fn begin(&mut self, dc: HDC) {
        self.dc = dc;
        *self.cur_font.borrow_mut() = 0;
        unsafe {
            SetBkMode(dc, TRANSPARENT);
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
        }
    }

    pub fn fill(&self, r: Rect, c: u32) {
        if r.is_empty_rect() || self.on() && gpu::fill(self.dc, &sides(&r), c, 255) {
            return;
        }
        unsafe {
            SetDCBrushColor(self.dc, c);
            FillRect(self.dc, &r, GetStockObject(DC_BRUSH));
        }
    }

    pub fn frame(&self, r: Rect, c: u32) {
        self.fill(rc(r.left, r.top, r.right, r.top + 1), c);
        self.fill(rc(r.left, r.bottom - 1, r.right, r.bottom), c);
        self.fill(rc(r.left, r.top, r.left + 1, r.bottom), c);
        self.fill(rc(r.right - 1, r.top, r.right, r.bottom), c);
    }

    pub fn hline(&self, x1: i32, x2: i32, y: i32, c: u32) {
        self.fill(rc(x1, y, x2, y + 1), c);
    }
    pub fn vline(&self, x: i32, y1: i32, y2: i32, c: u32) {
        self.fill(rc(x, y1, x + 1, y2), c);
    }

    /// Rounded rectangle; antialiased through GDI+ when smoothing is enabled.
    pub fn round_rect(&self, r: Rect, radius: i32, fill: u32, border: Option<u32>) {
        if r.is_empty_rect() {
            return;
        }
        if self.on() {
            gpu::round(self.dc, &sides(&r), radius as f32, 0.0, fill);
            if let Some(b) = border {
                gpu::round(self.dc, &sides(&r), radius as f32, 1.0, b);
            }
            return;
        }
        if self.smooth && self.gdip_ok && radius > 0 {
            unsafe {
                let mut g = 0isize;
                if GdipCreateFromHDC(self.dc, &mut g) != 0 {
                    return;
                }
                GdipSetSmoothingMode(g, 4);
                GdipSetPixelOffsetMode(g, 4);
                let mut path = 0isize;
                GdipCreatePath(0, &mut path);
                let (x, y, w, h) = (r.left as f32, r.top as f32, r.w() as f32 - 1.0, r.h() as f32 - 1.0);
                let d = (radius * 2) as f32;
                let d = d.min(w).min(h);
                GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
                GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
                GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
                GdipClosePathFigure(path);
                let mut br = 0isize;
                GdipCreateSolidFill(argb(fill, 255), &mut br);
                GdipFillPath(g, br, path);
                GdipDeleteBrush(br);
                if let Some(bc) = border {
                    let mut pen = 0isize;
                    GdipCreatePen1(argb(bc, 255), 1.0, 2, &mut pen);
                    GdipDrawPath(g, pen, path);
                    GdipDeletePen(pen);
                }
                GdipDeletePath(path);
                GdipDeleteGraphics(g);
            }
        } else {
            unsafe {
                SetDCBrushColor(self.dc, fill);
                SetDCPenColor(self.dc, border.unwrap_or(fill));
                let d = radius * 2;
                RoundRect(self.dc, r.left, r.top, r.right, r.bottom, d, d);
            }
        }
    }

    pub fn ellipse(&self, r: Rect, fill: u32) {
        if self.on() {
            gpu::ellipse(self.dc, &sides(&r), 0.0, fill);
            return;
        }
        if self.smooth && self.gdip_ok {
            unsafe {
                let mut g = 0isize;
                if GdipCreateFromHDC(self.dc, &mut g) != 0 {
                    return;
                }
                GdipSetSmoothingMode(g, 4);
                let mut br = 0isize;
                GdipCreateSolidFill(argb(fill, 255), &mut br);
                GdipFillEllipse(g, br, r.left as f32, r.top as f32, r.w() as f32, r.h() as f32);
                GdipDeleteBrush(br);
                GdipDeleteGraphics(g);
            }
        } else {
            unsafe {
                SetDCBrushColor(self.dc, fill);
                SetDCPenColor(self.dc, fill);
                Ellipse(self.dc, r.left, r.top, r.right, r.bottom);
            }
        }
    }

    pub fn text(&self, r: Rect, s: &str, f: Font, color: u32, flags: u32) {
        let s = crate::i18n::drawn(s);
        if s.is_empty() || r.is_empty_rect() {
            return;
        }
        self.select_font(f);
        let mut w = self.wbuf.borrow_mut();
        w.clear();
        w.extend(s.encode_utf16());
        let mut r = r;
        unsafe {
            SetTextColor(self.dc, color);
            if !self.on() {
                DrawTextW(self.dc, w.as_ptr(), w.len() as i32, &mut r, flags);
            } else if !gpu::text(self.dc, &w, &sides(&r), flags) {
                gpu::through(self.dc, &sides(&r), &mut || {
                    let mut r = r;
                    DrawTextW(self.dc, w.as_ptr(), w.len() as i32, &mut r, flags);
                });
            }
        }
    }

    pub fn text_width(&self, s: &str, f: Font) -> i32 {
        let s = crate::i18n::drawn(s);
        if s.is_empty() {
            return 0;
        }
        self.select_font(f);
        let mut w = self.wbuf.borrow_mut();
        w.clear();
        w.extend(s.encode_utf16());
        let mut sz = SIZE::default();
        unsafe { GetTextExtentPoint32W(self.dc, w.as_ptr(), w.len() as i32, &mut sz) };
        sz.cx
    }

    pub fn icon_glyph(&self, r: Rect, glyph: char, size: i32, color: u32) {
        let mut buf = [0u8; 4];
        self.text(r, glyph.encode_utf8(&mut buf), font(size, 400, Family::Icons), color, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }

    pub fn draw_icon(&self, icon: isize, x: i32, y: i32, size: i32) {
        if icon != 0 {
            let draw = || _ = unsafe { DrawIconEx(self.dc, x, y, icon, size, size, 0, 0, DI_NORMAL) };
            if self.on() {
                gpu::through(self.dc, &[x, y, x + size, y + size], &mut || draw());
            } else {
                draw();
            }
        }
    }

    pub fn clip(&self, r: Rect) -> i32 {
        unsafe {
            let n = SaveDC(self.dc);
            IntersectClipRect(self.dc, r.left, r.top, r.right, r.bottom);
            n
        }
    }
    pub fn unclip(&self, n: i32) {
        unsafe { RestoreDC(self.dc, n) };
        *self.cur_font.borrow_mut() = 0;
        unsafe {
            SelectObject(self.dc, GetStockObject(DC_BRUSH));
            SelectObject(self.dc, GetStockObject(DC_PEN));
        }
    }

    pub fn polyline(&self, pts: &[POINT], c: u32, width: i32) {
        if pts.len() < 2 {
            return;
        }
        if self.on() {
            // the middle of the pixels
            let pts: Vec<(f32, f32)> = pts.iter().map(|p| (p.x as f32 + 0.5, p.y as f32 + 0.5)).collect();
            gpu::lines(self.dc, &pts, width.max(1) as f32, false, c, 255);
            return;
        }
        unsafe {
            if width <= 1 {
                SetDCPenColor(self.dc, c);
                Polyline(self.dc, pts.as_ptr(), pts.len() as i32);
            } else {
                let pen = CreatePen(PS_SOLID, width, c);
                let old = SelectObject(self.dc, pen);
                Polyline(self.dc, pts.as_ptr(), pts.len() as i32);
                SelectObject(self.dc, old);
                DeleteObject(pen);
            }
        }
    }

    /// Draws a time-series graph inside `r`.
    /// * `data` newest last; `points` = how many samples span the width;
    /// * values are divided by `max`.
    pub fn series(&self, r: Rect, data: &[f32], points: usize, max: f32, line: u32, fill: Option<(u32, u8)>, dashed: bool, width: f32) {
        if data.is_empty() || r.w() < 2 || r.h() < 2 || points < 2 {
            return;
        }
        let n = data.len().min(points);
        let slice = &data[data.len() - n..];
        let step = r.w() as f32 / (points - 1) as f32;
        let x0 = r.right as f32 - (n - 1) as f32 * step;
        let hh = (r.h() - 1) as f32;
        let ys = |v: f32| r.bottom as f32 - 1.0 - (v / max).clamp(0.0, 1.0) * hh;
        if self.on() {
            let n0 = self.clip(r);
            let mut pts: Vec<(f32, f32)> = slice.iter().enumerate().map(|(i, &v)| (x0 + i as f32 * step, ys(v))).collect();
            if let Some((fc, alpha)) = fill {
                let mut poly = pts.clone();
                poly.push((r.right as f32, r.bottom as f32));
                poly.push((x0, r.bottom as f32));
                gpu::lines(self.dc, &poly, 0.0, false, fc, alpha);
            }
            if pts.len() == 1 {
                pts.push(pts[0]);
            }
            gpu::lines(self.dc, &pts, self.sf(width), dashed, line, 255);
            self.unclip(n0);
        } else if self.smooth && self.gdip_ok {
            unsafe {
                let mut g = 0isize;
                if GdipCreateFromHDC(self.dc, &mut g) != 0 {
                    return;
                }
                GdipSetClipRectI(g, r.left, r.top, r.w(), r.h(), 0);
                GdipSetSmoothingMode(g, 4);
                GdipSetPixelOffsetMode(g, 4);
                let mut pts: Vec<GpPointF> = slice.iter().enumerate().map(|(i, &v)| GpPointF { x: x0 + i as f32 * step, y: ys(v) }).collect();
                if let Some((fc, alpha)) = fill {
                    let mut poly = pts.clone();
                    poly.push(GpPointF { x: r.right as f32, y: r.bottom as f32 });
                    poly.push(GpPointF { x: x0, y: r.bottom as f32 });
                    let mut br = 0isize;
                    GdipCreateSolidFill(argb(fc, alpha), &mut br);
                    GdipFillPolygon(g, br, poly.as_ptr(), poly.len() as i32, 0);
                    GdipDeleteBrush(br);
                }
                let mut pen = 0isize;
                GdipCreatePen1(argb(line, 255), self.sf(width), 2, &mut pen);
                GdipSetPenLineJoin(pen, 2);
                if dashed {
                    GdipSetPenDashStyle(pen, 1);
                }
                if pts.len() == 1 {
                    pts.push(pts[0]);
                }
                GdipDrawLines(g, pen, pts.as_ptr(), pts.len() as i32);
                GdipDeletePen(pen);
                GdipDeleteGraphics(g);
            }
        } else {
            let pts: Vec<POINT> = slice.iter().enumerate().map(|(i, &v)| POINT { x: (x0 + i as f32 * step).round() as i32, y: ys(v).round() as i32 }).collect();
            let n0 = self.clip(r);
            if let Some((fc, _)) = fill {
                let mut poly = pts.clone();
                poly.push(POINT { x: r.right, y: r.bottom });
                poly.push(POINT { x: x0 as i32, y: r.bottom });
                unsafe {
                    SetDCBrushColor(self.dc, fc);
                    SetDCPenColor(self.dc, fc);
                    Polygon(self.dc, poly.as_ptr(), poly.len() as i32);
                }
            }
            if dashed {
                unsafe {
                    let pen = CreatePen(PS_DOT, 1, line);
                    let old = SelectObject(self.dc, pen);
                    Polyline(self.dc, pts.as_ptr(), pts.len() as i32);
                    SelectObject(self.dc, old);
                    DeleteObject(pen);
                }
            } else {
                self.polyline(&pts, line, (width * self.scale).round().max(1.0) as i32);
            }
            self.unclip(n0);
        }
    }

    /// Copies the back buffer into a PNG (used by `--screenshot`).
    pub fn snapshot_png(&self, bmp: HBITMAP, w: i32, h: i32) -> Vec<u8> {
        let mut bi: BITMAPINFO = unsafe { std::mem::zeroed() };
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut px = vec![0u8; (w * h * 4) as usize];
        unsafe { GetDIBits(self.dc, bmp, 0, h as u32, px.as_mut_ptr() as *mut _, &mut bi, DIB_RGB_COLORS) };
        encode_png(w as u32, h as u32, &px)
    }
}

pub fn argb(c: u32, a: u8) -> u32 {
    let r = c & 0xff;
    let g = (c >> 8) & 0xff;
    let b = (c >> 16) & 0xff;
    (a as u32) << 24 | r << 16 | g << 8 | b
}

/// Back buffer that survives between paints and is only recreated on resize.
pub struct BackBuffer {
    pub dc: HDC,
    pub bmp: HBITMAP,
    old: HGDIOBJ,
    pub w: i32,
    pub h: i32,
}

impl BackBuffer {
    pub fn new() -> Self {
        BackBuffer { dc: 0, bmp: 0, old: 0, w: 0, h: 0 }
    }
    pub fn ensure(&mut self, wnd_dc: HDC, w: i32, h: i32) {
        if self.dc != 0 && self.w == w && self.h == h {
            return;
        }
        self.release();
        unsafe {
            self.dc = CreateCompatibleDC(wnd_dc);
            self.bmp = CreateCompatibleBitmap(wnd_dc, w.max(1), h.max(1));
            self.old = SelectObject(self.dc, self.bmp);
        }
        self.w = w;
        self.h = h;
    }
    pub fn release(&mut self) {
        if self.dc != 0 {
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                DeleteDC(self.dc);
            }
            self.dc = 0;
        }
    }
}
