//! Voicemeeter Remote API (VoicemeeterRemote64.dll), loaded at runtime from
//! the folder in Voicemeeter's uninstall registry key. Never required: a
//! missing DLL or a stopped Voicemeeter just turns the integration off.
//!
//! Parameters are read into a `Snapshot` whenever VBVMR_IsParametersDirty
//! says something changed (polled by the mixer timer and by `master()`).
use super::Master;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::Mutex;
use std::time::Instant;

const UNINSTALL_KEY: &str = "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\VB:Voicemeeter {17359A74-1236-5467}";
const UNINSTALL_KEY_64: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\VB:Voicemeeter {17359A74-1236-5467}";

/// Voicemeeter edition (VBVMR_GetVoicemeeterType).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Standard,
    Banana,
    Potato,
}

impl Kind {
    pub fn from_type(t: i32) -> Option<Kind> {
        match t {
            1 => Some(Kind::Standard),
            2 => Some(Kind::Banana),
            3 | 6 => Some(Kind::Potato),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Standard => "Voicemeeter",
            Kind::Banana => "Voicemeeter Banana",
            Kind::Potato => "Voicemeeter Potato",
        }
    }
    /// (hardware strips, virtual strips, hardware buses, virtual buses)
    pub fn layout(self) -> (usize, usize, usize, usize) {
        match self {
            Kind::Standard => (2, 1, 1, 1),
            Kind::Banana => (3, 2, 3, 2),
            Kind::Potato => (5, 3, 5, 3),
        }
    }
    pub fn strips(self) -> usize {
        let (h, v, _, _) = self.layout();
        h + v
    }
    pub fn buses(self) -> usize {
        let (_, _, h, v) = self.layout();
        h + v
    }
    /// Bus names in index order: A1.. then B1.. ("A1", "B1" on the standard edition).
    pub fn bus_names(self) -> Vec<String> {
        let (_, _, ha, vb) = self.layout();
        (1..=ha).map(|i| format!("A{i}")).chain((1..=vb).map(|i| format!("B{i}"))).collect()
    }
    /// Name used when a strip has no label.
    pub fn strip_default_name(self, i: usize) -> String {
        let (h, _, _, _) = self.layout();
        if i < h {
            format!("Hardware Input {}", i + 1)
        } else {
            ["Voicemeeter VAIO", "Voicemeeter AUX", "Voicemeeter VAIO3"].get(i - h).copied().unwrap_or("Virtual Input").to_string()
        }
    }
    pub fn strip_is_virtual(self, i: usize) -> bool {
        i >= self.layout().0
    }
    pub fn bus_is_virtual(self, i: usize) -> bool {
        i >= self.layout().2
    }
    /// Index of the bus named "A1".."B3" in this edition (case-insensitive).
    pub fn bus_index(self, name: &str) -> Option<usize> {
        self.bus_names().iter().position(|b| b.eq_ignore_ascii_case(name.trim()))
    }
    /// Input level channels of strip `i` (first channel, count) for VBVMR_GetLevel
    /// types 0..2: hardware strips are stereo, virtual strips 8 channels.
    pub fn strip_channels(self, i: usize) -> (i32, i32) {
        let h = self.layout().0;
        if i < h {
            (2 * i as i32, 2)
        } else {
            (2 * h as i32 + 8 * (i - h) as i32, 8)
        }
    }
}

/// Output level channels of bus `i` (VBVMR_GetLevel type 3): 8 per bus.
pub fn bus_channels(i: usize) -> (i32, i32) {
    (8 * i as i32, 8)
}

pub fn strip_param(i: usize, p: &str) -> String {
    format!("Strip[{i}].{p}")
}
pub fn bus_param(i: usize, p: &str) -> String {
    format!("Bus[{i}].{p}")
}

/// VBVMR device types.
pub const DEV_MME: i32 = 1;
pub const DEV_WDM: i32 = 3;
pub const DEV_KS: i32 = 4;
pub const DEV_ASIO: i32 = 5;

