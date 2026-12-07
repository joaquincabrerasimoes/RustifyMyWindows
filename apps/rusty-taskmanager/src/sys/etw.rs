//! Real-time kernel ETW session (the same data source Resource Monitor uses):
//! per-process / per-file disk I/O and per-process / per-remote-address network traffic.
//! Requires administrator rights; everything else in Rusty Task Manager works without it.
use crate::ffi::*;
use crate::util::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const TCPIP: GUID = GUID::new(0x9a280ac0, 0xc8e0, 0x11d1, [0x84, 0xe2, 0x00, 0xc0, 0x4f, 0xb9, 0x98, 0xa2]);
const UDPIP: GUID = GUID::new(0xbf3a50c5, 0xa9c9, 0x4988, [0xa0, 0x05, 0x2d, 0xf0, 0xb7, 0xc8, 0x0f, 0x80]);
const DISKIO: GUID = GUID::new(0x3d6fa8d4, 0xfe05, 0x11d0, [0x9d, 0xda, 0x00, 0xc0, 0x4f, 0xd7, 0xba, 0x7c]);
const FILEIO: GUID = GUID::new(0x90cbdc39, 0x4a3e, 0x11d1, [0x84, 0xf4, 0x00, 0x00, 0xf8, 0x04, 0x64, 0xe3]);
const SYSTEM_TRACE_CONTROL: GUID = GUID::new(0x9e814aad, 0x3204, 0x11d2, [0x9a, 0x82, 0x00, 0x60, 0x08, 0xa8, 0x69, 0x39]);
const SESSION_GUID: GUID = GUID::new(0x5a1b7d3e, 0x2c4f, 0x4e8a, [0x9b, 0x61, 0x7a, 0x3d, 0x12, 0xc4, 0x55, 0x01]);
const SESSION_NAME: &str = "Rusty Task Manager Kernel Trace";
const KERNEL_LOGGER: &str = "NT Kernel Logger";

#[derive(Clone, Copy, Default)]
pub struct NetCount {
    pub send: u64,
    pub recv: u64,
    pub tcp: bool,
}

#[derive(Clone, Copy, Default)]
pub struct DiskCount {
    pub read: u64,
    pub write: u64,
    pub resp_ticks: u64,
    pub ops: u64,
}

#[derive(Default)]
pub struct EtwData {
    /// (pid, remote address, v6) -> bytes
    pub net: HashMap<(u32, [u8; 16], bool), NetCount>,
    /// (pid, file object) -> bytes
    pub disk: HashMap<(u32, u64), DiskCount>,
}

pub struct EtwShared {
    pub running: AtomicBool,
    pub events: AtomicU64,
    pub error: Mutex<String>,
    pub data: Mutex<EtwData>,
    pub files: Mutex<HashMap<u64, String>>,
    pub threads: Mutex<HashMap<u32, u32>>,
    session: Mutex<String>,
    qpc_freq: AtomicU64,
}

static SHARED: OnceLock<Arc<EtwShared>> = OnceLock::new();

pub fn shared() -> &'static Arc<EtwShared> {
    SHARED.get_or_init(|| {
        Arc::new(EtwShared {
            running: AtomicBool::new(false),
            events: AtomicU64::new(0),
            error: Mutex::new(String::new()),
            data: Mutex::new(EtwData::default()),
            files: Mutex::new(HashMap::new()),
            threads: Mutex::new(HashMap::new()),
            session: Mutex::new(String::new()),
            qpc_freq: AtomicU64::new(1),
        })
    })
}

fn props_buf(name: &str, flags: u32, system_logger: bool) -> Vec<u64> {
    let name_w = wz(name);
    let base = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let total = base + name_w.len() * 2 + 2048;
    let mut buf = vec![0u64; total / 8 + 1];
    unsafe {
        let p = &mut *(buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES);
        p.Wnode.BufferSize = total as u32;
        p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.Wnode.ClientContext = 1; // QPC timestamps
        p.Wnode.Guid = if system_logger { SESSION_GUID } else { SYSTEM_TRACE_CONTROL };
        p.BufferSize = 64;
        p.MinimumBuffers = 8;
        p.MaximumBuffers = 64;
        p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | if system_logger { EVENT_TRACE_SYSTEM_LOGGER_MODE } else { 0 };
        p.FlushTimer = 1;
        p.EnableFlags = flags;
        p.LoggerNameOffset = base as u32;
        let dst = (buf.as_mut_ptr() as *mut u8).add(base) as *mut u16;
        std::ptr::copy_nonoverlapping(name_w.as_ptr(), dst, name_w.len());
    }
    buf
}

fn stop_session(name: &str) {
    let mut b = props_buf(name, 0, false);
    let n = wz(name);
    unsafe { ControlTraceW(0, n.as_ptr(), b.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES, EVENT_TRACE_CONTROL_STOP) };
}

