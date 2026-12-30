//! Rusty Explorer plugin SDK for Rust: the JSON-RPC plumbing of both transports.
//!
//! No crates: include it with its two shared helpers,
//!
//! ```ignore
//! #[path = "../../../shared/json.rs"] mod json;
//! #[path = "../../../shared/http.rs"] mod http;   // when the plugin uses HTTP
//! #[macro_use]
//! #[path = "../../sdk/rpc.rs"] mod rpc;
//! ```
//!
//! then implement [`Plugin`] and either call [`run_exe`] from `main` (an exe plugin) or write
//! `export_plugin!(MyPlugin::new());` at the crate root of a `cdylib` (a DLL plugin).
//! The protocol itself is in docs/plugins.md; any language can speak it.
#![allow(dead_code)]

use crate::json::{self, Json};
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a plugin does. Handlers may run on several threads at once (exe plugins answer each
/// request on a thread of its own), so keep state behind a `Mutex`.
pub trait Plugin: Send + Sync + 'static {
    /// `initialize`: `params` has api, host, host_version, role, plugin_dir, data_dir, settings.
    /// Answer `{"capabilities": {...}}`.
    fn initialize(&self, host: &Arc<Host>, params: &Json) -> Result<Json, String>;
    /// Any other request from Rusty Explorer (`sidebar.items`, `columns.values`, `calendar.*`,
    /// `action`...). Unknown methods should answer an error.
    fn request(&self, host: &Arc<Host>, method: &str, params: &Json) -> Result<Json, String>;
    /// Notifications (`settings.changed`, `shutdown`).
    fn notification(&self, _host: &Arc<Host>, _method: &str, _params: &Json) {}
}

pub type SendFn = unsafe extern "C" fn(ctx: *mut c_void, msg: *const u8, len: usize);

enum Wire {
    Stdout(Mutex<std::io::Stdout>),
    Dll { send: SendFn, ctx: usize },
}

/// Rusty Explorer, as seen from the plugin: requests and notifications to it.
pub struct Host {
    wire: Wire,
    pending: Mutex<HashMap<u64, Sender<Result<Json, String>>>>,
    next: AtomicU64,
    stopping: AtomicBool,
    /// From `initialize`.
    pub info: Mutex<Json>,
}

impl Host {
    fn new(wire: Wire) -> Host {
        Host { wire, pending: Mutex::new(HashMap::new()), next: AtomicU64::new(1), stopping: AtomicBool::new(false), info: Mutex::new(Json::Null) }
    }

    fn write(&self, line: String) -> bool {
        match &self.wire {
            Wire::Stdout(o) => {
                let mut o = o.lock().unwrap();
                o.write_all(line.as_bytes()).and_then(|_| o.write_all(b"\n")).and_then(|_| o.flush()).is_ok()
            }
            Wire::Dll { send, ctx } => {
                unsafe { send(*ctx as *mut c_void, line.as_ptr(), line.len()) };
                true
            }
        }
    }

