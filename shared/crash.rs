//! What is written when an app of ours ends in a way it shouldn't, all in the app's data folder:
//! * `crash.log`: panics (message and stack), and native crashes, which no panic hook sees: an access violation or a
//!   stack overflow in Windows, in a driver or in our own unsafe code. Those have the module and offset, the stack
//!   and a minidump beside the log.
//! * `last-run.log` (only for an app that calls `begin`): how far this run got, a line for each step. Some ends can't
//!   be seen from inside (heap corruption, abort, being ended by another program): the next start finds a run
//!   that never closed and copies its steps to `crash.log`. Without this file the app didn't even reach `main`.
//!
//! No names of processes, files or windows go in here. Source included; shared/gui.rs includes it for the small apps.
#![allow(dead_code, non_snake_case, clashing_extern_declarations)]

use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

#[repr(C)]
struct Record {
    code: u32,
    flags: u32,
    next: *mut Record,
    address: *mut c_void,
    n: u32,
    info: [usize; 15],
}
/// A CONTEXT of x64, 1232 bytes.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Context([u64; 154]);
const RSP: usize = 0x98 / 8;
const RIP: usize = 0xF8 / 8;
#[repr(C)]
struct Pointers {
    record: *mut Record,
    context: *mut Context,
}
#[repr(C, packed(4))]
struct DumpInfo {
    thread: u32,
    pointers: *mut Pointers,
    client: i32,
}
type Filter = unsafe extern "system" fn(*mut Pointers) -> i32;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn SetUnhandledExceptionFilter(f: Option<Filter>) -> *mut c_void;
    fn GetModuleHandleExW(flags: u32, at: *const c_void, out: *mut isize) -> i32;
    fn GetModuleFileNameW(m: isize, buf: *mut u16, n: u32) -> u32;
    fn GetCurrentProcess() -> isize;
    fn GetCurrentThreadId() -> u32;
    fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *mut c_void, disp: u32, flags: u32, tmpl: isize) -> isize;
    fn WriteFile(h: isize, p: *const u8, n: u32, done: *mut u32, o: *mut c_void) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn CreateThread(sa: *mut c_void, stack: usize, f: unsafe extern "system" fn(*mut c_void) -> u32, p: *mut c_void, flags: u32, id: *mut u32) -> isize;
    fn WaitForSingleObject(h: isize, ms: u32) -> u32;
    fn Sleep(ms: u32);
    fn GetLocalTime(t: *mut [u16; 8]);
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> isize;
    fn GetProcAddress(m: isize, name: *const u8) -> *const c_void;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn QueryFullProcessImageNameW(h: isize, flags: u32, buf: *mut u16, n: *mut u32) -> i32;
    #[cfg(target_arch = "x86_64")]
    fn RtlLookupFunctionEntry(pc: u64, base: *mut u64, history: *mut c_void) -> *mut c_void;
    #[cfg(target_arch = "x86_64")]
    fn RtlVirtualUnwind(kind: u32, base: u64, pc: u64, f: *mut c_void, ctx: *mut Context, data: *mut *mut c_void, frame: *mut u64, ptrs: *mut c_void) -> *mut c_void;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetNtVersionNumbers(major: *mut u32, minor: *mut u32, build: *mut u32);
}