pub fn dev_type_name(t: i32) -> &'static str {
    match t {
        DEV_MME => "MME",
        DEV_WDM => "WDM",
        DEV_KS => "KS",
        DEV_ASIO => "ASIO",
        _ => "",
    }
}

/// Parameter that selects a device: "Bus[0].device.wdm".
pub fn device_param(bus: bool, i: usize, dev_type: i32) -> Option<String> {
    let t = match dev_type {
        DEV_MME => "mme",
        DEV_WDM => "wdm",
        DEV_KS => "ks",
        DEV_ASIO if bus => "asio",
        _ => return None,
    };
    let p = format!("device.{t}");
    Some(if bus { bus_param(i, &p) } else { strip_param(i, &p) })
}

/// Index among the virtual strips that a Windows device feeds, from its
/// friendly name ("Voicemeeter Input (VB-Audio Voicemeeter VAIO)" -> 0,
/// "Voicemeeter AUX Input (...)" -> 1, "Voicemeeter VAIO3 Input (...)" -> 2).
pub fn virtual_input_of_device(name: &str) -> Option<usize> {
    let n = name.to_ascii_lowercase();
    let head = n.split(" (").next().unwrap_or(&n).trim();
    match head {
        "voicemeeter input" | "voicemeeter vaio" => Some(0),
        "voicemeeter aux input" | "voicemeeter aux" => Some(1),
        "voicemeeter vaio3 input" | "voicemeeter vaio3" => Some(2),
        _ => None,
    }
}

/// Folder of the Voicemeeter install from its UninstallString
/// ("C:\Program Files (x86)\VB\Voicemeeter\Voicemeeter8Setup.exe", maybe quoted).
pub fn dll_dir_from_uninstall(s: &str) -> Option<String> {
    let s = s.trim();
    let s = if let Some(rest) = s.strip_prefix('"') { rest.split('"').next().unwrap_or("") } else { s };
    let i = s.rfind('\\')?;
    if i == 0 {
        return None;
    }
    Some(s[..i].to_string())
}

// ------------------------------------------------------------------ DLL

type FnL = unsafe extern "system" fn() -> i32;
struct Api {
    login: FnL,
    logout: FnL,
    get_type: unsafe extern "system" fn(*mut i32) -> i32,
    dirty: FnL,
    get_float: unsafe extern "system" fn(*const u8, *mut f32) -> i32,
    get_string_w: unsafe extern "system" fn(*const u8, *mut u16) -> i32,
    set_float: unsafe extern "system" fn(*const u8, f32) -> i32,
    set_string_w: unsafe extern "system" fn(*const u8, *const u16) -> i32,
    get_level: unsafe extern "system" fn(i32, i32, *mut f32) -> i32,
    out_count: FnL,
    out_desc: unsafe extern "system" fn(i32, *mut i32, *mut u16, *mut u16) -> i32,
    in_count: FnL,
    in_desc: unsafe extern "system" fn(i32, *mut i32, *mut u16, *mut u16) -> i32,
}

fn dll_path() -> Option<String> {
    for k in [UNINSTALL_KEY, UNINSTALL_KEY_64] {
        if let Some(dir) = reg_get_string(HKEY_LOCAL_MACHINE, k, "UninstallString").and_then(|s| dll_dir_from_uninstall(&s)) {
            let p = join_path(&dir, "VoicemeeterRemote64.dll");
            if path_exists(&p) {
                return Some(p);
            }
        }
    }
    let p = expand_env("%ProgramFiles(x86)%\\VB\\Voicemeeter\\VoicemeeterRemote64.dll");
    path_exists(&p).then_some(p)
}

/// Is Voicemeeter installed (its remote DLL found)?
pub fn installed() -> bool {
    dll_path().is_some()
}

