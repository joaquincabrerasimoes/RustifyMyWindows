//! The window: what the gallery, the viewer and the editor have in common.

mod editor;
mod gallery;
mod viewer;

use crate::files::Item;
use crate::gui::*;
use crate::library::{self, Watcher, APP};
use crate::shell::{self, Before, Cursor};
use crate::work::{Event, Loader, Post, Thumbs, WM_EVENTS};
#[cfg(test)]
pub use editor::save as save_edit;
use editor::Editor;
use gallery::Gallery;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
use viewer::Viewer;

pub const CLASS: &str = "RustyPhotosWindow";
const NAME: &str = "Rusty Photos";

const TIMER_TOAST: usize = 1;
const TIMER_SLIDE: usize = 2;

const WM_SETCURSOR: u32 = 0x0020;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_XBUTTONUP: u32 = 0x020C;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_DROPFILES: u32 = 0x0233;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Gallery,
    Viewer,
    Editor,
}

/// What a place in the window does when it is clicked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    // gallery
    AllPhotos,
    Favorites,
    Folder(usize),
    Expand(usize),
    AddFolder,
    Search,
    ClearSearch,
    Sort,
    CellSize,
    Refresh,
    Cell(usize),
    Check(usize),
    Scroll,
    CopySelected,
    FavoriteSelected,
    DeleteSelected,
    ClearSelected,
    // viewer
    ToGallery,
    Previous,
    Next,
    Strip(usize),
    Stage,
    Edit,
    Rotate,
    KeepTurn,
    Delete,
    Favorite,
    Info,
    Slideshow,
    FullScreen,
    More,
    ZoomIn,
    ZoomOut,
    Fit,
    Play,
    Seek,
    Mute,
    OpenOther,
    // editor
    Cancel,
    Undo,
    Redo,
    SaveCopy,
    Overwrite,
    Tab(usize),
    Ratio(usize),
    TurnLeft,
    TurnRight,
    FlipAcross,
    FlipDown,
    Slider(usize),
    Reset,
    Filter(usize),
    Tool(usize),
    Color(usize),
    /// The frame's edges and corners; (0, 0) is its inside.
    Handle(i32, i32),
    Canvas,
}

/// What the mouse is dragging.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Scroll(i32),
    Pan(i32, i32),
    Seek,
    Slider(usize),
    Frame(i32, i32),
    Draw,
}

pub struct Ui {
    pub look: Look,
    hwnd: HWND,
    rx: Receiver<Event>,
    post: Post,
    /// Don't write settings (screenshots and tests).
    pub quiet: bool,
    pub screen: Screen,
    size: (i32, i32),
    hits: Vec<(RECT, Hit)>,
    tips: Vec<(Hit, String)>,
    hover: Option<Hit>,
    mouse: (i32, i32),
    /// Reached with Tab.
    focus: Option<Hit>,
    drag: Drag,
    drag_from: (i32, i32),
    last_click: Option<(Instant, i32, i32)>,
    /// The click that changed the screen: the second one of a double click is meant for the old one.
    changed_by: Option<(Instant, i32, i32)>,
    ignore_click: bool,
    toast: String,
    pub thumbs: Thumbs,
    loader: Loader,
    pub favorites: HashSet<PathBuf>,
    pub gallery: Gallery,
    pub viewer: Viewer,
    pub editor: Option<Editor>,
    full: Option<Before>,
    maximized: bool,
    /// What to open once the window is there.
    open: Option<PathBuf>,
    _watcher: Option<Watcher>,
}

pub fn run(open: Option<PathBuf>) {
    let settings: HashMap<String, String> = load_settings(APP).into_iter().collect();
    let n = |k: &str, d: i32| settings.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (w, h) = (n("width", 1180).clamp(400, 10000), n("height", 780).clamp(300, 10000));
    let mut ui = Ui::new(&settings);
    ui.maximized = n("maximized", 0) == 1;
    // the dialogs are shown from this thread
    let _com = crate::com::Apartment::single();
    ui.open = open;
    crate::gui::run(CLASS, NAME, w, h, ui);
}

