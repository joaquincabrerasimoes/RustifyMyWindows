//! The preview pane's previews by other programs (`IPreviewHandler`: Office, PDF readers...).
//! They crash and hang, so each preview runs in a helper process of its own (`--preview-host`),
//! which is ended when it does either and always lets go of the file.
//!
//! Where the preview is drawn: Explorer makes the handler's window a child of its own. Windows
//! then joins the input queues of the two threads, and a handler that hangs takes the file manager
//! with it. An owned window of another process does the same, so an owner is no way out. Here the
//! preview is in a popup that belongs to the helper, has no owner, never takes the focus, and is
//! kept on top of the pane by a second thread of the helper (`follow`), so nothing ties it to the
//! file manager's threads. The file manager itself only posts messages: its side of the helper
//! (starting it, the pipes, the time limits, ending it) is a thread of its own (`supervise`).
//!
//! The helper takes no arguments. On its stdin come a header (`Job::header`), then commands of 17
//! bytes: 1 = place (left, top, right, bottom), 2 = show (0 or 1). The end of the input closes it.
//! On its stdout go 9 bytes: W (its window), S (shown) or F (failed, with the error).
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::cell::Cell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Posted to the parent window when `Preview::state` changed.
pub const WM_PREVIEW: u32 = WM_APP + 912;

/// A preview that isn't there after this long has failed.
const LOAD_LIMIT: Duration = Duration::from_secs(10);
/// How long the helper has to close by itself.
const CLOSE_LIMIT: Duration = Duration::from_secs(2);
/// Nothing is started for a file that is only passed by with the arrow keys.
const PAUSE: Duration = Duration::from_millis(120);

const IID_PREVIEW_HANDLER: GUID = guid(0x8895B1C6, 0xB41F, 0x4C1C, [0xA5, 0x62, 0x0D, 0x56, 0x42, 0x50, 0x83, 0x6F]);
const IID_VISUALS: GUID = guid(0x196BF9A5, 0xB346, 0x4EF0, [0xAA, 0x1E, 0x5D, 0xCD, 0xB7, 0x67, 0x68, 0xB1]);
const IID_WITH_STREAM: GUID = guid(0xB824B49D, 0x22AC, 0x4161, [0xAC, 0x8A, 0x99, 0x16, 0xE8, 0xFA, 0x3F, 0x7F]);
const IID_WITH_FILE: GUID = guid(0xB7D14566, 0x0509, 0x4CCE, [0xA7, 0x1F, 0x0A, 0x55, 0x42, 0x33, 0xBD, 0x9B]);
const IID_WITH_ITEM: GUID = guid(0x7F73BE3F, 0xFB79, 0x493C, [0xA6, 0xC7, 0x7E, 0xE1, 0x4E, 0x24, 0x58, 0x41]);
const IID_SHELL_ITEM: GUID = guid(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);

#[link(name = "ole32")]
extern "system" {
    fn CLSIDFromString(s: *const u16, out: *mut GUID) -> HRESULT;
}
#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateStreamOnFileEx(file: *const u16, mode: u32, attrs: u32, create: BOOL, template: *mut c_void, out: *mut *mut c_void) -> HRESULT;
}
type WinEventProc = unsafe extern "system" fn(hook: HANDLE, event: u32, hwnd: HWND, id_object: i32, id_child: i32, thread: u32, time: u32);
#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(min: u32, max: u32, module: HINSTANCE, f: WinEventProc, pid: u32, tid: u32, flags: u32) -> HANDLE;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(which: u32) -> HANDLE;
    fn SetStdHandle(which: u32, h: HANDLE) -> BOOL;
}

fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------------ which handler
/// The handler registered for this type of file, if it isn't one we gave up on.
fn handler(path: &str) -> Option<GUID> {
    static KNOWN: Mutex<Option<HashMap<String, Option<GUID>>>> = Mutex::new(None);
    let ext = ext_of(file_name(path));
    if ext.is_empty() {
        return None;
    }
    let found = *lk(&KNOWN).get_or_insert_with(HashMap::new).entry(ext).or_insert_with_key(|e| registered(e));
    found.filter(|c| !given_up(c))
}
fn registered(ext: &str) -> Option<GUID> {
    let of = |key: &str| {
        let s = reg_get_string(HKEY_CLASSES_ROOT, &format!("{key}\\shellex\\{{8895b1c6-b41f-4c1c-a562-0d564250836f}}"), "")?;
        let mut id = GUID::default();
        (unsafe { CLSIDFromString(wz(s.trim()).as_ptr(), &mut id) } == 0).then_some(id)
    };
    let text = |key: &str, value: &str| reg_get_string(HKEY_CLASSES_ROOT, key, value).filter(|s| !s.is_empty());
    let dot = format!(".{ext}");
    // the program the user chose for it, the one it is registered to, the type itself
    let chosen = reg_get_string(HKEY_CURRENT_USER, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{dot}\\UserChoice"), "ProgId").filter(|s| !s.is_empty());
    for prog in [chosen, text(&dot, "")].into_iter().flatten() {
        if let Some(id) = of(&prog).or_else(|| of(&text(&format!("{prog}\\CurVer"), "")?)) {
            return Some(id);
        }
    }
    of(&dot).or_else(|| of(&format!("SystemFileAssociations\\{dot}"))).or_else(|| of(&format!("SystemFileAssociations\\{}", text(&dot, "PerceivedType")?)))
}

/// Handlers that crashed or hung, and how many times.
static BAD: Mutex<Vec<(GUID, u32)>> = Mutex::new(Vec::new());
fn given_up(id: &GUID) -> bool {
    lk(&BAD).iter().any(|b| b.0 == *id && b.1 >= 2)
}
fn blame(id: &GUID) {
    let mut v = lk(&BAD);
    match v.iter_mut().find(|b| b.0 == *id) {
        Some(b) => b.1 += 1,
        None => v.push((*id, 1)),
    }
}

/// Is there a preview handler for this file? Only looks at its extension.
pub fn supported(path: &str) -> bool {
    handler(path).is_some()
}

// ------------------------------------------------------------------ this end
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Loading,
    Shown,
    Failed,
}

struct Shared {
    parent: HWND,
    state: AtomicU8,
    /// The helper's window, once there is one.
    popup: AtomicIsize,
}
impl Shared {
    fn set(&self, s: State) {
        if self.state.swap(s as u8, Ordering::SeqCst) != s as u8 {
            unsafe { PostMessageW(self.parent, WM_PREVIEW, 0, 0) };
        }
    }
}

enum Msg {
    Place(RECT),
    Show(bool),
    Close,
    // from the helper
    Said(u8, i64),
    Gone,
}

/// A file shown by its preview handler over a part of a window. Nothing here waits.
pub struct Preview {
    shared: Arc<Shared>,
    tx: Sender<Msg>,
}

struct Job {
    parent: HWND,
    path: String,
    clsid: GUID,
    rect: RECT,
    show: bool,
    back: COLORREF,
    text: COLORREF,
}

impl Preview {
    /// `rect` in client pixels of `parent`. None: there is no handler for the file.
    pub fn open(parent: HWND, path: &str, rect: &RECT) -> Option<Preview> {
        let clsid = handler(path)?;
        let t = crate::gfx::theme();
        let job = Job { parent, path: path.to_string(), clsid, rect: *rect, show: true, back: t.bg, text: t.text };
        let shared = Arc::new(Shared { parent, state: AtomicU8::new(State::Loading as u8), popup: AtomicIsize::new(0) });
        let (tx, rx) = channel();
        let (s, back) = (shared.clone(), tx.clone());
        std::thread::Builder::new().name("preview".into()).spawn(move || supervise(job, &s, &rx, back)).ok()?;
        Some(Preview { shared, tx })
    }
    pub fn place(&self, rect: &RECT) {
        let _ = self.tx.send(Msg::Place(*rect));
    }
    #[allow(dead_code)]
    pub fn show(&self, on: bool) {
        let _ = self.tx.send(Msg::Show(on));
    }
    pub fn state(&self) -> State {
        match self.shared.state.load(Ordering::SeqCst) {
            0 => State::Loading,
            1 => State::Shown,
            _ => State::Failed,
        }
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Close);
        let h = self.shared.popup.load(Ordering::SeqCst);
        if h != 0 {
            // (asks its thread to, and doesn't wait for it)
            unsafe { ShowWindowAsync(h, SW_HIDE) };
        }
    }
}

