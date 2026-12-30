//! Running plugins: the two transports and JSON-RPC 2.0 message routing.
//!
//! Both kinds exchange the same messages (docs/plugins.md):
//! * **exe**: the plugin's own process, started with `--rusty-plugin`; one JSON message per line
//!   on its stdin (from Rusty Explorer) and stdout (to Rusty Explorer); stderr goes to our log.
//! * **dll**: loaded into this process. Exports
//!   `rusty_plugin_open(api, send, ctx) -> instance`, `rusty_plugin_message(instance, ptr, len)` and
//!   `rusty_plugin_close(instance)`. Messages to the plugin are delivered on a thread of its own
//!   (never a UI thread); the plugin sends with `send(ctx, ptr, len)` from any thread. Our answers
//!   to the plugin's own requests are delivered before `send` returns.
//!
//! Calls into plugins block the calling thread (with a timeout), so they are made from worker
//! threads only; the UI threads get results as posted messages.
use super::manifest::{Kind, Manifest};
use crate::json::{self, Json};
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type SendFn = unsafe extern "C" fn(ctx: *mut c_void, msg: *const u8, len: usize);
type OpenFn = unsafe extern "C" fn(api: u32, send: SendFn, ctx: *mut c_void) -> *mut c_void;
type MessageFn = unsafe extern "C" fn(inst: *mut c_void, msg: *const u8, len: usize);
type CloseFn = unsafe extern "C" fn(inst: *mut c_void);

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(path: *const u16, file: isize, flags: u32) -> isize;
    fn GetProcAddress(m: isize, name: *const u8) -> *const c_void;
    fn FreeLibrary(m: isize) -> i32;
}
const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;

enum Out {
    Exe(Mutex<std::process::ChildStdin>),
    /// Messages for the DLL's thread.
    Dll(Mutex<Sender<String>>),
}

/// One running plugin in this process.
pub struct Instance {
    pub id: String,
    pub manifest: Manifest,
    /// Where its files are.
    pub dir: String,
    out: Mutex<Option<Out>>,
    pending: Mutex<HashMap<u64, Sender<Result<Json, String>>>>,
    next: AtomicU64,
    alive: AtomicBool,
    /// What `initialize` answered (`capabilities`, ...), updated by `capabilities` messages.
    pub caps: Mutex<Json>,
    child: Mutex<Option<std::process::Child>>,
    /// The DLL's instance pointer (for re-entrant replies), and its module.
    dll_inst: Mutex<usize>,
    dll_fns: Mutex<Option<(MessageFn, CloseFn)>>,
}

/// Called for messages the plugin sends that aren't answers: notifications and requests.
/// Returns the result of a request (ignored for notifications).
pub type Incoming = fn(&Arc<Instance>, &str, &Json) -> Result<Json, String>;

static ON_INCOMING: Mutex<Option<Incoming>> = Mutex::new(None);
pub fn set_incoming(f: Incoming) {
    *ON_INCOMING.lock().unwrap() = Some(f);
}