impl Ui {
    pub fn new(settings: &HashMap<String, String>) -> Ui {
        let (tx, rx) = channel();
        let post = Post { tx, hwnd: 0 };
        Ui {
            look: Look::new(),
            hwnd: 0,
            rx,
            quiet: false,
            screen: Screen::Gallery,
            size: (1180, 780),
            hits: vec![],
            tips: vec![],
            hover: None,
            mouse: (-1, -1),
            focus: None,
            drag: Drag::None,
            drag_from: (0, 0),
            last_click: None,
            changed_by: None,
            ignore_click: false,
            toast: String::new(),
            thumbs: Thumbs::new(None),
            loader: Loader::new(None),
            favorites: library::read_paths("favorites.txt").into_iter().collect(),
            gallery: Gallery::new(settings),
            viewer: Viewer::new(settings),
            editor: None,
            full: None,
            maximized: false,
            open: None,
            _watcher: None,
            post,
        }
    }

    /// Start the threads and show a file, a folder or the gallery.
    pub fn begin(&mut self, open: Option<PathBuf>) {
        self.post.hwnd = self.hwnd;
        self.thumbs = Thumbs::new(Some(self.post.clone()));
        self.loader = Loader::new(Some(self.post.clone()));
        match open.map(|p| std::path::absolute(&p).unwrap_or(p)) {
            Some(p) if p.is_dir() => {
                self.gallery.show_only(p);
                self.start_library();
            }
            Some(p) => self.open_file(&p),
            None => self.start_library(),
        }
    }

    fn save_settings(&self) {
        if self.quiet {
            return;
        }
        let on = |b: bool| (b as u8).to_string();
        let mut values = vec![];
        let place = self.full.is_none().then(|| shell::placement(self.hwnd)).flatten();
        let dpi = self.look.dpi;
        // from a full screen window: keep what was remembered
        let old: HashMap<String, String> = load_settings(APP).into_iter().collect();
        let kept = |k: &str, d: &str| old.get(k).cloned().unwrap_or_else(|| d.to_string());
        match place {
            Some((w, h, max)) => values.extend([("width", (w * 96 / dpi).to_string()), ("height", (h * 96 / dpi).to_string()), ("maximized", on(max))]),
            None => values.extend([("width", kept("width", "1180")), ("height", kept("height", "780")), ("maximized", kept("maximized", "0"))]),
        }
        self.gallery.settings(&mut values);
        self.viewer.settings(&mut values);
        save_settings(APP, &values);
    }

    // ---- window calls that do nothing without a window (screenshots, tests) ----

    fn redraw(&self) {
        if self.hwnd != 0 {
            redraw(self.hwnd);
        }
    }

    fn timer(&self, id: usize, ms: u32) {
        if self.hwnd != 0 {
            unsafe {
                if ms == 0 {
                    KillTimer(self.hwnd, id);
                } else {
                    SetTimer(self.hwnd, id, ms, std::ptr::null());
                }
            }
        }
    }

    fn title(&self, s: &str) {
        if self.hwnd != 0 {
            shell::set_title(self.hwnd, &if s.is_empty() { NAME.to_string() } else { format!("{s} - {NAME}") });
        }
    }

    fn start_drag(&mut self, d: Drag) {
        self.drag = d;
        self.drag_from = self.mouse;
        if self.hwnd != 0 {
            capture_mouse(self.hwnd, true);
        }
    }

    fn end_drag(&mut self) {
        let d = std::mem::replace(&mut self.drag, Drag::None);
        if d != Drag::None {
            if self.hwnd != 0 {
                capture_mouse(self.hwnd, false);
            }
            if self.screen == Screen::Editor {
                self.edit_drag_end();
            }
            if d == Drag::Seek {
                self.seek_to_mouse(true);
            }
            self.redraw();
        }
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        self.toast = s.into();
        self.timer(TIMER_TOAST, 5000);
        self.redraw();
    }

