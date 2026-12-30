//! Voicemeeter Remote API (VoicemeeterRemote64.dll), loaded from the folder in Voicemeeter's
//! uninstall registry key.
//!
//! Parameters are read into a `Snapshot` whenever VBVMR_IsParametersDirty says something changed.
//! Only the plugin's own thread calls anything here.
use crate::win::{from_wide, reg_str, wz, HKLM};
use std::ffi::c_void;
use std::path::Path;
use std::time::Instant;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(m: isize, name: *const u8) -> *const c_void;
}

/// Lowest and highest gain of a fader (dB).
pub const MIN_DB: f32 = -60.0;
pub const MAX_DB: f32 = 12.0;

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
            1 | 4 => Some(Kind::Standard),
            2 | 5 => Some(Kind::Banana),
            3 | 6 => Some(Kind::Potato),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Standard => tr!("Voicemeeter"),
            Kind::Banana => tr!("Voicemeeter Banana"),
            Kind::Potato => tr!("Voicemeeter Potato"),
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
    /// Short: a column is narrow, and the panel says whose it is.
    pub fn strip_default_name(self, i: usize) -> String {
        let (h, _, _, _) = self.layout();
        if i < h {
            tf!("Input {0}", i + 1)
        } else {
            ["VAIO", "AUX", "VAIO3"].get(i - h).copied().unwrap_or(tr!("Virtual Input")).to_string()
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
    format!("Strip[{0}].{1}", i, p)
}
pub fn bus_param(i: usize, p: &str) -> String {
    format!("Bus[{0}].{1}", i, p)
}

fn param(bus: bool, i: usize, p: &str) -> String {
    if bus { bus_param(i, p) } else { strip_param(i, p) }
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
    let p = format!("device.{0}", t);
    Some(param(bus, i, &p))
}

/// The Windows output devices that play into the virtual strip `n` (counted among the virtual ones).
pub fn devices_of_input(n: usize) -> &'static [&'static str] {
    match n {
        0 => &["Voicemeeter Input", "Voicemeeter VAIO"],
        1 => &["Voicemeeter AUX Input", "Voicemeeter AUX"],
        2 => &["Voicemeeter VAIO3 Input", "Voicemeeter VAIO3"],
        _ => &[],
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
    run: unsafe extern "system" fn(i32) -> i32,
}

fn folder() -> Option<String> {
    let has = |d: &String| Path::new(d).join("VoicemeeterRemote64.dll").is_file();
    [UNINSTALL_KEY, UNINSTALL_KEY_64]
        .iter()
        .filter_map(|k| reg_str(HKLM, k, "UninstallString"))
        .filter_map(|s| dll_dir_from_uninstall(&s))
        .chain(std::env::var("ProgramFiles(x86)").ok().map(|p| format!("{p}\\VB\\Voicemeeter")))
        .find(has)
}

/// Is Voicemeeter installed (its remote DLL found)?
pub fn installed() -> bool {
    folder().is_some()
}

fn load() -> Option<Api> {
    let path = format!("{}\\VoicemeeterRemote64.dll", folder()?);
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
            run: f!("VBVMR_RunVoicemeeter"),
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
        let n = self.kind.bus_names().get(i).cloned().unwrap_or_else(|| tf!("Bus {0}", i + 1));
        match self.buses.get(i) {
            Some(b) if !b.label.trim().is_empty() => format!("{n} \u{b7} {}", b.label.trim()),
            _ => n,
        }
    }
}

/// The connection.
#[derive(Default)]
pub struct Vm {
    api: Option<Api>,
    logged_in: bool,
    connected: bool,
    snap: Option<Snapshot>,
    /// When something was last changed from here.
    last_set: Option<Instant>,
}
/// After a change of ours Voicemeeter still answers with the value from before for a moment. What it says
/// isn't read meanwhile: a slider being dragged would jump back and wait for it.
const SETTLE_MS: u128 = 250;