impl Instance {
    /// The process of an exe plugin.
    pub fn pid(&self) -> Option<u32> {
        self.child.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|c| c.id())
    }
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn write(&self, line: String) -> bool {
        let g = self.out.lock().unwrap();
        match g.as_ref() {
            Some(Out::Exe(w)) => {
                let mut w = w.lock().unwrap();
                w.write_all(line.as_bytes()).and_then(|_| w.write_all(b"\n")).and_then(|_| w.flush()).is_ok()
            }
            Some(Out::Dll(tx)) => tx.lock().unwrap().send(line).is_ok(),
            None => false,
        }
    }

    /// A request; waits for the answer up to `timeout`.
    pub fn request(&self, method: &str, params: Json, timeout: Duration) -> Result<Json, String> {
        if !self.alive() {
            return Err(tf!("{0} is not running", self.manifest.name));
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = Json::obj(vec![("jsonrpc", "2.0".into()), ("id", (id as i64).into()), ("method", method.into()), ("params", params)]);
        trace!("plugin {} <- {}", self.id, method);
        if !self.write(msg.to_string()) {
            self.pending.lock().unwrap().remove(&id);
            return Err(tf!("{0} is not running", self.manifest.name));
        }
        match rx.recv_timeout(timeout) {
            Ok(r) => r,
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                warn!("plugin {}: no answer to {} in {} s", self.id, method, timeout.as_secs());
                Err(tf!("{0} did not answer", self.manifest.name))
            }
        }
    }

    pub fn notify(&self, method: &str, params: Json) {
        let msg = Json::obj(vec![("jsonrpc", "2.0".into()), ("method", method.into()), ("params", params)]);
        self.write(msg.to_string());
    }

    /// A message line from the plugin.
    fn dispatch(self: &Arc<Self>, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let msg = match json::parse(line) {
            Ok(m) => m,
            Err(e) => {
                warn!("plugin {}: bad message ({e}): {}", self.id, line.chars().take(200).collect::<String>());
                return;
            }
        };
        let id = msg.get("id").cloned();
        match msg.str("method") {
            Some(method) => {
                let handler = *ON_INCOMING.lock().unwrap();
                let params = msg.at("params").clone();
                let r = match handler {
                    Some(h) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h(self, method, &params))).unwrap_or_else(|_| Err(tr!("internal error").into())),
                    None => Err(tr!("not ready").into()),
                };
                if let Some(id) = id {
                    let reply = match r {
                        Ok(v) => Json::obj(vec![("jsonrpc", "2.0".into()), ("id", id), ("result", v)]),
                        Err(e) => Json::obj(vec![("jsonrpc", "2.0".into()), ("id", id), ("error", Json::obj(vec![("code", (-32000i64).into()), ("message", e.into())]))]),
                    };
                    self.reply(reply.to_string());
                }
            }
            None => {
                let Some(n) = id.as_ref().and_then(|i| i.as_i64()) else { return };
                if let Some(tx) = self.pending.lock().unwrap().remove(&(n as u64)) {
                    let r = match msg.get("error") {
                        Some(e) => Err(e.str("message").unwrap_or("error").to_string()),
                        None => Ok(msg.at("result").clone()),
                    };
                    let _ = tx.send(r);
                }
            }
        }
    }

    /// Our answer to a request of the plugin.
    fn reply(&self, line: String) {
        // DLL: delivered right away, on the plugin's own calling thread, so a plugin waiting
        // inside `send` for the answer gets it
        let fns = *self.dll_fns.lock().unwrap();
        if let Some((message, _)) = fns {
            let inst = *self.dll_inst.lock().unwrap();
            unsafe { message(inst as *mut c_void, line.as_ptr(), line.len()) };
            return;
        }
        self.write(line);
    }

    fn died(&self, why: &str) {
        if self.alive.swap(false, Ordering::SeqCst) {
            warn!("plugin {} stopped: {why}", self.id);
        }
        for (_, tx) in self.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(tf!("{0} stopped", self.manifest.name)));
        }
    }

    /// Ask the plugin to stop and let go of it.
    pub fn stop(&self) {
        if !self.alive() {
            return;
        }
        self.notify("shutdown", Json::obj::<&str>(vec![]));
        let child = self.child.lock().unwrap().take();
        if let Some(mut c) = child {
            // give it a moment to save, then end it
            for _ in 0..20 {
                if matches!(c.try_wait(), Ok(Some(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = c.kill();
        }
        *self.out.lock().unwrap() = None; // the DLL thread ends when its channel closes
        self.died("stopped");
    }
}

fn new_instance(m: &Manifest, dir: &str) -> Arc<Instance> {
    Arc::new(Instance {
        id: m.id.clone(),
        manifest: m.clone(),
        dir: dir.to_string(),
        out: Mutex::new(None),
        pending: Mutex::new(HashMap::new()),
        next: AtomicU64::new(1),
        alive: AtomicBool::new(true),
        caps: Mutex::new(Json::Null),
        child: Mutex::new(None),
        dll_inst: Mutex::new(0),
        dll_fns: Mutex::new(None),
    })
}

/// Start an exe plugin.
pub fn start_exe(m: &Manifest, dir: &str) -> Result<Arc<Instance>, String> {
    use std::os::windows::process::CommandExt;
    let path = format!(r"{}\{}", dir, m.entry);
    let mut child = std::process::Command::new(&path)
        .arg("--rusty-plugin")
        .current_dir(dir)
        .env("RUSTY_PLUGIN_API", super::manifest::API_VERSION.to_string())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| tf!("could not start {0}: {1}", path, e))?;
    let inst = new_instance(m, dir);
    let stdin = child.stdin.take().ok_or(tr!("no stdin"))?;
    let stdout = child.stdout.take().ok_or(tr!("no stdout"))?;
    let stderr = child.stderr.take().ok_or(tr!("no stderr"))?;
    *inst.out.lock().unwrap() = Some(Out::Exe(Mutex::new(stdin)));
    *inst.child.lock().unwrap() = Some(child);
    let i2 = inst.clone();
    std::thread::Builder::new()
        .name(format!("plugin-{0}", m.id))
        .spawn(move || {
            let mut r = std::io::BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match r.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => i2.dispatch(&line),
                }
            }
            i2.died(tr!("its process ended"));
        })
        .map_err(|e| e.to_string())?;
    let id = m.id.clone();
    std::thread::Builder::new()
        .name(format!("plugin-{0}-err", m.id))
        .spawn(move || {
            for l in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                debug!("plugin {id} (stderr): {l}");
            }
        })
        .ok();
    Ok(inst)
}