    fn set_full_screen(&mut self, on: bool) {
        if on && self.full.is_none() {
            self.full = shell::full_screen(self.hwnd);
        } else if !on {
            if let Some(b) = self.full.take() {
                shell::leave_full_screen(self.hwnd, &b);
            }
        }
        self.redraw();
    }

    /// Show another screen.
    fn go(&mut self, s: Screen) {
        self.changed_by = self.last_click.take();
        self.screen = s;
        self.focus = None;
        self.hover = None;
        self.hits.clear();
        self.toast.clear();
        if s == Screen::Gallery {
            self.viewer.stop();
            self.set_slideshow(false);
            self.set_full_screen(false);
            self.title("");
            if self._watcher.is_none() {
                self.start_library();
            }
        }
        self.redraw();
    }

    /// Read the library's folders, and watch them.
    pub fn start_library(&mut self) {
        let roots = self.gallery.roots();
        if !self.quiet {
            self._watcher = Some(Watcher::start(self.post.clone(), &roots));
        }
        self.gallery.scan(self.post.clone(), roots);
    }

    // ---- events of the threads ----

    /// Take what the threads have sent. True if there was something.
    pub fn events(&mut self) -> bool {
        let mut any = false;
        while let Ok(e) = self.rx.try_recv() {
            any = true;
            self.event(e);
        }
        if any {
            self.redraw();
        }
        any
    }

    fn event(&mut self, e: Event) {
        match e {
            Event::Library(id, items, error) => {
                if self.gallery.loaded(id, items, &self.favorites) {
                    if let Some(e) = error {
                        self.toast(e);
                    }
                }
            }
            Event::Dates(id, dates, done) => self.gallery.dated(id, dates, done, &self.favorites),
            Event::Changed => {
                let roots = self.gallery.roots();
                self.gallery.scan(self.post.clone(), roots);
            }
            Event::Thumb(path, modified, side, pic) => self.thumbs.put(path, modified, side, pic),
            Event::Loaded(path, full, r) => self.picture_loaded(path, full, r),
            Event::Frame => self.new_frame(),
            Event::Info(path, r) => self.viewer.info_read(path, r),
            Event::Deleted(gone, error) => {
                self.gallery.removed(&gone, &self.favorites);
                self.viewer_removed(&gone);
                let n = gone.len();
                match error {
                    Some(e) => self.toast(tf!("Not everything was deleted. {0}", e)),
                    None if n == 1 => self.toast(tr!("Moved to the Recycle Bin")),
                    None if n > 1 => self.toast(tf!("{0} files moved to the Recycle Bin", n)),
                    None => {}
                }
            }
            Event::Saved(r) => self.edit_saved(r),
            Event::Turned(path, r) => self.turn_saved(path, r),
            Event::Message(s) => self.toast(s),
            Event::Copy(data, message) => {
                let ok = self.hwnd != 0 && shell::set_clipboard(self.hwnd, &data);
                self.toast(if ok { message } else { tr!("The clipboard is in use by another program. Try again.").into() });
            }
        }
    }

    // ---- actions on files, for every screen ----

    fn delete(&mut self, items: Vec<Item>) {
        let text = match items.as_slice() {
            [] => return,
            [i] => tf!("Move {0} to the Recycle Bin?", crate::files::name(&i.path)),
            many => tf!("Move these {0} files to the Recycle Bin?", many.len()),
        };
        if !shell::ask(self.hwnd, NAME, &text) {
            return;
        }
        // a video being played holds its file
        self.viewer.stop();
        let (post, hwnd) = (self.post.clone(), self.hwnd);
        let paths = items.into_iter().map(|i| i.path).collect();
        std::thread::spawn(move || {
            let (gone, error) = shell::recycle(hwnd, paths);
            post.send(Event::Deleted(gone, error));
        });
    }

