//! Diagnostic log, written so a log file from another machine is enough to find a problem.
//!
//! * One file per process in `%LOCALAPPDATA%\RustyExplorer\logs`, named
//!   `<date>_<time>_<role>_<pid>.log`, starting with a header (version and commit, Windows build,
//!   monitors and DPI, locale, relevant settings). Old files are pruned.
//! * `error!` / `warn!` / `info!` / `debug!` / `trace!` add a line with time, level, thread and
//!   module. The level comes from Settings > Diagnostics (default: detailed) or `RE_LOG`.
//! * Panics: message, location, thread and a symbolized backtrace.
//! * Native crashes (access violations in FFI code...): exception, faulting module+offset, the
//!   stack, and a minidump next to the log.
//! * Hangs: every window procedure call is tracked per thread. A watchdog thread notices a UI
//!   thread that has stopped answering, then logs what message it is stuck in, the stacks of all
//!   threads (the stuck one first), and writes a minidump. Slow messages are logged too.
//!
//! Stacks are symbolized with dbghelp from `rusty_explorer.pdb` next to the exe (the installer
//! copies it there); without it they still show module+offset.
#![allow(clippy::upper_case_acronyms, non_snake_case, non_camel_case_types)]

use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

// ------------------------------------------------------------------ levels and macros

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
    Trace = 4,
}

impl Level {
    fn tag(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN ",
            Level::Info => "INFO ",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        }
    }
    #[cfg(test)]
    pub fn from_u8(v: u8) -> Level {
        match v {
            0 => Level::Error,
            1 => Level::Warn,
            2 => Level::Info,
            3 => Level::Debug,
            _ => Level::Trace,
        }
    }
    fn parse(s: &str) -> Option<Level> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "error" | "0" => Level::Error,
            "warn" | "warning" | "1" => Level::Warn,
            "info" | "2" => Level::Info,
            "debug" | "3" => Level::Debug,
            "trace" | "all" | "4" => Level::Trace,
            _ => return None,
        })
    }
}

/// Names for Settings, index = level.
pub const LEVEL_NAMES: [&str; 5] = ["Errors only", "Warnings", "Normal", "Detailed", "Everything"];

#[macro_export]
macro_rules! error {
    ($($t:tt)*) => { $crate::logging::write($crate::logging::Level::Error, module_path!(), format_args!($($t)*)) };
}
#[macro_export]
macro_rules! warn {
    ($($t:tt)*) => { $crate::logging::write($crate::logging::Level::Warn, module_path!(), format_args!($($t)*)) };
}
#[macro_export]
macro_rules! info {
    ($($t:tt)*) => { $crate::logging::write($crate::logging::Level::Info, module_path!(), format_args!($($t)*)) };
}
#[macro_export]
macro_rules! debug {
    ($($t:tt)*) => { if $crate::logging::enabled($crate::logging::Level::Debug) { $crate::logging::write($crate::logging::Level::Debug, module_path!(), format_args!($($t)*)) } };
}
#[macro_export]
macro_rules! trace {
    ($($t:tt)*) => { if $crate::logging::enabled($crate::logging::Level::Trace) { $crate::logging::write($crate::logging::Level::Trace, module_path!(), format_args!($($t)*)) } };
}

static LEVEL: AtomicU8 = AtomicU8::new(Level::Debug as u8);
/// RE_LOG was set: it wins over the setting.
static LEVEL_FROM_ENV: AtomicBool = AtomicBool::new(false);
static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);
static PATH: OnceLock<String> = OnceLock::new();
static WRITTEN: AtomicU64 = AtomicU64::new(0);
/// Past this a file only takes warnings and errors.
const MAX_BYTES: u64 = 64 << 20;
const KEEP_LOGS: usize = 30;
const KEEP_DUMPS: usize = 5;

pub fn enabled(l: Level) -> bool {
    (l as u8) <= LEVEL.load(Ordering::Relaxed)
}

/// From Settings (ignored when RE_LOG is set).
pub fn set_level(v: u8) {
    if !LEVEL_FROM_ENV.load(Ordering::Relaxed) {
        let old = LEVEL.swap(v.min(4), Ordering::Relaxed);
        if old != v.min(4) && PATH.get().is_some() {
            write(Level::Info, "logging", format_args!("log level: {}", LEVEL_NAMES[v.min(4) as usize]));
        }
    }
}

pub fn dir() -> String {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| temp_dir());
    format!("{}\\RustyExplorer\\logs", base.trim_end_matches('\\'))
}

/// This process's log file, once `init` ran.
#[allow(dead_code)]
pub fn path() -> Option<&'static str> {
    PATH.get().map(|s| s.as_str())
}