/// The `send` callback given to DLL plugins: `ctx` is a leaked `Arc<Instance>`.
unsafe extern "C" fn dll_send(ctx: *mut c_void, msg: *const u8, len: usize) {
    if ctx.is_null() || msg.is_null() {
        return;
    }
    let inst = &*(ctx as *const Arc<Instance>);
    let text = String::from_utf8_lossy(std::slice::from_raw_parts(msg, len)).into_owned();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for line in text.lines() {
            inst.dispatch(line);
        }
    }));
}

/// Load a DLL plugin on a thread of its own.
pub fn start_dll(m: &Manifest, dir: &str) -> Result<Arc<Instance>, String> {
    let path = format!(r"{}\{}", dir, m.entry);
    let inst = new_instance(m, dir);
    let (tx, rx): (Sender<String>, Receiver<String>) = channel();
    *inst.out.lock().unwrap() = Some(Out::Dll(Mutex::new(tx)));
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    let i2 = inst.clone();
    std::thread::Builder::new()
        .name(format!("plugin-{0}", m.id))
        .spawn(move || unsafe {
            crate::util::com_init();
            let w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let module = LoadLibraryExW(w.as_ptr(), 0, LOAD_WITH_ALTERED_SEARCH_PATH);
            if module == 0 {
                let _ = ready_tx.send(Err(tf!("could not load {0} (error {1})", path, crate::util::last_error())));
                i2.died(tr!("not loaded"));
                return;
            }
            let f = |n: &[u8]| GetProcAddress(module, n.as_ptr());
            let (open, message, close) = (f(b"rusty_plugin_open\0"), f(b"rusty_plugin_message\0"), f(b"rusty_plugin_close\0"));
            if open.is_null() || message.is_null() || close.is_null() {
                let _ = ready_tx.send(Err(tf!("{0} doesn't export rusty_plugin_open / _message / _close", path)));
                FreeLibrary(module);
                i2.died(tr!("not a plugin"));
                return;
            }
            let open: OpenFn = std::mem::transmute(open);
            let message: MessageFn = std::mem::transmute(message);
            let close: CloseFn = std::mem::transmute(close);
            // the context the plugin passes back to `send`: kept alive while the DLL is loaded
            let ctx = Box::into_raw(Box::new(i2.clone()));
            let handle = open(super::manifest::API_VERSION, dll_send, ctx as *mut c_void);
            if handle.is_null() {
                let _ = ready_tx.send(Err(tf!("{0}: rusty_plugin_open refused to start", path)));
                drop(Box::from_raw(ctx));
                FreeLibrary(module);
                i2.died(tr!("refused to start"));
                return;
            }
            *i2.dll_inst.lock().unwrap() = handle as usize;
            *i2.dll_fns.lock().unwrap() = Some((message, close));
            let _ = ready_tx.send(Ok(()));
            while let Ok(line) = rx.recv() {
                message(handle, line.as_ptr(), line.len());
            }
            *i2.dll_fns.lock().unwrap() = None;
            close(handle);
            i2.died("closed");
            // the DLL stays loaded: threads it started may still be finishing
            let _ = Box::from_raw(ctx);
        })
        .map_err(|e| e.to_string())?;
    match ready_rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(())) => Ok(inst),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(tf!("{0} took too long to load", m.name)),
    }
}

pub fn start(m: &Manifest, dir: &str) -> Result<Arc<Instance>, String> {
    match m.kind {
        Kind::Exe => start_exe(m, dir),
        Kind::Dll => start_dll(m, dir),
    }
}
