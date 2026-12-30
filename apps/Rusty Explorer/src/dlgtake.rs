//! Open / Save As dialogs that the file dialog DLL never sees.
//!
//! Some apps get the Windows dialog without asking COM for it through the per-user class
//! (filedialog.rs): Office (Click-to-Run runs in an App-V virtual registry), and every app that
//! still calls GetOpenFileName / GetSaveFileName. While the shell runs, this watches for those
//! dialogs appearing (an out-of-context WinEvent hook, nothing is injected), makes the real
//! dialog invisible, and shows the picker (fm/pick.rs) with what the dialog offers: title, file
//! name, file types, folder. The choice is then typed into the real dialog (file type and full
//! path) and its OK button pressed, so the app gets exactly what its own dialog would give it.
//! Anything that goes wrong shows the real dialog again.
//!
//! Not taken over: elevated apps (Windows doesn't let us drive them), Open dialogs without file
//! types (folder pickers look like that), and dialogs the DLL chose to show itself.
use crate::fdproto as proto;
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicU32, Ordering};

type WinEventProc = unsafe extern "system" fn(hook: HANDLE, event: u32, hwnd: HWND, id_object: i32, id_child: i32, thread: u32, time: u32);

#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(min: u32, max: u32, module: HINSTANCE, f: WinEventProc, pid: u32, tid: u32, flags: u32) -> HANDLE;
    fn EnumChildWindows(parent: HWND, f: unsafe extern "system" fn(HWND, LPARAM) -> BOOL, l: LPARAM) -> BOOL;
    fn GetDlgItem(h: HWND, id: i32) -> HWND;
    fn GetDlgCtrlID(h: HWND) -> i32;
    fn GetParent(h: HWND) -> HWND;
    fn GetAncestor(h: HWND, flags: u32) -> HWND;
    fn GetLayeredWindowAttributes(h: HWND, key: *mut u32, alpha: *mut u8, flags: *mut u32) -> BOOL;
}

const EVENT_OBJECT_SHOW: u32 = 0x8002;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const WINEVENT_SKIPOWNPROCESS: u32 = 2;
const CB_GETCOUNT: u32 = 0x0146;
const CB_GETCURSEL: u32 = 0x0147;
const CB_GETLBTEXT: u32 = 0x0148;
const CB_GETLBTEXTLEN: u32 = 0x0149;
const CB_SETCURSEL: u32 = 0x014E;
const CBN_SELCHANGE: usize = 1;
const CBN_CLOSEUP: usize = 8;
const CBN_SELENDOK: usize = 9;
const GW_OWNER: u32 = 4;
const GA_ROOT: u32 = 2;
const WS_EX_LAYERED_: isize = 0x80000;
const WS_EX_TRANSPARENT_: isize = 0x20;
const LWA_ALPHA: u32 = 2;
const T_WATCH: usize = 1;
/// Keeps the real dialog out of sight: it still arranges itself after it appears.
const T_HIDE: usize = 2;
/// Where it is meanwhile: outside of every display.
const AWAY: i32 = -30000;
const CLASS: &str = "RustyDialogTakeover";
/// Set on the owner window by the DLL when it shows the Windows dialog on purpose.
pub const NO_TAKEOVER_PROP: &str = "RustyExplorer.NoTakeover";

static THREAD: AtomicU32 = AtomicU32::new(0);

/// Start watching (shell start). Does nothing when the replacement is off; checked again for
/// every dialog, so turning it off in Settings takes effect at once.
pub fn start() {
    if THREAD.load(Ordering::SeqCst) != 0 {
        return;
    }
    std::thread::Builder::new()
        .name("dialog-takeover".into())
        .spawn(|| unsafe {
            THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
            register_class::<Takeover>(CLASS, 0, IDC_ARROW);
            let h = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, 0, on_event, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            if h == 0 {
                warn!("dialog takeover: SetWinEventHook failed: {}", last_error());
                return;
            }
            debug!("dialog takeover: watching for Open / Save As dialogs");
            message_loop();
        })
        .ok();
}