struct App {
    dir: PathBuf,
    name: &'static str,
    version: &'static str,
    /// `crash.log` for CreateFileW: made ahead, as the memory may be broken when it is needed.
    log: Vec<u16>,
}
static APP: OnceLock<App> = OnceLock::new();
static CRASHED: AtomicBool = AtomicBool::new(false);
static AT: AtomicUsize = AtomicUsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
/// `last-run.log` while it is open, and the steps in it.
static RUN: Mutex<Option<(std::fs::File, Vec<&'static str>)>> = Mutex::new(None);

const KEEP_DUMPS: usize = 3;
const MAX_LOG: u64 = 1 << 20;
const CLOSED: &str = "Closed: ";

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain([0]).collect()
}
fn now() -> [u16; 8] {
    let mut t = [0u16; 8];
    unsafe { GetLocalTime(&mut t) };
    t
}
/// Text without asking for memory.
struct Line([u8; 600], usize);
impl std::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let n = s.len().min(self.0.len() - self.1);
        self.0[self.1..self.1 + n].copy_from_slice(&s.as_bytes()[..n]);
        self.1 += n;
        Ok(())
    }
}
fn stamp(o: &mut dyn std::fmt::Write) {
    let t = now();
    let _ = write!(o, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t[0], t[1], t[3], t[4], t[5], t[6]);
}
fn append(text: &str) {
    if let Some(a) = APP.get() {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(a.dir.join("crash.log")) {
            let _ = f.write_all(text.as_bytes());
        }
    }
}
fn windows() -> String {
    let (mut a, mut b, mut c) = (0, 0, 0);
    unsafe { RtlGetNtVersionNumbers(&mut a, &mut b, &mut c) };
    format!("Windows {a}.{b} build {}", c & 0xFFFF)
}

/// From here on, panics and native crashes are written to `dir`\crash.log.
pub fn install(dir: PathBuf, name: &'static str, version: &'static str) {
    let _ = std::fs::create_dir_all(&dir);
    let log = dir.join("crash.log");
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > MAX_LOG) {
        let _ = std::fs::rename(&log, dir.join("crash.old.log"));
    }
    let log = wide(log.as_os_str());
    let _ = APP.set(App { dir, name, version, log });
    std::panic::set_hook(Box::new(|info| {
        let Some(a) = APP.get() else { return };
        let mut s = String::from("\r\n");
        stamp(&mut s);
        let thread = std::thread::current();
        let _ = write!(s, " {} {} panicked in thread {}: {info}\r\n{}\r\n{}\r\n", a.name, a.version, thread.name().unwrap_or("?"), windows(), std::backtrace::Backtrace::force_capture());
        append(&s);
        end("a panic, written to crash.log");
    }));
    arm();
}
/// Again after a DLL that isn't ours was loaded: some put their own handler in the place of this one.
pub fn arm() {
    if APP.get().is_some() {
        unsafe { SetUnhandledExceptionFilter(Some(on_crash)) };
    }
}

/// "nvml.dll+0x1a2b" for an address.
fn place(o: &mut dyn std::fmt::Write, at: u64) {
    let mut m = 0isize;
    let mut buf = [0u16; 300];
    // of the address, without holding on to the module
    let known = unsafe { GetModuleHandleExW(4 | 2, at as *const c_void, &mut m) != 0 };
    let n = if known { (unsafe { GetModuleFileNameW(m, buf.as_mut_ptr(), 300) }) as usize } else { 0 };
    let from = buf[..n].iter().rposition(|&c| c == b'\\' as u16).map_or(0, |i| i + 1);
    for c in char::decode_utf16(buf[from..n].iter().copied()) {
        let _ = o.write_char(c.unwrap_or('?'));
    }
    let _ = write!(o, "{}0x{:X}", if n > 0 { "+" } else { "" }, at.wrapping_sub(m as u64));
}
fn what(code: u32) -> &'static str {
    match code {
        0xC000_0005 => "access violation",
        0xC000_0006 => "a page could not be read from the disk",
        0xC000_001D => "illegal instruction",
        0xC000_0094 => "division by zero",
        0xC000_00FD => "stack overflow",
        0xC000_0374 => "heap corruption",
        0xC000_0409 => "fail fast",
        0xC06D_007E => "a DLL is missing",
        0xC06D_007F => "a function is missing in a DLL",
        0xE06D_7363 => "C++ exception",
        0x8000_0003 => "breakpoint",
        _ => "exception",
    }
}