fn load() -> Option<Api> {
    let path = dll_path()?;
    unsafe {
        let m = LoadLibraryW(wz(&path).as_ptr());
        if m == 0 {
            return None;
        }
        let get = |n: &[u8]| -> Option<*const c_void> {
            let p = GetProcAddress(m, n.as_ptr());
            (!p.is_null()).then_some(p)
        };
        macro_rules! f {
            ($n:literal) => {
                std::mem::transmute::<*const c_void, _>(get(concat!($n, "\0").as_bytes())?)
            };
        }
        Some(Api {
            login: f!("VBVMR_Login"),
            logout: f!("VBVMR_Logout"),
            get_type: f!("VBVMR_GetVoicemeeterType"),
            dirty: f!("VBVMR_IsParametersDirty"),
            get_float: f!("VBVMR_GetParameterFloat"),
            get_string_w: f!("VBVMR_GetParameterStringW"),
            set_float: f!("VBVMR_SetParameterFloat"),
            set_string_w: f!("VBVMR_SetParameterStringW"),
            get_level: f!("VBVMR_GetLevel"),
            out_count: f!("VBVMR_Output_GetDeviceNumber"),
            out_desc: f!("VBVMR_Output_GetDeviceDescW"),
            in_count: f!("VBVMR_Input_GetDeviceNumber"),
            in_desc: f!("VBVMR_Input_GetDeviceDescW"),
        })
    }
}

fn cstr(s: &str) -> Vec<u8> {
    s.bytes().chain(Some(0)).collect()
}

// ------------------------------------------------------------------ state

#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub label: String,
    pub gain: f32,
    pub mute: bool,
    /// Routing to each bus, in `Kind::bus_names` order.
    pub routes: Vec<bool>,
    /// Selected device (hardware strips).
    pub device: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bus {
    pub label: String,
    pub gain: f32,
    pub mute: bool,
    pub device: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub kind: Kind,
    pub strips: Vec<Strip>,
    pub buses: Vec<Bus>,
}

impl Snapshot {
    pub fn strip_name(&self, i: usize) -> String {
        match self.strips.get(i) {
            Some(s) if !s.label.trim().is_empty() => s.label.trim().to_string(),
            _ => self.kind.strip_default_name(i),
        }
    }
    /// "A1", or "A1 · Speakers" when the bus has a label.
    pub fn bus_name(&self, i: usize) -> String {
        let n = self.kind.bus_names().get(i).cloned().unwrap_or_else(|| format!("Bus {}", i + 1));
        match self.buses.get(i) {
            Some(b) if !b.label.trim().is_empty() => format!("{n} \u{b7} {}", b.label.trim()),
            _ => n,
        }
    }
}

struct Vm {
    api: Option<Api>,
    loaded: bool,
    logged_in: bool,
    connected: bool,
    snap: Option<Snapshot>,
    last_poll: Option<Instant>,
    /// When something was last changed from here.
    last_set: Option<Instant>,
}
/// After a change of ours Voicemeeter still answers with the value from before for a moment. What it says
/// isn't read meanwhile: a slider being dragged would jump back and wait for it.
const SETTLE_MS: u128 = 250;

static VM: Mutex<Vm> = Mutex::new(Vm { api: None, loaded: false, logged_in: false, connected: false, snap: None, last_poll: None, last_set: None });

fn lock() -> std::sync::MutexGuard<'static, Vm> {
    VM.lock().unwrap_or_else(|e| e.into_inner())
}

fn enabled() -> bool {
    crate::config::get().vm_enabled
}

impl Vm {
    fn ensure(&mut self) -> bool {
        if !self.loaded {
            self.loaded = true;
            self.api = load();
        }
        let Some(api) = &self.api else { return false };
        if !self.logged_in {
            let r = unsafe { (api.login)() };
            if r < 0 {
                return false;
            }
            self.logged_in = true;
        }
        true
    }