impl Job {
    fn header(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(64 + self.path.len());
        b.extend((self.parent as i64).to_le_bytes());
        b.extend(command(self.show as u8, &self.rect));
        b.extend(self.back.to_le_bytes());
        b.extend(self.text.to_le_bytes());
        b.extend(self.clsid.data1.to_le_bytes());
        b.extend(self.clsid.data2.to_le_bytes());
        b.extend(self.clsid.data3.to_le_bytes());
        b.extend(self.clsid.data4);
        b.extend((self.path.len() as u32).to_le_bytes());
        b.extend(self.path.as_bytes());
        b
    }
}
fn command(op: u8, r: &RECT) -> [u8; 17] {
    let mut b = [op; 17];
    for (i, v) in [r.left, r.top, r.right, r.bottom].into_iter().enumerate() {
        b[1 + i * 4..5 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    b
}

fn start(job: &Job, back: Sender<Msg>) -> Option<(Child, ChildStdin)> {
    let mut c = Command::new(exe_path());
    c.arg("--preview-host").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/);
    let mut child = c.spawn().ok()?;
    let (Some(mut input), Some(mut out)) = (child.stdin.take(), child.stdout.take()) else { return None };
    std::thread::spawn(move || {
        let mut b = [0u8; 9];
        while out.read_exact(&mut b).is_ok() {
            let v = i64::from_le_bytes([b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8]]);
            let _ = back.send(Msg::Said(b[0], v));
        }
        let _ = back.send(Msg::Gone);
    });
    // when this fails, it has ended: the thread above says so
    let _ = input.write_all(&job.header()).and_then(|_| input.flush());
    Some((child, input))
}