    fn set_favorite(&mut self, paths: &[PathBuf], on: bool) {
        for p in paths {
            if on {
                self.favorites.insert(p.clone());
            } else {
                self.favorites.remove(p);
            }
        }
        if !self.quiet {
            let mut all: Vec<&PathBuf> = self.favorites.iter().collect();
            all.sort();
            if let Err(e) = library::write_paths("favorites.txt", all.into_iter()) {
                self.toast(tf!("The favorites couldn't be saved: {0}", e));
            }
        }
        self.gallery.arrange(&self.favorites);
        self.redraw();
    }

    // ---- painting ----

    /// A square button with an icon; lit when what it stands for is on.
    fn icon(&mut self, dc: HDC, r: RECT, glyph: &str, tip: &str, on: bool, h: Hit) {
        let t = self.look.t;
        if self.hover == Some(h) {
            round_rect(dc, &r, self.look.sc(5), t.hover);
        }
        text(dc, &r, glyph, self.look.icons(16), if on { t.accent } else { t.text }, CENTER);
        self.hits.push((r, h));
        if !tip.is_empty() {
            self.tips.push((h, tip.to_string()));
        }
    }

    fn button(&mut self, dc: HDC, r: RECT, s: &str, strong: bool, h: Hit) {
        let t = self.look.t;
        let hot = self.hover == Some(h);
        let (back, ink) = match (strong, hot) {
            (true, true) => (t.accent_hover, t.on_accent),
            (true, false) => (t.accent, t.on_accent),
            (false, true) => (t.hover, t.text),
            (false, false) => (t.card, t.text),
        };
        round_rect(dc, &r, self.look.sc(5), back);
        text(dc, &r.inset(self.look.sc(4)), s, self.look.font(13, if strong { 600 } else { 400 }), ink, CENTER | DT_END_ELLIPSIS);
        self.hits.push((r, h));
    }

    /// The width of a text button.
    fn button_width(&self, dc: HDC, s: &str) -> i32 {
        text_width(dc, s, self.look.font(13, 600)) + self.look.sc(28)
    }

    fn paint_over(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.look.t;
        if !self.toast.is_empty() {
            let font = self.look.font(14, 600);
            let tw = (text_width(dc, &self.toast, font) + self.look.sc(36)).min(w - self.look.sc(20));
            let y = h - self.look.sc(if self.full.is_some() { 60 } else { 170 });
            let r = RECT::new((w - tw) / 2, y, (w + tw) / 2, y + self.look.sc(38));
            round_rect(dc, &r, self.look.sc(8), t.text);
            text(dc, &r.inset(self.look.sc(8)), &self.toast, font, t.bg, CENTER | DT_END_ELLIPSIS);
        }
        if let Some((r, _)) = self.focus.and_then(|f| self.hits.iter().find(|h| h.1 == f)) {
            let (n, r) = (self.look.sc(2), r.inset(-self.look.sc(1)));
            for e in [RECT::new(r.left, r.top, r.right, r.top + n), RECT::new(r.left, r.bottom - n, r.right, r.bottom), RECT::new(r.left, r.top, r.left + n, r.bottom), RECT::new(r.right - n, r.top, r.right, r.bottom)] {
                fill(dc, &e, t.accent);
            }
        }
        // the name of the button under the mouse
        let tip = self.hover.or(self.focus).filter(|_| self.drag == Drag::None).and_then(|h| self.tips.iter().find(|t| t.0 == h));
        if let Some((hit, s)) = tip {
            if let Some((r, _)) = self.hits.iter().find(|x| x.1 == *hit) {
                let font = self.look.font(12, 400);
                let tw = text_width(dc, s, font) + self.look.sc(16);
                let x = ((r.left + r.right - tw) / 2).clamp(self.look.sc(4), (w - tw - self.look.sc(4)).max(self.look.sc(4)));
                let th = self.look.sc(24);
                let y = if r.bottom + th + self.look.sc(6) < h { r.bottom + self.look.sc(4) } else { r.top - th - self.look.sc(4) };
                let b = RECT::new(x, y, x + tw, y + th);
                round_rect(dc, &b, self.look.sc(4), t.text);
                text(dc, &b, s, font, t.bg, CENTER);
            }
        }
    }

