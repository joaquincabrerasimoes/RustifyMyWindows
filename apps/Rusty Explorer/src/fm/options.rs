//! What Folder Options changes in the file manager: where it opens, one click to open, the
//! descriptions of items, colors of names, the previews of installed programs and the sidebar's
//! trees.
use super::*;

/// The mouse has been on an item for a moment: describe it, or select it.
pub(super) const T_TIP: usize = 9;
pub(super) const T_HOVER: usize = 10;
/// A file stayed selected long enough to ask for its preview.
pub(super) const T_PREVIEW: usize = 11;

const VK_LBUTTON: i32 = 1;
const VK_RBUTTON: i32 = 2;

#[derive(Default)]
pub(super) struct State {
    /// The interface font, underlined.
    pub(super) under: HFONT,
    /// The description on screen, and the worker that adds the size of a folder to it.
    tip: String,
    tip_at: POINT,
    tip_gen: u64,
    tip_stop: Option<Arc<AtomicBool>>,
    /// The preview another program draws in the pane, of this file (`preview_want`) in this place.
    preview: Option<crate::prevhost::Preview>,
    preview_key: String,
    preview_rect: RECT,
    /// The file `T_PREVIEW` waits for, and one that has no preview or mustn't be held open.
    preview_next: String,
    preview_off: String,
    /// The folder the sidebar's trees were opened for, and whether it has yet to be scrolled to.
    followed: String,
    reveal: bool,
    /// See restore.rs.
    pub(super) restored: bool,
    pub(super) saved: bool,
}

/// Where a new window or tab opens (Folder Options).
pub fn start_loc() -> Loc {
    let (to, recent) = {
        let c = config::get();
        (c.open_to, c.recent_files || c.frequent_folders)
    };
    let id = match to {
        1 => folders::PROFILE,
        2 => folders::DESKTOP,
        3 => folders::DOCUMENTS,
        4 => folders::DOWNLOADS,
        5 if recent => return Loc::Recent,
        _ => return Loc::ThisPc,
    };
    known_folder(&id).map_or(Loc::ThisPc, Loc::Local)
}

/// Whether an item with these attributes is listed. Protected files of Windows are both hidden
/// and system.
pub(crate) fn attrs_shown(attrs: u32, show_hidden: bool, show_system: bool) -> bool {
    attrs & FILE_ATTRIBUTE_HIDDEN == 0 || (show_hidden && (show_system || attrs & FILE_ATTRIBUTE_SYSTEM == 0))
}

/// Compressed names in blue, encrypted ones in green.
pub(crate) fn ntfs_color(attrs: u32, t: &Theme) -> Option<COLORREF> {
    if attrs & 0x4000 /*FILE_ATTRIBUTE_ENCRYPTED*/ != 0 {
        Some(if t.dark { gfx::rgb(108, 203, 95) } else { gfx::rgb(15, 123, 15) })
    } else if attrs & 0x800 /*FILE_ATTRIBUTE_COMPRESSED*/ != 0 {
        Some(if t.dark { gfx::rgb(96, 172, 255) } else { gfx::rgb(0, 76, 210) })
    } else {
        None
    }
}

/// The icon of a file's type in the corner of its thumbnail, which was drawn in `ir`.
pub(crate) fn type_badge(dc: HDC, th: &thumbs::Thumb, ir: &RECT, bottom: bool, icon: i32, dpi: u32) {
    if icon < 0 {
        return;
    }
    let size = if gfx::width(ir) >= sc(90, dpi) { icons::Size::Large } else { icons::Size::Small };
    let (side, gap) = (icons::px(size), sc(2, dpi));
    let x = ir.left + (gfx::width(ir) + th.w) / 2 - gap;
    let y = if bottom { ir.bottom } else { ir.top + (gfx::height(ir) + th.h) / 2 } - gap;
    // (a very narrow picture: the icon stays inside the cell)
    let x = x.max(ir.left + side);
    icons::draw_centered(dc, icon, &gfx::rc(x - side, y - side, x, y), size);
}

