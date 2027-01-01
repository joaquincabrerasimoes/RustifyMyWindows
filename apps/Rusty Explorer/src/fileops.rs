//! Shell integration for file items: native context menus (IContextMenu via raw
//! COM vtables), opening, properties, "open with", clipboard (CF_HDROP compatible
//! with every other app) and OLE drag-out through the shell's own data object.
use crate::sys::*;
use crate::transfer::Ep;
use crate::util::*;
use core::ffi::c_void;
use std::cell::Cell;
use std::sync::Mutex;

pub const IID_ISHELLFOLDER: GUID = guid(0x000214E6, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_ICONTEXTMENU: GUID = guid(0x000214E4, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_ICONTEXTMENU2: GUID = guid(0x000214F4, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_ICONTEXTMENU3: GUID = guid(0xBCFCE0A0, 0xEC17, 0x11D0, [0x8D, 0x10, 0x00, 0xA0, 0xC9, 0x0F, 0x27, 0x19]);
pub const IID_IDATAOBJECT: GUID = guid(0x0000010E, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const CLSID_SHELLLINK: GUID = guid(0x00021401, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_ISHELLLINKW: GUID = guid(0x000214F9, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
pub const IID_IPERSISTFILE: GUID = guid(0x0000010B, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

thread_local! {
    /// The context menu currently on screen (for owner-drawn submenus).
    static ACTIVE_MENU: Cell<(*mut c_void, u8)> = const { Cell::new((std::ptr::null_mut(), 0)) };
}

/// Forward menu messages to the shell context menu while it is open, so that
/// submenus like "Open with" and "Send to" populate and draw correctly.
pub fn forward_menu_msg(_hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        return None;
    }
    let (p, ver) = ACTIVE_MENU.with(|c| c.get());
    if p.is_null() {
        return None;
    }
    unsafe {
        if ver == 3 {
            let f: unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM, *mut LRESULT) -> HRESULT = vfn(p, 7);
            let mut res: LRESULT = 0;
            if f(p, msg, wp, lp, &mut res) == 0 {
                return Some(res);
            }
        } else if ver == 2 {
            let f: unsafe extern "system" fn(*mut c_void, u32, WPARAM, LPARAM) -> HRESULT = vfn(p, 6);
            if f(p, msg, wp, lp) == 0 {
                return Some(if msg == WM_INITMENUPOPUP { 0 } else { 1 });
            }
        }
    }
    None
}

pub enum CtxResult {
    None,
    /// One of our own items (id >= 0x8000).
    Ours(usize),
    /// A shell verb we handle ourselves ("open" on folders, "rename", ...).
    Verb(String),
    /// The shell executed the command.
    Invoked,
}

pub(crate) struct Pidls(pub(crate) Vec<*mut c_void>);
impl Drop for Pidls {
    fn drop(&mut self) {
        for &p in &self.0 {
            unsafe { CoTaskMemFree(p) };
        }
    }
}
pub(crate) fn parse_pidls(paths: &[String]) -> Pidls {
    let mut v = Vec::new();
    for p in paths {
        let mut pidl = std::ptr::null_mut();
        unsafe {
            if SHParseDisplayName(wz(p).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) == 0 && !pidl.is_null() {
                v.push(pidl);
            }
        }
    }
    Pidls(v)
}
/// Get a UI object (IContextMenu, IDataObject) for items sharing one parent.
pub(crate) unsafe fn ui_object(hwnd: HWND, pidls: &Pidls, iid: &GUID) -> Option<Com> {
    let first = *pidls.0.first()?;
    let mut psf = std::ptr::null_mut();
    let mut child: *const c_void = std::ptr::null();
    if SHBindToParent(first, &IID_ISHELLFOLDER, &mut psf, &mut child) != 0 {
        return None;
    }
    let folder = Com(psf);
    let children: Vec<*const c_void> = pidls.0.iter().map(|&p| ILFindLastID(p) as *const c_void).collect();
    let get: unsafe extern "system" fn(*mut c_void, HWND, u32, *const *const c_void, *const GUID, *mut u32, *mut *mut c_void) -> HRESULT = folder.f(10);
    let mut out = std::ptr::null_mut();
    if get(folder.0, hwnd, children.len() as u32, children.as_ptr(), iid, std::ptr::null_mut(), &mut out) != 0 || out.is_null() {
        return None;
    }
    Some(Com(out))
}

/// Show the native shell context menu for `paths` (all in one folder) with our
/// own items added on top by `ours` (ids must be >= 0x8000).
pub fn shell_menu(hwnd: HWND, paths: &[String], x: i32, y: i32, ours: &dyn Fn(&Menu), dirs: bool) -> CtxResult {
    let menu = Menu::new();
    ours(&menu);
    let pidls = parse_pidls(paths);
    let cm = if pidls.0.is_empty() { None } else { unsafe { ui_object(hwnd, &pidls, &IID_ICONTEXTMENU) } };
    unsafe {
        if let Some(cm) = &cm {
            let qcm: unsafe extern "system" fn(*mut c_void, HMENU, u32, u32, u32, u32) -> HRESULT = cm.f(3);
            let mut flags = CMF_NORMAL | CMF_CANRENAME | CMF_EXPLORE;
            if key_down(VK_SHIFT) {
                flags |= CMF_EXTENDEDVERBS;
            }
            qcm(cm.0, menu.0, GetMenuItemCount(menu.0) as u32, 1, 0x7FFF, flags);
        }
        let v3 = cm.as_ref().and_then(|c| c.query(&IID_ICONTEXTMENU3));
        let v2 = if v3.is_none() { cm.as_ref().and_then(|c| c.query(&IID_ICONTEXTMENU2)) } else { None };
        let active = match (&v3, &v2) {
            (Some(c), _) => (c.0, 3u8),
            (None, Some(c)) => (c.0, 2u8),
            _ => (std::ptr::null_mut(), 0u8),
        };
        ACTIVE_MENU.with(|c| c.set(active));
        let cmd = menu.show(hwnd, x, y);
        ACTIVE_MENU.with(|c| c.set((std::ptr::null_mut(), 0)));
        if cmd == 0 {
            return CtxResult::None;
        }
        if cmd >= 0x8000 {
            return CtxResult::Ours(cmd);
        }
        let Some(cm) = cm else { return CtxResult::None };
        // Which verb was it?
        let gcs: unsafe extern "system" fn(*mut c_void, usize, u32, *mut u32, *mut u8, u32) -> HRESULT = cm.f(5);
        let mut buf = [0u16; 128];
        let verb = if gcs(cm.0, cmd - 1, GCS_VERBW, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, 128) == 0 { from_wz(&buf).to_ascii_lowercase() } else { String::new() };
        match verb.as_str() {
            "rename" | "delete" | "cut" | "copy" | "paste" | "link" => return CtxResult::Verb(verb),
            "open" | "explore" | "opennewwindow" | "opennewprocess" | "opennewtab" if dirs => return CtxResult::Verb(verb),
            _ => {}
        }
        let mut ci: CMINVOKECOMMANDINFOEX = zeroed();
        ci.cbSize = std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32;
        ci.fMask = CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE;
        if key_down(VK_SHIFT) {
            ci.fMask |= CMIC_MASK_SHIFT_DOWN;
        }
        if key_down(VK_CONTROL) {
            ci.fMask |= CMIC_MASK_CONTROL_DOWN;
        }
        ci.hwnd = hwnd;
        ci.lpVerb = (cmd - 1) as *const u8;
        ci.lpVerbW = (cmd - 1) as *const u16;
        ci.nShow = SW_SHOWNORMAL;
        ci.ptInvoke = POINT { x, y };
        let dir = paths.first().and_then(|p| parent_path(p)).map(|d| wz(&d));
        if let Some(d) = &dir {
            ci.lpDirectoryW = d.as_ptr();
        }
        let invoke: unsafe extern "system" fn(*mut c_void, *mut CMINVOKECOMMANDINFOEX) -> HRESULT = cm.f(4);
        invoke(cm.0, &mut ci);
        CtxResult::Invoked
    }
}

#[cfg(test)]
pub fn data_object(paths: &[String]) -> Option<Com> {
    unsafe { ui_object(0, &parse_pidls(paths), &IID_IDATAOBJECT) }
}

/// Start an OLE drag of local files using the shell's data object (works with
/// any drop target: other apps, the desktop, our own windows).
pub fn drag_files(hwnd: HWND, paths: &[String]) -> u32 {
    if paths.is_empty() {
        return 0;
    }
    // All items must share a parent for one data object.
    let parent = parent_path(&paths[0]).unwrap_or_default();
    let same: Vec<String> = paths.iter().filter(|p| parent_path(p).unwrap_or_default().eq_ignore_ascii_case(&parent)).cloned().collect();
    let pidls = parse_pidls(&same);
    unsafe {
        let Some(data) = ui_object(hwnd, &pidls, &IID_IDATAOBJECT) else { return 0 };
        let mut effect = 0u32;
        DRAGGING.store(true, std::sync::atomic::Ordering::SeqCst);
        SHDoDragDrop(hwnd, data.0, std::ptr::null_mut(), DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &mut effect);
        DRAGGING.store(false, std::sync::atomic::Ordering::SeqCst);
        effect
    }
}
static DRAGGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// What is being dragged comes from one of our windows.
pub fn dragging() -> bool {
    DRAGGING.load(std::sync::atomic::Ordering::SeqCst)
}
/// The paths in a list of files, which stays the caller's.
pub fn hdrop_files(h: HDROP) -> Vec<String> {
    let mut v = Vec::new();
    unsafe {
        let n = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
        for i in 0..n {
            let len = DragQueryFileW(h, i, std::ptr::null_mut(), 0);
            let mut buf = vec![0u16; len as usize + 1];
            DragQueryFileW(h, i, buf.as_mut_ptr(), len + 1);
            v.push(from_wz(&buf));
        }
    }
    v
}

/// Files dropped on a window via WM_DROPFILES.
pub fn dropped_files(hdrop: WPARAM) -> (Vec<String>, POINT) {
    let h = hdrop as HDROP;
    let v = hdrop_files(h);
    let mut pt = POINT::default();
    unsafe {
        DragQueryPoint(h, &mut pt);
        DragFinish(h);
    }
    (v, pt)
}

// ------------------------------------------------------------------ open
/// A .lnk shortcut, read (its target isn't looked for).
fn load_lnk(path: &str) -> Option<Com> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_SHELLLINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELLLINKW, &mut p) != 0 {
            return None;
        }
        let link = Com(p);
        let pf = link.query(&IID_IPERSISTFILE)?;
        let load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> HRESULT = pf.f(5);
        (load(pf.0, wz(path).as_ptr(), 0) == 0).then_some(link)
    }
}
/// The place a .lnk shortcut leads to when it isn't a file, as an ID list to free with ILFree.
pub fn lnk_idlist(path: &str) -> Option<*mut c_void> {
    let link = load_lnk(path)?;
    let mut p: *mut c_void = std::ptr::null_mut();
    unsafe {
        let get: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = link.f(4);
        (get(link.0, &mut p) == 0 && !p.is_null()).then_some(p)
    }
}
/// Target of a .lnk shortcut.
pub fn resolve_lnk(path: &str) -> Option<String> {
    let link = load_lnk(path)?;
    unsafe {
        let get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut WIN32_FIND_DATAW, u32) -> HRESULT = link.f(3);
        let mut buf = [0u16; 1024];
        if get_path(link.0, buf.as_mut_ptr(), 1024, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
        let s = from_wz(&buf);
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

pub fn open_file(hwnd: HWND, path: &str) -> bool {
    if crate::diskimage::is_image(path) && crate::openwith::image_is_ours(path) {
        crate::diskimage::mount(path);
        return true;
    }
    if crate::openwith::zip_is_ours(path) {
        crate::recent::file(path);
        crate::fm::open_window(crate::vfs::Loc::Archive(path.to_string(), String::new()), None);
        return true;
    }
    // the program chosen for its type, or our window to choose one
    if crate::openwith::take(path) {
        crate::recent::file(path);
        return true;
    }
    let dir = parent_path(path);
    let class = crate::openwith::default_class(path);
    let ok = match class {
        // (when that doesn't work, as Windows itself would, unless the user said no)
        Some(c) => shell_exec_as(hwnd, path, &c, dir.as_deref()) || unsafe { GetLastError() } != ERROR_CANCELLED && shell_exec(hwnd, path, "", None, dir.as_deref()),
        None => shell_exec(hwnd, path, "", None, dir.as_deref()),
    };
    if ok {
        crate::recent::file(path);
    } else {
        let e = unsafe { GetLastError() };
        if e != ERROR_CANCELLED {
            // No association: offer "Open with".
            crate::openwith::open(path);
        }
    }
    ok
}
pub fn properties(hwnd: HWND, path: &str) {
    unsafe { SHObjectProperties(hwnd, SHOP_FILEPATH, wz(path).as_ptr(), std::ptr::null()) };
}
/// Properties of This PC: the page About, as in Windows.
pub fn pc_properties() {
    crate::cpanel::open_uri("ms-settings:about");
}
pub fn terminal_here(hwnd: HWND, dir: &str) {
    if !shell_exec(hwnd, "wt.exe", &format!("-d \"{dir}\""), None, Some(dir)) {
        shell_exec(hwnd, "cmd.exe", "", None, Some(dir));
    }
}
pub fn new_text_file(dir: &str, existing: &[String]) -> Result<String, String> {
    let name = crate::vfs::unique_name(tr!("New Text Document.txt"), existing);
    let full = join_path(dir, &name);
    std::fs::OpenOptions::new().write(true).create_new(true).open(&full).map_err(|e| e.to_string())?;
    crate::undo::created(full.clone());
    Ok(full)
}

// ------------------------------------------------------------------ clipboard
struct Internal {
    eps: Vec<Ep>,
    cut: bool,
    seq: u32,
}
static INTERNAL: Mutex<Option<Internal>> = Mutex::new(None);

fn drop_effect_format() -> u32 {
    unsafe { RegisterClipboardFormatW(wz("Preferred DropEffect").as_ptr()) }
}

/// Put files (or FTP items) on the clipboard.
pub fn copy_to_clipboard(hwnd: HWND, eps: &[Ep], cut: bool) -> bool {
    let locals: Vec<String> = eps.iter().filter_map(|e| if let Ep::Local(p) = e { Some(p.clone()) } else { None }).collect();
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        EmptyClipboard();
        if locals.len() == eps.len() && !locals.is_empty() {
            // Standard CF_HDROP so every application understands it.
            let mut chars: Vec<u16> = Vec::new();
            for p in &locals {
                chars.extend(w(p));
                chars.push(0);
            }
            chars.push(0);
            let hdr = std::mem::size_of::<DROPFILES>();
            let h = GlobalAlloc(GHND, hdr + chars.len() * 2);
            let p = GlobalLock(h) as *mut u8;
            let df = p as *mut DROPFILES;
            (*df).pFiles = hdr as u32;
            (*df).fWide = 1;
            std::ptr::copy_nonoverlapping(chars.as_ptr() as *const u8, p.add(hdr), chars.len() * 2);
            GlobalUnlock(h);
            SetClipboardData(CF_HDROP, h);
            let he = GlobalAlloc(GHND, 4);
            let pe = GlobalLock(he) as *mut u32;
            *pe = if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY | DROPEFFECT_LINK };
            GlobalUnlock(he);
            SetClipboardData(drop_effect_format(), he);
            // Also the paths as text, handy for pasting into editors.
            let text: Vec<u16> = w(&locals.join("\r\n")).into_iter().chain(Some(0)).collect();
            let ht = GlobalAlloc(GHND, text.len() * 2);
            let pt = GlobalLock(ht) as *mut u16;
            std::ptr::copy_nonoverlapping(text.as_ptr(), pt, text.len());
            GlobalUnlock(ht);
            SetClipboardData(CF_UNICODETEXT, ht);
        }
        CloseClipboard();
        *INTERNAL.lock().unwrap() = Some(Internal { eps: eps.to_vec(), cut, seq: GetClipboardSequenceNumber() });
    }
    true
}
pub fn set_clipboard_text(hwnd: HWND, s: &str) {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        EmptyClipboard();
        let text: Vec<u16> = wz(s);
        let h = GlobalAlloc(GHND, text.len() * 2);
        let p = GlobalLock(h) as *mut u16;
        std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
        GlobalUnlock(h);
        SetClipboardData(CF_UNICODETEXT, h);
        CloseClipboard();
    }
}

/// What a paste would bring: (sources, is_cut).
pub fn clipboard_sources(hwnd: HWND) -> Option<(Vec<Ep>, bool)> {
    unsafe {
        let seq = GetClipboardSequenceNumber();
        if let Some(i) = INTERNAL.lock().unwrap().as_ref() {
            if i.seq == seq {
                return Some((i.eps.clone(), i.cut));
            }
        }
        if IsClipboardFormatAvailable(CF_HDROP) == 0 && crate::clipfiles::available() {
            // files of another computer or program: listed and read by the transfer
            return Some((vec![Ep::Clip(0, String::new())], false));
        }
        if IsClipboardFormatAvailable(CF_HDROP) == 0 || OpenClipboard(hwnd) == 0 {
            return None;
        }
        let mut files = Vec::new();
        let h = GetClipboardData(CF_HDROP);
        if h != 0 {
            let n = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
            for i in 0..n {
                let len = DragQueryFileW(h, i, std::ptr::null_mut(), 0);
                let mut buf = vec![0u16; len as usize + 1];
                DragQueryFileW(h, i, buf.as_mut_ptr(), len + 1);
                files.push(Ep::Local(from_wz(&buf)));
            }
        }
        let mut cut = false;
        let he = GetClipboardData(drop_effect_format());
        if he != 0 {
            let p = GlobalLock(he) as *const u32;
            if !p.is_null() {
                cut = *p & DROPEFFECT_MOVE != 0 && *p & DROPEFFECT_COPY == 0;
                GlobalUnlock(he);
            }
        }
        CloseClipboard();
        if files.is_empty() {
            None
        } else {
            Some((files, cut))
        }
    }
}
pub fn can_paste() -> bool {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) != 0 || crate::clipfiles::available() {
            return true;
        }
        INTERNAL.lock().unwrap().as_ref().is_some_and(|i| i.seq == GetClipboardSequenceNumber())
    }
}
/// After a cut has been pasted the clipboard no longer refers to anything.
pub fn clear_cut(hwnd: HWND) {
    unsafe {
        if OpenClipboard(hwnd) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
    *INTERNAL.lock().unwrap() = None;
}