/// WM_GETTEXT across processes (GetWindowText doesn't read other apps' controls).
fn text_of(h: HWND) -> String {
    let mut buf = vec![0u16; 2048];
    let mut r = 0usize;
    unsafe { SendMessageTimeoutW(h, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize, SMTO_ABORTIFHUNG, 1000, &mut r) };
    String::from_utf16_lossy(&buf[..r.min(buf.len())])
}

fn send_to(h: HWND, m: u32, w: usize, l: isize) -> Option<usize> {
    let mut r = 0usize;
    (unsafe { SendMessageTimeoutW(h, m, w, l, SMTO_ABORTIFHUNG, 2000, &mut r) } != 0).then_some(r)
}

fn children(parent: HWND) -> Vec<HWND> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        (*(l as *mut Vec<HWND>)).push(h);
        1
    }
    let mut v: Vec<HWND> = vec![];
    unsafe { EnumChildWindows(parent, cb, &mut v as *mut Vec<HWND> as LPARAM) };
    v
}

fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h) != 0 }
}

/// The parts of a Windows file dialog we drive.
#[derive(Clone, Copy, Debug)]
struct Parts {
    save: bool,
    name: HWND,
    /// The file type list, and where (and with which id) it reports a change.
    ty: HWND,
    ty_parent: HWND,
    ty_id: usize,
}

fn find_parts(dlg: HWND) -> Option<Parts> {
    let kids = children(dlg);
    if !kids.iter().any(|&h| class_name(h) == "DUIViewWndClassName") {
        return None; // not the Vista-style file dialog
    }
    unsafe {
        if GetDlgItem(dlg, 1) == 0 || GetDlgItem(dlg, 2) == 0 {
            return None;
        }
        // Open: "File name" is a ComboBoxEx32 (1148), the types a combo (1136) on the dialog
        let cbex = GetDlgItem(dlg, 1148);
        if cbex != 0 && class_name(cbex) == "ComboBoxEx32" && visible(cbex) {
            let name = children(cbex).into_iter().find(|&h| class_name(h) == "Edit")?;
            let ty = GetDlgItem(dlg, 1136);
            if ty == 0 || !visible(ty) {
                return None; // no file types: a folder picker, or nothing to filter by
            }
            return Some(Parts { save: false, name, ty, ty_parent: dlg, ty_id: 1136 });
        }
    }
    // Save: both are combos in FloatNotifySink windows inside the DirectUI view
    let mut name = 0;
    let mut ty = 0;
    for &h in &kids {
        if class_name(h) != "ComboBox" || !visible(h) || class_name(unsafe { GetParent(h) }) != "FloatNotifySink" {
            continue;
        }
        match children(h).into_iter().find(|&e| class_name(e) == "Edit") {
            Some(e) if name == 0 => name = e,
            None if ty == 0 => ty = h,
            _ => {}
        }
    }
    if name == 0 || ty == 0 {
        return None;
    }
    let id = unsafe { GetDlgCtrlID(ty) } as usize;
    Some(Parts { save: true, name, ty, ty_parent: unsafe { GetParent(ty) }, ty_id: id })
}

/// `Excel Workbook (*.xlsx)` → `*.xlsx`; `Text (*.txt; *.log)` → `*.txt;*.log`.
fn spec_of(label: &str) -> String {
    let mut best = String::new();
    let mut rest = label;
    while let Some(i) = rest.find('(') {
        let after = &rest[i + 1..];
        let Some(j) = after.find(')') else { break };
        let inner = &after[..j];
        if inner.contains('*') {
            best = inner.split([';', ',', ' ']).map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(";");
        }
        rest = &after[j + 1..];
    }
    if best.is_empty() {
        "*.*".into()
    } else {
        best
    }
}

