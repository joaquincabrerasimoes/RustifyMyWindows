//! `--settings-host`: a helper process that reads and changes Windows' settings
//! for the Control Panel (engine.rs is the other end).
//!
//! Every setting of Windows' Settings app is an object (`ISettingItem`) made by
//! the DLL its registry entry names. Those DLLs are not ours, so they run here:
//! one that crashes or hangs takes this process down, not the shell. Each DLL
//! gets its own thread, so a slow one doesn't hold up the others.
//!
//! JSON lines. In: {"op":"watch","s":[ids]}, {"op":"set","s":path,"t":n,"v":..},
//! {"op":"invoke","s":path}. Out: {"b":id} before and {"e":id} after code that
//! may crash, {"s":id,...} a setting's state (again whenever it changes),
//! {"r":path,"hr":n} the result of a change. The items of a collection have the
//! path "collection>item".
use crate::json::Json;
use crate::quick::winrt::{self, get_bool, get_i32, get_string, iid, HStr, HSTRING};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

const IID_SETTING: GUID = iid("40c037cc-d8bf-489e-8697-d66baa3221bf");
const IID_PROPERTYVALUE: GUID = iid("4bd682dd-7554-40e9-9a9b-82654ede7e62");
const IID_PROPERTYVALUE_STATICS: GUID = iid("629bdbc8-d932-4ff4-96b9-8d96c5c1e858");
const IID_VECTOR_OBJECT: GUID = iid("b32bdca4-5e52-5b27-bc5d-d66a1a268c2a");
const IID_VECTOR_SETTING: GUID = iid("c5267a7c-640e-5cfc-a7cc-401ccf426e36");
const MAX_ITEMS: u32 = 600;

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> HRESULT;
}
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: HANDLE, flags: u32) -> HMODULE;
}

/// Extra values the items of lists carry (names, publishers, sizes, icons...).
const EXTRA: &[&str] = &["DisplayName", "Name", "Title", "Status", "SecondaryDescription", "AdditionalDescription", "Publisher", "Version", "Size", "InstallDate", "IconPath", "LogoPath", "Icon", "ErrorText"];

enum Cmd {
    Watch(Vec<String>),
    Set(String, i64, Json),
    Invoke(String),
}

fn emit(j: Json) {
    let mut s = j.to_string();
    s.push('\n');
    let out = std::io::stdout();
    let mut o = out.lock();
    if o.write_all(s.as_bytes()).and_then(|_| o.flush()).is_err() {
        std::process::exit(0); // the Control Panel is gone
    }
}

pub fn dll_of(id: &str) -> Option<String> {
    let k = format!("SOFTWARE\\Microsoft\\SystemSettings\\SettingId\\{id}");
    reg_get_string(HKEY_LOCAL_MACHINE, &k, "DllPath").filter(|s| !s.is_empty()).map(|s| expand_env(&s))
}

/// `--one-by-one`: only one handler runs at a time, so a crash tells which it was.
static TURN: Mutex<()> = Mutex::new(());
static SERIAL: AtomicBool = AtomicBool::new(false);

fn send(workers: &mut HashMap<String, Sender<Cmd>>, dll: String, c: Cmd) {
    let tx = workers.entry(dll.clone()).or_insert_with(|| {
        let (tx, rx) = channel();
        std::thread::spawn(move || Worker::new(dll).run(rx));
        tx
    });
    let _ = tx.send(c);
}

pub fn run(one_by_one: bool) {
    // a crash in here is expected and handled by the other end: no message box about it
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | 0x0002 /*SEM_NOGPFAULTERRORBOX*/ | SEM_NOOPENFILEERRORBOX) };
    SERIAL.store(one_by_one, Ordering::Relaxed);
    let mut workers: HashMap<String, Sender<Cmd>> = HashMap::new();
    let mut dlls: HashMap<String, String> = HashMap::new();
    let input = std::io::stdin();
    for line in input.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(j) = crate::json::parse(&line) else { continue };
        let mut dll_for = |id: &str| -> Option<String> {
            let root = id.split('>').next().unwrap_or(id);
            if let Some(d) = dlls.get(root) {
                return Some(d.clone());
            }
            let d = dll_of(root)?.to_ascii_lowercase();
            dlls.insert(root.to_string(), d.clone());
            Some(d)
        };
        match j.str("op") {
            Some("watch") => {
                let mut by: HashMap<String, Vec<String>> = HashMap::new();
                for id in j.at("s").arr().iter().filter_map(|x| x.as_str()) {
                    match dll_for(id) {
                        Some(d) => by.entry(d).or_default().push(id.to_string()),
                        None => emit(Json::obj(vec![("s", id.into()), ("no", true.into())])),
                    }
                }
                // The threads that have nothing on this page stop looking.
                let idle: Vec<String> = workers.keys().filter(|k| !by.contains_key(*k)).cloned().collect();
                for d in idle {
                    let _ = workers[&d].send(Cmd::Watch(vec![]));
                }
                for (d, ids) in by {
                    send(&mut workers, d, Cmd::Watch(ids));
                }
            }
            Some("set") => {
                if let Some((s, d)) = j.str("s").and_then(|s| Some((s, dll_for(s)?))) {
                    send(&mut workers, d, Cmd::Set(s.to_string(), j.at("t").as_i64().unwrap_or(12), j.at("v").clone()));
                }
            }
            Some("invoke") => {
                if let Some((s, d)) = j.str("s").and_then(|s| Some((s, dll_for(s)?))) {
                    send(&mut workers, d, Cmd::Invoke(s.to_string()));
                }
            }
            _ => {}
        }
    }
    std::process::exit(0);
}