    /// Poll IsParametersDirty and re-read everything when needed.
    fn poll(&mut self, force: bool) -> bool {
        if !self.ensure() {
            self.connected = false;
            self.snap = None;
            return false;
        }
        self.last_poll = Some(Instant::now());
        if !force && self.connected && self.last_set.is_some_and(|t| t.elapsed().as_millis() < SETTLE_MS) {
            return false;
        }
        let api = self.api.as_ref().unwrap();
        let d = unsafe { (api.dirty)() };
        if d < 0 {
            let changed = self.connected;
            self.connected = false;
            self.snap = None;
            return changed;
        }
        let mut t = 0i32;
        let kind = if unsafe { (api.get_type)(&mut t) } == 0 { Kind::from_type(t) } else { None };
        let Some(kind) = kind else {
            let changed = self.connected;
            self.connected = false;
            self.snap = None;
            return changed;
        };
        if d == 1 || force || !self.connected || self.snap.as_ref().is_none_or(|s| s.kind != kind) {
            let snap = read_snapshot(api, kind);
            let changed = self.snap.as_ref() != Some(&snap);
            self.snap = Some(snap);
            self.connected = true;
            return changed;
        }
        false
    }

    /// Poll at most every 100 ms (master() may be called on every paint).
    fn fresh(&mut self) -> Option<&Snapshot> {
        if self.last_poll.is_none_or(|t| t.elapsed().as_millis() >= 100) {
            self.poll(false);
        }
        if self.connected {
            self.snap.as_ref()
        } else {
            None
        }
    }
}

unsafe fn get_f(api: &Api, name: &str) -> Option<f32> {
    let mut v = 0f32;
    ((api.get_float)(cstr(name).as_ptr(), &mut v) == 0).then_some(v)
}
unsafe fn get_s(api: &Api, name: &str) -> String {
    let mut buf = [0u16; 512];
    if (api.get_string_w)(cstr(name).as_ptr(), buf.as_mut_ptr()) == 0 {
        from_wz(&buf)
    } else {
        String::new()
    }
}

fn read_snapshot(api: &Api, kind: Kind) -> Snapshot {
    let names = kind.bus_names();
    unsafe {
        let strips = (0..kind.strips())
            .map(|i| Strip {
                label: get_s(api, &strip_param(i, "Label")),
                gain: get_f(api, &strip_param(i, "Gain")).unwrap_or(0.0),
                mute: get_f(api, &strip_param(i, "Mute")).unwrap_or(0.0) >= 0.5,
                routes: names.iter().map(|b| get_f(api, &strip_param(i, b)).unwrap_or(0.0) >= 0.5).collect(),
                device: if kind.strip_is_virtual(i) { String::new() } else { get_s(api, &strip_param(i, "device.name")) },
            })
            .collect();
        let buses = (0..kind.buses())
            .map(|i| Bus {
                label: get_s(api, &bus_param(i, "Label")),
                gain: get_f(api, &bus_param(i, "Gain")).unwrap_or(0.0),
                mute: get_f(api, &bus_param(i, "Mute")).unwrap_or(0.0) >= 0.5,
                device: if kind.bus_is_virtual(i) { String::new() } else { get_s(api, &bus_param(i, "device.name")) },
            })
            .collect();
        Snapshot { kind, strips, buses }
    }
}

// ------------------------------------------------------------------ public API

/// Poll now; returns true when the parameters changed.
pub fn poll() -> bool {
    if !enabled() {
        return false;
    }
    lock().poll(false)
}

/// The current parameters (None when disabled or not running).
pub fn snapshot() -> Option<Snapshot> {
    if !enabled() {
        return None;
    }
    lock().fresh().cloned()
}

/// Read-only: log in and read everything (test hook / diagnostics).
pub fn probe() -> Option<Snapshot> {
    let mut v = lock();
    v.poll(true);
    if v.connected {
        v.snap.clone()
    } else {
        None
    }
}