/// The user's folder with this name, as Windows writes it in its language.
fn user_folder(name: &str) -> Option<String> {
    let shown = |p: &str| {
        let mut sfi: SHFILEINFOW = unsafe { std::mem::zeroed() };
        unsafe { SHGetFileInfoW(wz(p).as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME) };
        from_wz(&sfi.szDisplayName)
    };
    [folders::DESKTOP, folders::DOCUMENTS, folders::DOWNLOADS, folders::PICTURES, folders::MUSIC, folders::VIDEOS, folders::PROFILE]
        .iter()
        .filter_map(known_folder)
        .find(|p| file_name(p).eq_ignore_ascii_case(name) || shown(p) == name)
}

/// The folder the dialog shows (its address bar reads "Address: <path>").
fn folder_of(dlg: HWND) -> Option<String> {
    for h in children(dlg) {
        if class_name(h) == "ToolbarWindow32" && class_name(unsafe { GetParent(h) }) == "Breadcrumb Parent" {
            let t = get_text(h);
            let p = t.split_once(": ").map(|x| x.1.to_string()).unwrap_or(t);
            if is_dir(&p) {
                return Some(p);
            }
            // the user's own folders have only their name there ("Desktop")
            if let Some(f) = user_folder(&p) {
                return Some(f);
            }
        }
    }
    None
}

fn combo_items(cb: HWND) -> (Vec<String>, usize) {
    let n = send_to(cb, CB_GETCOUNT, 0, 0).unwrap_or(0).min(200);
    let mut v = vec![];
    for i in 0..n {
        let len = send_to(cb, CB_GETLBTEXTLEN, i, 0).unwrap_or(0).min(1000);
        let mut buf = vec![0u16; len + 1];
        send_to(cb, CB_GETLBTEXT, i, buf.as_mut_ptr() as isize);
        v.push(from_wz(&buf));
    }
    let cur = send_to(cb, CB_GETCURSEL, 0, 0).map(|c| c as isize).unwrap_or(0).max(0) as usize;
    (v, cur)
}

unsafe extern "system" fn on_event(_hook: HANDLE, _event: u32, hwnd: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
    if id_object != 0 || id_child != 0 || hwnd == 0 || class_name(hwnd) != "#32770" {
        return;
    }
    let _ = std::panic::catch_unwind(|| consider(hwnd));
}