    /// A request to Rusty Explorer (`secret.get`, ...); waits up to 30 s for the answer.
    pub fn request(&self, method: &str, params: Json) -> Result<Json, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = channel();
        self.pending.lock().unwrap().insert(id, tx);
        let msg = Json::obj(vec![("jsonrpc", "2.0".into()), ("id", (id as i64).into()), ("method", method.into()), ("params", params)]);
        if !self.write(msg.to_string()) {
            self.pending.lock().unwrap().remove(&id);
            return Err(tr!("Rusty Explorer is gone").into());
        }
        // DLL: the answer came in before `send` returned
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(r) => r,
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(tf!("no answer to {0}", method))
            }
        }
    }

    pub fn notify(&self, method: &str, params: Json) {
        let msg = Json::obj(vec![("jsonrpc", "2.0".into()), ("method", method.into()), ("params", params)]);
        self.write(msg.to_string());
    }

    // ---- the host's methods, typed

    /// A line in Rusty Explorer's log. `level`: error, warn, info, debug, trace.
    pub fn log(&self, level: &str, message: &str) {
        self.notify("log", Json::obj(vec![("level", level.into()), ("message", message.into())]));
    }
    /// The status line shown under the plugin in Control Panel > Rustify My Windows > Plugins ("Signed in as ...").
    pub fn status(&self, text: &str) {
        self.notify("status", Json::obj(vec![("text", text.into())]));
    }
    /// A Rusty Explorer notification; `open` is a path or URL opened when it's clicked.
    pub fn toast(&self, title: &str, message: &str, open: &str) {
        self.notify("notify", Json::obj(vec![("title", title.into()), ("message", message.into()), ("open", open.into())]));
    }
    /// Ask Rusty Explorer to reload what the plugin shows: "sidebar", "columns", "calendar".
    pub fn refresh(&self, what: &[&str]) {
        self.notify("refresh", Json::obj(vec![("what", Json::Arr(what.iter().map(|w| (*w).into()).collect()))]));
    }
    /// Replace the capabilities given by `initialize`.
    pub fn capabilities(&self, caps: Json) {
        self.notify("capabilities", Json::obj(vec![("capabilities", caps)]));
    }
    /// A secret kept encrypted for this user (DPAPI) by Rusty Explorer.
    pub fn secret(&self, key: &str) -> Option<String> {
        self.request("secret.get", Json::obj(vec![("key", key.into())])).ok().and_then(|v| v.as_str().map(str::to_string))
    }
    /// Store (Some) or forget (None) a secret.
    pub fn set_secret(&self, key: &str, value: Option<&str>) {
        let _ = self.request("secret.set", Json::obj(vec![("key", key.into()), ("value", value.map(Json::from).unwrap_or(Json::Null))]));
    }
    /// Change one of the plugin's own settings (shown in its Settings form).
    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.try_set_setting(key, value);
    }
    /// The same, with Rusty Explorer's reason when it doesn't take the value: an `account` that is
    /// already signed in in another copy of the plugin.
    pub fn try_set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.request("settings.set", Json::obj(vec![("key", key.into()), ("value", value.into())]))?;
        let mut info = self.info.lock().unwrap();
        let mut s = info.at("settings").clone();
        s.set(key, value.into());
        info.set("settings", s);
        Ok(())
    }
    /// Open a URL in the user's browser.
    pub fn open_url(&self, url: &str) -> Result<(), String> {
        self.request("open_url", Json::obj(vec![("url", url.into())])).map(|_| ())
    }
    /// Show a folder, or a file in its folder, in Rusty Explorer.
    pub fn open_path(&self, path: &str) -> Result<(), String> {
        self.request("open_path", Json::obj(vec![("path", path.into())])).map(|_| ())
    }
    /// Show the Plugins page of the Control Panel.
    pub fn open_settings(&self) -> Result<(), String> {
        self.request("open_settings", Json::Obj(vec![])).map(|_| ())
    }
    /// The plugin's settings as Rusty Explorer gave them last (`initialize`, `settings.changed`).
    /// A toggle is "1" or "0".
    pub fn setting(&self, key: &str) -> String {
        match self.info.lock().unwrap().at("settings").at(key) {
            Json::Bool(on) => if *on { "1" } else { "0" }.to_string(),
            v => v.as_str().unwrap_or("").to_string(),
        }
    }
    /// The folder the plugin may write to.
    pub fn data_dir(&self) -> String {
        self.info.lock().unwrap().str("data_dir").unwrap_or("").to_string()
    }
    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// A message from Rusty Explorer. `threaded`: answer requests on threads of their own.
    fn on_message(self: &Arc<Self>, plugin: &Arc<dyn Plugin>, line: &str, threaded: bool) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let Ok(msg) = json::parse(line) else { return };
        let id = msg.get("id").cloned();
        let Some(method) = msg.str("method").map(str::to_string) else {
            // an answer to one of our requests
            if let Some(n) = id.as_ref().and_then(|i| i.as_i64()) {
                if let Some(tx) = self.pending.lock().unwrap().remove(&(n as u64)) {
                    let _ = tx.send(match msg.get("error") {
                        Some(e) => Err(e.str("message").unwrap_or("error").to_string()),
                        None => Ok(msg.at("result").clone()),
                    });
                }
            }
            return;
        };
        let params = msg.at("params").clone();
        if method == "initialize" || method == "settings.changed" {
            let mut info = self.info.lock().unwrap();
            if method == "initialize" {
                *info = params.clone();
            } else {
                info.set("settings", params.at("settings").clone());
            }
        }
        if method == "shutdown" {
            self.stopping.store(true, Ordering::SeqCst);
        }
        let Some(id) = id else {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| plugin.notification(self, &method, &params)));
            return;
        };
        let (h, p) = (self.clone(), plugin.clone());
        let run = move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if method == "initialize" {
                    p.initialize(&h, &params)
                } else {
                    p.request(&h, &method, &params)
                }
            }))
            .unwrap_or_else(|_| Err(tf!("the plugin failed in {0}", method)));
            let reply = match r {
                Ok(v) => Json::obj(vec![("jsonrpc", "2.0".into()), ("id", id), ("result", v)]),
                Err(e) => Json::obj(vec![("jsonrpc", "2.0".into()), ("id", id), ("error", Json::obj(vec![("code", (-32000i64).into()), ("message", e.into())]))]),
            };
            h.write(reply.to_string());
        };
        if threaded {
            std::thread::spawn(run);
        } else {
            run();
        }
    }
}

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, flags: u32) -> i32;
}