/// Starts the kernel session and a consumer thread. Returns an error string on failure.
pub fn start() -> Result<(), String> {
    let sh = shared();
    if sh.running.load(Ordering::SeqCst) {
        return Ok(());
    }
    let mut f = 0i64;
    unsafe { QueryPerformanceFrequency(&mut f) };
    sh.qpc_freq.store(f.max(1) as u64, Ordering::Relaxed);
    let flags = EVENT_TRACE_FLAG_NETWORK_TCPIP | EVENT_TRACE_FLAG_DISK_IO | EVENT_TRACE_FLAG_DISK_FILE_IO;
    let mut used = String::new();
    for (name, sys) in [(SESSION_NAME, true), (KERNEL_LOGGER, false)] {
        stop_session(name);
        let mut b = props_buf(name, flags, sys);
        let n = wz(name);
        let mut h = 0u64;
        let r = unsafe { StartTraceW(&mut h, n.as_ptr(), b.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES) };
        if r == 0 {
            used = name.to_string();
            break;
        }
        if r == ERROR_ACCESS_DENIED {
            return Err("Administrator rights are required for per-file disk and per-connection network activity.".into());
        }
        *sh.error.lock().unwrap() = format!("StartTrace failed ({})", r);
    }
    if used.is_empty() {
        return Err(sh.error.lock().unwrap().clone());
    }
    *sh.session.lock().unwrap() = used.clone();
    sh.running.store(true, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("etw-consumer".into())
        .spawn(move || unsafe {
            let mut name = wz(&used);
            let mut lf: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
            lf.LoggerName = name.as_mut_ptr();
            lf.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            lf.EventRecordCallback = Some(on_event);
            let h = OpenTraceW(&mut lf);
            if h == INVALID_PROCESSTRACE_HANDLE {
                *shared().error.lock().unwrap() = format!("OpenTrace failed ({})", GetLastError());
                shared().running.store(false, Ordering::SeqCst);
                return;
            }
            ProcessTrace(&h, 1, std::ptr::null(), std::ptr::null());
            CloseTrace(h);
            shared().running.store(false, Ordering::SeqCst);
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn stop() {
    let sh = shared();
    let name = sh.session.lock().unwrap().clone();
    if !name.is_empty() {
        stop_session(&name);
    }
}

pub fn is_running() -> bool {
    shared().running.load(Ordering::SeqCst)
}

/// Takes the counters accumulated since the last call.
pub fn take() -> EtwData {
    std::mem::take(&mut *shared().data.lock().unwrap())
}

pub fn qpc_freq() -> u64 {
    shared().qpc_freq.load(Ordering::Relaxed)
}

unsafe extern "system" fn on_event(ev: *mut EVENT_RECORD) {
    let ev = &*ev;
    let sh = shared();
    sh.events.fetch_add(1, Ordering::Relaxed);
    let pid_hdr = ev.EventHeader.ProcessId;
    let op = ev.EventHeader.EventDescriptor.Opcode;
    let d = ev.UserData;
    let len = ev.UserDataLength as usize;
    let g = &ev.EventHeader.ProviderId;
    let rd32 = |o: usize| (d.add(o) as *const u32).read_unaligned();
    let rd64 = |o: usize| (d.add(o) as *const u64).read_unaligned();
    if *g == TCPIP || *g == UDPIP {
        let tcp = *g == TCPIP;
        let (v6, send) = match op {
            10 => (false, true),
            11 => (false, false),
            26 => (true, true),
            27 => (true, false),
            _ => return,
        };
        if (!v6 && len < 20) || (v6 && len < 44) {
            return;
        }
        let pid = rd32(0);
        let size = rd32(4) as u64;
        let mut addr = [0u8; 16];
        if v6 {
            std::ptr::copy_nonoverlapping(d.add(8), addr.as_mut_ptr(), 16);
        } else {
            std::ptr::copy_nonoverlapping(d.add(8), addr.as_mut_ptr(), 4);
        }
        let mut data = sh.data.lock().unwrap();
        let e = data.net.entry((pid, addr, v6)).or_default();
        e.tcp = tcp;
        if send {
            e.send += size;
        } else {
            e.recv += size;
        }
    } else if *g == DISKIO {
        if (op != 10 && op != 11) || len < 40 {
            return;
        }
        let size = rd32(8) as u64;
        let fobj = rd64(24);
        let resp = if len >= 48 { rd64(40) } else { 0 };
        let mut pid = pid_hdr;
        if len >= 52 {
            let tid = rd32(48);
            if let Some(&p) = sh.threads.lock().unwrap().get(&tid) {
                pid = p;
            }
        }
        if pid == u32::MAX {
            pid = 0;
        }
        let mut data = sh.data.lock().unwrap();
        let e = data.disk.entry((pid, fobj)).or_default();
        if op == 10 {
            e.read += size;
        } else {
            e.write += size;
        }
        e.resp_ticks += resp;
        e.ops += 1;
    } else if *g == FILEIO {
        // FileIo_Name: Name(0), FileCreate(32), FileDelete(35), FileRundown(36)
        if !matches!(op, 0 | 32 | 35 | 36) || len < 10 {
            return;
        }
        let fobj = rd64(0);
        let wlen = (len - 8) / 2;
        let w = std::slice::from_raw_parts(d.add(8) as *const u16, wlen);
        let n = w.iter().position(|&c| c == 0).unwrap_or(wlen);
        if n == 0 {
            return;
        }
        let name = String::from_utf16_lossy(&w[..n]);
        let mut files = sh.files.lock().unwrap();
        if files.len() > 200_000 {
            files.clear();
        }
        files.insert(fobj, name);
    }
}

pub fn file_name(fobj: u64) -> Option<String> {
    shared().files.lock().unwrap().get(&fobj).cloned()
}

pub fn set_thread_map(map: HashMap<u32, u32>) {
    *shared().threads.lock().unwrap() = map;
}

pub fn error() -> String {
    shared().error.lock().unwrap().clone()
}

#[allow(dead_code)]
fn _unused(_: *const c_void) {}