fn consider(dlg: HWND) {
    if unsafe { GetAncestor(dlg, GA_ROOT) } != dlg || !crate::filedialog::is_enabled() {
        return;
    }
    let Some(parts) = find_parts(dlg) else { return };
    let pid = window_pid(dlg);
    let app = process_path(pid).map(|p| file_name(&p).to_string()).unwrap_or_default();
    let owner = unsafe { GetWindow(dlg, GW_OWNER) };
    let owner_root = if owner != 0 { unsafe { GetAncestor(owner, GA_ROOT) } } else { 0 };
    if app.eq_ignore_ascii_case("rusty-explorer.exe") || (owner_root != 0 && unsafe { GetPropW(owner_root, wz(NO_TAKEOVER_PROP).as_ptr()) } != 0) {
        return;
    }
    // Windows refuses to let us change the window of an elevated app
    let ex = unsafe { GetWindowLongPtrW(dlg, GWL_EXSTYLE) };
    unsafe { SetLastError(0) };
    if unsafe { SetWindowLongPtrW(dlg, GWL_EXSTYLE, ex | WS_EX_LAYERED_ | WS_EX_TRANSPARENT_) } == 0 && unsafe { GetLastError() } != 0 {
        debug!("dialog takeover: {app} can't be driven (elevated?)");
        return;
    }
    let mut home = RECT::default();
    unsafe { GetWindowRect(dlg, &mut home) };
    hide(dlg, &mut home);
    let (types, cur) = combo_items(parts.ty);
    let title = get_text(dlg);
    let name = text_of(parts.name);
    let folder = folder_of(dlg);
    info!("dialog takeover: {} dialog of {app} ({title:?}), {} file types, folder {:?}", if parts.save { "save" } else { "open" }, types.len(), folder);
    let t = Takeover { dlg, parts, ex, home, hidden: true, picker: 0, process: None, request: String::new(), restore_at: None, done: false, pending: None };
    let host = create_window(t, CLASS, "", 0, 0, 0, 0, 0, 0, HWND_MESSAGE);
    if host == 0 {
        restore(dlg, ex, &home);
        return;
    }
    unsafe { SetTimer(host, T_HIDE, 30, std::ptr::null()) };
    unsafe { ChangeWindowMessageFilterEx(host, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut()) };
    // the request, as the DLL writes it
    let ok_text = text_of(unsafe { GetDlgItem(dlg, 1) }).replace('&', "");
    let options = if parts.save { proto::FOS_OVERWRITEPROMPT | proto::FOS_PATHMUSTEXIST } else { proto::FOS_FILEMUSTEXIST | proto::FOS_ALLOWMULTISELECT };
    let first_ext = types.get(cur).map(|l| spec_of(l)).and_then(|s| s.split(';').next().and_then(|p| p.strip_prefix("*.")).map(|e| e.to_string())).filter(|e| !e.contains('*')).unwrap_or_default();
    let mut recs = vec![
        proto::rec(&["mode", if parts.save { "save" } else { "open" }]),
        proto::rec(&["options", &options.to_string()]),
        proto::rec(&["owner", &owner_root.to_string()]),
        proto::rec(&["proxy", &host.to_string()]),
        proto::rec(&["app", &app.to_ascii_lowercase()]),
        proto::rec(&["title", &title]),
        proto::rec(&["ok", &ok_text]),
        proto::rec(&["name", &name]),
        proto::rec(&["ext", if parts.save { &first_ext } else { "" }]),
        proto::rec(&["type", &(cur + 1).to_string()]),
    ];
    if let Some(f) = &folder {
        recs.push(proto::rec(&["folder", f]));
    }
    for l in &types {
        recs.push(vec!["filter".into(), l.clone(), spec_of(l)]);
    }
    let file = format!("{}\\rusty-take-{}-{}.txt", temp_dir(), host, unsafe { GetTickCount64() });
    if std::fs::write(&file, proto::encode(&recs)).is_err() {
        restore(dlg, ex, &home);
        unsafe { DestroyWindow(host) };
        return;
    }
    match std::process::Command::new(exe_path()).arg("--pick").arg(&file).arg(host.to_string()).spawn() {
        Ok(child) => {
            unsafe { AllowSetForegroundWindow(child.id()) };
            if let Some(t) = take_state(host) {
                t.process = Some(child);
                t.request = file;
            }
            unsafe { SetTimer(host, T_WATCH, 400, std::ptr::null()) };
        }
        Err(e) => {
            warn!("dialog takeover: could not start the picker: {e}");
            let _ = std::fs::remove_file(&file);
            restore(dlg, ex, &home);
            unsafe { DestroyWindow(host) };
        }
    }
}