/// Peak of a strip (post fader) or bus output, linear 0..1+.
pub fn level(bus: bool, kind: Kind, i: usize) -> f32 {
    let v = lock();
    let Some(api) = v.api.as_ref().filter(|_| v.connected) else { return 0.0 };
    let ((first, n), ty) = if bus { (bus_channels(i), 3) } else { (kind.strip_channels(i), 1) };
    let mut peak = 0f32;
    for c in first..first + n {
        let mut x = 0f32;
        if unsafe { (api.get_level)(ty, c, &mut x) } == 0 {
            peak = peak.max(x);
        }
    }
    peak
}

/// Audio devices Voicemeeter can use: (type, name). `output`: for buses.
pub fn devices(output: bool) -> Vec<(i32, String)> {
    let v = lock();
    let Some(api) = v.api.as_ref().filter(|_| v.connected) else { return vec![] };
    let mut out = vec![];
    unsafe {
        let n = if output { (api.out_count)() } else { (api.in_count)() };
        for i in 0..n.clamp(0, 256) {
            let mut t = 0i32;
            let mut name = [0u16; 512];
            let mut hw = [0u16; 512];
            let r = if output { (api.out_desc)(i, &mut t, name.as_mut_ptr(), hw.as_mut_ptr()) } else { (api.in_desc)(i, &mut t, name.as_mut_ptr(), hw.as_mut_ptr()) };
            if r == 0 {
                let s = from_wz(&name);
                if !s.is_empty() {
                    out.push((t, s));
                }
            }
        }
    }
    out
}

fn set_float(name: &str, val: f32) -> bool {
    let mut v = lock();
    let Some(api) = v.api.as_ref().filter(|_| v.connected) else { return false };
    let ok = unsafe { (api.set_float)(cstr(name).as_ptr(), val) == 0 };
    v.last_set = Some(Instant::now());
    ok
}

fn update(f: impl FnOnce(&mut Snapshot)) {
    if let Some(s) = lock().snap.as_mut() {
        f(s);
    }
}

pub fn set_strip_gain(i: usize, db: f32) {
    let db = db.clamp(super::MIN_DB, 12.0);
    if set_float(&strip_param(i, "Gain"), db) {
        update(|s| s.strips.get_mut(i).into_iter().for_each(|x| x.gain = db));
    }
}
pub fn set_strip_mute(i: usize, m: bool) {
    if set_float(&strip_param(i, "Mute"), m as i32 as f32) {
        update(|s| s.strips.get_mut(i).into_iter().for_each(|x| x.mute = m));
    }
}
/// Route strip `i` to bus number `b` (index into `Kind::bus_names`).
pub fn set_route(i: usize, b: usize, on: bool) {
    let Some(kind) = lock().snap.as_ref().map(|s| s.kind) else { return };
    let Some(name) = kind.bus_names().get(b).cloned() else { return };
    if set_float(&strip_param(i, &name), on as i32 as f32) {
        update(|s| {
            if let Some(r) = s.strips.get_mut(i).and_then(|x| x.routes.get_mut(b)) {
                *r = on;
            }
        });
    }
}
pub fn set_bus_gain(i: usize, db: f32) {
    let db = db.clamp(super::MIN_DB, 12.0);
    if set_float(&bus_param(i, "Gain"), db) {
        update(|s| s.buses.get_mut(i).into_iter().for_each(|x| x.gain = db));
    }
}
pub fn set_bus_mute(i: usize, m: bool) {
    if set_float(&bus_param(i, "Mute"), m as i32 as f32) {
        update(|s| s.buses.get_mut(i).into_iter().for_each(|x| x.mute = m));
    }
}
/// Select a device for a hardware strip / bus; empty name removes it.
pub fn set_device(bus: bool, i: usize, dev_type: i32, name: &str) -> bool {
    let Some(p) = device_param(bus, i, dev_type) else { return false };
    let v = lock();
    let Some(api) = v.api.as_ref().filter(|_| v.connected) else { return false };
    unsafe { (api.set_string_w)(cstr(&p).as_ptr(), wz(name).as_ptr()) == 0 }
}

