//! Picker mode: the file manager window as another app's Open / Save As dialog.
//!
//! `rusty-explorer.exe --pick <request file> <proxy window>` is started by the file dialog DLL
//! (filedialog/, loaded in the app in place of the Windows dialog). The request says what the
//! app asked for (open or save, file types, title, start folder, file name, custom controls).
//! The window is the normal file manager with a panel at the bottom (file name, file type,
//! the app's own controls, Open/Save and Cancel). Everything the user does that the app may
//! listen to goes back to the proxy at once (folder, selection, type, control changes), and
//! the final choice with OK (the proxy answers whether the app accepted it). See
//! filedialog/src/proto.rs.
use super::*;
use crate::fdproto as proto;

pub(super) const ID_PICKNAME: usize = 13;
/// Edit boxes of the app's controls: this + control id.
const ID_PICKEDIT0: usize = 0x5000;
const T_PROXY: usize = 7;

const CDCS_ENABLED: u32 = 1;
const CDCS_VISIBLE: u32 = 2;

#[derive(Clone, Default, Debug)]
pub(super) struct PCtl {
    id: u32,
    kind: String,
    label: String,
    state: u32,
    checked: bool,
    text: String,
    group: String,
    /// (item id, label, state, selected)
    items: Vec<(u32, String, u32, bool)>,
    edit: HWND,
}
impl PCtl {
    fn visible(&self) -> bool {
        self.state & CDCS_VISIBLE != 0
    }
    fn enabled(&self) -> bool {
        self.state & CDCS_ENABLED != 0
    }
    fn selected_item(&self) -> Option<&(u32, String, u32, bool)> {
        self.items.iter().find(|i| i.3)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum PHit {
    Ok,
    OkDrop,
    Cancel,
    Type,
    Ctl(u32),
    Item(u32, u32),
}

pub(super) struct Picker {
    pub save: bool,
    pub options: u32,
    proxy: HWND,
    pub owner: HWND,
    pub title: String,
    ok_label: String,
    cancel_label: String,
    name_label: String,
    ext: String,
    filters: Vec<(String, String)>,
    /// 1-based, like IFileDialog.
    type_idx: usize,
    /// A pattern typed in the file name box (`*.log`), shown instead of the file type's.
    custom: Option<String>,
    ctls: Vec<PCtl>,
    pub start: Loc,
    start_name: String,
    // ---- window
    pub name: HWND,
    pub hits: Vec<(RECT, PHit)>,
    labels: Vec<(RECT, String)>,
    r_name_label: RECT,
    r_name: RECT,
    last_sel: Vec<String>,
    last_folder: Option<String>,
    finished: bool,
    setting_name: bool,
}

fn parse_ctls(recs: &[Vec<String>]) -> Vec<PCtl> {
    let mut v: Vec<PCtl> = vec![];
    let f = |r: &Vec<String>, i: usize| r.get(i).cloned().unwrap_or_default();
    let n = |r: &Vec<String>, i: usize| r.get(i).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    for r in recs {
        match r.first().map(|s| s.as_str()) {
            Some("ctl") => {
                let kind = f(r, 2);
                let extra = f(r, 5);
                v.push(PCtl {
                    id: n(r, 1),
                    label: f(r, 3),
                    state: n(r, 4),
                    checked: kind != "edit" && extra == "1",
                    text: if kind == "edit" { extra } else { String::new() },
                    group: f(r, 6),
                    kind,
                    ..Default::default()
                });
            }
            Some("item") => {
                let id = n(r, 1);
                if let Some(c) = v.iter_mut().find(|c| c.id == id) {
                    c.items.push((n(r, 2), f(r, 3), n(r, 4), f(r, 5) == "1"));
                }
            }
            _ => {}
        }
    }
    v
}

/// The request file written by the proxy.
pub(super) fn load(file: &str, proxy: HWND) -> Option<Picker> {
    let text = std::fs::read_to_string(file).ok()?;
    let recs = proto::decode(&text);
    let get = |k: &str| proto::get(&recs, k).unwrap_or("").to_string();
    let save = get("mode") == "save";
    let options: u32 = get("options").parse().unwrap_or(0);
    let filters: Vec<(String, String)> = recs.iter().filter(|r| r.first().map(|s| s == "filter").unwrap_or(false)).map(|r| (r.get(1).cloned().unwrap_or_default(), r.get(2).cloned().unwrap_or_default())).collect();
    let folder = get("folder");
    let start = if !folder.is_empty() && is_dir(&folder) { Loc::Local(folder) } else { Loc::parse(&known_folder_documents()).unwrap_or(Loc::ThisPc) };
    // the file name: SetFileName, else a full path in it is split into folder and name
    let mut name = proto::all(&recs, "name").last().map(|s| s.to_string()).unwrap_or_default();
    let mut start = start;
    if name.contains('\\') {
        if let Some(p) = parent_path(&name) {
            if is_dir(&p) {
                start = Loc::Local(p);
            }
        }
        name = file_name(&name).to_string();
    }
    let type_idx = get("type").parse::<usize>().unwrap_or(1).clamp(1, filters.len().max(1));
    Some(Picker {
        save,
        options,
        proxy,
        owner: get("owner").parse().unwrap_or(0),
        title: get("title"),
        ok_label: get("ok"),
        cancel_label: get("cancel"),
        name_label: get("namelabel"),
        ext: get("ext").trim_start_matches('.').to_string(),
        filters,
        type_idx,
        custom: None,
        ctls: parse_ctls(&recs),
        start,
        start_name: name,
        name: 0,
        hits: vec![],
        labels: vec![],
        r_name_label: RECT::default(),
        r_name: RECT::default(),
        last_sel: vec![],
        last_folder: None,
        finished: false,
        setting_name: false,
    })
}

fn known_folder_documents() -> String {
    std::env::var("USERPROFILE").map(|p| format!(r"{}\Documents", p)).unwrap_or_default()
}

/// `*`/`?` match, case-insensitive.
fn glob(pat: &[char], s: &[char]) -> bool {
    match (pat.first(), s.first()) {
        (None, None) => true,
        (Some('*'), _) => glob(&pat[1..], s) || (!s.is_empty() && glob(pat, &s[1..])),
        (Some('?'), Some(_)) => glob(&pat[1..], &s[1..]),
        (Some(a), Some(b)) => a == b && glob(&pat[1..], &s[1..]),
        _ => false,
    }
}

/// Which items the picker lists.
pub(super) struct Matcher {
    folders_only: bool,
    pats: Vec<Vec<char>>,
}
impl Matcher {
    pub(super) fn shows(&self, it: &Item) -> bool {
        if it.is_container() {
            return true;
        }
        if self.folders_only {
            return false;
        }
        if self.pats.is_empty() {
            return true;
        }
        let name: Vec<char> = it.name_str().to_lowercase().chars().collect();
        self.pats.iter().any(|p| glob(p, &name))
    }
}

/// A file type's patterns (`*.txt;*.log`), lowercase; empty = everything.
fn patterns(spec: &str) -> Vec<Vec<char>> {
    let v: Vec<Vec<char>> = spec.split(';').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).map(|s| s.chars().collect()).collect();
    if v.iter().any(|p| p.iter().collect::<String>() == "*.*" || p.iter().collect::<String>() == "*") {
        vec![]
    } else {
        v
    }
}

/// The extension a file type stands for (`*.xlsx;*.xlsm` → `xlsx`), if it is a concrete one.
fn type_ext(spec: &str) -> Option<String> {
    let first = spec.split(';').next()?.trim();
    let ext = first.strip_prefix("*.")?;
    (!ext.is_empty() && !ext.contains(['*', '?'])).then(|| ext.to_string())
}

/// `"a.txt" "b.txt"` → two names; a single unquoted name stays whole.
fn parse_names(s: &str) -> Vec<String> {
    let s = s.trim();
    if !s.starts_with('"') {
        return if s.is_empty() { vec![] } else { vec![s.to_string()] };
    }
    s.split('"').map(|x| x.trim()).filter(|x| !x.is_empty()).map(|x| x.to_string()).collect()
}

impl Picker {
    pub(super) fn matcher(&self) -> Matcher {
        let spec = self.custom.clone().unwrap_or_else(|| self.filters.get(self.type_idx - 1).map(|f| f.1.clone()).unwrap_or_default());
        Matcher { folders_only: self.options & proto::FOS_PICKFOLDERS != 0, pats: patterns(&spec) }
    }
    /// What to say in a folder where nothing is listed but `hidden` files are there, left out by the
    /// file type (or because a folder is being chosen).
    pub(super) fn nothing_shown(&self, hidden: usize) -> String {
        let files = if hidden == 1 { "1 file".to_string() } else { tf!("{0} files", hidden) };
        if self.folders() {
            tf!("There are no folders here, only {0}.", files)
        } else {
            let of = if hidden == 1 { tr!("1 file of another type isn't shown").to_string() } else { tf!("{0} of other types aren't shown", files) };
            tf!("Nothing here matches the chosen file type. {0}.", of)
        }
    }
    fn folders(&self) -> bool {
        self.options & proto::FOS_PICKFOLDERS != 0
    }
    fn ok_text(&self) -> String {
        if !self.ok_label.is_empty() {
            self.ok_label.replace('&', "")
        } else if self.folders() {
            tr!("Select Folder").into()
        } else if self.save {
            tr!("Save").into()
        } else {
            tr!("Open").into()
        }
    }
    pub(super) fn window_title(&self) -> String {
        if !self.title.is_empty() {
            self.title.clone()
        } else if self.folders() {
            tr!("Select Folder").into()
        } else if self.save {
            tr!("Save As").into()
        } else {
            tr!("Open").into()
        }
    }
    /// Send a message to the proxy and return its answer (None when it is gone).
    fn send(&self, code: usize, recs: &[Vec<String>]) -> Option<usize> {
        if unsafe { IsWindow(self.proxy) } == 0 {
            return None;
        }
        let text: Vec<u16> = proto::encode(recs).encode_utf16().collect();
        let cds = COPYDATASTRUCT { dwData: code, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *mut std::ffi::c_void };
        let mut r = 0usize;
        // The app's handlers may take a while (an OnFileOk that asks the user something).
        let ok = unsafe { SendMessageTimeoutW(self.proxy, WM_COPYDATA, 0, &cds as *const COPYDATASTRUCT as isize, 0 /* SMTO_NORMAL */, 30 * 60 * 1000, &mut r) };
        if ok == 0 {
            warn!("picker: no answer from the app's dialog (code {code})");
            return None;
        }
        Some(r)
    }
    fn name_rec(&self) -> Vec<String> {
        proto::rec(&["name", &get_text(self.name)])
    }
}

const PROXY_CLASS_CHECK_MS: u32 = 1000;

/// `--pick <request file> <proxy window>`: runs on this thread until the user is done.
pub fn run(file: &str, proxy: HWND) -> i32 {
    let Some(p) = load(file, proxy) else {
        error!("picker: cannot read the request {file}");
        return 1;
    };
    info!("picker: {} {:?} options {:#x}, {} file types, {} controls, start {:?}", if p.save { "save" } else { "open" }, p.title, p.options, p.filters.len(), p.ctls.len(), p.start);
    register_class::<Explorer>(CLASS, CS_DBLCLKS, IDC_ARROW);
    let owner = if unsafe { IsWindow(p.owner) } != 0 { p.owner } else { 0 };
    // centred on the app's window (or the screen with the mouse)
    let mi = if owner != 0 { monitor_info_at(window_center(owner)) } else { monitor_info_at(cursor_pos()) };
    let dpi = unsafe { GetDpiForSystem() };
    let wa = mi.rcWork;
    let w = sc(1000, dpi).min(wa.right - wa.left - 40);
    let h = sc(680, dpi).min(wa.bottom - wa.top - 40);
    let (cx, cy) = if owner != 0 {
        let c = window_center(owner);
        (c.x, c.y)
    } else {
        ((wa.left + wa.right) / 2, (wa.top + wa.bottom) / 2)
    };
    let x = (cx - w / 2).clamp(wa.left, (wa.right - w).max(wa.left));
    let y = (cy - h / 2).clamp(wa.top, (wa.bottom - h).max(wa.top));
    let title = p.window_title();
    let mut e = Explorer::new(p.start.clone(), None);
    e.pick = Some(Box::new(p));
    app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    let hwnd = create_window(e, CLASS, &title, WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 0, x, y, w, h, owner);
    if hwnd == 0 {
        error!("picker: window not created");
        return 1;
    }
    unsafe {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
        SetTimer(hwnd, T_PROXY, PROXY_CLASS_CHECK_MS, std::ptr::null());
    }
    message_loop();
    0
}

fn window_center(h: HWND) -> POINT {
    let r = window_rect(h);
    POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }
}