/// Really transparent? Some apps' dialogs lose it while they finish appearing.
fn is_clear(dlg: HWND) -> bool {
    let (mut key, mut alpha, mut flags) = (0u32, 255u8, 0u32);
    unsafe { GetWindowLongPtrW(dlg, GWL_EXSTYLE) & WS_EX_LAYERED_ != 0 && GetLayeredWindowAttributes(dlg, &mut key, &mut alpha, &mut flags) != 0 && flags & LWA_ALPHA != 0 && alpha == 0 }
}
/// Out of sight twice, transparent and outside of the displays: either may be undone by the dialog itself. `home` keeps
/// the place it had, or gives itself later.
fn hide(dlg: HWND, home: &mut RECT) {
    unsafe {
        if !is_clear(dlg) {
            let ex = GetWindowLongPtrW(dlg, GWL_EXSTYLE);
            SetWindowLongPtrW(dlg, GWL_EXSTYLE, ex | WS_EX_LAYERED_ | WS_EX_TRANSPARENT_);
            SetLayeredWindowAttributes(dlg, 0, 0, LWA_ALPHA);
        }
        let mut r = RECT::default();
        if GetWindowRect(dlg, &mut r) != 0 && r.left > AWAY / 2 {
            *home = r;
            move_to(dlg, AWAY, AWAY);
        }
    }
}
/// (without waiting for the app)
fn move_to(dlg: HWND, x: i32, y: i32) {
    const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
    unsafe { SetWindowPos(dlg, 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
}

fn restore(dlg: HWND, ex: isize, home: &RECT) {
    move_to(dlg, home.left, home.top);
    unsafe {
        SetLayeredWindowAttributes(dlg, 0, 255, LWA_ALPHA);
        SetWindowLongPtrW(dlg, GWL_EXSTYLE, ex);
        SetForegroundWindow(dlg);
    }
}

fn take_state<'a>(host: HWND) -> Option<&'a mut Takeover> {
    let p = unsafe { GetWindowLongPtrW(host, GWLP_USERDATA) } as *mut Takeover;
    (!p.is_null()).then(|| unsafe { &mut *p })
}

/// One dialog being shown as the picker: the proxy end of the picker's messages.
struct Takeover {
    dlg: HWND,
    parts: Parts,
    ex: isize,
    /// Where the real dialog belongs, and whether it is being kept out of sight.
    home: RECT,
    hidden: bool,
    picker: HWND,
    process: Option<std::process::Child>,
    request: String,
    /// Show the real dialog again at this time if it is still open (it refused the choice).
    restore_at: Option<std::time::Instant>,
    done: bool,
    /// The choice, typed in from WM_APPLY.
    pending: Option<(Vec<String>, Option<usize>)>,
}

const WM_APPLY: u32 = WM_APP + 1;

impl Takeover {
    fn show_real(&mut self) {
        self.hidden = false;
        restore(self.dlg, self.ex, &self.home);
    }
    /// Before it closes: Windows remembers the place of the dialog for the next time.
    fn go_home(&mut self) {
        self.hidden = false;
        if is_clear(self.dlg) {
            move_to(self.dlg, self.home.left, self.home.top);
        }
    }
    /// Type the choice into the real dialog and press its OK button.
    fn apply(&mut self, paths: &[String], ty: Option<usize>) {
        let p = self.parts;
        if let Some(t) = ty {
            let cur = send_to(p.ty, CB_GETCURSEL, 0, 0).unwrap_or(0);
            if t >= 1 && t - 1 != cur {
                send_to(p.ty, CB_SETCURSEL, t - 1, 0);
                // what the combo itself tells its parent when the user picks an item
                for code in [CBN_SELENDOK, CBN_SELCHANGE, CBN_CLOSEUP] {
                    send_to(p.ty_parent, WM_COMMAND, (code << 16) | (p.ty_id & 0xFFFF), p.ty);
                }
            }
        }
        let text = if paths.len() == 1 { paths[0].clone() } else { paths.iter().map(|x| format!("\"{}\"", x)).collect::<Vec<_>>().join(" ") };
        let w = wz(&text);
        // A new file type makes the app rewrite the name a little later (Office does it from a
        // timer): wait until the name box is quiet, then set it, and press OK only once it
        // has kept our text for a while.
        let ms = |n| std::thread::sleep(std::time::Duration::from_millis(n));
        let settle = |max_ms: u64| {
            let mut last = text_of(p.name);
            let mut quiet = 0;
            let mut waited = 0;
            while quiet < 250 && waited < max_ms {
                ms(50);
                waited += 50;
                let now = text_of(p.name);
                if now == last {
                    quiet += 50;
                } else {
                    last = now;
                    quiet = 0;
                }
            }
        };
        if ty.is_some() {
            settle(1500);
        }
        // Typed in like a user would: after a type change Office ignores WM_SETTEXT (it keeps
        // the name it set itself), but not keystrokes.
        let type_in = || {
            send_to(p.name, EM_SETSEL, 0, -1);
            send_to(p.name, WM_CHAR, 8 /*backspace*/, 1);
            for u in text.encode_utf16() {
                send_to(p.name, WM_CHAR, u as usize, 1);
            }
        };
        for attempt in 0..3 {
            type_in();
            settle(800);
            if text_of(p.name) == text {
                break;
            }
            if attempt == 2 {
                send_to(p.name, WM_SETTEXT, 0, w.as_ptr() as isize);
            }
        }
        self.go_home();
        unsafe { PostMessageW(self.dlg, WM_COMMAND, 1 /*IDOK*/, GetDlgItem(self.dlg, 1)) };
        self.done = true;
        self.restore_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(1500));
    }
}

impl Wnd for Takeover {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_COPYDATA => {
                let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
                let text = if cds.lpData.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) }) };
                let recs = proto::decode(&text);
                match cds.dwData {
                    proto::READY => {
                        self.picker = proto::get(&recs, "hwnd").and_then(|v| v.parse().ok()).unwrap_or(0);
                    }
                    proto::OK => {
                        let paths: Vec<String> = proto::all(&recs, "path").iter().map(|s| s.to_string()).collect();
                        let ty = proto::get(&recs, "type").and_then(|v| v.parse().ok());
                        info!("dialog takeover: chosen {paths:?}");
                        if !paths.is_empty() && unsafe { IsWindow(self.dlg) } != 0 {
                            // typing into the dialog takes a moment: after answering the picker
                            self.done = true;
                            self.pending = Some((paths, ty));
                            unsafe { PostMessageW(hwnd, WM_APPLY, 0, 0) };
                        }
                    }
                    proto::CANCEL => {
                        if !self.done {
                            self.done = true;
                            self.go_home();
                            unsafe { PostMessageW(self.dlg, WM_COMMAND, 2 /*IDCANCEL*/, GetDlgItem(self.dlg, 2)) };
                        }
                    }
                    // the real dialog asks before replacing a file
                    proto::OVERWRITE => return Some(1),
                    _ => {}
                }
                Some(1)
            }
            WM_APPLY => {
                if let Some((paths, ty)) = self.pending.take() {
                    if unsafe { IsWindow(self.dlg) } != 0 {
                        self.apply(&paths, ty);
                    }
                }
                Some(0)
            }
            WM_TIMER if wp == T_HIDE => {
                if self.hidden && unsafe { IsWindow(self.dlg) } != 0 {
                    hide(self.dlg, &mut self.home);
                } else {
                    unsafe { KillTimer(hwnd, T_HIDE) };
                }
                Some(0)
            }
            WM_TIMER if wp == T_WATCH => {
                let alive = unsafe { IsWindow(self.dlg) } != 0;
                let running = self.process.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
                if !alive && running && self.picker != 0 && !self.done {
                    // the app closed its dialog on its own
                    self.done = true;
                    let cds = COPYDATASTRUCT { dwData: proto::CLOSE, cbData: 0, lpData: std::ptr::null_mut() };
                    send_to(self.picker, WM_COPYDATA, hwnd as usize, &cds as *const COPYDATASTRUCT as isize);
                }
                if alive && !running && !self.done {
                    // the picker failed: the user still has the real dialog
                    warn!("dialog takeover: the picker ended without an answer; showing the Windows dialog");
                    self.show_real();
                    self.done = true;
                }
                if let Some(at) = self.restore_at {
                    if std::time::Instant::now() >= at {
                        self.restore_at = None;
                        if alive {
                            // still open after OK: it has something to say (an error, a question)
                            info!("dialog takeover: the dialog stayed open after OK; showing it");
                            self.show_real();
                        } else {
                            info!("dialog takeover: the dialog closed with the choice");
                        }
                    }
                }
                if !running && self.restore_at.is_none() && (self.done || !alive) {
                    unsafe { KillTimer(hwnd, T_WATCH) };
                    unsafe { DestroyWindow(hwnd) };
                }
                Some(0)
            }
            WM_DESTROY => {
                let _ = std::fs::remove_file(&self.request);
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_labels() {
        assert_eq!(spec_of("Excel Workbook (*.xlsx)"), "*.xlsx");
        assert_eq!(spec_of("CSV UTF-8 (Comma delimited) (*.csv)"), "*.csv");
        assert_eq!(spec_of("Text files (*.txt; *.log)"), "*.txt;*.log");
        assert_eq!(spec_of("All Files"), "*.*");
    }
}