/// How long the mouse has to rest on something, as set in Windows.
pub(crate) fn hover_ms() -> u32 {
    let mut ms = 400u32;
    unsafe { SystemParametersInfoW(0x66 /*SPI_GETMOUSEHOVERTIME*/, 0, &mut ms as *mut u32 as *mut core::ffi::c_void, 0) };
    ms.clamp(100, 2000)
}
/// The mouse rests on this very window, with no button down and no menu open.
pub(crate) fn resting(hwnd: HWND) -> bool {
    unsafe { GetCapture() == 0 && WindowFromPoint(cursor_pos()) == hwnd && GetAsyncKeyState(VK_LBUTTON) >= 0 && GetAsyncKeyState(VK_RBUTTON) >= 0 }
}
/// The font of names, underlined.
pub(crate) fn underlined(dpi: u32) -> HFONT {
    unsafe { CreateFontW(-sc(12, dpi), 0, 0, 0, 400, 0, 1, 0, 1, 0, 0, 5, 0, wz("Segoe UI").as_ptr()) }
}

/// Pictures and videos: our own preview of them is as good as any.
fn own_picture(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "gif" | "bmp" | "dib" | "tif" | "tiff" | "webp" | "heic" | "heif" | "avif" | "jxl" | "ico" | "dng" | "cr2" | "cr3" | "nef" | "arw"
            | "mp4" | "m4v" | "mov" | "wmv" | "avi" | "mkv" | "webm" | "mpg" | "mpeg" | "m2ts" | "mts" | "3gp" | "asf"
    )
}