    // ---- input ----

    pub fn at(&self, x: i32, y: i32) -> Option<Hit> {
        self.hits.iter().rev().find(|h| h.0.contains(x, y)).map(|h| h.1)
    }

    pub fn click(&mut self, h: Hit) {
        self.gallery.typing = h == Hit::Search;
        match self.screen {
            Screen::Gallery => self.gallery_click(h),
            Screen::Viewer => self.viewer_click(h),
            Screen::Editor => self.editor_click(h),
        }
        self.redraw();
    }

    /// Open a popup menu under a button.
    fn menu_at(&mut self, h: Hit, items: &[(&str, bool)]) -> Option<usize> {
        let r = self.hits.iter().find(|x| x.1 == h)?.0;
        self.menu(r.left, r.bottom, items)
    }

    fn menu(&mut self, x: i32, y: i32, items: &[(&str, bool)]) -> Option<usize> {
        if self.hwnd == 0 {
            return None;
        }
        self.hover = None;
        let items: Vec<(String, bool)> = items.iter().map(|(s, c)| (s.to_string(), *c)).collect();
        menu(self.hwnd, x, y, &items)
    }

    fn mouse_down(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        self.focus = None;
        let second = |c: (Instant, i32, i32)| c.0.elapsed() < Duration::from_millis(shell::double_click_ms() as u64) && (c.1 - x).abs() < 5 && (c.2 - y).abs() < 5;
        self.ignore_click = self.changed_by.take().is_some_and(second);
        if self.ignore_click {
            return;
        }
        let double = self.last_click.take().is_some_and(second);
        if !double {
            self.last_click = Some((Instant::now(), x, y));
        }
        let Some(h) = self.at(x, y) else { return };
        match h {
            Hit::Scroll => {
                self.start_drag(Drag::Scroll(self.gallery.scroll));
                self.gallery_drag();
            }
            Hit::Seek => {
                self.start_drag(Drag::Seek);
                self.seek_to_mouse(false);
            }
            Hit::Stage if double => self.stage_double_click(),
            Hit::Stage => self.start_drag(Drag::Pan(x, y)),
            Hit::Slider(_) | Hit::Handle(..) | Hit::Canvas => self.edit_mouse_down(h, double),
            _ => {}
        }
        self.redraw();
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        match self.drag {
            Drag::None => {
                let h = self.at(x, y);
                if h != self.hover {
                    self.hover = h;
                    self.redraw();
                }
            }
            Drag::Scroll(_) => self.gallery_drag(),
            Drag::Pan(..) => self.pan(x, y),
            Drag::Seek => self.seek_to_mouse(false),
            _ => self.edit_mouse_move(),
        }
    }

    /// The buttons that Tab goes through.
    fn next_focus(&mut self, back: bool) {
        let list: Vec<Hit> = self.hits.iter().map(|h| h.1).filter(|h| !matches!(h, Hit::Cell(_) | Hit::Check(_) | Hit::Strip(_) | Hit::Stage | Hit::Scroll | Hit::Handle(..) | Hit::Canvas | Hit::Seek)).collect();
        if list.is_empty() {
            return;
        }
        let n = list.len();
        let i = self.focus.and_then(|f| list.iter().position(|h| *h == f));
        self.focus = Some(list[match (i, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        }]);
        self.redraw();
    }

    /// A key; false when it isn't used.
    pub fn key(&mut self, vk: usize, ctrl: bool, shift: bool) -> bool {
        if vk == 0x09 && !ctrl {
            self.gallery.typing = false;
            self.next_focus(shift);
            return true;
        }
        if let Some(f) = self.focus {
            match vk {
                0x0D | 0x20 if self.hits.iter().any(|h| h.1 == f) && !matches!(f, Hit::Slider(_)) => {
                    self.click(f);
                    return true;
                }
                0x1B => {
                    self.focus = None;
                    self.redraw();
                    return true;
                }
                _ => {}
            }
        }
        let used = match self.screen {
            Screen::Gallery => self.gallery_key(vk, ctrl, shift),
            Screen::Viewer => self.viewer_key(vk, ctrl, shift),
            Screen::Editor => self.editor_key(vk, ctrl, shift),
        };
        if used {
            self.redraw();
        }
        used
    }

