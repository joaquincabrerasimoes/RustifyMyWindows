//! The Plugins window (Settings > Plugins): installed plugins (on/off, settings, sign-in style
//! buttons, remove) and the ones published on GitHub (install, update). DLL plugins are marked
//! and confirmed before they are turned on, and safe mode is shown with a way out.
use super::manifest::{Kind, SettingType};
use super::{catalog, store, Plugin};
use crate::dialogs::{self, Field};
use crate::gfx::{self, sc, Fonts, Theme};
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicIsize, Ordering};

static HWND_: AtomicIsize = AtomicIsize::new(0);
const WM_LIST: u32 = WM_APP + 1;
const WM_DONE: u32 = WM_APP + 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    None,
    Tab(u8),
    LeaveSafe,
    Switch(usize),
    Settings(usize),
    /// A `button` setting of plugin i: (plugin, setting index)
    Action(usize, usize),
    Remove(usize),
    Folder(usize),
    Install(usize),
    OpenFolder,
}

struct Win {
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    tab: u8,
    installed: Vec<Plugin>,
    available: Option<Result<Vec<catalog::Available>, String>>,
    loading: bool,
    busy: Option<String>,
    hot: Hit,
    rects: Vec<(RECT, Hit)>,
    scroll: gfx::VScroll,
}

pub fn is_open() -> bool {
    let h = HWND_.load(Ordering::SeqCst);
    h != 0 && unsafe { IsWindow(h) } != 0
}

pub fn show() {
    let h = HWND_.load(Ordering::SeqCst);
    if h != 0 && unsafe { IsWindow(h) } != 0 {
        force_foreground(h);
        return;
    }
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Win>("BS_Plugins", CS_DBLCLKS, IDC_ARROW));
    let monitor = unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTOPRIMARY) };
    let dpi = crate::taskbar::monitor_dpi(monitor);
    let wa = crate::taskbar::usable_area(monitor);
    let (w, hh) = (sc(860, dpi).min(gfx::width(&wa)), sc(700, dpi).min(gfx::height(&wa)));
    let x = wa.left + (gfx::width(&wa) - w) / 2;
    let y = wa.top + (gfx::height(&wa) - hh) / 2;
    super::rescan();
    let st = Win { dpi, fonts: Fonts::new(dpi), bb: Default::default(), tab: 0, installed: super::plugins(), available: None, loading: false, busy: None, hot: Hit::None, rects: vec![], scroll: Default::default() };
    let h = create_window(st, "BS_Plugins", "Plugins - Control Panel", WS_OVERLAPPEDWINDOW, 0, x, y, w, hh, 0);
    if h != 0 {
        HWND_.store(h, Ordering::SeqCst);
        unsafe { ShowWindow(h, SW_SHOW) };
        force_foreground(h);
    }
}

fn dll_warning(name: &str) -> String {
    format!(
        "{name} is a DLL plugin: it runs inside Rusty Explorer instead of in its own program. That makes it faster, but if it has a bug it can make Rusty Explorer crash or stop responding.\n\n\
         If Rusty Explorer crashes 3 times in a row, it starts in safe mode with every DLL plugin turned off.\n\nTurn it on?"
    )
}

impl Win {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    fn reload(&mut self) {
        super::rescan();
        self.installed = super::plugins();
    }

    fn fetch(&mut self, hwnd: HWND) {
        if self.loading {
            return;
        }
        self.loading = true;
        std::thread::spawn(move || {
            let r = catalog::list();
            post_box(hwnd, WM_LIST, 0, r);
        });
    }

    /// Run `f` on a worker thread; its message (or error) is shown and the lists reloaded.
    fn run(&mut self, hwnd: HWND, what: &str, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(what.to_string());
        invalidate(hwnd);
        std::thread::spawn(move || {
            com_init();
            let r = f();
            post_box(hwnd, WM_DONE, 0, r);
        });
    }