// ------------------------------------------------------------------ master

/// (bus index, max gain dB) of the bus the master slider drives.
fn master_bus(kind: Kind) -> (usize, f32) {
    let c = crate::config::get();
    (kind.bus_index(&c.vm_master).unwrap_or(0), c.vm_max_gain as f32)
}

pub fn master() -> Option<Master> {
    let snap = snapshot()?;
    let (b, max) = master_bus(snap.kind);
    let bus = snap.buses.get(b)?;
    Some(Master { volume: super::db_to_slider(bus.gain, max), muted: bus.mute, label: format!("Voicemeeter {}", snap.bus_name(b)) })
}

/// Returns false when Voicemeeter is not in charge (the caller uses Windows).
#[allow(dead_code)] // via audio::set_master_*
pub fn set_master_volume(v: f32) -> bool {
    let Some(snap) = snapshot() else { return false };
    let (b, max) = master_bus(snap.kind);
    set_bus_gain(b, super::slider_to_db(v, max));
    if v > 0.0 && snap.buses.get(b).is_some_and(|x| x.mute) {
        set_bus_mute(b, false);
    }
    true
}
#[allow(dead_code)] // via audio::set_master_*
pub fn set_master_mute(m: bool) -> bool {
    let Some(snap) = snapshot() else { return false };
    let (b, _) = master_bus(snap.kind);
    set_bus_mute(b, m);
    true
}