    /// Files dropped on the window, or given by name.
    fn open_paths(&mut self, paths: Vec<PathBuf>) {
        if self.screen == Screen::Editor && !self.leave_editor() {
            return;
        }
        if let Some(p) = paths.first() {
            if p.is_dir() {
                self.gallery.show_only(p.clone());
                self.start_library();
                self.go(Screen::Gallery);
            } else if crate::files::kind(p).is_some() {
                self.open_file(p);
            } else {
                self.toast(tr!("That isn't a picture or a video."));
            }
        }
    }
}

/// The largest rectangle with the picture's shape, centered; never larger than the picture when
/// `grow` is false.
fn fit(r: &RECT, w: f64, h: f64, grow: bool) -> RECT {
    let mut k = (r.w().max(1) as f64 / w.max(1.0)).min(r.h().max(1) as f64 / h.max(1.0));
    if !grow {
        k = k.min(1.0);
    }
    let (pw, ph) = (((w * k).round() as i32).max(1), ((h * k).round() as i32).max(1));
    let (x, y) = (r.left + (r.w() - pw) / 2, r.top + (r.h() - ph) / 2);
    RECT::new(x, y, x + pw, y + ph)
}

/// A theme color (0x00BBGGRR) as a pixel.
fn pixel(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | c & 0xFF00 | c >> 16 & 255
}

/// The background behind a picture.
fn stage_color(t: &Theme) -> u32 {
    if t.bg == DARK.bg {
        rgb(20, 20, 20)
    } else {
        rgb(228, 228, 228)
    }
}