    fn button(&self, dc: HDC, r: &RECT, label: &str, hot: bool, accent: bool, t: &Theme) {
        let rad = self.s(5);
        if accent {
            gfx::round_fill(dc, r, rad, if hot { gfx::blend(t.accent, t.bg, 0.85) } else { t.accent });
            gfx::text(dc, label, r, t.accent_text, self.fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        } else {
            gfx::round_fill(dc, r, rad, if hot { t.hover } else { t.input });
            gfx::round_frame(dc, r, rad, t.border);
            gfx::text(dc, label, r, t.text, self.fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
    }

    fn switch(&self, dc: HDC, r: &RECT, on: bool, t: &Theme) {
        let (w, h) = (self.s(40), self.s(20));
        let sw = gfx::rcw(r.right - w, (r.top + r.bottom - h) / 2, w, h);
        let k = self.s(12);
        if on {
            gfx::round_fill(dc, &sw, h, t.accent);
            gfx::round_fill(dc, &gfx::rcw(sw.right - h / 2 - k / 2 - self.s(1), (sw.top + sw.bottom - k) / 2, k, k), k, t.accent_text);
        } else {
            gfx::round_frame(dc, &sw, h, t.dim);
            let kk = self.s(10);
            gfx::round_fill(dc, &gfx::rcw(sw.left + h / 2 - kk / 2, (sw.top + sw.bottom - kk) / 2, kk, kk), kk, t.dim);
        }
        gfx::text(dc, if on { "On" } else { "Off" }, &gfx::rc(r.left, r.top, sw.left - self.s(10), r.bottom), t.text, self.fonts.ui, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
    }

    fn paint(&mut self, hwnd: HWND) {
        let cr = client_rect(hwnd);
        let mut bb = std::mem::take(&mut self.bb);
        gfx::paint(hwnd, &mut bb, |dc, _| self.draw(dc, &cr));
        self.bb = bb;
    }

    fn draw(&mut self, dc: HDC, cr: &RECT) {
        let t = gfx::theme();
        let s = |v| sc(v, self.dpi);
        self.rects.clear();
        gfx::fill(dc, cr, t.bg);
        let left = s(28);
        let right = cr.right - s(28);
        gfx::label(dc, "Plugins", &gfx::rc(left, s(14), right, s(60)), t.text, self.fonts.big);
        gfx::label(dc, "Add features to Rusty Explorer. Programs run on their own; DLLs run inside Rusty Explorer.", &gfx::rc(left, s(58), right, s(80)), t.dim, self.fonts.small);
        // tabs
        let mut x = left;
        for (i, name) in ["Installed", "Get plugins"].iter().enumerate() {
            let w = gfx::measure(dc, self.fonts.ui, name) + s(28);
            let r = gfx::rc(x, s(90), x + w, s(122));
            let sel = self.tab == i as u8;
            gfx::round_fill(dc, &r, s(16), if sel { t.sel } else if self.hot == Hit::Tab(i as u8) { t.hover } else { t.bg });
            gfx::text(dc, name, &r, t.text, if sel { self.fonts.bold } else { self.fonts.ui }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            self.rects.push((r, Hit::Tab(i as u8)));
            x = r.right + s(6);
        }
        let of = gfx::rc(right - s(160), s(90), right, s(122));
        self.button(dc, &of, "Plugins folder", self.hot == Hit::OpenFolder, false, &t);
        self.rects.push((of, Hit::OpenFolder));
        let mut top = s(134);
        let cfg = crate::config::snapshot();
        if cfg.plugins_safe_mode {
            let b = gfx::rc(left, top, right, top + s(64));
            gfx::round_fill(dc, &b, s(6), gfx::blend(t.warn, t.bg, 0.22));
            gfx::glyph(dc, self.fonts.icon, '\u{E7BA}', &gfx::rcw(b.left + s(12), b.top, s(28), gfx::height(&b)), t.warn);
            let tr = gfx::rc(b.left + s(48), b.top + s(8), b.right - s(230), b.bottom - s(8));
            gfx::text(dc, "Safe mode: Rusty Explorer crashed 3 times in a row, so DLL plugins are off.", &tr, t.text, self.fonts.ui, DT_WORDBREAK | DT_VCENTER);
            let br = gfx::rc(b.right - s(220), b.top + s(14), b.right - s(12), b.bottom - s(14));
            self.button(dc, &br, "Turn DLL plugins back on", self.hot == Hit::LeaveSafe, false, &t);
            self.rects.push((br, Hit::LeaveSafe));
            top = b.bottom + s(10);
        }
        if let Some(b) = &self.busy {
            gfx::label(dc, &format!("{b}\u{2026}"), &gfx::rc(left, top, right, top + s(24)), t.accent, self.fonts.small);
            top += s(26);
        }
        let list = gfx::rc(left, top, right, cr.bottom - s(12));
        unsafe {
            let sv = SaveDC(dc);
            IntersectClipRect(dc, list.left, list.top, list.right + s(20), list.bottom);
            let card_h = s(124);
            let gap = s(8);
            let n = if self.tab == 0 { self.installed.len() } else { self.available.as_ref().and_then(|r| r.as_ref().ok()).map(|v| v.len()).unwrap_or(0) };
            self.scroll.set(n as i32 * (card_h + gap), gfx::height(&list));
            let mut y = list.top - self.scroll.pos;
            if self.tab == 0 {
                if self.installed.is_empty() {
                    gfx::label(dc, "No plugins yet. Get some from the Get plugins tab.", &gfx::rc(list.left, list.top, list.right, list.top + s(30)), t.dim, self.fonts.ui);
                }
                let running = super::running_ids();
                for (i, p) in self.installed.iter().enumerate() {
                    let card = gfx::rc(list.left, y, list.right, y + card_h);
                    y += card_h + gap;
                    if card.bottom < list.top || card.top > list.bottom {
                        continue;
                    }
                    self.draw_card(dc, &card, &p.m, &t, true);
                    let on = super::is_enabled(p);
                    let sw = gfx::rc(card.right - s(120), card.top + s(14), card.right - s(16), card.top + s(46));
                    self.switch(dc, &sw, on, &t);
                    self.rects.push((sw, Hit::Switch(i)));
                    // status line
                    let st = store::status(&p.m.id);
                    let state = if !on {
                        "Off".to_string()
                    } else if p.m.kind == Kind::Dll && cfg.plugins_safe_mode {
                        "Off in safe mode".to_string()
                    } else if !st.is_empty() {
                        st
                    } else if running.contains(&p.m.id) {
                        "Running".to_string()
                    } else {
                        "Starts when needed".to_string()
                    };
                    gfx::label(dc, &state, &gfx::rc(card.left + s(64), card.top + s(64), card.right - s(16), card.top + s(84)), t.accent, self.fonts.small);
                    // buttons
                    let mut bx = card.left + s(64);
                    let by = card.bottom - s(38);
                    let mut btn = |label: &str, h: Hit, rects: &mut Vec<(RECT, Hit)>, me: &Self| {
                        let w = gfx::measure(dc, me.fonts.ui, label) + s(28);
                        let r = gfx::rc(bx, by, bx + w, by + s(30));
                        me.button(dc, &r, label, me.hot == h, false, &t);
                        rects.push((r, h));
                        bx = r.right + s(8);
                    };
                    let mut rects = std::mem::take(&mut self.rects);
                    if p.m.settings.iter().any(|x| x.ty != SettingType::Button) {
                        btn("Settings", Hit::Settings(i), &mut rects, self);
                    }
                    for (k, sd) in p.m.settings.iter().enumerate().filter(|(_, x)| x.ty == SettingType::Button) {
                        btn(&sd.label, Hit::Action(i, k), &mut rects, self);
                    }
                    btn("Open folder", Hit::Folder(i), &mut rects, self);
                    if p.dir.to_ascii_lowercase().starts_with(&super::user_dir().to_ascii_lowercase()) {
                        btn("Remove", Hit::Remove(i), &mut rects, self);
                    }
                    self.rects = rects;
                }
            } else {
                match &self.available {
                    None => gfx::label(dc, "Looking for plugins\u{2026}", &gfx::rc(list.left, list.top, list.right, list.top + s(30)), t.dim, self.fonts.ui),
                    Some(Err(e)) => {
                        gfx::text(dc, &format!("Couldn't get the list of plugins: {e}"), &gfx::rc(list.left, list.top, list.right, list.top + s(60)), t.dim, self.fonts.ui, DT_WORDBREAK);
                    }
                    Some(Ok(v)) if v.is_empty() => gfx::label(dc, "No plugins are published yet.", &gfx::rc(list.left, list.top, list.right, list.top + s(30)), t.dim, self.fonts.ui),
                    Some(Ok(v)) => {
                        for (i, a) in v.iter().enumerate() {
                            let card = gfx::rc(list.left, y, list.right, y + card_h);
                            y += card_h + gap;
                            if card.bottom < list.top || card.top > list.bottom {
                                continue;
                            }
                            let Some(m) = &a.manifest else { continue };
                            self.draw_card(dc, &card, m, &t, false);
                            let have = self.installed.iter().find(|p| p.m.id == a.id).map(|p| p.m.version.clone());
                            let label = match &have {
                                None => "Install".to_string(),
                                Some(hv) if super::manifest::version_cmp(&a.version, hv) == std::cmp::Ordering::Greater => format!("Update to {}", a.version),
                                Some(_) => String::new(),
                            };
                            let br = gfx::rc(card.right - s(170), card.top + s(14), card.right - s(16), card.top + s(46));
                            if label.is_empty() {
                                gfx::text(dc, "Installed", &br, t.dim, self.fonts.ui, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                            } else {
                                self.button(dc, &br, &label, self.hot == Hit::Install(i), true, &t);
                                self.rects.push((br, Hit::Install(i)));
                            }
                        }
                    }
                }
            }
            RestoreDC(dc, sv);
        }
        let track = gfx::rc(cr.right - s(14), list.top, cr.right - s(2), list.bottom);
        self.scroll.draw(dc, &track, &t, self.dpi);
    }

    fn draw_card(&self, dc: HDC, card: &RECT, m: &super::manifest::Manifest, t: &Theme, _installed: bool) {
        let s = |v| sc(v, self.dpi);
        gfx::round_fill(dc, card, s(6), t.surface);
        let ic = gfx::rcw(card.left + s(14), card.top + s(14), s(36), s(36));
        gfx::round_fill(dc, &ic, s(8), gfx::blend(t.accent, t.surface, 0.18));
        gfx::glyph(dc, self.fonts.icon, m.glyph, &ic, t.accent);
        let nx = card.left + s(64);
        let name_w = gfx::measure(dc, self.fonts.bold, &m.name);
        gfx::label(dc, &m.name, &gfx::rc(nx, card.top + s(10), card.right - s(130), card.top + s(34)), t.text, self.fonts.bold);
        let vx = nx + name_w + s(8);
        let ver = format!("{}{}", m.version, if m.author.is_empty() { String::new() } else { format!(" \u{00b7} {}", m.author) });
        gfx::label(dc, &ver, &gfx::rc(vx, card.top + s(10), card.right - s(130), card.top + s(34)), t.dim, self.fonts.small);
        // kind badge
        let (badge, col) = match m.kind {
            Kind::Dll => ("DLL \u{00b7} runs inside Rusty Explorer", t.warn),
            Kind::Exe => ("Program \u{00b7} runs on its own", t.dim),
        };
        let bw = gfx::measure(dc, self.fonts.small, badge) + s(16);
        let br = gfx::rc(nx, card.top + s(38), nx + bw, card.top + s(58));
        gfx::round_frame(dc, &br, s(10), col);
        gfx::text(dc, badge, &br, col, self.fonts.small, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        gfx::label(dc, &m.description, &gfx::rc(br.right + s(10), card.top + s(38), card.right - s(130), card.top + s(58)), t.dim, self.fonts.small);
    }

    fn hit(&self, x: i32, y: i32) -> Hit {
        self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| *h).unwrap_or(Hit::None)
    }

    fn click(&mut self, hwnd: HWND, h: Hit) {
        match h {
            Hit::Tab(i) => {
                self.tab = i;
                self.scroll.pos = 0;
                if i == 1 && self.available.is_none() {
                    self.fetch(hwnd);
                }
            }
            Hit::OpenFolder => {
                let d = super::user_dir();
                let _ = std::fs::create_dir_all(&d);
                crate::fm::open_window(crate::vfs::Loc::Local(d), None);
            }
            Hit::LeaveSafe => {
                crate::config::update(|c| c.plugins_safe_mode = false);
                super::sync();
            }
            Hit::Switch(i) => {
                let Some(p) = self.installed.get(i).cloned() else { return };
                let on = super::is_enabled(&p);
                if !on && p.m.kind == Kind::Dll && message_box(hwnd, &dll_warning(&p.m.name), "Plugins", MB_YESNO | MB_ICONWARNING) != IDYES {
                    return;
                }
                super::set_enabled(&p.m.id, !on);
            }
            Hit::Settings(i) => {
                let Some(p) = self.installed.get(i).cloned() else { return };
                let defs: Vec<_> = p.m.settings.iter().filter(|s| s.ty != SettingType::Button).cloned().collect();
                // each field, then its help as a note under it (notes wrap; labels don't)
                let fields: Vec<Field> = defs
                    .iter()
                    .flat_map(|d| {
                        let v = store::setting(&p.m, &d.key);
                        let label = d.label.as_str();
                        let field = match &d.ty {
                            SettingType::Secret => Field::password(label, &v),
                            SettingType::Toggle => Field::check(label, v == "1"),
                            SettingType::Choice(opts) => Field::choice(label, opts.clone(), opts.iter().position(|o| *o == v).unwrap_or(0)),
                            _ => Field::text(label, &v),
                        };
                        std::iter::once(field).chain((!d.help.is_empty()).then(|| Field::Note(d.help.clone())))
                    })
                    .collect();
                if let Some(vals) = dialogs::form(hwnd, &format!("{} settings", p.m.name), &p.m.description, fields, "Save") {
                    let vals = vals.into_iter().filter(|v| !matches!(v, dialogs::Value::None));
                    for (d, v) in defs.iter().zip(vals) {
                        let s = match &d.ty {
                            SettingType::Toggle => if v.bool() { "1" } else { "0" }.to_string(),
                            SettingType::Choice(opts) => opts.get(v.index()).cloned().unwrap_or_default(),
                            _ => v.text(),
                        };
                        store::set_setting(&p.m, &d.key, &s);
                    }
                    super::settings_changed(&p);
                }
            }
            Hit::Action(i, k) => {
                let Some(p) = self.installed.get(i).cloned() else { return };
                let Some(sd) = p.m.settings.get(k).cloned() else { return };
                if !super::is_enabled(&p) {
                    message_box(hwnd, &format!("Turn {} on first.", p.m.name), "Plugins", MB_ICONINFORMATION);
                    return;
                }
                let id = p.m.id.clone();
                self.run(hwnd, &format!("{}: {}", p.m.name, sd.label), move || super::action(&id, &sd.key));
            }
            Hit::Folder(i) => {
                if let Some(p) = self.installed.get(i) {
                    crate::fm::open_window(crate::vfs::Loc::Local(p.dir.clone()), None);
                }
            }
            Hit::Remove(i) => {
                let Some(p) = self.installed.get(i).cloned() else { return };
                if message_box(hwnd, &format!("Remove {}? Its settings and sign-ins are removed too.", p.m.name), "Plugins", MB_YESNO | MB_ICONQUESTION) == IDYES {
                    catalog::remove(&p.m.id);
                    self.reload();
                }
            }
            Hit::Install(i) => {
                let Some(a) = self.available.as_ref().and_then(|r| r.as_ref().ok()).and_then(|v| v.get(i)).cloned() else { return };
                let Some(m) = a.manifest.clone() else { return };
                let had = self.installed.iter().any(|p| p.m.id == a.id);
                if !had && m.kind == Kind::Dll && message_box(hwnd, &dll_warning(&m.name), "Plugins", MB_YESNO | MB_ICONWARNING) != IDYES {
                    return;
                }
                let name = m.name.clone();
                self.run(hwnd, &format!("Installing {name}"), move || {
                    catalog::install(&a)?;
                    if !had {
                        super::set_enabled(&a.id, true);
                    } else {
                        super::sync();
                    }
                    Ok(format!("{name} {} is installed.", a.version))
                });
            }
            Hit::None => {}
        }
        self.reload();
        invalidate(hwnd);
    }
}

impl Wnd for Win {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                crate::app::register(hwnd);
                // a page of the Control Panel in a window of its own: it goes with it on the taskbar
                set_window_icon(hwnd, ICON_CONTROL_PANEL);
                crate::applink::set_apart(hwnd, crate::applink::CONTROL_PANEL, "--control-panel", "Control Panel", ICON_CONTROL_PANEL);
                set_dark_titlebar(hwnd, gfx::is_dark());
                Some(0)
            }
            WM_PAINT => {
                self.paint(hwnd);
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_SIZE => {
                invalidate(hwnd);
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let mmi = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mmi.ptMinTrackSize = POINT { x: sc(640, self.dpi), y: sc(420, self.dpi) };
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let (x, y) = (x_of(lp), y_of(lp));
                if self.scroll.dragging() {
                    let cr = client_rect(hwnd);
                    let track = gfx::rc(cr.right - self.s(14), self.s(134), cr.right - self.s(2), cr.bottom - self.s(12));
                    if self.scroll.drag_to(y, &track) {
                        invalidate(hwnd);
                    }
                    return Some(0);
                }
                let h = self.hit(x, y);
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = Hit::None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let cr = client_rect(hwnd);
                let track = gfx::rc(cr.right - self.s(14), self.s(134), cr.right - self.s(2), cr.bottom - self.s(12));
                if self.scroll.press(x_of(lp), y_of(lp), &track) {
                    unsafe { SetCapture(hwnd) };
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.scroll.release() {
                    unsafe { ReleaseCapture() };
                    return Some(0);
                }
                let h = self.hit(x_of(lp), y_of(lp));
                self.click(hwnd, h);
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                if self.scroll.by(-d * self.s(90) / 120) {
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_LIST => {
                let r = unsafe { take_box::<Result<Vec<catalog::Available>, String>>(lp) };
                self.available = Some(*r);
                self.loading = false;
                invalidate(hwnd);
                Some(0)
            }
            WM_DONE => {
                let r = unsafe { take_box::<Result<String, String>>(lp) };
                let what = self.busy.take().unwrap_or_default();
                match *r {
                    Ok(m) if !m.is_empty() => {
                        message_box(hwnd, &m, "Plugins", MB_ICONINFORMATION);
                    }
                    Ok(_) => {}
                    Err(e) => {
                        message_box(hwnd, &format!("{what}: {e}"), "Plugins", MB_ICONWARNING);
                    }
                }
                self.reload();
                invalidate(hwnd);
                Some(0)
            }
            m if m == super::WM_APP_PLUGINS || m == crate::app::WM_APP_CONFIG => {
                self.reload();
                invalidate(hwnd);
                Some(0)
            }
            m if m == crate::app::WM_APP_THEME => {
                set_dark_titlebar(hwnd, gfx::is_dark());
                invalidate(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                HWND_.store(0, Ordering::SeqCst);
                Some(0)
            }
            _ => None,
        }
    }
}