/// `--settings-apply <id> <type> <value>`, run elevated for a setting that
/// refused the change without administrator rights.
pub fn apply(id: &str, ptype: i64, value: &str) -> i32 {
    let Some(dll) = dll_of(id.split('>').next().unwrap_or(id)) else { return 2 };
    let mut w = Worker::new(dll);
    let root = id.split('>').next().unwrap_or(id).to_string();
    w.init();
    w.read(&root, true);
    std::thread::sleep(Duration::from_millis(700));
    w.read(&root, true);
    let v = match ptype {
        11 => (value == "true").into(),
        12 => value.into(),
        _ => value.parse::<f64>().unwrap_or(0.0).into(),
    };
    let hr = if ptype == 0 { w.invoke(id) } else { w.set(id, ptype, &v) };
    // Some handlers finish the change on a thread of their own.
    std::thread::sleep(Duration::from_millis(1500));
    (hr < 0) as i32
}

struct Worker {
    dll: String,
    get: Option<unsafe extern "system" fn(HSTRING, *mut *mut c_void, *mut c_void) -> HRESULT>,
    items: HashMap<String, Com>,
    watch: Vec<(String, bool, String)>, // id, a collection, last state sent
}

impl Worker {
    fn new(dll: String) -> Worker {
        Worker { dll, get: None, items: HashMap::new(), watch: vec![] }
    }