impl Vm {
    fn ensure(&mut self) -> bool {
        if self.api.is_none() {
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

    /// Ask whether something changed, and read everything again if so. True when it is different.
    pub fn poll(&mut self) -> bool {
        if !self.ensure() {
            self.snap = None;
            return std::mem::take(&mut self.connected);
        }
        if self.connected && self.last_set.is_some_and(|t| t.elapsed().as_millis() < SETTLE_MS) {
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
        if d == 1 || !self.connected || self.snap.as_ref().is_none_or(|s| s.kind != kind) {
            let snap = read_snapshot(api, kind);
            let changed = self.snap.as_ref() != Some(&snap);
            self.snap = Some(snap);
            self.connected = true;
            return changed;
        }
        false
    }

    /// None while Voicemeeter isn't running.
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snap.as_ref().filter(|_| self.connected)
    }
    fn api(&self) -> Option<&Api> {
        self.api.as_ref().filter(|_| self.connected)
    }

    /// Peak of a strip (post fader) or bus output, linear 0..1+.
    pub fn level(&self, bus: bool, kind: Kind, i: usize) -> f32 {
        let Some(api) = self.api() else { return 0.0 };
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
    pub fn devices(&self, output: bool) -> Vec<(i32, String)> {
        let Some(api) = self.api() else { return vec![] };
        let mut out = vec![];
        let (count, desc) = if output { (api.out_count, api.out_desc) } else { (api.in_count, api.in_desc) };
        unsafe {
            for i in 0..count().clamp(0, 256) {
                let mut t = 0i32;
                let mut name = [0u16; 512];
                let mut hw = [0u16; 512];
                if desc(i, &mut t, name.as_mut_ptr(), hw.as_mut_ptr()) == 0 && name[0] != 0 {
                    out.push((t, from_wide(&name)));
                }
            }
        }
        out
    }

    fn set_float(&mut self, name: &str, val: f32) -> bool {
        let Some(api) = self.api() else { return false };
        let ok = unsafe { (api.set_float)(cstr(name).as_ptr(), val) == 0 };
        self.last_set = Some(Instant::now());
        ok
    }

    pub fn set_gain(&mut self, bus: bool, i: usize, db: f32) {
        let db = db.clamp(MIN_DB, MAX_DB);
        if self.set_float(&param(bus, i, "Gain"), db) {
            if let Some(s) = &mut self.snap {
                let gain = if bus { s.buses.get_mut(i).map(|b| &mut b.gain) } else { s.strips.get_mut(i).map(|x| &mut x.gain) };
                gain.into_iter().for_each(|g| *g = db);
            }
        }
    }
    pub fn set_mute(&mut self, bus: bool, i: usize, on: bool) {
        if self.set_float(&param(bus, i, "Mute"), on as i32 as f32) {
            if let Some(s) = &mut self.snap {
                let mute = if bus { s.buses.get_mut(i).map(|b| &mut b.mute) } else { s.strips.get_mut(i).map(|x| &mut x.mute) };
                mute.into_iter().for_each(|m| *m = on);
            }
        }
    }
    /// Send strip `i` to the bus called "A1".."B3", or not.
    pub fn set_route(&mut self, i: usize, bus: &str, on: bool) {
        let Some(b) = self.snap.as_ref().and_then(|s| s.kind.bus_index(bus)) else { return };
        if self.set_float(&strip_param(i, &bus.to_ascii_uppercase()), on as i32 as f32) {
            self.snap.iter_mut().filter_map(|s| s.strips.get_mut(i)?.routes.get_mut(b)).for_each(|r| *r = on);
        }
    }
    /// Select a device for a hardware strip / bus; empty name removes it.
    pub fn set_device(&mut self, bus: bool, i: usize, dev_type: i32, name: &str) {
        let (Some(p), Some(api)) = (device_param(bus, i, dev_type), self.api()) else { return };
        unsafe { (api.set_string_w)(cstr(&p).as_ptr(), wz(name).as_ptr()) };
    }
    /// "Show", "Restart": Voicemeeter's window comes up, its audio engine starts again.
    pub fn command(&mut self, name: &str) {
        self.set_float(&format!("Command.{name}"), 1.0);
    }

    /// Start Voicemeeter: the largest edition that is installed.
    pub fn start(&mut self) {
        if !self.ensure() {
            return;
        }
        let (Some(api), Some(dir)) = (&self.api, folder()) else { return };
        let editions = [("voicemeeter8x64.exe", 6), ("voicemeeter8.exe", 3), ("voicemeeterpro_x64.exe", 5), ("voicemeeterpro.exe", 2), ("voicemeeter_x64.exe", 4), ("voicemeeter.exe", 1)];
        if let Some((_, n)) = editions.iter().find(|(f, _)| Path::new(&dir).join(f).is_file()) {
            unsafe { (api.run)(*n) };
        }
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        if let Some(api) = self.api.as_ref().filter(|_| self.logged_in) {
            unsafe { (api.logout)() };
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
        from_wide(&buf)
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
        assert_eq!(Kind::Potato.strip_default_name(0), "Input 1");
        assert_eq!(Kind::Potato.strip_default_name(5), "VAIO");
        assert_eq!(Kind::Potato.strip_default_name(7), "VAIO3");
        assert_eq!(Kind::Banana.strip_default_name(4), "AUX");
        assert_eq!(Kind::Standard.strip_default_name(2), "VAIO");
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
        assert_eq!(snap.strip_name(1), "Input 2");
        assert_eq!(snap.strip_name(3), "VAIO");
        assert_eq!(snap.bus_name(0), "A1 \u{b7} Speakers");
        assert_eq!(snap.bus_name(1), "A2");
    }
}