impl Explorer {
    /// Picker set-up, at window creation (before the first folder is shown).
    pub(super) fn pick_create(&mut self) {
        let hwnd = self.hwnd;
        let Some(p) = self.pick.as_mut() else { return };
        unsafe {
            let e = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, ID_PICKNAME as isize, hinst(), std::ptr::null_mut());
            gfx::center_edit(e);
            SetWindowSubclass(e, edit_proc, ID_PICKNAME, hwnd as usize);
            SendMessageW(e, WM_SETFONT, self.fonts.ui as usize, 1);
            SHAutoComplete(e, SHACF_FILESYSTEM);
            p.name = e;
            p.setting_name = true;
            set_text(e, &p.start_name);
            p.setting_name = false;
        }
        Self::pick_make_edits(p, hwnd, self.fonts.ui);
        p.send(proto::READY, &[proto::rec(&["hwnd", &hwnd.to_string()])]);
    }

    /// Real edit boxes for the app's edit controls.
    fn pick_make_edits(p: &mut Picker, hwnd: HWND, font: HFONT) {
        for c in p.ctls.iter_mut().filter(|c| c.kind == "edit") {
            if c.edit == 0 {
                unsafe {
                    c.edit = CreateWindowExW(0, wz("EDIT").as_ptr(), wz(&c.text).as_ptr(), WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, (ID_PICKEDIT0 + c.id as usize) as isize, hinst(), std::ptr::null_mut());
                    gfx::center_edit(c.edit);
                    SendMessageW(c.edit, WM_SETFONT, font as usize, 1);
                }
            }
        }
    }

    /// Height of the bottom panel (in place of the status bar).
    pub(super) fn pick_height(&self) -> i32 {
        let Some(p) = &self.pick else { return 0 };
        let s = |v| self.s(v);
        // file name row + one row of the app's controls per ~4 controls + buttons
        let n = p.ctls.iter().filter(|c| c.visible() && !matches!(c.kind.as_str(), "menu" | "opendrop")).count();
        let rows = if n == 0 { 0 } else { self.pick_ctl_rows() };
        s(12) + s(32) + rows * s(38) + s(12) + s(34) + s(14)
    }

    fn pick_ctl_rows(&self) -> i32 {
        // measured by pick_layout: the number of rows it used last time (at least 1)
        let Some(p) = &self.pick else { return 0 };
        let ys: Vec<i32> = p.hits.iter().filter(|(_, h)| matches!(h, PHit::Ctl(_) | PHit::Item(..))).map(|(r, _)| r.top).chain(p.labels.iter().map(|(r, _)| r.top)).collect();
        let mut rows: Vec<i32> = vec![];
        for y in ys {
            if !rows.iter().any(|&r| (r - y).abs() < self.s(10)) {
                rows.push(y);
            }
        }
        (rows.len() as i32).max(1)
    }

    /// Lay out the panel in `r` (the status bar's place).
    pub(super) fn pick_layout(&mut self, r: RECT) {
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        let font = self.fonts.ui;
        let hwnd = self.hwnd;
        let Some(p) = self.pick.as_mut() else { return };
        let dc = unsafe { GetDC(hwnd) };
        let m = |t: &str| gfx::measure(dc, font, t);
        p.hits.clear();
        p.labels.clear();
        let left = r.left + s(14);
        let right = r.right - s(14);
        // file name row
        let y = r.top + s(12);
        let row_h = s(32);
        let label = if !p.name_label.is_empty() {
            p.name_label.replace('&', "")
        } else if p.folders() {
            tr!("Folder:").into()
        } else {
            tr!("File name:").into()
        };
        let lw = m(&label) + s(10);
        p.r_name_label = gfx::rc(left, y, left + lw, y + row_h);
        let type_w = if p.filters.is_empty() || p.folders() { 0 } else { s(280).min((right - left) / 3) };
        let name_right = if type_w > 0 { right - type_w - s(10) } else { right };
        p.r_name = gfx::rc(left + lw, y, name_right, y + row_h);
        if type_w > 0 {
            p.hits.push((gfx::rc(right - type_w, y, right, y + row_h), PHit::Type));
        }
        let eh = s(22);
        unsafe { MoveWindow(p.name, p.r_name.left + s(8), (p.r_name.top + p.r_name.bottom - eh) / 2, gfx::width(&p.r_name) - s(16), eh, 1) };
        // the app's controls, left to right, wrapping
        let mut cy = y + row_h + s(10);
        let ch = s(30);
        let mut cx = left;
        let mut last_group = String::new();
        let mut used = false;
        let ctls = p.ctls.clone();
        for c in ctls.iter().filter(|c| c.visible() && !matches!(c.kind.as_str(), "menu" | "opendrop")) {
            let mut parts: Vec<(i32, Option<PHit>, String)> = vec![];
            if !c.group.is_empty() && c.group != last_group {
                parts.push((m(&c.group.replace('&', "")) + s(8), None, c.group.replace('&', "")));
            }
            last_group = c.group.clone();
            match c.kind.as_str() {
                "push" => parts.push((m(&c.label.replace('&', "")) + s(28), Some(PHit::Ctl(c.id)), String::new())),
                "check" => parts.push((s(26) + m(&c.label.replace('&', "")) + s(8), Some(PHit::Ctl(c.id)), String::new())),
                "text" => parts.push((m(&c.label.replace('&', "")) + s(8), None, c.label.replace('&', ""))),
                "sep" => parts.push((s(12), None, String::new())),
                "edit" => parts.push((s(200), Some(PHit::Ctl(c.id)), String::new())),
                "combo" => {
                    let w = c.items.iter().map(|i| m(&i.1)).max().unwrap_or(s(60)) + s(44);
                    parts.push((w.clamp(s(120), s(320)), Some(PHit::Ctl(c.id)), String::new()));
                }
                "radio" => {
                    for it in c.items.iter().filter(|i| i.2 & CDCS_VISIBLE != 0) {
                        parts.push((s(26) + m(&it.1.replace('&', "")) + s(12), Some(PHit::Item(c.id, it.0)), String::new()));
                    }
                }
                _ => {}
            }
            for (w, hit, text) in parts {
                if cx > left && cx + w > right {
                    cx = left;
                    cy += s(38);
                }
                let rr = gfx::rc(cx, cy, cx + w, cy + ch);
                match hit {
                    Some(h) => p.hits.push((rr, h)),
                    None if !text.is_empty() => p.labels.push((rr, text)),
                    None => p.labels.push((rr, String::new())),
                }
                if c.kind == "edit" && c.edit != 0 {
                    unsafe {
                        MoveWindow(c.edit, rr.left + s(8), (rr.top + rr.bottom - eh) / 2, w - s(16), eh, 1);
                        ShowWindow(c.edit, SW_SHOW);
                        EnableWindow(c.edit, c.enabled() as BOOL);
                    }
                }
                cx += w + s(10);
                used = true;
            }
        }
        for c in p.ctls.iter().filter(|c| c.kind == "edit" && !c.visible() && c.edit != 0) {
            unsafe { ShowWindow(c.edit, SW_HIDE) };
        }
        let by = if used { cy + ch + s(12) } else { y + row_h + s(12) };
        let bh = s(34);
        // buttons: [menus] [OK (▾)] [Cancel], right aligned
        let cancel = if p.cancel_label.is_empty() { tr!("Cancel").to_string() } else { p.cancel_label.replace('&', "") };
        let cw = (m(&cancel) + s(40)).max(s(100));
        let mut bx = right - cw;
        p.hits.push((gfx::rc(bx, by, right, by + bh), PHit::Cancel));
        let drop = p.ctls.iter().any(|c| c.kind == "opendrop" && c.visible());
        let ow = (m(&p.ok_text()) + s(40)).max(s(100)) + if drop { s(30) } else { 0 };
        bx -= s(10) + ow;
        if drop {
            p.hits.push((gfx::rc(bx + ow - s(30), by, bx + ow, by + bh), PHit::OkDrop));
            p.hits.push((gfx::rc(bx, by, bx + ow - s(30), by + bh), PHit::Ok));
        } else {
            p.hits.push((gfx::rc(bx, by, bx + ow, by + bh), PHit::Ok));
        }
        for c in ctls.iter().filter(|c| c.visible() && c.kind == "menu").rev() {
            let w = m(&c.label.replace('&', "")) + s(48);
            bx -= s(10) + w;
            p.hits.push((gfx::rc(bx, by, bx + w, by + bh), PHit::Ctl(c.id)));
        }
        unsafe { ReleaseDC(hwnd, dc) };
    }

    pub(super) fn pick_hit(&self, x: i32, y: i32) -> Option<usize> {
        self.pick.as_ref()?.hits.iter().position(|(r, _)| gfx::hit(r, x, y))
    }

    pub(super) fn draw_pick(&self, dc: HDC, t: &Theme) {
        let Some(p) = &self.pick else { return };
        let s = |v| self.s(v);
        let r = self.r_status;
        gfx::fill(dc, &r, t.surface);
        gfx::hline(dc, r.left, r.right, r.top, t.border);
        let font = self.fonts.ui;
        let rad = s(4);
        gfx::label(dc, &gfx_text(&p.r_name_label, p, true), &p.r_name_label, t.text, font);
        gfx::round_fill(dc, &p.r_name, rad, t.input);
        gfx::round_frame(dc, &p.r_name, rad, if unsafe { GetFocus() } == p.name { t.accent } else { t.border });
        for (lr, text) in &p.labels {
            if text.is_empty() {
                gfx::vline(dc, (lr.left + lr.right) / 2, lr.top + s(4), lr.bottom - s(4), t.border);
            } else {
                gfx::label(dc, text, lr, t.text, font);
            }
        }
        for (i, (hr, h)) in p.hits.iter().enumerate() {
            let hot = self.hover == Hit::Pick(i);
            let ctl = |id: u32| p.ctls.iter().find(|c| c.id == id);
            match *h {
                PHit::Ok | PHit::OkDrop => {
                    let ok_r = if *h == PHit::Ok { *hr } else { *hr };
                    gfx::round_fill(dc, &ok_r, rad, if hot { gfx::blend(t.accent, t.bg, 0.85) } else { t.accent });
                    if *h == PHit::Ok {
                        gfx::text(dc, &p.ok_text(), &ok_r, t.accent_text, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX);
                    } else {
                        gfx::vline(dc, ok_r.left, ok_r.top + s(6), ok_r.bottom - s(6), t.accent_text);
                        gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_DOWN, &ok_r, t.accent_text);
                    }
                }
                PHit::Cancel => {
                    let label = if p.cancel_label.is_empty() { tr!("Cancel").to_string() } else { p.cancel_label.replace('&', "") };
                    self.pick_button(dc, hr, &label, hot, true, false, t);
                }
                PHit::Type => {
                    let label = match &p.custom {
                        Some(c) => c.clone(),
                        None => p.filters.get(p.type_idx - 1).map(|f| f.0.clone()).unwrap_or_default(),
                    };
                    self.pick_button(dc, hr, &label, hot, true, true, t);
                }
                PHit::Ctl(id) => {
                    let Some(c) = ctl(id) else { continue };
                    let en = c.enabled();
                    let label = c.label.replace('&', "");
                    match c.kind.as_str() {
                        "push" => self.pick_button(dc, hr, &label, hot && en, en, false, t),
                        "menu" => self.pick_button(dc, hr, &label, hot && en, en, true, t),
                        "combo" => {
                            let txt = c.selected_item().map(|i| i.1.clone()).unwrap_or_default();
                            self.pick_button(dc, hr, &txt, hot && en, en, true, t);
                        }
                        "check" => {
                            let bs = s(18);
                            let br = gfx::rcw(hr.left + s(2), (hr.top + hr.bottom - bs) / 2, bs, bs);
                            self.draw_checkbox(dc, &br, c.checked, t);
                            let lr = gfx::rc(br.right + s(8), hr.top, hr.right, hr.bottom);
                            gfx::label(dc, &label, &lr, if en { t.text } else { blend_dim(t) }, font);
                        }
                        "edit" => {
                            gfx::round_fill(dc, hr, rad, t.input);
                            gfx::round_frame(dc, hr, rad, t.border);
                        }
                        _ => {}
                    }
                }
                PHit::Item(id, item) => {
                    let Some(c) = ctl(id) else { continue };
                    let Some(it) = c.items.iter().find(|i| i.0 == item) else { continue };
                    let en = c.enabled() && it.2 & CDCS_ENABLED != 0;
                    let bs = s(18);
                    let br = gfx::rcw(hr.left + s(2), (hr.top + hr.bottom - bs) / 2, bs, bs);
                    gfx::round_fill(dc, &br, bs / 2, if it.3 { t.accent } else { t.bg });
                    if it.3 {
                        let dot = gfx::inflate(&br, -s(5), -s(5));
                        gfx::round_fill(dc, &dot, gfx::width(&dot) / 2, t.accent_text);
                    } else {
                        gfx::round_frame(dc, &br, bs / 2, t.dim);
                    }
                    let lr = gfx::rc(br.right + s(8), hr.top, hr.right, hr.bottom);
                    gfx::label(dc, &it.1.replace('&', ""), &lr, if en { t.text } else { blend_dim(t) }, font);
                }
            }
        }
    }

    fn pick_button(&self, dc: HDC, r: &RECT, label: &str, hot: bool, enabled: bool, drop: bool, t: &Theme) {
        let s = |v| self.s(v);
        let rad = s(4);
        gfx::round_fill(dc, r, rad, if hot { t.hover } else { t.input });
        gfx::round_frame(dc, r, rad, t.border);
        let col = if enabled { t.text } else { blend_dim(t) };
        if drop {
            let gr = gfx::rc(r.right - s(28), r.top, r.right - s(6), r.bottom);
            gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_DOWN, &gr, col);
            let lr = gfx::rc(r.left + s(12), r.top, gr.left, r.bottom);
            gfx::text(dc, label, &lr, col, self.fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        } else {
            gfx::text(dc, label, r, col, self.fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        }
    }

    pub(super) fn pick_click(&mut self, i: usize) {
        let Some(p) = self.pick.as_ref() else { return };
        let Some(&(r, h)) = p.hits.get(i) else { return };
        let mut pt = POINT { x: r.left, y: r.bottom };
        unsafe { ClientToScreen(self.hwnd, &mut pt) };
        match h {
            PHit::Ok => self.pick_ok(),
            PHit::Cancel => self.pick_cancel(),
            PHit::OkDrop => {
                let Some(c) = p.ctls.iter().find(|c| c.kind == "opendrop").cloned() else { return };
                let m = Menu::new();
                for (id, label, st, _) in c.items.iter().filter(|i| i.2 & CDCS_VISIBLE != 0) {
                    m.item_if(*id as usize + 1, label, st & CDCS_ENABLED != 0);
                }
                let chosen = m.show(self.hwnd, pt.x, pt.y);
                if chosen > 0 {
                    let item = (chosen - 1) as u32;
                    self.pick_set_item(c.id, item);
                    self.pick_ok();
                }
            }
            PHit::Type => {
                let m = Menu::new();
                for (k, (name, _)) in p.filters.iter().enumerate() {
                    m.check(k + 1, name, k + 1 == p.type_idx && p.custom.is_none());
                }
                let chosen = m.show(self.hwnd, pt.x, pt.y);
                if chosen > 0 {
                    self.pick_set_type(chosen);
                    let n = self.pick.as_ref().map(|p| p.type_idx).unwrap_or(1);
                    let recs = vec![proto::rec(&["type", &n.to_string()]), self.pick.as_ref().unwrap().name_rec()];
                    self.pick.as_ref().unwrap().send(proto::TYPE, &recs);
                }
            }
            PHit::Ctl(id) => {
                let Some(c) = p.ctls.iter().find(|c| c.id == id).cloned() else { return };
                if !c.enabled() {
                    return;
                }
                match c.kind.as_str() {
                    "push" => {
                        p.send(proto::CONTROL, &[proto::rec(&["button", &id.to_string()]), p.name_rec()]);
                    }
                    "check" => {
                        let on = !c.checked;
                        if let Some(c) = self.pick.as_mut().unwrap().ctls.iter_mut().find(|c| c.id == id) {
                            c.checked = on;
                        }
                        invalidate(self.hwnd);
                        let p = self.pick.as_ref().unwrap();
                        p.send(proto::CONTROL, &[proto::rec(&["check", &id.to_string(), if on { "1" } else { "0" }]), p.name_rec()]);
                    }
                    "menu" | "combo" => {
                        if c.kind == "menu" {
                            // the app may fill the menu now
                            p.send(proto::CONTROL, &[proto::rec(&["activating", &id.to_string()]), p.name_rec()]);
                        }
                        let Some(c) = self.pick.as_ref().and_then(|p| p.ctls.iter().find(|c| c.id == id).cloned()) else { return };
                        let m = Menu::new();
                        for (item, label, st, sel) in c.items.iter().filter(|i| i.2 & CDCS_VISIBLE != 0) {
                            if c.kind == "combo" {
                                m.check(*item as usize + 1, label, *sel);
                            } else {
                                m.item_if(*item as usize + 1, label, st & CDCS_ENABLED != 0);
                            }
                        }
                        let chosen = m.show(self.hwnd, pt.x, pt.y);
                        if chosen > 0 {
                            self.pick_set_item(id, (chosen - 1) as u32);
                        }
                    }
                    _ => {}
                }
            }
            PHit::Item(id, item) => self.pick_set_item(id, item),
        }
        invalidate(self.hwnd);
    }

    /// An item of a combo box, radio list, menu or the Open drop-down was chosen.
    fn pick_set_item(&mut self, id: u32, item: u32) {
        let Some(p) = self.pick.as_mut() else { return };
        if let Some(c) = p.ctls.iter_mut().find(|c| c.id == id) {
            if matches!(c.kind.as_str(), "combo" | "radio" | "opendrop") {
                for i in c.items.iter_mut() {
                    i.3 = i.0 == item;
                }
            }
        }
        invalidate(self.hwnd);
        let p = self.pick.as_ref().unwrap();
        p.send(proto::CONTROL, &[proto::rec(&["item", &id.to_string(), &item.to_string()]), p.name_rec()]);
    }

    fn pick_set_type(&mut self, idx: usize) {
        let Some(p) = self.pick.as_mut() else { return };
        let old = p.filters.get(p.type_idx - 1).and_then(|f| type_ext(&f.1));
        p.type_idx = idx.clamp(1, p.filters.len().max(1));
        p.custom = None;
        // Save As: the name's extension follows the type, like Windows
        if p.save {
            let new = p.filters.get(p.type_idx - 1).and_then(|f| type_ext(&f.1));
            let name = get_text(p.name);
            let (stem, ext) = split_ext(&name);
            let ext = ext.trim_start_matches('.');
            if let Some(new) = new {
                if !name.is_empty() && (old.as_deref().map(|o| o.eq_ignore_ascii_case(ext)).unwrap_or(false) || ext.is_empty()) && !stem.is_empty() {
                    let n = format!("{}.{}", stem, new);
                    p.setting_name = true;
                    set_text(p.name, &n);
                    p.setting_name = false;
                }
            }
        }
        let c = self.cur;
        self.rebuild_view(c);
        self.update_scroll();
        invalidate(self.hwnd);
    }

    pub(super) fn pick_cancel(&mut self) {
        if let Some(p) = self.pick.as_mut() {
            if !p.finished {
                p.finished = true;
                p.send(proto::CANCEL, &[]);
            }
        }
        // closed from WM_CLOSE: never destroy the window inside a handler that still uses it
        unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
    }

    /// Open / Save / Select Folder.
    pub(super) fn pick_ok(&mut self) {
        let Some(p) = self.pick.as_ref() else { return };
        let hwnd = self.hwnd;
        let loc = self.tab().loc.clone();
        let folder = loc.local().map(|s| s.to_string());
        let text = get_text(p.name);
        let names = parse_names(&text);
        let (save, opts, folders) = (p.save, p.options, p.folders());
        let resolve = |n: &str| -> Option<String> {
            let n = n.trim();
            if n.len() >= 2 && (n.as_bytes()[1] == b':' || n.starts_with("\\\\")) {
                Some(n.trim_end_matches('\\').to_string() + if n.len() == 2 { "\\" } else { "" })
            } else {
                folder.as_ref().map(|f| format!("{}\\{}", f.trim_end_matches('\\'), n))
            }
        };
        if names.is_empty() {
            let sel = self.selected_items();
            let paths: Vec<(String, bool)> = sel.iter().filter_map(|it| match it.target(&loc) {
                Some(Loc::Local(x)) => Some((x, it.is_container())),
                _ => None,
            }).collect();
            if folders {
                let chosen: Vec<String> = if paths.is_empty() { folder.into_iter().collect() } else { paths.iter().filter(|p| p.1).map(|p| p.0.clone()).collect() };
                if chosen.is_empty() {
                    unsafe { MessageBeep(0) };
                    return;
                }
                self.pick_finish(chosen);
                return;
            }
            if sel.len() == 1 && sel[0].is_container() {
                self.open_selected(false);
                return;
            }
            let files: Vec<String> = paths.iter().filter(|p| !p.1).map(|p| p.0.clone()).collect();
            if !save && !files.is_empty() {
                self.pick_finish(files);
            } else {
                unsafe { MessageBeep(0) };
            }
            return;
        }
        if names.len() == 1 && names[0].contains(['*', '?']) {
            let pat = names[0].clone();
            if let Some(p) = self.pick.as_mut() {
                p.custom = Some(pat);
            }
            let c = self.cur;
            self.rebuild_view(c);
            self.update_scroll();
            invalidate(hwnd);
            return;
        }
        let mut out = vec![];
        for n in &names {
            let Some(full) = resolve(n) else {
                dialogs::error(hwnd, tr!("Choose a folder first."));
                return;
            };
            if is_dir(&full) {
                if folders {
                    out.push(full);
                    continue;
                }
                if names.len() == 1 {
                    if let Some(p) = self.pick.as_mut() {
                        p.setting_name = true;
                        set_text(p.name, "");
                        p.setting_name = false;
                    }
                    self.navigate(Loc::Local(full), true);
                    return;
                }
                continue;
            }
            if folders {
                dialogs::error(hwnd, &tf!("{0}\nThe folder doesn't exist.", full));
                return;
            }
            let mut full = full;
            if save {
                let p = self.pick.as_ref().unwrap();
                let (_, ext) = split_ext(file_name(&full));
                if ext.is_empty() && !p.ext.is_empty() {
                    let e = p.filters.get(p.type_idx - 1).and_then(|f| type_ext(&f.1)).unwrap_or_else(|| p.ext.clone());
                    full = format!("{}.{}", full, e);
                }
                if let Some(parent) = parent_path(&full) {
                    if !is_dir(&parent) {
                        dialogs::error(hwnd, &tf!("{0}\nThe folder doesn't exist. Check the path and try again.", parent));
                        return;
                    }
                }
                if path_exists(&full) && opts & proto::FOS_OVERWRITEPROMPT != 0 {
                    let ans = p.send(proto::OVERWRITE, &[proto::rec(&["path", &full]), p.name_rec()]).unwrap_or(0);
                    match ans {
                        1 => {}
                        2 => return,
                        _ => {
                            let q = tf!("{0} already exists.\nDo you want to replace it?", file_name(&full));
                            if message_box(hwnd, &q, tr!("Confirm Save As"), MB_YESNO | MB_ICONWARNING) != IDYES {
                                return;
                            }
                        }
                    }
                }
            } else if !path_exists(&full) {
                if opts & proto::FOS_FILEMUSTEXIST != 0 {
                    dialogs::error(hwnd, &tf!("{0}\nFile not found.\nCheck the file name and try again.", file_name(&full)));
                    return;
                }
                if opts & proto::FOS_CREATEPROMPT != 0 {
                    let q = tf!("{0} doesn't exist.\nDo you want to create it?", file_name(&full));
                    if message_box(hwnd, &q, tr!("Open"), MB_YESNO | MB_ICONQUESTION) != IDYES {
                        return;
                    }
                }
            }
            out.push(full);
        }
        if out.is_empty() {
            unsafe { MessageBeep(0) };
            return;
        }
        if out.len() > 1 && opts & proto::FOS_ALLOWMULTISELECT == 0 {
            out.truncate(1);
        }
        self.pick_finish(out);
    }

    /// Hand the choice to the app; close if it takes it.
    fn pick_finish(&mut self, paths: Vec<String>) {
        let folder = self.tab().loc.local().map(|s| s.to_string()).unwrap_or_default();
        let Some(p) = self.pick.as_mut() else { return };
        let mut recs: Vec<Vec<String>> = paths.iter().map(|x| proto::rec(&["path", x])).collect();
        recs.push(proto::rec(&["type", &p.type_idx.to_string()]));
        recs.push(proto::rec(&["folder", &folder]));
        // GetFileName: the chosen file's name (with the extension added on save)
        let name = if paths.len() == 1 { file_name(&paths[0]).to_string() } else { get_text(p.name) };
        recs.push(proto::rec(&["name", &name]));
        info!("picker: OK {:?}", paths);
        match p.send(proto::OK, &recs) {
            Some(0) => debug!("picker: the app refused the choice"),
            _ => {
                p.finished = true;
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
            }
        }
    }

    /// Double-click / Enter on items.
    pub(super) fn pick_open_selected(&mut self) {
        let loc = self.tab().loc.clone();
        let items = self.selected_items();
        if items.len() == 1 && items[0].is_container() {
            let folders = self.pick.as_ref().map(|p| p.folders()).unwrap_or(false);
            if let Some(t) = items[0].target(&loc) {
                if !folders || unsafe { GetFocus() } == self.hwnd {
                    self.navigate(t, true);
                }
            }
            return;
        }
        if items.iter().any(|i| !i.is_container()) {
            if let Some(p) = self.pick.as_mut() {
                p.setting_name = true;
                set_text(p.name, "");
                p.setting_name = false;
            }
            let files: Vec<String> = items.iter().filter(|i| !i.is_container()).filter_map(|it| match it.target(&loc) {
                Some(Loc::Local(x)) => Some(x),
                _ => None,
            }).collect();
            if files.is_empty() {
                return;
            }
            if self.pick.as_ref().map(|p| p.save).unwrap_or(false) {
                // Save As: double-clicking a file means "save over it"
                if let Some(p) = self.pick.as_mut() {
                    p.setting_name = true;
                    set_text(p.name, file_name(&files[0]));
                    p.setting_name = false;
                }
                self.pick_ok();
            } else {
                let multi = self.pick.as_ref().map(|p| p.options & proto::FOS_ALLOWMULTISELECT != 0).unwrap_or(false);
                self.pick_finish(if multi { files } else { files[..1].to_vec() });
            }
        }
    }

    /// Navigation in the picker: the app may refuse a folder (OnFolderChanging).
    pub(super) fn pick_allow_folder(&self, loc: &Loc) -> bool {
        let Some(p) = &self.pick else { return true };
        match loc.local() {
            Some(f) => p.send(proto::FOLDER, &[proto::rec(&["folder", f])]) != Some(0),
            None => true,
        }
    }

    /// After every message: tell the app about a new folder or selection, and fill the
    /// file name box from the selection.
    pub(super) fn pick_sync(&mut self) {
        let Some(p) = self.pick.as_ref() else { return };
        if p.finished {
            return;
        }
        let loc = self.tab().loc.clone();
        let folder = loc.local().map(|s| s.to_string());
        let folders = p.folders();
        let save = p.save;
        let sel: Vec<(String, bool)> = if self.tab().loading { p.last_sel.iter().map(|s| (s.clone(), false)).collect() } else {
            self.selected_items().iter().filter_map(|it| match it.target(&loc) {
                Some(Loc::Local(x)) => Some((x, it.is_container())),
                _ => None,
            }).collect()
        };
        let sel_paths: Vec<String> = sel.iter().map(|s| s.0.clone()).collect();
        let folder_changed = folder != p.last_folder && !self.tab().loading;
        let sel_changed = sel_paths != p.last_sel;
        if !folder_changed && !sel_changed {
            return;
        }
        let p = self.pick.as_mut().unwrap();
        if folder_changed {
            p.last_folder = folder.clone();
            if let Some(f) = &folder {
                p.send(proto::FOLDER_DONE, &[proto::rec(&["folder", f])]);
            }
        }
        if sel_changed {
            p.last_sel = sel_paths.clone();
            // the name box shows the chosen files (folders in folder mode)
            let names: Vec<&str> = sel.iter().filter(|s| s.1 == folders).map(|s| file_name(&s.0)).collect();
            if !names.is_empty() && !(save && folders) {
                let text = if names.len() == 1 { names[0].to_string() } else { names.iter().map(|n| format!("\"{}\"", n)).collect::<Vec<_>>().join(" ") };
                p.setting_name = true;
                set_text(p.name, &text);
                p.setting_name = false;
            }
            let mut recs: Vec<Vec<String>> = sel_paths.iter().map(|x| proto::rec(&["path", x])).collect();
            recs.push(p.name_rec());
            p.send(proto::SELECTION, &recs);
        }
    }

    /// Messages from the proxy, and the picker's own controls. Some(..) when handled.
    pub(super) fn pick_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        self.pick.as_ref()?;
        match msg {
            WM_COPYDATA => {
                let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
                let text = if cds.lpData.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) }) };
                let recs = proto::decode(&text);
                match cds.dwData {
                    proto::SET_NAME => {
                        let p = self.pick.as_mut().unwrap();
                        p.setting_name = true;
                        set_text(p.name, proto::get(&recs, "name").unwrap_or(""));
                        p.setting_name = false;
                    }
                    proto::SET_FOLDER => {
                        if let Some(f) = proto::get(&recs, "folder") {
                            if is_dir(f) {
                                self.navigate(Loc::Local(f.to_string()), true);
                            }
                        }
                    }
                    proto::SET_TYPE => {
                        if let Some(t) = proto::get(&recs, "type").and_then(|v| v.parse().ok()) {
                            self.pick_set_type(t);
                        }
                    }
                    proto::CLOSE => {
                        self.pick.as_mut().unwrap().finished = true;
                        unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
                    }
                    proto::CONTROLS => {
                        let hwnd = self.hwnd;
                        let font = self.fonts.ui;
                        let p = self.pick.as_mut().unwrap();
                        let mut new = parse_ctls(&recs);
                        // keep the edit boxes that are still there
                        for old in p.ctls.drain(..) {
                            match new.iter_mut().find(|c| c.id == old.id && c.kind == "edit") {
                                Some(c) if old.edit != 0 => {
                                    c.edit = old.edit;
                                    if get_text(old.edit) != c.text {
                                        set_text(old.edit, &c.text);
                                    }
                                }
                                _ if old.edit != 0 => unsafe {
                                    DestroyWindow(old.edit);
                                },
                                _ => {}
                            }
                        }
                        p.ctls = new;
                        Self::pick_make_edits(p, hwnd, font);
                        self.layout();
                        invalidate(hwnd);
                    }
                    _ => return Some(0),
                }
                invalidate(self.hwnd);
                Some(1)
            }
            WM_COMMAND => {
                let id = loword(wp) as usize;
                let code = hiword(wp);
                let p = self.pick.as_ref().unwrap();
                if id == ID_PICKNAME && code == EN_CHANGE && !p.setting_name {
                    p.send(proto::NAME, &[p.name_rec()]);
                    return Some(0);
                }
                if id == ID_PICKNAME && (code == EN_SETFOCUS || code == EN_KILLFOCUS) {
                    invalidate(self.hwnd);
                    return Some(0);
                }
                if id > ID_PICKEDIT0 && code == EN_CHANGE {
                    let cid = (id - ID_PICKEDIT0) as u32;
                    let p = self.pick.as_mut().unwrap();
                    if let Some(c) = p.ctls.iter_mut().find(|c| c.id == cid) {
                        c.text = get_text(c.edit);
                        let t = c.text.clone();
                        let p = self.pick.as_ref().unwrap();
                        p.send(proto::CONTROL, &[proto::rec(&["edit", &cid.to_string(), &t])]);
                    }
                    return Some(0);
                }
                None
            }
            WM_EDITKEY if wp >> 8 == ID_PICKNAME => {
                match wp & 0xFF {
                    1 => self.pick_ok(),
                    2 => self.pick_cancel(),
                    3 => unsafe {
                        SetFocus(self.hwnd);
                    },
                    _ => {}
                }
                Some(0)
            }
            WM_TIMER if wp == T_PROXY => {
                // the app closed (or crashed) while we were open
                let p = self.pick.as_ref().unwrap();
                if unsafe { IsWindow(p.proxy) } == 0 {
                    warn!("picker: the app's dialog is gone; closing");
                    self.pick.as_mut().unwrap().finished = true;
                    unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
                }
                Some(0)
            }
            WM_CLOSE => {
                // the normal WM_CLOSE handling destroys the window
                let p = self.pick.as_mut().unwrap();
                if !p.finished {
                    p.finished = true;
                    p.send(proto::CANCEL, &[]);
                }
                None
            }
            WM_DESTROY => {
                if let Some(p) = self.pick.as_mut() {
                    if !p.finished {
                        p.finished = true;
                        p.send(proto::CANCEL, &[]);
                    }
                }
                None
            }
            _ => None,
        }
    }
}

fn gfx_text(_r: &RECT, p: &Picker, _label: bool) -> String {
    if !p.name_label.is_empty() {
        p.name_label.replace('&', "")
    } else if p.folders() {
        tr!("Folder:").into()
    } else {
        tr!("File name:").into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_patterns() {
        let g = |p: &str, s: &str| glob(&p.chars().collect::<Vec<_>>(), &s.chars().collect::<Vec<_>>());
        assert!(g("*.txt", "a.txt"));
        assert!(!g("*.txt", "a.txt.bak"));
        assert!(g("a?c.*", "abc.rs"));
        assert!(patterns("*.*").is_empty());
        assert_eq!(patterns("*.xlsx; *.XLSM").len(), 2);
        assert_eq!(type_ext("*.xlsx;*.xlsm").as_deref(), Some("xlsx"));
        assert_eq!(type_ext("*.*"), None);
        assert_eq!(parse_names("\"a b.txt\" \"c.txt\""), vec!["a b.txt", "c.txt"]);
        assert_eq!(parse_names("plain name.txt"), vec!["plain name.txt"]);
    }
}