unsafe extern "system" fn on_crash(ep: *mut Pointers) -> i32 {
    if CRASHED.swap(true, Ordering::SeqCst) {
        // another thread is writing: the process ends when it is done
        Sleep(12_000);
        return 0;
    }
    let (Some(a), false) = (APP.get(), ep.is_null()) else { return 0 };
    // The essential first, with next to nothing: the stack may be full and the heap locked or broken.
    let r = &*(*ep).record;
    let mut l = Line([0; 600], 0);
    let _ = l.write_str("\r\n");
    stamp(&mut l);
    let _ = write!(l, " {} {} crashed: {} 0x{:08X} at ", a.name, a.version, what(r.code), r.code);
    place(&mut l, r.address as u64);
    if r.code == 0xC000_0005 && r.n >= 2 {
        let _ = write!(l, " ({} 0x{:X})", ["reading", "writing"].get(r.info[0]).unwrap_or(&"executing"), r.info[1]);
    }
    let _ = write!(l, ", thread {}\r\n", GetCurrentThreadId());
    // FILE_APPEND_DATA, shared, OPEN_ALWAYS
    let f = CreateFileW(a.log.as_ptr(), 4, 7, null_mut(), 4, 0x80, 0);
    if f != -1 {
        let mut done = 0;
        WriteFile(f, l.0.as_ptr().cast(), l.1 as u32, &mut done, null_mut());
        CloseHandle(f);
    }
    // The rest in a thread with a stack of its own, which may hang without keeping the app from ending.
    AT.store(ep as usize, Ordering::SeqCst);
    THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
    let t = CreateThread(null_mut(), 1 << 20, details, null_mut(), 0, null_mut());
    if t != 0 {
        WaitForSingleObject(t, 8_000);
    }
    0 // to Windows, which writes it in its event log
}

unsafe extern "system" fn details(_: *mut c_void) -> u32 {
    let ep = AT.load(Ordering::SeqCst) as *mut Pointers;
    end("a crash, written to crash.log");
    let mut s = format!("{}\r\n", windows());
    if !(*ep).context.is_null() {
        for (i, pc) in walk(*(*ep).context).into_iter().enumerate() {
            let _ = write!(s, "  #{i:02} ");
            place(&mut s, pc);
            s.push_str("\r\n");
        }
    }
    append(&s);
    match dump(ep) {
        Some(f) => append(&format!("Minidump: {f} (it can hold pieces of what was in memory: send it only to somebody you trust)\r\n")),
        None => append("No minidump could be written\r\n"),
    }
    0
}

#[cfg(target_arch = "x86_64")]
unsafe fn walk(mut c: Context) -> Vec<u64> {
    let mut out = Vec::new();
    while out.len() < 64 && c.0[RIP] != 0 {
        let pc = c.0[RIP];
        out.push(pc);
        let mut base = 0u64;
        let f = RtlLookupFunctionEntry(pc, &mut base, null_mut());
        if f.is_null() {
            // no unwind data: a leaf function, whose return address is on top; only believed for the first
            if out.len() > 1 || c.0[RSP] == 0 {
                break;
            }
            c.0[RIP] = *(c.0[RSP] as *const u64);
            c.0[RSP] += 8;
        } else {
            let (mut data, mut frame) = (null_mut(), 0u64);
            RtlVirtualUnwind(0, base, pc, f, &mut c, &mut data, &mut frame, null_mut());
        }
    }
    out
}
#[cfg(not(target_arch = "x86_64"))]
unsafe fn walk(_: Context) -> Vec<u64> {
    Vec::new()
}