/// Log out (process exit).
pub fn shutdown() {
    let mut v = lock();
    if v.logged_in {
        if let Some(api) = &v.api {
            unsafe { (api.logout)() };
        }
        v.logged_in = false;
        v.connected = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editions() {
        assert_eq!(Kind::from_type(1), Some(Kind::Standard));
        assert_eq!(Kind::from_type(2), Some(Kind::Banana));
        assert_eq!(Kind::from_type(3), Some(Kind::Potato));
        assert_eq!(Kind::from_type(6), Some(Kind::Potato));
        assert_eq!(Kind::from_type(0), None);
        assert_eq!((Kind::Standard.strips(), Kind::Standard.buses()), (3, 2));
        assert_eq!((Kind::Banana.strips(), Kind::Banana.buses()), (5, 5));
        assert_eq!((Kind::Potato.strips(), Kind::Potato.buses()), (8, 8));
        assert_eq!(Kind::Standard.bus_names(), vec!["A1", "B1"]);
        assert_eq!(Kind::Banana.bus_names(), vec!["A1", "A2", "A3", "B1", "B2"]);
        assert_eq!(Kind::Potato.bus_names(), vec!["A1", "A2", "A3", "A4", "A5", "B1", "B2", "B3"]);
        assert_eq!(Kind::Potato.bus_index("b1"), Some(5));
        assert_eq!(Kind::Banana.bus_index("A4"), None);
        assert_eq!(Kind::Standard.bus_index("B1"), Some(1));
        assert_eq!(Kind::Potato.strip_default_name(0), "Hardware Input 1");
        assert_eq!(Kind::Potato.strip_default_name(5), "Voicemeeter VAIO");
        assert_eq!(Kind::Potato.strip_default_name(7), "Voicemeeter VAIO3");
        assert_eq!(Kind::Banana.strip_default_name(4), "Voicemeeter AUX");
        assert_eq!(Kind::Standard.strip_default_name(2), "Voicemeeter VAIO");
        assert!(Kind::Banana.strip_is_virtual(3) && !Kind::Banana.strip_is_virtual(2));
        assert!(Kind::Potato.bus_is_virtual(5) && !Kind::Potato.bus_is_virtual(4));
        assert!(Kind::Standard.bus_is_virtual(1) && !Kind::Standard.bus_is_virtual(0));
    }

    #[test]
    fn level_channels() {
        // From the API documentation's channel tables.
        assert_eq!(Kind::Standard.strip_channels(1), (2, 2));
        assert_eq!(Kind::Standard.strip_channels(2), (4, 8));
        assert_eq!(Kind::Banana.strip_channels(3), (6, 8));
        assert_eq!(Kind::Banana.strip_channels(4), (14, 8));
        assert_eq!(Kind::Potato.strip_channels(4), (8, 2));
        assert_eq!(Kind::Potato.strip_channels(5), (10, 8));
        assert_eq!(Kind::Potato.strip_channels(7), (26, 8));
        assert_eq!(bus_channels(0), (0, 8));
        assert_eq!(bus_channels(7), (56, 8));
    }

    #[test]
    fn params() {
        assert_eq!(strip_param(3, "Gain"), "Strip[3].Gain");
        assert_eq!(strip_param(0, "B2"), "Strip[0].B2");
        assert_eq!(bus_param(1, "Mute"), "Bus[1].Mute");
        assert_eq!(device_param(true, 0, DEV_WDM).as_deref(), Some("Bus[0].device.wdm"));
        assert_eq!(device_param(false, 2, DEV_MME).as_deref(), Some("Strip[2].device.mme"));
        assert_eq!(device_param(false, 1, DEV_KS).as_deref(), Some("Strip[1].device.ks"));
        assert_eq!(device_param(true, 0, DEV_ASIO).as_deref(), Some("Bus[0].device.asio"));
        assert_eq!(device_param(false, 0, DEV_ASIO), None);
        assert_eq!(device_param(true, 0, 9), None);
        assert_eq!(cstr("Bus[0].Gain"), b"Bus[0].Gain\0".to_vec());
    }

    #[test]
    fn device_mapping() {
        assert_eq!(virtual_input_of_device("Voicemeeter Input (VB-Audio Voicemeeter VAIO)"), Some(0));
        assert_eq!(virtual_input_of_device("Voicemeeter AUX Input (VB-Audio Voicemeeter VAIO)"), Some(1));
        assert_eq!(virtual_input_of_device("Voicemeeter VAIO3 Input (VB-Audio Voicemeeter VAIO)"), Some(2));
        assert_eq!(virtual_input_of_device("Voicemeeter Out B1 (VB-Audio Voicemeeter VAIO)"), None);
        assert_eq!(virtual_input_of_device("Speakers (Focusrite USB Audio)"), None);
        assert_eq!(dll_dir_from_uninstall("C:\\Program Files (x86)\\VB\\Voicemeeter\\Voicemeeter8Setup.exe").as_deref(), Some("C:\\Program Files (x86)\\VB\\Voicemeeter"));
        assert_eq!(dll_dir_from_uninstall("\"C:\\VB\\Voicemeeter\\setup.exe\" /u").as_deref(), Some("C:\\VB\\Voicemeeter"));
        assert_eq!(dll_dir_from_uninstall("setup.exe"), None);
    }

    #[test]
    fn names() {
        let snap = Snapshot {
            kind: Kind::Banana,
            strips: vec![Strip { label: "Mic".into(), gain: 0.0, mute: false, routes: vec![false; 5], device: String::new() }, Strip { label: " ".into(), gain: 0.0, mute: false, routes: vec![false; 5], device: String::new() }],
            buses: vec![Bus { label: "Speakers".into(), gain: 0.0, mute: false, device: String::new() }, Bus { label: String::new(), gain: 0.0, mute: false, device: String::new() }],
        };
        assert_eq!(snap.strip_name(0), "Mic");
        assert_eq!(snap.strip_name(1), "Hardware Input 2");
        assert_eq!(snap.strip_name(3), "Voicemeeter VAIO");
        assert_eq!(snap.bus_name(0), "A1 \u{b7} Speakers");
        assert_eq!(snap.bus_name(1), "A2");
    }
}