    fn init(&mut self) {
        unsafe {
            RoInitialize(1);
            let m = LoadLibraryExW(wz(&self.dll).as_ptr(), 0, 0);
            if m != 0 {
                let p = GetProcAddress(m, c"GetSetting".as_ptr() as *const _);
                self.get = (!p.is_null()).then(|| std::mem::transmute(p));
            }
        }
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        self.init();
        let mut tick = 0u32;
        loop {
            let wait = if self.watch.is_empty() { Duration::from_secs(3600) } else { Duration::from_millis(if tick < 8 { 250 } else { 1000 }) };
            match rx.recv_timeout(wait) {
                Ok(Cmd::Watch(ids)) => {
                    self.watch.clear();
                    tick = 0;
                    for id in ids {
                        if !SERIAL.load(Ordering::Relaxed) {
                            emit(Json::obj(vec![("b", id.as_str().into())]));
                        }
                        let (state, coll) = self.read(&id, true);
                        emit(state.clone());
                        emit(Json::obj(vec![("e", id.as_str().into())]));
                        self.watch.push((id, coll, state.to_string()));
                    }
                }
                Ok(Cmd::Set(path, t, v)) => {
                    emit(Json::obj(vec![("b", path.as_str().into())]));
                    let hr = self.set(&path, t, &v);
                    emit(Json::obj(vec![("r", path.as_str().into()), ("hr", (hr as i64).into())]));
                    emit(Json::obj(vec![("e", path.as_str().into())]));
                    tick = 0;
                }
                Ok(Cmd::Invoke(path)) => {
                    emit(Json::obj(vec![("b", path.as_str().into())]));
                    let hr = self.invoke(&path);
                    emit(Json::obj(vec![("r", path.as_str().into()), ("hr", (hr as i64).into())]));
                    emit(Json::obj(vec![("e", path.as_str().into())]));
                    tick = 0;
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            // Handlers load in the background and change behind our back: look again.
            tick += 1;
            let mut watch = std::mem::take(&mut self.watch);
            for (id, coll, last) in watch.iter_mut() {
                if *coll && tick > 8 && tick % 4 != 0 {
                    continue;
                }
                let (state, c) = self.read(id, true);
                *coll = c;
                let s = state.to_string();
                if s != *last {
                    *last = s;
                    emit(state);
                }
            }
            self.watch = watch;
        }
    }

    /// A setting's state, and whether it is a collection.
    fn read(&mut self, id: &str, top: bool) -> (Json, bool) {
        let serial = SERIAL.load(Ordering::Relaxed);
        let _turn = serial.then(|| TURN.lock().unwrap());
        if serial {
            emit(Json::obj(vec![("b", id.into())]));
        }
        let r = self.read_now(id, top);
        if serial {
            emit(Json::obj(vec![("e", id.into())]));
        }
        r
    }
    fn read_now(&mut self, id: &str, top: bool) -> (Json, bool) {
        if top && !self.items.contains_key(id) {
            let Some(get) = self.get else { return (Json::obj(vec![("s", id.into()), ("no", true.into())]), false) };
            let mut p = std::ptr::null_mut();
            let name = HStr::new(id);
            let hr = unsafe { get(name.0, &mut p, std::ptr::null_mut()) };
            if hr < 0 || p.is_null() {
                return (Json::obj(vec![("s", id.into()), ("no", true.into()), ("hr", (hr as i64).into())]), false);
            }
            self.items.insert(id.to_string(), Com(p));
        }
        let prefix = format!("{id}>");
        self.items.retain(|k, _| !k.starts_with(&prefix));
        let it = self.items.remove(id).unwrap();
        let mut j = self.describe(&it, id, 0);
        j.set("s", id.into());
        let coll = j.get("items").is_some();
        self.items.insert(id.to_string(), it);
        (j, coll)
    }

    fn describe(&mut self, it: &Com, path: &str, depth: u32) -> Json {
        let mut o = vec![
            ("t", Json::from(get_i32(it, 7).unwrap_or(0) as i64)),
            ("on", get_bool(it, 9).unwrap_or(false).into()),
            ("ok", get_bool(it, 10).unwrap_or(false).into()),
        ];
        if get_bool(it, 8) == Some(true) {
            o.push(("pol", true.into()));
        }
        if get_bool(it, 12) == Some(true) {
            o.push(("busy", true.into()));
        }
        let d = get_string(it, 11);
        if !d.is_empty() {
            o.push(("d", d.into()));
        }
        if let Some(v) = value(it, 13, "Value") {
            match unbox(&v) {
                Some((t, j)) => {
                    o.push(("pt", t.into()));
                    o.push(("v", j));
                }
                None => {
                    if let Some(list) = vector(&v) {
                        let mut out = vec![];
                        if depth < 3 {
                            for (i, e) in list.into_iter().enumerate() {
                                if let Some((_, j)) = unbox(&e) {
                                    out.push(Json::obj(vec![("d", j)]));
                                    continue;
                                }
                                let Some(e) = (unsafe { e.query(&IID_SETTING) }) else { continue };
                                let mut key = get_string(&e, 6);
                                if key.is_empty() {
                                    key = format!("#{i}");
                                }
                                let mut p = format!("{path}>{key}");
                                if self.items.contains_key(&p) {
                                    p = format!("{p}#{i}");
                                }
                                let mut j = self.describe(&e, &p, depth + 1);
                                j.set("s", p.as_str().into());
                                self.items.insert(p, e);
                                out.push(j);
                            }
                        }
                        o.push(("items", Json::Arr(out)));
                    }
                }
            }
        }
        if let Some(l) = value(it, 13, "PossibleValues").and_then(|v| vector(&v)) {
            let opts: Vec<Json> = l.iter().map(|e| unbox(e).map(|x| x.1).or_else(|| unsafe { e.query(&IID_SETTING) }.map(|s| get_string(&s, 11).into())).unwrap_or(Json::Null)).collect();
            if !opts.is_empty() {
                o.push(("opts", Json::Arr(opts)));
            }
        }
        for (k, n) in [("min", "MinValue"), ("max", "MaxValue")] {
            if let Some((t, j)) = value(it, 13, n).or_else(|| value(it, 15, n)).and_then(|v| unbox(&v)) {
                if t < 10 {
                    o.push((k, j));
                }
            }
        }
        if depth > 0 {
            for n in EXTRA {
                if let Some((t, j)) = value(it, 13, n).and_then(|v| unbox(&v)) {
                    if t != 12 || j.as_str().is_some_and(|s| !s.is_empty()) {
                        o.push((*n, j));
                    }
                }
            }
        }
        Json::obj(o)
    }

    fn set(&mut self, path: &str, t: i64, v: &Json) -> HRESULT {
        let Some(it) = self.items.get(path) else { return -2147024894 /*ERROR_FILE_NOT_FOUND*/ };
        let Some(b) = make_box(t, v) else { return -2147467259 /*E_FAIL*/ };
        let name = HStr::new(tr!("Value"));
        let f: unsafe extern "system" fn(*mut c_void, HSTRING, *mut c_void) -> HRESULT = unsafe { it.f(14) };
        unsafe { f(it.0, name.0, b.0) }
    }

    fn invoke(&mut self, path: &str) -> HRESULT {
        let Some(it) = self.items.get(path) else { return -2147024894 };
        #[repr(C)]
        struct Rect(f32, f32, f32, f32);
        let r = Rect(0.0, 0.0, 0.0, 0.0);
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *const Rect) -> HRESULT = unsafe { it.f(17) };
        unsafe { f(it.0, std::ptr::null_mut(), &r) }
    }
}

/// GetValue (slot 13) or GetProperty (15) by name.
fn value(it: &Com, slot: usize, name: &str) -> Option<Com> {
    let n = HStr::new(name);
    winrt::get_obj_with(it, slot, n.0)
}

/// The type (Windows.Foundation.PropertyType) and value of a boxed scalar.
fn unbox(v: &Com) -> Option<(i64, Json)> {
    let p = unsafe { v.query(&IID_PROPERTYVALUE) }?;
    let t = get_i32(&p, 6)?;
    fn num<T: Default + Copy>(p: &Com, slot: usize) -> T {
        let mut v = T::default();
        let f: unsafe extern "system" fn(*mut c_void, *mut T) -> HRESULT = unsafe { p.f(slot) };
        unsafe { f(p.0, &mut v) };
        v
    }
    let j: Json = match t {
        1 => (num::<u8>(&p, 8) as i64).into(),
        2 => (num::<i16>(&p, 9) as i64).into(),
        3 => (num::<u16>(&p, 10) as i64).into(),
        4 => (num::<i32>(&p, 11) as i64).into(),
        5 => num::<u32>(&p, 12).into(),
        6 => num::<i64>(&p, 13).into(),
        7 => (num::<u64>(&p, 14) as i64).into(),
        8 => (num::<f32>(&p, 15) as f64).into(),
        9 => num::<f64>(&p, 16).into(),
        11 => (num::<u8>(&p, 18) != 0).into(),
        12 => get_string(&p, 19).into(),
        _ => return None,
    };
    Some((t as i64, j))
}

fn make_box(t: i64, v: &Json) -> Option<Com> {
    let st = winrt::factory("Windows.Foundation.PropertyValue", &IID_PROPERTYVALUE_STATICS)?;
    let n = match v {
        Json::Num(n) => *n,
        Json::Bool(b) => *b as i32 as f64,
        _ => 0.0,
    };
    unsafe fn call<T>(st: &Com, slot: usize, v: T) -> Option<Com> {
        let f: unsafe extern "system" fn(*mut c_void, T, *mut *mut c_void) -> HRESULT = st.f(slot);
        let mut p = std::ptr::null_mut();
        (f(st.0, v, &mut p) >= 0 && !p.is_null()).then(|| Com(p))
    }
    unsafe {
        match t {
            1 => call(&st, 7, n as u8),
            2 => call(&st, 8, n as i16),
            3 => call(&st, 9, n as u16),
            4 => call(&st, 10, n as i32),
            5 => call(&st, 11, n as u32),
            6 => call(&st, 12, n as i64),
            7 => call(&st, 13, n as u64),
            8 => call(&st, 14, n as f32),
            9 => call(&st, 15, n),
            11 => call(&st, 17, (n != 0.0) as u8),
            _ => {
                let h = HStr::new(v.as_str().unwrap_or(""));
                call(&st, 18, h.0)
            }
        }
    }
}

fn vector(v: &Com) -> Option<Vec<Com>> {
    let l = unsafe { v.query(&IID_VECTOR_OBJECT).or_else(|| v.query(&IID_VECTOR_SETTING)) }?;
    let mut n = 0u32;
    let size: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT = unsafe { l.f(7) };
    let at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { l.f(6) };
    if unsafe { size(l.0, &mut n) } < 0 {
        return None;
    }
    let mut out = vec![];
    for i in 0..n.min(MAX_ITEMS) {
        let mut p = std::ptr::null_mut();
        if unsafe { at(l.0, i, &mut p) } >= 0 && !p.is_null() {
            out.push(Com(p));
        }
    }
    Some(out)
}