/// The life of one preview, on a thread of its own.
fn supervise(mut job: Job, shared: &Shared, rx: &Receiver<Msg>, back: Sender<Msg>) {
    let t0 = Instant::now();
    while let Some(left) = PAUSE.checked_sub(t0.elapsed()) {
        match rx.recv_timeout(left) {
            Ok(Msg::Place(r)) => job.rect = r,
            Ok(Msg::Show(on)) => job.show = on,
            Ok(_) => return,
            Err(_) => break,
        }
    }
    let name = file_name(&job.path);
    let attrs = crate::cloudfiles::attributes(&job.path);
    // reading a file that is only online would download it
    if attrs == u32::MAX || attrs & FILE_ATTRIBUTE_DIRECTORY != 0 || crate::cloudfiles::online_only(attrs) {
        return shared.set(State::Failed);
    }
    let Some((mut child, mut input)) = start(&job, back) else {
        warn!("preview: the helper doesn't start: {}", last_error());
        return shared.set(State::Failed);
    };
    let t0 = Instant::now();
    let (mut shown, mut closed, mut hung) = (false, false, None::<Instant>);
    let trouble = loop {
        let msg = rx.recv_timeout(Duration::from_millis(250));
        let popup = shared.popup.load(Ordering::SeqCst);
        match msg {
            Ok(Msg::Place(r)) => drop(input.write_all(&command(1, &r)).and_then(|_| input.flush())),
            Ok(Msg::Show(on)) => drop(input.write_all(&command(2, &RECT { left: on as i32, ..Default::default() })).and_then(|_| input.flush())),
            Ok(Msg::Close) | Err(RecvTimeoutError::Disconnected) => {
                closed = true;
                break None;
            }
            Ok(Msg::Said(b'W', h)) => shared.popup.store(h as isize, Ordering::SeqCst),
            Ok(Msg::Said(b'S', _)) => {
                shown = true;
                debug!("preview of {name} after {} ms", t0.elapsed().as_millis());
                shared.set(State::Shown);
            }
            Ok(Msg::Said(_, e)) => {
                info!("preview: the handler can't show {name} (0x{:08X})", e as u32);
                break None;
            }
            Ok(Msg::Gone) => break Some("crashed"),
            Err(RecvTimeoutError::Timeout) => {
                // Windows says so after 5 s without an answer; it gets a little more
                if popup != 0 && unsafe { IsHungAppWindow(popup) } != 0 {
                    if hung.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(5) {
                        break Some("hangs");
                    }
                } else {
                    hung = None;
                }
            }
        }
        if !shown && t0.elapsed() > LOAD_LIMIT {
            break Some(tr!("takes too long"));
        }
    };
    if let Some(what) = trouble {
        blame(&job.clsid);
        warn!("preview: the handler of {name} {what}{}", if given_up(&job.clsid) { ": it isn't used any more until the next start" } else { "" });
        let _ = child.kill();
    }
    shared.popup.store(0, Ordering::SeqCst);
    if !closed {
        shared.set(State::Failed);
    }
    // the end of its input tells it to close the file and leave
    drop(input);
    let t0 = Instant::now();
    while let Ok(None) = child.try_wait() {
        if t0.elapsed() > CLOSE_LIMIT + Duration::from_millis(500) {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ------------------------------------------------------------------ the helper
static PARENT: AtomicIsize = AtomicIsize::new(0);
static POPUP: AtomicIsize = AtomicIsize::new(0);
/// The thread that keeps the popup in its place.
static FOLLOWER: AtomicU32 = AtomicU32::new(0);
static LOADED: AtomicBool = AtomicBool::new(false);
static CLOSING: AtomicBool = AtomicBool::new(false);
/// Where it goes, in client pixels of the parent, and whether it is wanted.
static PLACE: Mutex<(RECT, bool)> = Mutex::new((RECT { left: 0, top: 0, right: 0, bottom: 0 }, false));

/// Take the standard input (-10) or output (-11) away from everything else in the process: a DLL
/// that looks at them while loading would wait for our read (as in thumbs/host.rs).
fn own(which: i32) -> Option<File> {
    unsafe {
        let h = GetStdHandle(which as u32);
        SetStdHandle(which as u32, 0);
        (h != 0 && h != -1).then(|| File::from_raw_handle(h as _))
    }
}
fn num<const N: usize>(r: &mut impl Read) -> Option<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b).ok()?;
    Some(b)
}
fn rect_of(b: &[u8; 17]) -> RECT {
    let v = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    RECT { left: v(1), top: v(5), right: v(9), bottom: v(13) }
}
/// Ends the process without running the end of other programs' DLLs, which may hang as well.
fn leave() -> ! {
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::abort()
}

fn read_job(r: &mut impl Read) -> Option<Job> {
    let parent = i64::from_le_bytes(num(r)?) as HWND;
    let c: [u8; 17] = num(r)?;
    let (back, text) = (u32::from_le_bytes(num(r)?), u32::from_le_bytes(num(r)?));
    let clsid = guid(u32::from_le_bytes(num(r)?), u16::from_le_bytes(num(r)?), u16::from_le_bytes(num(r)?), num(r)?);
    let n = u32::from_le_bytes(num(r)?);
    if n > 1 << 18 {
        return None;
    }
    let mut b = vec![0; n as usize];
    r.read_exact(&mut b).ok()?;
    Some(Job { parent, path: String::from_utf8(b).ok()?, clsid, rect: rect_of(&c), show: c[0] != 0, back, text })
}

pub fn run() {
    // a crash in here is expected and handled by the other end: no message box about it
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | 0x0002 /*SEM_NOGPFAULTERRORBOX*/ | SEM_NOOPENFILEERRORBOX) };
    let (Some(mut input), Some(mut out)) = (own(-10), own(-11)) else { return };
    let Some(job) = read_job(&mut input) else { return };
    let mut say = move |what: u8, v: i64| {
        let mut b = [what; 9];
        b[1..].copy_from_slice(&v.to_le_bytes());
        let _ = out.write_all(&b);
    };
    com_init();
    PARENT.store(job.parent, Ordering::SeqCst);
    *lk(&PLACE) = (job.rect, job.show);
    register_class::<Popup>("RE_PreviewHost", 0, IDC_ARROW);
    let (w, h) = ((job.rect.right - job.rect.left).max(1), (job.rect.bottom - job.rect.top).max(1));
    let popup = create_window(Popup { back: job.back }, "RE_PreviewHost", "", WS_POPUP | WS_CLIPCHILDREN, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, 0, 0, w, h, 0);
    if popup == 0 {
        say(b'F', 0);
        return;
    }
    POPUP.store(popup, Ordering::SeqCst);
    say(b'W', popup as i64);
    std::thread::spawn(follow);
    let main = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        while let Some(b) = num::<17>(&mut input) {
            {
                let mut p = lk(&PLACE);
                if b[0] == 1 {
                    p.0 = rect_of(&b);
                } else {
                    p.1 = rect_of(&b).left != 0;
                }
            }
            wake();
        }
        // closed, or the file manager is gone
        CLOSING.store(true, Ordering::SeqCst);
        unsafe {
            ShowWindowAsync(popup, SW_HIDE);
            PostThreadMessageW(main, WM_QUIT, 0, 0);
        }
        std::thread::sleep(CLOSE_LIMIT);
        leave();
    });

    BUSY.with(|b| b.set(true));
    let loaded = unsafe { load(&job, popup) };
    BUSY.with(|b| b.set(false));
    match loaded {
        Ok(()) if !CLOSING.load(Ordering::SeqCst) => {
            // it may have been placed anew in the meantime
            set_rect(popup);
            LOADED.store(true, Ordering::SeqCst);
            say(b'S', 0);
            wake();
            message_loop();
        }
        Ok(()) => {}
        Err(e) => say(b'F', e as i64),
    }
    // lets go of the file; the thread above ends it all if this hangs
    BUSY.with(|b| b.set(true));
    let h = HANDLER.with(|h| h.replace(std::ptr::null_mut()));
    if !h.is_null() {
        let h = Com(h);
        unsafe {
            let unload: unsafe extern "system" fn(*mut c_void) -> HRESULT = h.f(6);
            unload(h.0);
        }
    }
    unsafe {
        DestroyWindow(popup);
        OleUninitialize();
    }
    leave();
}