/// `main` of an exe plugin: talks with Rusty Explorer over stdin/stdout until it closes them or
/// sends `shutdown`.
pub fn run_exe<P: Plugin>(plugin: P) {
    if !std::env::args().any(|a| a == "--rusty-plugin") {
        let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let text = w(tr!("This is a Rusty Explorer plugin. Rusty Explorer starts it: turn it on in Control Panel > Rustify My Windows > Plugins."));
        unsafe { MessageBoxW(0, text.as_ptr(), w("Rusty Explorer plugin").as_ptr(), 0x40) };
        return;
    }
    let host = Arc::new(Host::new(Wire::Stdout(Mutex::new(std::io::stdout()))));
    let plugin: Arc<dyn Plugin> = Arc::new(plugin);
    let stdin = std::io::stdin();
    let mut line = String::new();
    let mut r = stdin.lock();
    loop {
        line.clear();
        match r.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => host.on_message(&plugin, &line, true),
        }
        if host.stopping() {
            break;
        }
    }
    host.stopping.store(true, Ordering::SeqCst);
}

/// A host with nobody behind it, for a plugin that draws itself with made-up data.
pub fn nobody() -> Arc<Host> {
    Arc::new(Host::new(Wire::Stdout(Mutex::new(std::io::stdout()))))
}

/// The instance handed to Rusty Explorer by a DLL plugin.
pub struct DllInstance {
    host: Arc<Host>,
    plugin: Arc<dyn Plugin>,
}

pub unsafe fn dll_open(api: u32, send: SendFn, ctx: *mut c_void, make: impl FnOnce() -> Arc<dyn Plugin>) -> *mut c_void {
    if api < 1 {
        return std::ptr::null_mut();
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)) {
        Ok(plugin) => Box::into_raw(Box::new(DllInstance { host: Arc::new(Host::new(Wire::Dll { send, ctx: ctx as usize })), plugin })) as *mut c_void,
        Err(_) => std::ptr::null_mut(),
    }
}

/// A message: requests from Rusty Explorer (on the plugin's own thread, answered there, in
/// order), or the answer to one of our requests (on the thread that is waiting for it).
pub unsafe fn dll_message(inst: *mut c_void, msg: *const u8, len: usize) {
    if inst.is_null() || msg.is_null() {
        return;
    }
    let i = &*(inst as *const DllInstance);
    let text = String::from_utf8_lossy(std::slice::from_raw_parts(msg, len)).into_owned();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for l in text.lines() {
            i.host.on_message(&i.plugin, l, false);
        }
    }));
}

pub unsafe fn dll_close(inst: *mut c_void) {
    if !inst.is_null() {
        let i = Box::from_raw(inst as *mut DllInstance);
        i.host.stopping.store(true, Ordering::SeqCst);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| i.plugin.notification(&i.host, "shutdown", &Json::Null)));
    }
}

/// The three exports of a DLL plugin, at the crate root: `export_plugin!(MyPlugin::new());`
macro_rules! export_plugin {
    ($make:expr) => {
        #[no_mangle]
        pub unsafe extern "C" fn rusty_plugin_open(api: u32, send: crate::rpc::SendFn, ctx: *mut std::ffi::c_void) -> *mut std::ffi::c_void {
            crate::rpc::dll_open(api, send, ctx, || std::sync::Arc::new($make))
        }
        #[no_mangle]
        pub unsafe extern "C" fn rusty_plugin_message(inst: *mut std::ffi::c_void, msg: *const u8, len: usize) {
            crate::rpc::dll_message(inst, msg, len)
        }
        #[no_mangle]
        pub unsafe extern "C" fn rusty_plugin_close(inst: *mut std::ffi::c_void) {
            crate::rpc::dll_close(inst)
        }
    };
}