unsafe fn dump(ep: *mut Pointers) -> Option<String> {
    type Write = unsafe extern "system" fn(isize, u32, isize, u32, *const DumpInfo, *const c_void, *const c_void) -> i32;
    let a = APP.get()?;
    // from System32, and only now: it is needed for nothing else
    let m = LoadLibraryExW(wide("dbghelp.dll".as_ref()).as_ptr(), 0, 0x800);
    if m == 0 {
        return None;
    }
    let p = GetProcAddress(m, b"MiniDumpWriteDump\0".as_ptr());
    if p.is_null() {
        return None;
    }
    let write: Write = std::mem::transmute(p);
    let is_dump = |n: &str| n.starts_with("crash-") && n.ends_with(".dmp");
    let mut old: Vec<PathBuf> = std::fs::read_dir(&a.dir).ok()?.flatten().filter(|e| is_dump(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    old.sort();
    for f in old.iter().take((old.len() + 1).saturating_sub(KEEP_DUMPS)) {
        let _ = std::fs::remove_file(f);
    }
    let t = now();
    let path = a.dir.join(format!("crash-{:04}{:02}{:02}-{:02}{:02}{:02}.dmp", t[0], t[1], t[3], t[4], t[5], t[6]));
    // GENERIC_WRITE, CREATE_ALWAYS
    let f = CreateFileW(wide(path.as_os_str()).as_ptr(), 0x4000_0000, 0, null_mut(), 2, 0x80, 0);
    if f == -1 {
        return None;
    }
    let info = DumpInfo { thread: THREAD.load(Ordering::SeqCst), pointers: ep, client: 0 };
    // with the times of the threads, what the stacks point to and the modules unloaded before
    let ok = write(GetCurrentProcess(), std::process::id(), f, 0x1000 | 0x40 | 0x20, &info, null(), null());
    CloseHandle(f);
    if ok == 0 {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(path.display().to_string())
}

// ---- how far a run got ----

/// Starts `last-run.log`, after telling about the run before if it never closed. For an app that runs once at a time.
pub fn begin() {
    let Some(a) = APP.get() else { return };
    let file = a.dir.join("last-run.log");
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let pid = old.lines().next().and_then(|l| l.rsplit("process ").next()).and_then(|p| p.trim().parse().ok());
    if let Some(pid) = pid {
        if !old.lines().any(|l| l.contains(CLOSED)) && !still_running(pid) {
            let mut s = String::from("\r\n");
            stamp(&mut s);
            let _ = write!(s, " The run before this one ended without closing: a crash that could not be caught, or something ended it. How far it got:\r\n{old}");
            append(&s);
        }
    }
    let Ok(mut f) = OpenOptions::new().create(true).write(true).truncate(true).open(&file) else { return };
    let mut s = String::new();
    stamp(&mut s);
    let _ = write!(s, " {} {}, {}, process {}\r\n", a.name, a.version, windows(), std::process::id());
    let _ = f.write_all(s.as_bytes());
    *RUN.lock().unwrap_or_else(|e| e.into_inner()) = Some((f, Vec::new()));
}
/// The process of the run before is one of ours that hasn't ended.
fn still_running(pid: u32) -> bool {
    unsafe {
        let h = OpenProcess(0x1000 /*PROCESS_QUERY_LIMITED_INFORMATION*/, 0, pid);
        if h == 0 {
            return false;
        }
        let mut buf = [0u16; 1024];
        let mut n = 1024;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        let name = |p: &std::path::Path| p.file_name().map(|n| n.to_ascii_lowercase());
        ok && std::env::current_exe().is_ok_and(|e| name(&e) == name(String::from_utf16_lossy(&buf[..n as usize]).as_ref()))
    }
}
/// What is about to be done, written before doing it. Each one is written the first time only.
pub fn step(what: &'static str) {
    let mut run = RUN.lock().unwrap_or_else(|e| e.into_inner());
    let Some((f, seen)) = run.as_mut() else { return };
    if !seen.contains(&what) {
        seen.push(what);
        let mut s = String::new();
        stamp(&mut s);
        let _ = write!(s, " [{}] {what}\r\n", std::thread::current().name().unwrap_or("?"));
        let _ = f.write_all(s.as_bytes());
    }
}
/// The run ends, and why.
pub fn end(why: &str) {
    // (a crash may have come while the lock was held)
    let Ok(mut run) = RUN.try_lock() else { return };
    if let Some((mut f, _)) = run.take() {
        let mut s = String::new();
        stamp(&mut s);
        let _ = write!(s, " {CLOSED}{why}\r\n");
        let _ = f.write_all(s.as_bytes());
    }
}