thread_local! {
    /// The handler, held here once it has been created.
    static HANDLER: Cell<*mut c_void> = const { Cell::new(std::ptr::null_mut()) };
    /// A call to it is under way: messages that arrive meanwhile must not make another.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

/// Create the handler, give it the file and have it draw into the window.
unsafe fn load(job: &Job, popup: HWND) -> Result<(), HRESULT> {
    let mut p = std::ptr::null_mut();
    // in the process Windows has for them, or whichever the handler asks for; else in here
    let mut hr = CoCreateInstance(&job.clsid, std::ptr::null_mut(), 4 /*CLSCTX_LOCAL_SERVER*/, &IID_PREVIEW_HANDLER, &mut p);
    if hr < 0 || p.is_null() {
        p = std::ptr::null_mut();
        hr = CoCreateInstance(&job.clsid, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_PREVIEW_HANDLER, &mut p);
    }
    if hr < 0 || p.is_null() {
        return Err(hr);
    }
    HANDLER.with(|h| h.set(p));
    give_file(p, &job.path)?;
    let me = Com(p);
    if let Some(v) = me.query(&IID_VISUALS) {
        let color: unsafe extern "system" fn(*mut c_void, COLORREF) -> HRESULT = v.f(3);
        color(v.0, job.back);
        let color: unsafe extern "system" fn(*mut c_void, COLORREF) -> HRESULT = v.f(5);
        color(v.0, job.text);
    }
    // (HANDLER keeps the reference)
    std::mem::forget(me);
    let set_window: unsafe extern "system" fn(*mut c_void, HWND, *const RECT) -> HRESULT = vfn(p, 3);
    let hr = set_window(p, popup, &client_rect(popup));
    if hr < 0 {
        return Err(hr);
    }
    let show: unsafe extern "system" fn(*mut c_void) -> HRESULT = vfn(p, 5);
    match show(p) {
        hr if hr < 0 => Err(hr),
        _ => Ok(()),
    }
}

/// Handlers take a stream, a path or a shell item; to read, and others may write and delete.
unsafe fn give_file(handler: *mut c_void, path: &str) -> Result<(), HRESULT> {
    type Init = unsafe extern "system" fn(*mut c_void, *const c_void, u32) -> HRESULT;
    let query = |iid: &GUID| {
        let me = Com(handler);
        let r = me.query(iid);
        std::mem::forget(me);
        r
    };
    let mut last = 0x8000_4002u32 as i32; // E_NOINTERFACE
    if let Some(i) = query(&IID_WITH_STREAM) {
        let mut s = std::ptr::null_mut();
        last = SHCreateStreamOnFileEx(long_path(path).as_ptr(), 0x40 /*STGM_READ | STGM_SHARE_DENY_NONE*/, 0, 0, std::ptr::null_mut(), &mut s);
        if last >= 0 && !s.is_null() {
            let s = Com(s);
            last = i.f::<Init>(3)(i.0, s.0, 0);
            if last >= 0 {
                return Ok(());
            }
        }
    }
    if let Some(i) = query(&IID_WITH_FILE) {
        last = i.f::<Init>(3)(i.0, if needs_exact(path) { long_path(path) } else { wz(path) }.as_ptr() as *const c_void, 0);
        if last >= 0 {
            return Ok(());
        }
    }
    // (the shell has no items for names like `nul`)
    if let Some(i) = query(&IID_WITH_ITEM).filter(|_| !needs_exact(path)) {
        let mut s = std::ptr::null_mut();
        last = SHCreateItemFromParsingName(wz(path).as_ptr(), std::ptr::null_mut(), &IID_SHELL_ITEM, &mut s);
        if last >= 0 && !s.is_null() {
            let s = Com(s);
            last = i.f::<Init>(3)(i.0, s.0, 0);
            if last >= 0 {
                return Ok(());
            }
        }
    }
    Err(last)
}

/// Tell the handler the size of the window.
fn set_rect(popup: HWND) {
    let h = HANDLER.with(|h| h.get());
    if h.is_null() || BUSY.with(|b| b.replace(true)) {
        return;
    }
    unsafe {
        let set: unsafe extern "system" fn(*mut c_void, *const RECT) -> HRESULT = vfn(h, 4);
        set(h, &client_rect(popup));
    }
    BUSY.with(|b| b.set(false));
}

struct Popup {
    back: COLORREF,
}
const T_SIZE: usize = 1;
impl Wnd for Popup {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_ERASEBKGND => {
                crate::gfx::fill(wp as HDC, &client_rect(hwnd), self.back);
                Some(1)
            }
            // a click scrolls and selects, the file manager stays the active window
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            // from a timer: the calls to the handler let other messages in
            WM_SIZE => {
                unsafe { SetTimer(hwnd, T_SIZE, 10, std::ptr::null()) };
                Some(0)
            }
            WM_TIMER if wp == T_SIZE => {
                if !BUSY.with(|b| b.get()) {
                    unsafe { KillTimer(hwnd, T_SIZE) };
                    set_rect(hwnd);
                }
                Some(0)
            }
            // the size always comes from the pane
            WM_DPICHANGED => Some(0),
            WM_CLOSE => Some(0),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ following the pane
fn wake() {
    let t = FOLLOWER.load(Ordering::SeqCst);
    if t != 0 {
        unsafe { PostThreadMessageW(t, WM_NULL, 0, 0) };
    }
}

fn follow() {
    unsafe {
        // Events of the file manager's process: a window comes to the front; is minimized or
        // restored; is shown, hidden or reordered; moves; goes to another desktop. The timer
        // finds whatever they miss.
        let mut pid = 0u32;
        GetWindowThreadProcessId(PARENT.load(Ordering::SeqCst), &mut pid);
        for (from, to) in [(0x0003, 0x0003), (0x0016, 0x0017), (0x8002, 0x8004), (0x800B, 0x800B), (0x8017, 0x8018)] {
            SetWinEventHook(from, to, 0, on_event, pid, 0, 0 /*WINEVENT_OUTOFCONTEXT*/);
        }
        SetTimer(0, 0, 200, std::ptr::null());
        FOLLOWER.store(GetCurrentThreadId(), Ordering::SeqCst);
        sync();
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, 0, 0, 0) > 0 {
            sync();
        }
    }
}
unsafe extern "system" fn on_event(_hook: HANDLE, _event: u32, hwnd: HWND, object: i32, _child: i32, _thread: u32, _time: u32) {
    let parent = PARENT.load(Ordering::SeqCst);
    if object == 0 && (hwnd == parent || hwnd == GetAncestor(parent, GA_ROOT)) {
        sync();
    }
}

/// Put the popup over the pane, right above the file manager's window and below whatever covers
/// it. Everything is asked of the popup's thread, which may be busy, without waiting for it.
fn sync() {
    const ASYNC: u32 = SWP_NOACTIVATE | SWP_NOOWNERZORDER | 0x4000 /*SWP_ASYNCWINDOWPOS*/;
    let (popup, parent) = (POPUP.load(Ordering::SeqCst), PARENT.load(Ordering::SeqCst));
    if CLOSING.load(Ordering::SeqCst) {
        return;
    }
    unsafe {
        if IsWindow(parent) == 0 {
            ShowWindowAsync(popup, SW_HIDE);
            return;
        }
        let root = GetAncestor(parent, GA_ROOT);
        let (r, wanted) = *lk(&PLACE);
        let c = client_rect(parent);
        let (l, t) = (r.left.max(0), r.top.max(0));
        let (w, h) = (r.right.min(c.right) - l, r.bottom.min(c.bottom) - t);
        let is_shown = IsWindowVisible(popup) != 0;
        let mut cloaked = 0u32; // on another desktop
        DwmGetWindowAttribute(root, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
        let there = w > 0 && h > 0 && IsWindowVisible(parent) != 0 && IsIconic(root) == 0 && cloaked == 0;
        if !there || !wanted {
            if is_shown {
                ShowWindowAsync(popup, SW_HIDE);
            }
            return;
        }
        let mut p = POINT { x: l, y: t };
        ClientToScreen(parent, &mut p);
        let show = LOADED.load(Ordering::SeqCst);
        let above = GetWindow(root, 3 /*GW_HWNDPREV*/);
        let to = RECT { left: p.x, top: p.y, right: p.x + w, bottom: p.y + h };
        let in_place = window_rect(popup) == to;
        if in_place && is_shown == show && (!show || above == popup) {
            return;
        }
        let mut flags = ASYNC | if show { SWP_SHOWWINDOW } else { 0 };
        let mut after = above;
        let topmost = |h: HWND| h != 0 && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
        if !show || above == popup {
            flags |= SWP_NOZORDER;
        } else if topmost(root) {
            if above == 0 {
                after = HWND_TOPMOST;
            }
        } else if above == 0 || topmost(above) {
            // The first of the normal windows. HWND_TOP isn't for a process in the background, and
            // behind a topmost window it would become one: up there and down again it is.
            SetWindowPos(popup, HWND_TOPMOST, 0, 0, 0, 0, ASYNC | SWP_NOMOVE | SWP_NOSIZE);
            after = HWND_NOTOPMOST;
        }
        SetWindowPos(popup, after, to.left, to.top, w, h, flags);
    }
}