fn timestamp() -> String {
    let mut t: SYSTEMTIME = zeroed();
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

thread_local! {
    static THREAD_LABEL: String = {
        let id = unsafe { GetCurrentThreadId() };
        match std::thread::current().name() {
            Some(n) => format!("{n}:{id}"),
            None => format!("t{id}"),
        }
    };
}

fn thread_label() -> String {
    THREAD_LABEL.try_with(|s| s.clone()).unwrap_or_else(|_| format!("t{}", unsafe { GetCurrentThreadId() }))
}

pub fn write(level: Level, module: &str, args: fmt::Arguments) {
    if !enabled(level) {
        return;
    }
    if level > Level::Warn && WRITTEN.load(Ordering::Relaxed) > MAX_BYTES {
        return;
    }
    let module = module.strip_prefix("rusty_explorer::").unwrap_or(module);
    let module = if module == "rusty_explorer" { "main" } else { module };
    let line = format!("{} {} [{}] {}: {}\r\n", timestamp(), level.tag(), thread_label(), module, args);
    write_raw(&line, false);
}

/// Append text. `urgent`: from a crash or hang report, where waiting forever on the lock (held
/// by a thread that will never run again) must not happen.
fn write_raw(s: &str, urgent: bool) {
    #[cfg(test)]
    {
        let _ = urgent;
        eprint!("{s}");
    }
    #[cfg(not(test))]
    {
        use std::io::Write;
        let mut guard = None;
        if urgent {
            for _ in 0..200 {
                if let Ok(g) = FILE.try_lock() {
                    guard = Some(g);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        } else {
            guard = Some(FILE.lock().unwrap_or_else(|e| e.into_inner()));
        }
        if let Some(mut g) = guard {
            if let Some(f) = g.as_mut() {
                if f.write_all(s.as_bytes()).is_ok() {
                    WRITTEN.fetch_add(s.len() as u64, Ordering::Relaxed);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ setup

/// Open this process's log and install the panic hook, the crash handler and (for processes
/// with windows) the hang watchdog. `role`: shell, files, settings, snip, tool...
pub fn init(role: &str, args: &[String]) {
    if let Ok(v) = std::env::var("RE_LOG") {
        if let Some(l) = Level::parse(&v) {
            LEVEL.store(l as u8, Ordering::Relaxed);
            LEVEL_FROM_ENV.store(true, Ordering::Relaxed);
        }
    }
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    prune(&dir);
    let mut t: SYSTEMTIME = zeroed();
    unsafe { GetLocalTime(&mut t) };
    let pid = unsafe { GetCurrentProcessId() };
    let path = format!("{dir}\\{:04}-{:02}-{:02}_{:02}-{:02}-{:02}_{role}_{pid}.log", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
        let _ = PATH.set(path);
    }
    write_raw(&header(role, args), false);
    install_panic_hook();
    unsafe { SetUnhandledExceptionFilter(Some(on_crash)) };
}

/// Header with everything needed to read the rest of a log from an unknown machine.
fn header(role: &str, args: &[String]) -> String {
    let mut h = String::new();
    let line = |h: &mut String, s: String| {
        h.push_str(&s);
        h.push_str("\r\n");
    };
    line(&mut h, format!("==================== Rusty Explorer {} ({}) ====================", env!("CARGO_PKG_VERSION"), build_id()));
    line(&mut h, format!("Started:   {}", timestamp()));
    line(&mut h, format!("Role:      {role}"));
    line(&mut h, format!("Args:      {}", if args.is_empty() { "(none)".to_string() } else { args.iter().map(|a| if a.starts_with("--") { a.as_str() } else { "(..)" }).collect::<Vec<_>>().join(" ") }));
    line(&mut h, format!("Exe:       {}", exe_path()));
    line(&mut h, format!("PID:       {}   elevated: {}", unsafe { GetCurrentProcessId() }, yes_no(elevated())));
    line(&mut h, format!("Windows:   {}", windows_version()));
    line(&mut h, format!("Locale:    {}", locale()));
    let pdb = std::path::Path::new(&exe_path()).with_file_name("rusty_explorer.pdb");
    line(&mut h, format!("Symbols:   {}", if pdb.exists() { "rusty_explorer.pdb found next to the exe" } else { "no rusty_explorer.pdb next to the exe (stacks show offsets only)" }));
    let explorer = crate::shell::explorer_running();
    line(&mut h, format!("explorer.exe running: {}", yes_no(explorer)));
    let mons = crate::taskbar::monitors();
    let primary = crate::taskbar::primary_monitor();
    line(&mut h, format!("Monitors:  {}", mons.len()));
    for (i, m) in mons.iter().enumerate() {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        unsafe { GetMonitorInfoW(*m, &mut mi) };
        let (r, w) = (mi.rcMonitor, mi.rcWork);
        let dpi = crate::taskbar::monitor_dpi(*m);
        line(
            &mut h,
            format!(
                "  #{} {}{},{} {}x{}  work {},{} {}x{}  dpi {} ({}%)",
                i + 1,
                if *m == primary { "primary " } else { "" },
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                w.left,
                w.top,
                w.right - w.left,
                w.bottom - w.top,
                dpi,
                dpi * 100 / 96
            ),
        );
    }
    let c = crate::config::snapshot();
    line(
        &mut h,
        format!(
            "Settings:  theme {} | taskbar on all monitors {} | snapping {} | desktop icons {} auto-arrange {} grid {} | classic menu {}",
            c.theme,
            yes_no(c.tb_all_monitors),
            yes_no(c.snap_enabled),
            yes_no(c.desktop_icons),
            yes_no(c.desktop_auto_arrange),
            yes_no(c.desktop_grid),
            yes_no(crate::ctxmenu::classic()),
        ),
    );
    line(&mut h, format!("Log level: {}{}", LEVEL_NAMES[LEVEL.load(Ordering::Relaxed) as usize], if LEVEL_FROM_ENV.load(Ordering::Relaxed) { " (from RE_LOG)" } else { "" }));
    line(&mut h, "=".repeat(80));
    h
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

/// "0.1.0 a3c7a57-dirty built 2026-12-07" style build identity (from build.rs).
pub fn build_id() -> String {
    format!("{} built {}", option_env!("RE_GIT").unwrap_or("unknown commit"), option_env!("RE_BUILD_DATE").unwrap_or("?"))
}

pub fn windows_version() -> String {
    const K: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let build = reg_get_string(HKEY_LOCAL_MACHINE, K, "CurrentBuild").unwrap_or_default();
    let ubr = reg_get_dword(HKEY_LOCAL_MACHINE, K, "UBR").unwrap_or(0);
    let mut product = reg_get_string(HKEY_LOCAL_MACHINE, K, "ProductName").unwrap_or_else(|| "Windows".into());
    if build.parse::<u32>().unwrap_or(0) >= 22000 {
        product = product.replace("Windows 10", "Windows 11");
    }
    let display = reg_get_string(HKEY_LOCAL_MACHINE, K, "DisplayVersion").unwrap_or_default();
    let arch = if cfg!(target_arch = "x86_64") { "x64" } else if cfg!(target_arch = "aarch64") { "arm64" } else { "x86" };
    format!("{product} {display} build {build}.{ubr} ({arch} build of Rusty Explorer)")
}

fn locale() -> String {
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        "?".into()
    }
}

pub fn elevated() -> bool {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let (mut e, mut n) = (0u32, 0u32);
        let ok = GetTokenInformation(tok, 20 /* TokenElevation */, &mut e as *mut u32 as *mut c_void, 4, &mut n);
        CloseHandle(tok);
        ok != 0 && e != 0
    }
}

/// Keep the newest logs and dumps.
fn prune(dir: &str) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut logs = Vec::new();
    let mut dumps = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        let t = e.metadata().and_then(|m| m.modified()).ok();
        match p.extension().and_then(|x| x.to_str()).map(|x| x.to_ascii_lowercase()) {
            Some(x) if x == "log" => logs.push((t, p)),
            Some(x) if x == "dmp" => dumps.push((t, p)),
            _ => {}
        }
    }
    // Past the newest ones, only files untouched for two days go: a long running shell's log
    // must not be deleted by a burst of short file-manager processes.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 86400);
    for (mut v, keep) in [(logs, KEEP_LOGS), (dumps, KEEP_DUMPS)] {
        v.sort_by(|a, b| b.0.cmp(&a.0));
        for (t, p) in v.into_iter().skip(keep) {
            if t.is_none_or(|t| t < old) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

// ------------------------------------------------------------------ panics

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".into());
        let loc = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
        let bt = std::backtrace::Backtrace::force_capture();
        let text = format!("{} ERROR [{}] PANIC at {loc}: {msg}\r\nBacktrace:\r\n{}\r\n", timestamp(), thread_label(), indent(&bt.to_string()));
        write_raw(&text, true);
    }));
}

fn indent(s: &str) -> String {
    s.lines().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\r\n")
}

// ------------------------------------------------------------------ native crashes

#[repr(C)]
struct EXCEPTION_RECORD {
    code: u32,
    flags: u32,
    next: *mut EXCEPTION_RECORD,
    address: *mut c_void,
    nparams: u32,
    info: [usize; 15],
}

#[repr(C)]
struct EXCEPTION_POINTERS {
    record: *mut EXCEPTION_RECORD,
    context: *mut CONTEXT,
}

/// x64 CONTEXT (1232 bytes); only the control registers are read here, the rest is opaque.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct CONTEXT {
    home: [u64; 6],
    flags: u32,
    mxcsr: u32,
    seg: [u16; 6],
    eflags: u32,
    dr: [u64; 6],
    rax: u64,
    rcx: u64,
    rdx: u64,
    rbx: u64,
    rsp: u64,
    rbp: u64,
    rsi: u64,
    rdi: u64,
    r8_15: [u64; 8],
    rip: u64,
    rest: [u8; 512 + 416],
    tail: [u64; 6],
}
const CONTEXT_FULL: u32 = 0x0010_000B;

#[repr(C, packed(4))]
struct MINIDUMP_EXCEPTION_INFORMATION {
    thread_id: u32,
    pointers: *mut EXCEPTION_POINTERS,
    client_pointers: BOOL,
}

#[link(name = "kernel32")]
extern "system" {
    fn SetUnhandledExceptionFilter(f: Option<unsafe extern "system" fn(*mut EXCEPTION_POINTERS) -> i32>) -> *mut c_void;
    fn RtlCaptureContext(ctx: *mut CONTEXT);
    fn RtlLookupFunctionEntry(pc: u64, base: *mut u64, history: *mut c_void) -> *mut c_void;
    fn RtlVirtualUnwind(kind: u32, base: u64, pc: u64, f: *mut c_void, ctx: *mut CONTEXT, data: *mut *mut c_void, frame: *mut u64, ptrs: *mut c_void) -> *mut c_void;
    fn OpenThread(access: u32, inherit: BOOL, tid: u32) -> HANDLE;
    fn SuspendThread(h: HANDLE) -> u32;
    fn ResumeThread(h: HANDLE) -> u32;
    fn GetThreadContext(h: HANDLE, ctx: *mut CONTEXT) -> BOOL;
    fn GetThreadDescription(h: HANDLE, out: *mut *mut u16) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    fn Thread32First(snap: HANDLE, e: *mut THREADENTRY32) -> BOOL;
    fn Thread32Next(snap: HANDLE, e: *mut THREADENTRY32) -> BOOL;
    fn GetModuleHandleExW(flags: u32, addr: *const c_void, out: *mut HMODULE) -> BOOL;
    fn GetUserDefaultLocaleName(buf: *mut u16, n: i32) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(p: HANDLE, access: u32, out: *mut HANDLE) -> BOOL;
    fn GetTokenInformation(t: HANDLE, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> BOOL;
}

#[link(name = "dbghelp")]
extern "system" {
    fn SymInitializeW(p: HANDLE, path: *const u16, invade: BOOL) -> BOOL;
    fn SymSetOptions(o: u32) -> u32;
    fn SymFromAddrW(p: HANDLE, addr: u64, disp: *mut u64, sym: *mut c_void) -> BOOL;
    fn SymGetLineFromAddrW64(p: HANDLE, addr: u64, disp: *mut u32, line: *mut IMAGEHLP_LINEW64) -> BOOL;
    fn MiniDumpWriteDump(p: HANDLE, pid: u32, file: HANDLE, kind: u32, exc: *const MINIDUMP_EXCEPTION_INFORMATION, user: *const c_void, cb: *const c_void) -> BOOL;
}

#[repr(C)]
struct THREADENTRY32 {
    size: u32,
    usage: u32,
    tid: u32,
    pid: u32,
    base_pri: i32,
    delta_pri: i32,
    flags: u32,
}

#[repr(C)]
struct IMAGEHLP_LINEW64 {
    size: u32,
    key: *mut c_void,
    line: u32,
    file: *mut u16,
    address: u64,
}

const TOKEN_QUERY: u32 = 8;
const THREAD_SUSPEND_RESUME: u32 = 0x2;
const THREAD_GET_CONTEXT: u32 = 0x8;
const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x800;
const TH32CS_SNAPTHREAD: u32 = 0x4;
const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x4;
const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x2;

static CRASHED: AtomicBool = AtomicBool::new(false);

fn exception_name(code: u32) -> &'static str {
    match code {
        0xC000_0005 => "access violation",
        0xC000_001D => "illegal instruction",
        0xC000_0094 => "integer divide by zero",
        0xC000_00FD => "stack overflow",
        0xC000_0374 => "heap corruption",
        0xC000_0409 => "stack buffer overrun / fail fast",
        0x8000_0003 => "breakpoint",
        0xE06D_7363 => "C++ exception (from a system component)",
        _ => "exception",
    }
}

unsafe extern "system" fn on_crash(ep: *mut EXCEPTION_POINTERS) -> i32 {
    if CRASHED.swap(true, Ordering::SeqCst) || ep.is_null() {
        return 0; // EXCEPTION_CONTINUE_SEARCH
    }
    let rec = &*(*ep).record;
    let mut text = format!(
        "{} ERROR [{}] CRASH: {} 0x{:08X} at {}",
        timestamp(),
        thread_label(),
        exception_name(rec.code),
        rec.code,
        module_offset(rec.address as u64)
    );
    if rec.code == 0xC000_0005 && rec.nparams >= 2 {
        let what = match rec.info[0] {
            0 => "reading",
            1 => "writing",
            8 => "executing",
            _ => "accessing",
        };
        text += &format!(" ({what} address 0x{:X})", rec.info[1]);
    }
    text += "\r\nStack of the crashing thread:\r\n";
    if !(*ep).context.is_null() {
        let mut ctx = *(*ep).context;
        let pcs = walk(&mut ctx);
        text += &symbolize(&pcs);
    }
    let dump = write_dump("crash", Some(ep));
    text += &format!("Minidump: {}\r\n", dump.unwrap_or_else(|| "could not be written".into()));
    write_raw(&text, true);
    // crash counting, plugin blame, safe mode and restarting the shell (plugins/safe.rs)
    crate::plugins::safe::on_crash(&module_offset(rec.address as u64));
    0
}

/// "rusty-explorer.exe+0x1a2b3c" for any code address.
fn module_offset(addr: u64) -> String {
    let mut m: HMODULE = 0;
    let ok = unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, addr as *const c_void, &mut m) };
    if ok == 0 || m == 0 {
        return format!("0x{addr:X}");
    }
    let mut buf = [0u16; 260];
    let n = unsafe { GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let path = String::from_utf16_lossy(&buf[..n]);
    format!("{}+0x{:X}", file_name(&path), addr - m as u64)
}

/// Return addresses, innermost first, from a thread context (x64 unwind data).
fn walk(ctx: &mut CONTEXT) -> Vec<u64> {
    let mut out = Vec::with_capacity(64);
    walk_into(ctx, &mut out);
    out
}

/// Fills `out` (whose capacity must already be reserved: this runs while another thread is
/// suspended and must not allocate).
fn walk_into(ctx: &mut CONTEXT, out: &mut Vec<u64>) {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        while out.len() < out.capacity() && ctx.rip != 0 {
            out.push(ctx.rip);
            let mut base = 0u64;
            let f = RtlLookupFunctionEntry(ctx.rip, &mut base, std::ptr::null_mut());
            if f.is_null() {
                // a leaf function has no unwind data: its return address is at [rsp] (only
                // trusted for the innermost frame)
                if out.len() > 1 || ctx.rsp == 0 {
                    break;
                }
                ctx.rip = *(ctx.rsp as *const u64);
                ctx.rsp += 8;
            } else {
                let mut data: *mut c_void = std::ptr::null_mut();
                let mut frame = 0u64;
                RtlVirtualUnwind(0, base, ctx.rip, f, ctx, &mut data, &mut frame, std::ptr::null_mut());
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (ctx, out);
    }
}

static SYMS: std::sync::Once = std::sync::Once::new();

/// One line per frame: module+offset, and function and source line when symbols are there.
fn symbolize(pcs: &[u64]) -> String {
    let proc_ = unsafe { GetCurrentProcess() };
    SYMS.call_once(|| unsafe {
        // SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES | SYMOPT_FAIL_CRITICAL_ERRORS
        SymSetOptions(0x2 | 0x4 | 0x10 | 0x200);
        let dir = parent_path(&exe_path()).unwrap_or_default();
        // fails harmlessly when std's backtrace code initialized dbghelp first
        SymInitializeW(proc_, wz(&dir).as_ptr(), 1);
    });
    let mut s = String::new();
    for (i, &pc) in pcs.iter().enumerate() {
        // a return address points after the call; look up the call itself
        let at = if i == 0 { pc } else { pc - 1 };
        let mut buf = [0u64; (88 + 2 * 512) / 8 + 1];
        let sym = buf.as_mut_ptr() as *mut u32;
        unsafe {
            *sym = 88; // SizeOfStruct
            *(sym.add(20)) = 512; // MaxNameLen (offset 80)
        }
        let mut disp = 0u64;
        let name = if unsafe { SymFromAddrW(proc_, at, &mut disp, buf.as_mut_ptr() as *mut c_void) } != 0 {
            let len = unsafe { *(sym.add(19)) } as usize; // NameLen (offset 76)
            let p = unsafe { (buf.as_ptr() as *const u8).add(84) as *const u16 };
            let n = unsafe { std::slice::from_raw_parts(p, len.min(511)) };
            format!("  {}+0x{:X}", String::from_utf16_lossy(n), disp)
        } else {
            String::new()
        };
        let mut line = IMAGEHLP_LINEW64 { size: std::mem::size_of::<IMAGEHLP_LINEW64>() as u32, key: std::ptr::null_mut(), line: 0, file: std::ptr::null_mut(), address: 0 };
        let mut ld = 0u32;
        let src = if unsafe { SymGetLineFromAddrW64(proc_, at, &mut ld, &mut line) } != 0 && !line.file.is_null() {
            let f = unsafe { from_ptr(line.file) };
            // shorten to the crate-relative path
            let f = f.rfind("\\src\\").map(|i| f[i + 1..].to_string()).unwrap_or(f);
            format!("  ({}:{})", f, line.line)
        } else {
            String::new()
        };
        s += &format!("    #{:02} {}{}{}\r\n", i, module_offset(at), name, src);
    }
    if pcs.is_empty() {
        s += "    (no stack available)\r\n";
    }
    s
}

/// Minidump next to the logs; returns its path.
fn write_dump(kind: &str, ep: Option<*mut EXCEPTION_POINTERS>) -> Option<String> {
    let mut t: SYSTEMTIME = zeroed();
    unsafe { GetLocalTime(&mut t) };
    let path = format!("{}\\{:04}-{:02}-{:02}_{:02}-{:02}-{:02}_{kind}_{}.dmp", dir(), t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, unsafe { GetCurrentProcessId() });
    unsafe {
        let h = CreateFileW(wz(&path).as_ptr(), GENERIC_WRITE, 0, std::ptr::null_mut(), CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let info = ep.map(|p| MINIDUMP_EXCEPTION_INFORMATION { thread_id: GetCurrentThreadId(), pointers: p, client_pointers: 0 });
        // MiniDumpWithThreadInfo | MiniDumpWithIndirectlyReferencedMemory | MiniDumpWithUnloadedModules
        let kind = 0x1000 | 0x40 | 0x20;
        let ok = MiniDumpWriteDump(GetCurrentProcess(), GetCurrentProcessId(), h, kind, info.as_ref().map_or(std::ptr::null(), |i| i as *const _), std::ptr::null(), std::ptr::null());
        CloseHandle(h);
        if ok == 0 {
            let _ = std::fs::remove_file(&path);
            return None;
        }
    }
    Some(path)
}

/// The stack of the calling thread (for "how did we get here" logs).
pub fn current_stack() -> String {
    let mut ctx: CONTEXT = zeroed();
    unsafe { RtlCaptureContext(&mut ctx) };
    symbolize(&walk(&mut ctx))
}

// ------------------------------------------------------------------ message tracking and hangs

/// Per UI thread: what its window procedures are doing, for the watchdog. Lock-free, because
/// it is updated on every message and read while threads may be stuck.
struct Slot {
    tid: AtomicU32,
    /// Window procedure nesting (a modal loop inside a handler nests).
    depth: AtomicU32,
    /// Tick (ms) the outermost handler started; 0 when not in one.
    since: AtomicU64,
    /// Tick of the latest message at any depth.
    last: AtomicU64,
    msg: AtomicU32,
    hwnd: AtomicIsize,
    /// A message was dispatched inside the outermost handler (a modal loop: not "slow").
    nested: AtomicBool,
    hung: AtomicBool,
}

const NSLOTS: usize = 128;
#[allow(clippy::declare_interior_mutable_const)]
const EMPTY: Slot = Slot {
    tid: AtomicU32::new(0),
    depth: AtomicU32::new(0),
    since: AtomicU64::new(0),
    last: AtomicU64::new(0),
    msg: AtomicU32::new(0),
    hwnd: AtomicIsize::new(0),
    nested: AtomicBool::new(false),
    hung: AtomicBool::new(false),
};
static SLOTS: [Slot; NSLOTS] = [EMPTY; NSLOTS];
/// Hang reports this process wrote (they are big: at most a few).
static HANG_REPORTS: AtomicU32 = AtomicU32::new(0);

struct SlotRef(usize);
impl Drop for SlotRef {
    fn drop(&mut self) {
        let s = &SLOTS[self.0];
        s.depth.store(0, Ordering::SeqCst);
        s.since.store(0, Ordering::SeqCst);
        s.tid.store(0, Ordering::SeqCst);
    }
}

thread_local! {
    static MY_SLOT: Option<SlotRef> = {
        let tid = unsafe { GetCurrentThreadId() };
        (0..NSLOTS).find(|&i| SLOTS[i].tid.compare_exchange(0, tid, Ordering::SeqCst, Ordering::SeqCst).is_ok()).map(SlotRef)
    };
}

fn tick() -> u64 {
    unsafe { GetTickCount64() }
}

/// Window procedure entry (util::tramp). Returns the start tick for `msg_leave`.
pub fn msg_enter(hwnd: HWND, msg: u32) -> u64 {
    let now = tick();
    let _ = MY_SLOT.try_with(|s| {
        if let Some(SlotRef(i)) = s {
            let s = &SLOTS[*i];
            s.last.store(now, Ordering::Relaxed);
            if s.depth.fetch_add(1, Ordering::Relaxed) == 0 {
                s.msg.store(msg, Ordering::Relaxed);
                s.hwnd.store(hwnd, Ordering::Relaxed);
                s.nested.store(false, Ordering::Relaxed);
                s.since.store(now, Ordering::Relaxed);
            } else {
                s.nested.store(true, Ordering::Relaxed);
            }
        }
    });
    now
}

/// Window procedure exit. Logs messages that kept the thread busy for long.
pub fn msg_leave(start: u64, hwnd: HWND, msg: u32) {
    let now = tick();
    let mut outer_plain = false;
    let _ = MY_SLOT.try_with(|s| {
        if let Some(SlotRef(i)) = s {
            let s = &SLOTS[*i];
            s.last.store(now, Ordering::Relaxed);
            if s.depth.fetch_sub(1, Ordering::Relaxed) == 1 {
                s.since.store(0, Ordering::Relaxed);
                outer_plain = !s.nested.load(Ordering::Relaxed);
            }
        }
    });
    let ms = now.saturating_sub(start);
    if ms >= 400 {
        if outer_plain {
            warn!("slow message: {} {} took {} ms (the UI did not respond meanwhile)", class_name(hwnd), msg_name(msg), ms);
        } else {
            trace!("{} {} returned after {} ms (modal loop)", class_name(hwnd), msg_name(msg), ms);
        }
    }
}

pub fn msg_name(m: u32) -> String {
    let n = match m {
        0x0001 => "WM_CREATE",
        0x0002 => "WM_DESTROY",
        0x0003 => "WM_MOVE",
        0x0005 => "WM_SIZE",
        0x0006 => "WM_ACTIVATE",
        0x000F => "WM_PAINT",
        0x0010 => "WM_CLOSE",
        0x001A => "WM_SETTINGCHANGE",
        0x0046 => "WM_WINDOWPOSCHANGING",
        0x0047 => "WM_WINDOWPOSCHANGED",
        0x004A => "WM_COPYDATA",
        0x007E => "WM_DISPLAYCHANGE",
        0x0081 => "WM_NCCREATE",
        0x0100 => "WM_KEYDOWN",
        0x0104 => "WM_SYSKEYDOWN",
        0x0111 => "WM_COMMAND",
        0x0112 => "WM_SYSCOMMAND",
        0x0113 => "WM_TIMER",
        0x0200 => "WM_MOUSEMOVE",
        0x0201 => "WM_LBUTTONDOWN",
        0x0202 => "WM_LBUTTONUP",
        0x0203 => "WM_LBUTTONDBLCLK",
        0x0204 => "WM_RBUTTONDOWN",
        0x0205 => "WM_RBUTTONUP",
        0x020A => "WM_MOUSEWHEEL",
        0x0233 => "WM_DROPFILES",
        0x02E0 => "WM_DPICHANGED",
        0x0218 => "WM_POWERBROADCAST",
        0x0219 => "WM_DEVICECHANGE",
        _ => "",
    };
    if !n.is_empty() {
        format!("{n} (0x{m:04X})")
    } else if (0x8000..0xC000).contains(&m) {
        format!("WM_APP+{} (0x{m:04X})", m - 0x8000)
    } else if (0x0400..0x8000).contains(&m) {
        format!("WM_USER+{} (0x{m:04X})", m - 0x0400)
    } else {
        format!("message 0x{m:04X}")
    }
}

/// Start the hang watchdog (once per process; processes with windows).
pub fn start_watchdog() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("watchdog".into()).spawn(|| {
        // resolve one backtrace now, off the UI threads, so dbghelp and the .pdb are loaded
        // before a crash or hang needs them
        let _ = std::backtrace::Backtrace::force_capture().to_string();
        let _ = symbolize(&[]);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            check_hangs();
        }
    });
}

fn check_hangs() {
    let now = tick();
    for (i, s) in SLOTS.iter().enumerate() {
        let tid = s.tid.load(Ordering::SeqCst);
        if tid == 0 {
            continue;
        }
        let since = s.since.load(Ordering::SeqCst);
        let last = s.last.load(Ordering::SeqCst);
        let quiet = now.saturating_sub(last);
        if since == 0 || quiet < 4000 {
            if s.hung.swap(false, Ordering::SeqCst) {
                warn!("thread {} responds again", thread_name(tid));
            }
            continue;
        }
        if s.hung.load(Ordering::SeqCst) {
            continue;
        }
        // In a handler with no message for 4 s: really stuck, or a modal loop waiting for the
        // user (a menu, a message box)? A modal loop answers a sent message.
        let hwnd = s.hwnd.load(Ordering::SeqCst);
        if unsafe { IsWindow(hwnd) } == 0 {
            continue;
        }
        let mut r = 0usize;
        let answered = unsafe { SendMessageTimeoutW(hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 2000, &mut r) } != 0;
        if answered || SLOTS[i].since.load(Ordering::SeqCst) != since {
            continue;
        }
        s.hung.store(true, Ordering::SeqCst);
        report_hang(tid, hwnd, s.msg.load(Ordering::SeqCst), tick().saturating_sub(since));
    }
}

fn thread_name(tid: u32) -> String {
    unsafe {
        let h = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid);
        let mut name = String::new();
        if h != 0 {
            let mut p: *mut u16 = std::ptr::null_mut();
            if GetThreadDescription(h, &mut p) >= 0 && !p.is_null() {
                name = from_ptr(p);
                LocalFree(p as isize);
            }
            CloseHandle(h);
        }
        if name.is_empty() {
            format!("t{tid}")
        } else {
            format!("{name}:{tid}")
        }
    }
}

fn process_threads() -> Vec<u32> {
    let mut v = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return v;
        }
        let pid = GetCurrentProcessId();
        let mut e = THREADENTRY32 { size: std::mem::size_of::<THREADENTRY32>() as u32, usage: 0, tid: 0, pid: 0, base_pri: 0, delta_pri: 0, flags: 0 };
        if Thread32First(snap, &mut e) != 0 {
            loop {
                if e.pid == pid {
                    v.push(e.tid);
                }
                e.size = std::mem::size_of::<THREADENTRY32>() as u32;
                if Thread32Next(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    v
}

/// Stack of another thread of this process: suspend, read its registers, unwind, resume.
/// Nothing between suspend and resume allocates or takes a lock (the suspended thread may hold
/// the heap lock).
fn thread_stack(tid: u32) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::with_capacity(64);
    unsafe {
        let h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION, 0, tid);
        if h == 0 {
            return out;
        }
        let mut ctx: CONTEXT = zeroed();
        ctx.flags = CONTEXT_FULL;
        if SuspendThread(h) != u32::MAX {
            if GetThreadContext(h, &mut ctx) != 0 {
                walk_into(&mut ctx, &mut out);
            }
            ResumeThread(h);
        }
        CloseHandle(h);
    }
    out
}

fn report_hang(tid: u32, hwnd: HWND, msg: u32, ms: u64) {
    let n = HANG_REPORTS.fetch_add(1, Ordering::SeqCst);
    let head = format!(
        "{} ERROR [watchdog] HANG: thread {} stopped responding: inside {} {} for {:.1} s",
        timestamp(),
        thread_name(tid),
        class_name(hwnd),
        msg_name(msg),
        ms as f64 / 1000.0
    );
    if n >= 3 {
        write_raw(&format!("{head} (no more stack reports in this process)\r\n"), true);
        return;
    }
    let me = unsafe { GetCurrentThreadId() };
    let mut threads = process_threads();
    threads.retain(|&t| t != me && t != tid);
    threads.insert(0, tid);
    let mut text = head + "\r\n";
    for t in threads {
        let pcs = thread_stack(t);
        text += &format!("  Thread {}{}:\r\n", thread_name(t), if t == tid { " (the stuck one)" } else { "" });
        text += &symbolize(&pcs);
    }
    let dump = write_dump("hang", None);
    text += &format!("Minidump: {}\r\n", dump.unwrap_or_else(|| "could not be written".into()));
    write_raw(&text, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!(Level::parse("Debug"), Some(Level::Debug));
        assert_eq!(Level::parse("warning"), Some(Level::Warn));
        assert_eq!(Level::parse("nope"), None);
        assert_eq!(Level::from_u8(9), Level::Trace);
        assert!(Level::Error < Level::Trace);
    }

    #[test]
    fn message_names() {
        assert_eq!(msg_name(0x000F), "WM_PAINT (0x000F)");
        assert_eq!(msg_name(0x8003), "WM_APP+3 (0x8003)");
        assert_eq!(msg_name(0x0401), "WM_USER+1 (0x0401)");
        assert_eq!(msg_name(0x00A1), "message 0x00A1");
    }

    #[test]
    fn own_stack_is_walkable() {
        // the walker must at least find this test function's module
        let s = current_stack();
        eprintln!("{s}");
        assert!(s.contains("+0x"), "{s}");
        assert!(s.lines().count() > 3, "{s}");
    }
}