/// Draw pixels at their size.
fn blit(dc: HDC, x: i32, y: i32, w: i32, px: &[u32]) {
    let h = px.len() as i32 / w.max(1);
    picture(dc, &RECT::new(x, y, x + w, y + h), w, h, crate::pic::bytes(px));
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

impl App for Ui {
    fn look(&mut self) -> &mut Look {
        &mut self.look
    }

    fn min_size(&self) -> (i32, i32) {
        (640, 480)
    }

    fn created(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        shell::accept_files(hwnd);
        if self.maximized {
            shell::maximize(hwnd);
        }
        let open = self.open.take();
        self.begin(open);
    }

    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        self.size = (w, h);
        self.hits.clear();
        self.tips.clear();
        match self.screen {
            Screen::Gallery => self.paint_gallery(dc, w, h),
            Screen::Viewer => self.paint_viewer(dc, w, h),
            Screen::Editor => self.paint_editor(dc, w, h),
        }
        self.paint_over(dc, w, h);
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            _ if is_settings_message(msg, APP) => {
                let s: HashMap<String, String> = load_settings(APP).into_iter().collect();
                self.gallery.set(&s);
                self.viewer.set(&s);
                self.gallery.arrange(&self.favorites);
                self.redraw();
            }
            WM_EVENTS => {
                self.events();
            }
            WM_MOUSEMOVE => {
                let (x, y) = mouse(lp);
                self.mouse_move(x, y);
                track_leave(hwnd);
            }
            WM_MOUSELEAVE => {
                if self.drag == Drag::None {
                    self.hover = None;
                    self.mouse = (-1, -1);
                    self.redraw();
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = mouse(lp);
                self.mouse_down(x, y);
            }
            WM_LBUTTONUP => {
                let (x, y) = mouse(lp);
                self.mouse = (x, y);
                if std::mem::take(&mut self.ignore_click) {
                } else if self.drag != Drag::None {
                    self.end_drag();
                    self.hover = self.at(x, y);
                } else if let Some(h) = self.at(x, y) {
                    // only where the button also went down
                    let from = self.last_click.map(|c| (c.1, c.2)).unwrap_or((x, y));
                    if self.at(from.0, from.1) == Some(h) {
                        self.click(h);
                    }
                }
            }
            WM_CAPTURECHANGED if lp != hwnd => {
                if self.drag != Drag::None {
                    self.end_drag();
                }
            }
            WM_RBUTTONUP => {
                let (x, y) = mouse(lp);
                self.mouse = (x, y);
                match self.screen {
                    Screen::Gallery => self.gallery_menu(x, y),
                    Screen::Viewer => self.viewer_menu(x, y),
                    Screen::Editor => {}
                }
                self.redraw();
            }
            WM_MBUTTONDOWN if self.screen == Screen::Viewer => self.viewer_click(Hit::Fit),
            // the back button of the mouse
            WM_XBUTTONUP if wp >> 16 & 0xFFFF == 1 && self.screen == Screen::Viewer => self.go(Screen::Gallery),
            WM_MOUSEWHEEL => {
                let (x, y) = mouse(lp);
                let (x, y) = shell::to_client(hwnd, x, y);
                let notches = (wp >> 16) as i16 as f64 / 120.0;
                match self.screen {
                    Screen::Gallery => self.gallery_wheel(x, notches, wp & 0x8 != 0),
                    Screen::Viewer => self.viewer_wheel(x, y, notches, wp & 0x8 != 0),
                    Screen::Editor => {}
                }
                self.mouse_move(x, y);
                self.redraw();
            }
            WM_SETCURSOR if lp & 0xFFFF == 1 => {
                let c = self.cursor();
                if c == Cursor::Arrow {
                    return None;
                }
                shell::set_cursor(c);
                return Some(1);
            }
            WM_KEYDOWN => {
                if !self.key(wp, shell::key_down(0x11), shell::key_down(0x10)) {
                    return None;
                }
            }
            WM_CHAR => self.gallery_char(char::from_u32(wp as u32).unwrap_or('\0')),
            WM_TIMER => match wp {
                TIMER_TOAST => {
                    self.timer(TIMER_TOAST, 0);
                    self.toast.clear();
                    self.redraw();
                }
                TIMER_SLIDE => self.slide(),
                _ => {}
            },
            WM_DROPFILES => {
                let paths = shell::dropped(wp as isize);
                self.open_paths(paths);
            }
            WM_CLOSE => {
                if self.screen == Screen::Editor && !self.leave_editor() {
                    return Some(0);
                }
                self.save_settings();
                self.viewer.stop();
                unsafe { DestroyWindow(hwnd) };
            }
            _ => return None,
        }
        Some(0)
    }
}

impl Ui {
    fn cursor(&self) -> Cursor {
        let h = match self.drag {
            Drag::Frame(x, y) => Some(Hit::Handle(x, y)),
            Drag::None => self.hover,
            _ => None,
        };
        match h {
            Some(Hit::Search) => Cursor::Text,
            Some(Hit::Canvas) => Cursor::Cross,
            Some(Hit::Handle(0, 0)) => Cursor::Move,
            Some(Hit::Handle(0, _)) => Cursor::Vertical,
            Some(Hit::Handle(_, 0)) => Cursor::Horizontal,
            Some(Hit::Handle(x, y)) => {
                if x == y {
                    Cursor::Falling
                } else {
                    Cursor::Rising
                }
            }
            _ => Cursor::Arrow,
        }
    }
}

/// For the tests: the mouse and where things are.
#[cfg(test)]
impl Ui {
    pub fn place_of(&self, h: Hit) -> Option<(i32, i32)> {
        self.hits.iter().find(|x| x.1 == h).map(|(r, _)| ((r.left + r.right) / 2, (r.top + r.bottom) / 2))
    }

    pub fn drag_for_test(&mut self, a: (i32, i32), b: (i32, i32)) {
        self.last_click = None;
        self.mouse_down(a.0, a.1);
        self.mouse_move((a.0 + b.0) / 2, (a.1 + b.1) / 2);
        self.mouse_move(b.0, b.1);
        self.end_drag();
        crate::shot::draw(self, 1200, 800);
    }
}