/// Worker thread: what the description of a folder says about its contents. None when cancelled
/// or when it can't be read.
fn folder_facts(path: &str, hidden: bool, system: bool, stop: &AtomicBool) -> Option<String> {
    let end = Instant::now() + std::time::Duration::from_secs(3);
    let (mut size, mut over) = (0u64, false);
    let (mut dirs, mut files) = (Names::default(), Names::default());
    let mut stack = vec![path.to_string()];
    let mut top = true;
    while let Some(d) = stack.pop() {
        let read = vfs::for_each_entry(&d, |fd| {
            let name = from_wz(&fd.cFileName);
            if name == "." || name == ".." {
                return true;
            }
            let a = fd.dwFileAttributes;
            let dir = a & FILE_ATTRIBUTE_DIRECTORY != 0;
            if top && attrs_shown(a, hidden, system) {
                let list = if dir { &mut dirs } else { &mut files };
                list.add(&name);
            }
            if !dir {
                size += (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64;
            } else if a & FILE_ATTRIBUTE_REPARSE_POINT == 0 && !crate::cloudfiles::online_only(a) {
                // (listing a folder that is only online would download its list)
                stack.push(join_path(&d, &name));
            }
            over = Instant::now() > end;
            !over && !stop.load(Ordering::Relaxed)
        });
        if stop.load(Ordering::Relaxed) || (top && read.is_err()) {
            return None;
        }
        top = false;
        if over {
            break;
        }
    }
    if dirs.n + files.n == 0 && size == 0 {
        return Some(tr!("Empty folder").into());
    }
    let mut v = vec![tf!("Size: {0}{1}", if over { tr!("more than ") } else { "" }, fmt_size(size))];
    v.extend(dirs.line(tr!("Folders")));
    v.extend(files.line(tr!("Files")));
    Some(v.join("\n"))
}
/// The first names of a list.
#[derive(Default)]
struct Names {
    text: String,
    n: usize,
    cut: bool,
}
impl Names {
    fn add(&mut self, name: &str) {
        self.n += 1;
        if self.cut || self.text.chars().count() + name.chars().count() > 70 && self.n > 1 {
            self.cut = true;
            return;
        }
        if !self.text.is_empty() {
            self.text += ", ";
        }
        self.text += name;
    }
    fn line(&self, title: &str) -> Option<String> {
        (self.n > 0).then(|| format!("{title}: {}{}", self.text, if self.cut { ", ..." } else { "" }))
    }
}

impl Explorer {
    // ------------------------------------------------------------------ one click opens
    /// Not in the Open and Save As dialogs: there a click chooses.
    pub(super) fn single(&self) -> bool {
        self.cfg.single_click && self.pick.is_none()
    }
    pub(super) fn name_font(&self, hot: bool) -> HFONT {
        if self.single() && (hot || self.cfg.underline_always) && self.opt.under != 0 { self.opt.under } else { self.fonts.ui }
    }
    pub(super) fn hover_changed(&mut self) {
        self.stop_hover();
        if let Hit::Row(_) = self.hover {
            unsafe {
                if self.single() {
                    SetTimer(self.hwnd, T_HOVER, hover_ms(), std::ptr::null());
                }
                if self.cfg.item_tips {
                    SetTimer(self.hwnd, T_TIP, hover_ms() + 200, std::ptr::null());
                }
            }
        }
    }
    /// The mouse went elsewhere, or does something else.
    pub(super) fn stop_hover(&mut self) {
        unsafe {
            KillTimer(self.hwnd, T_HOVER);
            KillTimer(self.hwnd, T_TIP);
        }
        self.opt.tip_gen += 1;
        if let Some(s) = self.opt.tip_stop.take() {
            s.store(true, Ordering::Relaxed);
        }
        if !self.opt.tip.is_empty() {
            self.opt.tip.clear();
            crate::tooltip::hide();
        }
    }
    /// The item the mouse rests on, for the two timers.
    fn rested_on(&self) -> Option<(usize, usize)> {
        let Hit::Row(vi) = self.hover else { return None };
        let quiet = matches!(self.mouse, Mouse::Idle) && self.rename.is_none() && resting(self.hwnd) && unsafe { GetForegroundWindow() } == self.hwnd;
        let ii = *self.tab().view.get(vi)? as usize;
        (quiet && ii < self.tab().items.len()).then_some((vi, ii))
    }
    /// T_HOVER: pointing at an item selects it. With Ctrl or Shift the clicks do.
    pub(super) fn hover_select(&mut self) {
        unsafe { KillTimer(self.hwnd, T_HOVER) };
        let Some((vi, ii)) = self.rested_on() else { return };
        if !self.single() || key_down(VK_CONTROL) || key_down(VK_SHIFT) || self.tab().sel.get(ii) == Some(&true) {
            return;
        }
        self.select_only(vi);
        invalidate(self.hwnd);
    }

    // ------------------------------------------------------------------ descriptions
    /// T_TIP: describe the item under the mouse.
    pub(super) fn show_tip(&mut self) {
        unsafe { KillTimer(self.hwnd, T_TIP) };
        let Some((_, ii)) = self.rested_on() else { return };
        if !self.cfg.item_tips {
            return;
        }
        let loc = self.tab().loc.clone();
        let it = &self.tab().items[ii];
        let mut lines: Vec<(&str, String)> = vec![];
        match it.kind {
            Kind::File => {
                lines.push((tr!("Type"), type_name(it)));
                lines.push((tr!("Size"), fmt_size(it.size)));
                lines.push((if loc == Loc::Recycle { tr!("Date deleted") } else { tr!("Date modified") }, fmt_time(it.mtime)));
            }
            Kind::Dir => lines.push((if loc == Loc::Recycle { tr!("Date deleted") } else { tr!("Date modified") }, fmt_time(it.mtime))),
            Kind::Drive => {
                if let Some(e) = it.extra.as_ref().filter(|e| e.total > 0) {
                    lines.push((tr!("Free space"), fmt_size(e.free)));
                    lines.push((tr!("Total size"), fmt_size(e.total)));
                }
            }
            Kind::Special => lines.push((tr!("Location"), it.path(&loc).unwrap_or_default())),
            _ => lines.push((tr!("Address"), it.info().to_string())),
        }
        if matches!(it.kind, Kind::File | Kind::Dir) && !it.info().is_empty() {
            lines.push((if loc == Loc::Recycle { tr!("Original location") } else { tr!("Folder") }, it.info().to_string()));
        }
        let text = lines.into_iter().filter(|l| !l.1.is_empty()).map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n");
        let folder = it.path(&loc).filter(|_| matches!(it.kind, Kind::Dir | Kind::Special) && !crate::cloudfiles::online_only(it.attrs));
        let p = cursor_pos();
        self.opt.tip = text.clone();
        self.opt.tip_at = p;
        if !text.is_empty() {
            crate::tooltip::show(&text, p.x, p.y, false);
        }
        let Some(path) = folder.filter(|_| self.cfg.tip_sizes) else { return };
        let stop = Arc::new(AtomicBool::new(false));
        self.opt.tip_stop = Some(stop.clone());
        let (hwnd, gen, hidden, system) = (self.hwnd, self.opt.tip_gen, self.cfg.show_hidden, self.cfg.show_system);
        std::thread::Builder::new()
            .name("folder-tip".into())
            .spawn(move || {
                if let Some(t) = folder_facts(&path, hidden, system, &stop) {
                    post_box(hwnd, WM_TIP, 0, (gen, t));
                }
            })
            .ok();
    }
    /// WM_TIP: the size and contents of the folder being described.
    pub(super) fn tip_facts(&mut self, gen: u64, facts: &str) {
        if gen != self.opt.tip_gen || !resting(self.hwnd) {
            return;
        }
        let o = &mut self.opt;
        if !o.tip.is_empty() {
            o.tip += "\n";
        }
        o.tip += facts;
        crate::tooltip::show(&o.tip, o.tip_at.x, o.tip_at.y, false);
    }

    // ------------------------------------------------------------------ previews of installed programs
    /// The selected file, when the preview pane shows it with the preview of another program:
    /// (key, path, place in the window).
    fn preview_want(&self) -> Option<(String, String, RECT)> {
        if !self.cfg.preview_pane || !self.cfg.preview_handlers {
            return None;
        }
        let PaneSubject::One(ii) = self.pane_subject() else { return None };
        let it = self.tab().items.get(ii)?;
        let ext = ext_of(&it.name_str());
        if it.kind != Kind::File || it.size == 0 || crate::cloudfiles::online_only(it.attrs) || text_ext(&ext) || own_picture(&ext) || self.tab().loc == Loc::Recycle || crate::search::in_archive(it) {
            return None;
        }
        let path = it.path(&self.tab().loc)?;
        let key = format!("{path}|{}|{}", it.mtime, it.size);
        if key == self.opt.preview_off || needs_exact(&path) || !crate::prevhost::supported(&path) {
            return None;
        }
        let r = self.r_pane;
        let at = gfx::rc(r.left + self.s(12), r.top + self.s(12), r.right - self.s(12), r.bottom - self.s(8));
        (gfx::width(&at) > 0 && gfx::height(&at) > 0).then_some((key, path, at))
    }
    /// The pane belongs to such a preview, or is about to.
    pub(super) fn preview_covers(&self) -> bool {
        self.preview_want().is_some()
    }
    /// Close, move or ask for the preview, to match what the pane shows. After every paint, as
    /// everything that changes it repaints.
    pub(super) fn preview_sync(&mut self) {
        let Some((key, _, at)) = self.preview_want() else {
            self.opt.preview_next.clear();
            self.opt.preview = None;
            return;
        };
        // another file is selected: the one that was left alone may be tried again
        self.opt.preview_off.clear();
        if self.opt.preview.is_some() && key == self.opt.preview_key {
            if at != self.opt.preview_rect {
                self.opt.preview_rect = at;
                if let Some(p) = &self.opt.preview {
                    p.place(&at);
                }
            }
            return;
        }
        self.opt.preview = None;
        // not for every file passed by with the arrow keys
        if key != self.opt.preview_next {
            self.opt.preview_next = key;
            unsafe { SetTimer(self.hwnd, T_PREVIEW, 250, std::ptr::null()) };
        }
    }
    /// T_PREVIEW
    pub(super) fn preview_open(&mut self) {
        unsafe { KillTimer(self.hwnd, T_PREVIEW) };
        let Some((key, path, at)) = self.preview_want() else { return };
        if self.opt.preview.is_some() || key != self.opt.preview_next {
            return;
        }
        self.opt.preview_next.clear();
        self.opt.preview = crate::prevhost::Preview::open(self.hwnd, &path, &at);
        self.opt.preview_rect = at;
        if self.opt.preview.is_none() {
            self.opt.preview_off = key;
        } else {
            self.opt.preview_key = key;
        }
        self.repaint_pane();
    }
    /// WM_PREVIEW: it is there, or it failed and the pane goes back to its own.
    pub(super) fn preview_changed(&mut self) {
        if self.opt.preview.as_ref().is_some_and(|p| matches!(p.state(), crate::prevhost::State::Failed)) {
            self.preview_drop();
        }
        self.repaint_pane();
    }
    /// Let go of the file, and don't open it again while it stays selected: it failed, or it is
    /// about to be renamed, moved or deleted.
    pub(super) fn preview_drop(&mut self) {
        if self.opt.preview.take().is_some() {
            self.opt.preview_off = std::mem::take(&mut self.opt.preview_key);
        }
    }
    /// Another folder, or the window closes.
    pub(super) fn preview_close(&mut self) {
        self.opt.preview = None;
        self.opt.preview_next.clear();
        self.opt.preview_off.clear();
    }
    fn repaint_pane(&self) {
        let r = self.r_pane;
        unsafe { InvalidateRect(self.hwnd, &r, 0) };
    }

    // ------------------------------------------------------------------ trees of the sidebar
    /// Expand the trees down to the current folder.
    pub(super) fn follow_folder(&mut self) {
        if !self.cfg.nav_follow || !self.cfg.nav_pane {
            return;
        }
        let Loc::Local(p) = self.tab().loc.clone() else { return };
        let roots: Vec<String> = self.side.iter().filter(|e| e.expandable && e.depth == 0).filter_map(|e| e.target.as_ref()?.local().map(|r| r.trim_end_matches('\\').to_lowercase())).collect();
        let inside = |a: &str| {
            let a = a.trim_end_matches('\\').to_lowercase();
            roots.iter().any(|r| a.strip_prefix(r.as_str()).is_some_and(|x| x.is_empty() || x.starts_with('\\')))
        };
        if !inside(&p) {
            return;
        }
        let mut up = parent_path(&p);
        while let Some(d) = up.filter(|d| inside(d)) {
            let key = d.to_lowercase();
            if !self.side_data.children.contains_key(&key) {
                sidebar::fetch_children(self.hwnd, WM_SIDECHILD, d.clone());
            }
            self.side_data.open.insert(key);
            up = parent_path(&d);
        }
        self.opt.followed = p;
        self.opt.reveal = true;
        self.side = sidebar::build(&self.cfg, &self.side_data);
        self.reveal_folder();
    }
    /// The drives came in: the first folder of the window may still be waiting for them.
    pub(super) fn follow_late(&mut self) {
        if self.tab().loc.local().is_some_and(|p| p != self.opt.followed) {
            self.follow_folder();
        }
    }
    /// Scroll the sidebar to the current folder, once its branch has been read.
    pub(super) fn reveal_folder(&mut self) {
        if !self.opt.reveal {
            return;
        }
        let key = self.tab().loc.key();
        let Some(i) = self.side.iter().position(|e| (e.depth > 0 || e.expandable) && e.key.eq_ignore_ascii_case(&key)) else { return };
        self.opt.reveal = false;
        let (a, b) = sidebar::span(&self.side, i, self.dpi);
        self.side_scroll.set(sidebar::content_height(&self.side, self.dpi), gfx::height(&self.r_side));
        self.side_scroll.ensure_visible(a, b);
        invalidate(self.hwnd);
    }
    /// The contents of a folder changed: so does its branch, when it is open.
    pub(super) fn reread_branch(&self, path: &str) {
        if self.side_data.open.contains(&path.to_lowercase()) {
            sidebar::fetch_children(self.hwnd, WM_SIDECHILD, path.to_string());
        }
    }
    /// Read every open branch again (hidden folders are shown now, say).
    pub(super) fn reread_tree(&mut self) {
        let open = &self.side_data.open;
        self.side_data.children.retain(|k, _| open.contains(k));
        for e in self.side.iter().filter(|e| e.expandable && e.expanded) {
            if let Some(Loc::Local(p)) = &e.target {
                sidebar::fetch_children(self.hwnd, WM_SIDECHILD, p.clone());
            }
        }
    }
    /// Collapse or expand a part of the sidebar that isn't a section of the user.
    pub(super) fn toggle_part(&self, section: usize) {
        let key = sidebar::part_key(section);
        config::update(|c| {
            let mut keys: Vec<String> = c.collapsed_groups.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            if let Some(p) = keys.iter().position(|k| k == key) {
                keys.remove(p);
            } else {
                keys.push(key.to_string());
            }
            c.collapsed_groups = keys.join(",");
        });
    }
    /// The right click menu of the title of such a part.
    pub(super) fn part_menu(&self, section: usize, collapsed: bool, sx: i32, sy: i32) {
        let m = Menu::new();
        m.item(1, if collapsed { tr!("Expand") } else { tr!("Collapse") }).item(2, tr!("Hide section")).sep().item(3, tr!("Options"));
        match m.show(self.hwnd, sx, sy) {
            1 => self.toggle_part(section),
            2 if section == sidebar::LIBRARIES => config::update(|c| c.nav_libraries = false),
            2 => config::update(|c| c.nav_all_folders = false),
            3 => crate::cpanel::open_own("Folder Options"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_and_system() {
        let both = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
        assert!(attrs_shown(FILE_ATTRIBUTE_SYSTEM, false, false));
        assert!(!attrs_shown(FILE_ATTRIBUTE_HIDDEN, false, true) && attrs_shown(FILE_ATTRIBUTE_HIDDEN, true, false));
        assert!(!attrs_shown(both, true, false) && !attrs_shown(both, false, true) && attrs_shown(both, true, true));
    }
}
