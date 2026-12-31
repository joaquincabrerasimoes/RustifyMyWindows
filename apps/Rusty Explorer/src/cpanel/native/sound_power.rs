//! Settings > Sound (devices and their properties, app volumes, sound scheme)
//! and Settings > Power & battery (power mode and plan, timeouts, buttons,
//! energy saver, battery, presence sensing).
use super::*;
use crate::audio::{self, core as wca};
use crate::cpanel::catalog::parse_spec;
use crate::cpanel::sysdata;
use crate::dialogs;
use crate::quick::winrt;
use core::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

mod energy;
mod levels;

const AREA: &str = "sound_power";

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    Some(match key {
        "Audio2" => Box::new(Sound::new(hwnd, View::Main)),
        "AudioDevices2" => Box::new(Sound::new(hwnd, View::Devices)),
        "AudioMixer2" => Box::new(Sound::new(hwnd, View::Mixer)),
        "AudioSoundscape" => Box::new(Scheme { live: Live::new(hwnd, 0, |_, _| load_scheme()) }),
        "PowerAndBattery" => Box::new(Power::new(hwnd, PView::Main)),
        "EnergySaving" => Box::new(Power::new(hwnd, PView::Saving)),
        "EmissionMonitor" => Box::new(Power::new(hwnd, PView::Usage)),
        "HumanPresence" => Box::new(Presence { live: Live::new(hwnd, 0, |_, _| load_presence()) }),
        _ => return None,
    })
}

/// The changes that need administrator rights.
pub fn elevated(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let ok = match a[..] {
        ["startup-sound", v] => {
            let off = (v != "1") as u32;
            set_dword(HKEY_LOCAL_MACHINE, BOOT_KEY, "DisableStartupSound", off) && set_dword(HKEY_LOCAL_MACHINE, EDITION_KEY, "UserSetting_DisableStartupSound", off)
        }
        ["restart-audio"] => {
            run_tool("net.exe", &["stop", "Audiosrv", "/y"]);
            run_tool("net.exe", &["start", "Audiosrv"])
        }
        ["hibernate", v] => run_tool("powercfg.exe", &["/hibernate", if v == "1" { "on" } else { "off" }]),
        ["fast-startup", v] => set_dword(HKEY_LOCAL_MACHINE, SESSION_POWER, "HiberbootEnabled", (v == "1") as u32),
        ["usb-saver", v] => set_dword(HKEY_LOCAL_MACHINE, USB_KEY, "AttemptRecoveryFromUsbPowerDrain", (v == "1") as u32),
        ["power", i, dc, v] => match (i.parse::<usize>(), v.parse::<u32>()) {
            (Ok(i), Ok(v)) if i < PS.len() => write_ps(i, dc == "1", v) == 0,
            _ => return 2,
        },
        _ => return 2,
    };
    !ok as i32
}

/// Run a console tool of System32 without a window. True when it returned 0.
fn run_tool(exe: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    let path = expand_env(&format!("%SystemRoot%\\System32\\{exe}"));
    std::process::Command::new(path).args(args).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).status().is_ok_and(|s| s.success())
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegSetKeyValueW(key: HKEY, sub: *const u16, name: *const u16, ty: u32, data: *const c_void, n: u32) -> i32;
}
fn set_dword(root: HKEY, key: &str, name: &str, v: u32) -> bool {
    unsafe { RegSetKeyValueW(root, wz(key).as_ptr(), wz(name).as_ptr(), REG_DWORD, &v as *const u32 as *const c_void, 4) == 0 }
}

// ------------------------------------------------------------------ data that stays current

type Loader<T> = dyn Fn(bool, Option<T>) -> T + Send + Sync;

/// Like `Load`, but also read again every few seconds, and drawn again only when it changed.
struct Live<T> {
    data: Arc<Mutex<Option<T>>>,
    /// Changes started; a slower, older reading doesn't replace a newer one.
    gen: Arc<AtomicU32>,
    load: Arc<Loader<T>>,
    failed: Arc<Mutex<bool>>,
}
impl<T: Clone + PartialEq + Send + 'static> Live<T> {
    /// `load(all, before)`: `all` is false for the readings every `secs` (0 = never), which can keep slow parts.
    fn new(hwnd: HWND, secs: u64, load: impl Fn(bool, Option<T>) -> T + Send + Sync + 'static) -> Live<T> {
        let l = Live { data: Arc::new(Mutex::new(None)), gen: Arc::new(AtomicU32::new(0)), load: Arc::new(load), failed: Arc::new(Mutex::new(false)) };
        l.change(hwnd, || true);
        if secs > 0 {
            let (data, gen, load) = (Arc::downgrade(&l.data), l.gen.clone(), l.load.clone());
            std::thread::spawn(move || {
                com_init();
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(secs));
                    let g = gen.load(Ordering::SeqCst);
                    // the page is gone when nobody else has the data
                    let Some(before) = data.upgrade().map(|d| d.lock().unwrap().clone()) else { return };
                    if before.is_none() {
                        continue;
                    }
                    let v = Some(load(false, before.clone()));
                    let Some(d) = data.upgrade() else { return };
                    if v != before && gen.load(Ordering::SeqCst) == g {
                        *d.lock().unwrap() = v;
                        invalidate(hwnd);
                    }
                }
            });
        }
        l
    }
    /// Change something on a thread, then read everything again.
    fn change(&self, hwnd: HWND, f: impl FnOnce() -> bool + Send + 'static) {
        let g = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        let (data, gen, load, failed) = (self.data.clone(), self.gen.clone(), self.load.clone(), self.failed.clone());
        std::thread::spawn(move || {
            com_init();
            let ok = f();
            let before = data.lock().unwrap().clone();
            let v = load(true, before);
            if gen.load(Ordering::SeqCst) == g {
                *data.lock().unwrap() = Some(v);
                *failed.lock().unwrap() = !ok;
                invalidate(hwnd);
            }
        });
    }
    fn get(&self) -> Option<T> {
        self.data.lock().unwrap().clone()
    }
    /// The data to draw; says so while loading and after a change that didn't work.
    fn draw(&self, p: &mut Pen) -> Option<T> {
        if *self.failed.lock().unwrap() {
            p.para(tr!("Windows didn't accept the last change."), p.t.danger);
        }
        let d = self.get();
        if d.is_none() {
            p.para(tr!("Loading..."), p.t.dim);
        }
        d
    }
}

fn pct(v: f32) -> f64 {
    (v as f64 * 100.0).round()
}

// ================================================================== SOUND

const CLSID_ENUMERATOR: GUID = guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_ENUMERATOR: GUID = guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_ENDPOINT_VOLUME: GUID = guid(0x5CDF2C82, 0x841E, 0x4546, [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A]);
const IID_AUDIO_CLIENT: GUID = guid(0x1CB9AD4C, 0xDBFA, 0x4C32, [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2]);
const CLSID_POLICY: GUID = guid(0x870AF99C, 0x171D, 0x4F9E, [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9]);
/// IPolicyConfig, what mmsys.cpl uses: GetDeviceFormat 4 (id, default, out), SetDeviceFormat 6
/// (id, format, null), Get/SetPropertyValue 11/12 (id, effects store, key, value),
/// SetDefaultEndpoint 13 (id, role), SetEndpointVisibility 14 (id, visible).
const IID_POLICY: GUID = guid(0xF8679F50, 0x850A, 0x41CF, [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8]);
/// Its Windows 11 extension: mono audio is 21 (set) and 22 (get), as the Settings app calls them.
const IID_POLICY_11: GUID = guid(0xE8478600, 0xA74B, 0x4B3A, [0xA9, 0x6B, 0x1F, 0xC3, 0xE7, 0x96, 0xFC, 0x46]);

#[repr(C)]
struct PropKey(GUID, u32);
const NAMES: GUID = guid(0xA45C254E, 0xDF1C, 0x4EFD, [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0]);
const PK_DESC: PropKey = PropKey(NAMES, 2);
const PK_FRIENDLY: PropKey = PropKey(NAMES, 14);
const PK_NO_EFFECTS: PropKey = PropKey(guid(0x1DA5D803, 0xD492, 0x4EDD, [0x8C, 0x23, 0xE0, 0xC0, 0xFF, 0xEE, 0x7F, 0x0E]), 5);
const EXCLUSIVE: GUID = guid(0xB3F8FA53, 0x0004, 0x438E, [0x90, 0x03, 0x51, 0xA4, 0x6E, 0x13, 0x9B, 0xFC]);
const PK_EXCLUSIVE: PropKey = PropKey(EXCLUSIVE, 3);
const PK_EXCLUSIVE_FIRST: PropKey = PropKey(EXCLUSIVE, 4);
const LISTEN: GUID = guid(0x24DBB0FC, 0x9311, 0x4B3D, [0x9C, 0xF0, 0x18, 0xFF, 0x15, 0x56, 0x39, 0xD4]);
const PK_LISTEN_ON: PropKey = PropKey(LISTEN, 0);
const PK_LISTEN: PropKey = PropKey(LISTEN, 1);

const ACTIVE: u32 = 1;
const DISABLED: u32 = 2;
const UNPLUGGED: u32 = 8;

const AUDIO_KEY: &str = "Software\\Microsoft\\Multimedia\\Audio";
const BOOT_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Authentication\\LogonUI\\BootAnimation";
const EDITION_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\EditionOverrides";

fn create(clsid: &GUID, iid: &GUID) -> Option<Com> {
    let mut p: *mut c_void = std::ptr::null_mut();
    (unsafe { CoCreateInstance(clsid, std::ptr::null_mut(), CLSCTX_ALL, iid, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
fn policy() -> Option<Com> {
    create(&CLSID_POLICY, &IID_POLICY)
}

/// A PROPVARIANT; cleared when dropped.
#[repr(C)]
struct Var([u64; 3]);
impl Var {
    fn vt(&self) -> u16 {
        self.0[0] as u16
    }
    fn num(&self) -> Option<u32> {
        match self.vt() {
            11 /*VT_BOOL*/ => Some((self.0[1] as u16 != 0) as u32),
            19 /*VT_UI4*/ | 3 /*VT_I4*/ => Some(self.0[1] as u32),
            _ => None,
        }
    }
    fn text(&self) -> Option<String> {
        (self.vt() == 31 /*VT_LPWSTR*/ && self.0[1] != 0).then(|| unsafe { from_ptr(self.0[1] as *const u16) })
    }
}
impl Drop for Var {
    fn drop(&mut self) {
        unsafe { PropVariantClear(self.0.as_mut_ptr() as *mut c_void) };
    }
}

fn prop(pc: &Com, id: &str, fx: bool, key: &PropKey) -> Option<Var> {
    type Get = unsafe extern "system" fn(*mut c_void, *const u16, BOOL, *const PropKey, *mut Var) -> HRESULT;
    let mut v = Var([0; 3]);
    (unsafe { pc.f::<Get>(11)(pc.0, wz(id).as_ptr(), fx as BOOL, key, &mut v) } == 0).then_some(v)
}
/// `raw`: a PROPVARIANT that stays the caller's.
fn set_prop(id: &str, fx: bool, key: &PropKey, raw: [u64; 3]) -> bool {
    type Set = unsafe extern "system" fn(*mut c_void, *const u16, BOOL, *const PropKey, *const [u64; 3]) -> HRESULT;
    policy().is_some_and(|pc| unsafe { pc.f::<Set>(12)(pc.0, wz(id).as_ptr(), fx as BOOL, key, &raw) >= 0 })
}
fn set_prop_num(id: &str, fx: bool, key: &PropKey, v: u32) -> bool {
    set_prop(id, fx, key, [19, v as u64, 0])
}
fn set_prop_bool(id: &str, key: &PropKey, on: bool) -> bool {
    set_prop(id, false, key, [11, if on { 0xffff } else { 0 }, 0])
}
fn set_prop_text(id: &str, key: &PropKey, s: &str) -> bool {
    let w = wz(s);
    set_prop(id, false, key, [31, w.as_ptr() as u64, 0])
}
/// `role`: 0 console, 1 multimedia, 2 communications.
fn set_default(id: &str, roles: &[i32]) -> bool {
    type Set = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT;
    let Some(pc) = policy() else { return false };
    let id = wz(id);
    roles.iter().all(|&r| unsafe { pc.f::<Set>(13)(pc.0, id.as_ptr(), r) } >= 0)
}
fn set_visible(id: &str, on: bool) -> bool {
    type Set = unsafe extern "system" fn(*mut c_void, *const u16, BOOL) -> HRESULT;
    policy().is_some_and(|pc| unsafe { pc.f::<Set>(14)(pc.0, wz(id).as_ptr(), on as BOOL) } >= 0)
}

fn mono() -> bool {
    if let Some(pc) = create(&CLSID_POLICY, &IID_POLICY_11) {
        type Get = unsafe extern "system" fn(*mut c_void, *mut BOOL) -> HRESULT;
        let mut v: BOOL = 0;
        if unsafe { pc.f::<Get>(22)(pc.0, &mut v) } >= 0 {
            return v != 0;
        }
    }
    reg_get_dword(HKEY_CURRENT_USER, AUDIO_KEY, "AccessibilityMonoMixState").unwrap_or(0) != 0
}
fn set_mono(on: bool) -> bool {
    if let Some(pc) = create(&CLSID_POLICY, &IID_POLICY_11) {
        type Set = unsafe extern "system" fn(*mut c_void, BOOL) -> HRESULT;
        return unsafe { pc.f::<Set>(21)(pc.0, on as BOOL) } >= 0;
    }
    // older Windows reads it when its audio service starts
    set_dword(HKEY_CURRENT_USER, AUDIO_KEY, "AccessibilityMonoMixState", on as u32)
}

// ---------------------------------------------------------------- formats

/// A WAVEFORMATEXTENSIBLE (or a plain WAVEFORMATEX: cbSize 0) by its bytes, as the structs are packed.
#[derive(Clone, Copy, PartialEq)]
struct Fmt([u8; 40]);
impl Fmt {
    fn new(ch: u16, rate: u32, bits: u16, container: u16, mask: u32, plain: bool) -> Fmt {
        let mut b = [0u8; 40];
        let align = ch * container / 8;
        b[0..2].copy_from_slice(&(if plain { 1u16 } else { 0xfffe }).to_le_bytes());
        b[2..4].copy_from_slice(&ch.to_le_bytes());
        b[4..8].copy_from_slice(&rate.to_le_bytes());
        b[8..12].copy_from_slice(&(rate * align as u32).to_le_bytes());
        b[12..14].copy_from_slice(&align.to_le_bytes());
        b[14..16].copy_from_slice(&container.to_le_bytes());
        if !plain {
            b[16..18].copy_from_slice(&22u16.to_le_bytes());
            b[18..20].copy_from_slice(&bits.to_le_bytes());
            b[20..24].copy_from_slice(&mask.to_le_bytes());
            // KSDATAFORMAT_SUBTYPE_PCM {00000001-0000-0010-8000-00aa00389b71}
            b[24..40].copy_from_slice(&[1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]);
        }
        Fmt(b)
    }
    fn u16(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.0[i], self.0[i + 1]])
    }
    fn channels(&self) -> u16 {
        self.u16(2)
    }
    fn rate(&self) -> u32 {
        u32::from_le_bytes([self.0[4], self.0[5], self.0[6], self.0[7]])
    }
    fn bits(&self) -> u16 {
        if self.u16(0) == 0xfffe && self.u16(18) != 0 { self.u16(18) } else { self.u16(14) }
    }
    fn mask(&self) -> u32 {
        if self.u16(0) == 0xfffe { u32::from_le_bytes([self.0[20], self.0[21], self.0[22], self.0[23]]) } else { default_mask(self.channels()) }
    }
    fn same(&self, o: &Fmt) -> bool {
        (self.channels(), self.rate(), self.bits()) == (o.channels(), o.rate(), o.bits())
    }
    fn label(&self) -> String {
        let q = match (self.bits(), self.rate()) {
            (16, 44100) => tr!(" (CD Quality)"),
            (16, 48000) => tr!(" (DVD Quality)"),
            (b, r) if b >= 16 && r >= 44100 => tr!(" (Studio Quality)"),
            _ => "",
        };
        tn!(self.channels(), "{0} channel, {1} bit, {2} Hz{3}", "{0} channels, {1} bit, {2} Hz{3}", self.channels(), self.bits(), self.rate(), q)
    }
}
fn default_mask(ch: u16) -> u32 {
    match ch {
        1 => 0x4,
        2 => 0x3,
        4 => 0x33,
        6 => 0x3f,
        8 => 0x63f,
        _ => 0,
    }
}

fn device_format(pc: &Com, id: &str) -> Option<Fmt> {
    type Get = unsafe extern "system" fn(*mut c_void, *const u16, BOOL, *mut *mut u8) -> HRESULT;
    unsafe {
        let mut p: *mut u8 = std::ptr::null_mut();
        if pc.f::<Get>(4)(pc.0, wz(id).as_ptr(), 0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let extra = u16::from_le_bytes([*p.add(16), *p.add(17)]) as usize;
        let mut b = [0u8; 40];
        std::ptr::copy_nonoverlapping(p, b.as_mut_ptr(), (18 + extra).min(40));
        CoTaskMemFree(p as *mut c_void);
        Some(Fmt(b))
    }
}
fn set_format(id: &str, f: &Fmt) -> bool {
    type Set = unsafe extern "system" fn(*mut c_void, *const u16, *const u8, *const u8) -> HRESULT;
    policy().is_some_and(|pc| unsafe { pc.f::<Set>(6)(pc.0, wz(id).as_ptr(), f.0.as_ptr(), std::ptr::null()) } >= 0)
}
/// The formats the device plays or records by itself, and the one in use.
fn formats(dev: &Com, cur: &Fmt, capture: bool) -> Vec<Fmt> {
    let mut out: Vec<Fmt> = vec![];
    type Supported = unsafe extern "system" fn(*mut c_void, i32, *const u8, *mut *mut u8) -> HRESULT;
    if let Some(ac) = activate(dev, &IID_AUDIO_CLIENT) {
        let ok = |f: &Fmt| unsafe { ac.f::<Supported>(7)(ac.0, 1 /*exclusive*/, f.0.as_ptr(), std::ptr::null_mut()) == 0 };
        let mut chans = if capture { vec![1, 2] } else { vec![] };
        if !chans.contains(&cur.channels()) {
            chans.push(cur.channels());
        }
        let rates: &[u32] = if capture { &[8000, 16000, 32000, 44100, 48000, 88200, 96000, 176400, 192000] } else { &[44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000] };
        for ch in chans {
            let mask = if ch == cur.channels() { cur.mask() } else { default_mask(ch) };
            for bits in [16u16, 24, 32] {
                for &rate in rates {
                    let mut tries = vec![Fmt::new(ch, rate, bits, if bits == 24 { 32 } else { bits }, mask, false)];
                    if bits == 24 {
                        tries.push(Fmt::new(ch, rate, 24, 24, mask, false));
                    }
                    if ch <= 2 && bits == 16 {
                        tries.push(Fmt::new(ch, rate, 16, 16, mask, true));
                    }
                    out.extend(tries.into_iter().find(|f| ok(f)));
                }
            }
        }
    }
    if !out.iter().any(|f| f.same(cur)) {
        out.insert(0, *cur);
    }
    out
}

// ---------------------------------------------------------------- spatial sound

/// Run on a thread of its own in the multithreaded apartment, where waiting for WinRT is fine.
fn mta<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    std::thread::spawn(move || {
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        f()
    })
    .join()
    .ok()
}

const IID_SPATIAL_STATICS: GUID = winrt::iid("3ec37f7b-936d-4e04-9728-2827d9f758c4");
const IID_SPATIAL_FORMATS: GUID = winrt::iid("b3de8a47-83ee-4266-a945-bedf507afeed");
const IID_SPATIAL_FORMATS2: GUID = winrt::iid("4565e6cb-d95b-5621-b6af-0e8849c57c80");
const NO_SPATIAL: &str = "{00000000-0000-0000-0000-000000000000}";

fn spatial_config(id: &str) -> Option<Com> {
    let st = winrt::factory("Windows.Media.Audio.SpatialAudioDeviceConfiguration", &IID_SPATIAL_STATICS)?;
    let h = winrt::HStr::new(&audio::policy_device_id(id, false));
    winrt::get_obj_with(&st, 6, h.0)
}
/// (name, subtype) of the spatial formats that work on the device, and the one in use ("" = off).
fn spatial(id: &str) -> Option<(Vec<(String, String)>, String)> {
    let c = spatial_config(id)?;
    if !winrt::get_bool(&c, 7)? {
        return None;
    }
    let fm = winrt::factory("Windows.Media.Audio.SpatialAudioFormatSubtype", &IID_SPATIAL_FORMATS)?;
    let mut v = vec![];
    let mut subs: Vec<(String, &str)> = [(6, tr!("Windows Sonic for Headphones")), (7, tr!("Dolby Atmos for Headphones")), (8, tr!("Dolby Atmos for home theater")), (9, tr!("Dolby Atmos for built-in speakers")), (10, tr!("DTS Headphone:X")), (11, "DTS:X Ultra")].map(|(slot, name)| (winrt::get_string(&fm, slot), name)).to_vec();
    if let Some(fm2) = winrt::factory("Windows.Media.Audio.SpatialAudioFormatSubtype", &IID_SPATIAL_FORMATS2) {
        subs.push((winrt::get_string(&fm2, 6), tr!("DTS:X for home theater")));
    }
    for (sub, name) in subs {
        let h = winrt::HStr::new(&sub);
        type Is = unsafe extern "system" fn(*mut c_void, winrt::HSTRING, *mut u8) -> HRESULT;
        let mut ok = 0u8;
        if !sub.is_empty() && unsafe { c.f::<Is>(8)(c.0, h.0, &mut ok) } == 0 && ok != 0 {
            v.push((name.to_string(), sub));
        }
    }
    let cur = winrt::get_string(&c, 10);
    Some((v, if cur == NO_SPATIAL { String::new() } else { cur }))
}
fn set_spatial(id: &str, sub: &str) -> bool {
    let Some(c) = spatial_config(id) else { return false };
    let try_one = |s: &str| {
        let h = winrt::HStr::new(s);
        let r = winrt::await_obj(winrt::get_obj_with(&c, 11, h.0), 10_000);
        r.and_then(|r| winrt::get_i32(&r, 6)) == Some(0)
    };
    if sub.is_empty() { try_one(NO_SPATIAL) || try_one("") } else { try_one(sub) }
}

// ---------------------------------------------------------------- reading the devices

#[derive(Clone, PartialEq)]
struct Dev {
    id: String,
    /// "Speakers (Realtek Audio)"
    name: String,
    capture: bool,
    state: u32,
    def: bool,
    calls: bool,
    vol: Option<(f32, bool)>,
    chans: Vec<f32>,
}
/// What only the opened device shows.
#[derive(Clone, PartialEq)]
struct Props {
    id: String,
    short: String,
    format: Option<Fmt>,
    formats: Vec<Fmt>,
    effects: bool,
    exclusive: bool,
    exclusive_first: bool,
    spatial: Option<(Vec<(String, String)>, String)>,
    listen: bool,
    listen_on: String,
}
#[derive(Clone, PartialEq)]
struct App {
    name: String,
    pids: Vec<u32>,
    system: bool,
    vol: f32,
    muted: bool,
    out: Option<String>,
    inp: Option<String>,
}
#[derive(Clone, PartialEq)]
struct Snd {
    devs: Vec<Dev>,
    props: Option<Props>,
    mono: bool,
    ducking: u32,
    apps: Vec<App>,
    per_app: bool,
}
impl Snd {
    fn default(&self, capture: bool) -> Option<&Dev> {
        self.devs.iter().find(|d| d.capture == capture && d.def)
    }
    fn active(&self, capture: bool) -> Vec<&Dev> {
        self.devs.iter().filter(|d| d.capture == capture && d.state == ACTIVE).collect()
    }
    fn name(&self, id: &str) -> Option<String> {
        self.devs.iter().find(|d| d.id.eq_ignore_ascii_case(id)).map(|d| d.name.clone())
    }
}

type Out = *mut *mut c_void;
fn activate(dev: &Com, iid: &GUID) -> Option<Com> {
    type Activate = unsafe extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, Out) -> HRESULT;
    let mut p: *mut c_void = std::ptr::null_mut();
    (unsafe { dev.f::<Activate>(3)(dev.0, iid, CLSCTX_ALL, std::ptr::null_mut(), &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
fn device_id(dev: &Com) -> String {
    type GetId = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT;
    let mut p: *mut u16 = std::ptr::null_mut();
    unsafe { if dev.f::<GetId>(5)(dev.0, &mut p) == 0 && !p.is_null() { take_cotask_str(p) } else { String::new() } }
}
fn device_by_id(id: &str) -> Option<Com> {
    type Get = unsafe extern "system" fn(*mut c_void, *const u16, Out) -> HRESULT;
    let en = create(&CLSID_ENUMERATOR, &IID_ENUMERATOR)?;
    let mut p: *mut c_void = std::ptr::null_mut();
    (unsafe { en.f::<Get>(5)(en.0, wz(id).as_ptr(), &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
fn default_of(en: &Com, flow: i32, role: i32) -> String {
    type Get = unsafe extern "system" fn(*mut c_void, i32, i32, Out) -> HRESULT;
    let mut p: *mut c_void = std::ptr::null_mut();
    if unsafe { en.f::<Get>(4)(en.0, flow, role, &mut p) } == 0 && !p.is_null() { device_id(&Com(p)) } else { String::new() }
}
fn store_text(dev: &Com, key: &PropKey) -> String {
    type Open = unsafe extern "system" fn(*mut c_void, u32, Out) -> HRESULT;
    type Get = unsafe extern "system" fn(*mut c_void, *const PropKey, *mut Var) -> HRESULT;
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        if dev.f::<Open>(4)(dev.0, 0 /*STGM_READ*/, &mut p) != 0 || p.is_null() {
            return String::new();
        }
        let ps = Com(p);
        let mut v = Var([0; 3]);
        if ps.f::<Get>(5)(ps.0, key, &mut v) == 0 { v.text().unwrap_or_default() } else { String::new() }
    }
}

type SetF32 = unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> HRESULT;
type SetMute = unsafe extern "system" fn(*mut c_void, BOOL, *const GUID) -> HRESULT;
type SetChan = unsafe extern "system" fn(*mut c_void, u32, f32, *const GUID) -> HRESULT;

fn volume_of(dev: &Com) -> (Option<(f32, bool)>, Vec<f32>) {
    type GetF32 = unsafe extern "system" fn(*mut c_void, *mut f32) -> HRESULT;
    type GetU32 = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
    type GetChan = unsafe extern "system" fn(*mut c_void, u32, *mut f32) -> HRESULT;
    let Some(v) = activate(dev, &IID_ENDPOINT_VOLUME) else { return (None, vec![]) };
    unsafe {
        let (mut lvl, mut mute, mut n) = (0f32, 0u32, 0u32);
        if v.f::<GetF32>(9)(v.0, &mut lvl) != 0 {
            return (None, vec![]);
        }
        v.f::<GetU32>(15)(v.0, &mut mute);
        v.f::<GetU32>(5)(v.0, &mut n);
        let chans = (0..n.min(8)).map(|i| {
            let mut c = 0f32;
            v.f::<GetChan>(13)(v.0, i, &mut c);
            c
        });
        (Some((lvl, mute != 0)), chans.collect())
    }
}
fn with_volume(id: &str, f: impl FnOnce(&Com) -> HRESULT) -> bool {
    device_by_id(id).and_then(|d| activate(&d, &IID_ENDPOINT_VOLUME)).is_some_and(|v| f(&v) >= 0)
}
/// Set the volume; above 0 it also unmutes, like Windows' own slider.
fn set_volume(id: &str, v: f32) -> bool {
    with_volume(id, |e| unsafe {
        let r = e.f::<SetF32>(7)(e.0, v.clamp(0.0, 1.0), std::ptr::null());
        if v > 0.0 {
            e.f::<SetMute>(14)(e.0, 0, std::ptr::null());
        }
        r
    })
}
fn set_mute(id: &str, m: bool) -> bool {
    with_volume(id, |e| unsafe { e.f::<SetMute>(14)(e.0, m as BOOL, std::ptr::null()) })
}
fn set_channel(id: &str, ch: u32, v: f32) -> bool {
    with_volume(id, |e| unsafe { e.f::<SetChan>(11)(e.0, ch, v.clamp(0.0, 1.0), std::ptr::null()) })
}

fn read_devices() -> Vec<Dev> {
    let mut out = vec![];
    let Some(en) = create(&CLSID_ENUMERATOR, &IID_ENUMERATOR) else { return out };
    type Enum = unsafe extern "system" fn(*mut c_void, i32, u32, Out) -> HRESULT;
    type Count = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
    type Item = unsafe extern "system" fn(*mut c_void, u32, Out) -> HRESULT;
    for flow in [wca::RENDER, wca::CAPTURE] {
        let (def, calls) = (default_of(&en, flow, 1), default_of(&en, flow, 2));
        unsafe {
            let mut p: *mut c_void = std::ptr::null_mut();
            if en.f::<Enum>(3)(en.0, flow, ACTIVE | DISABLED | UNPLUGGED, &mut p) != 0 || p.is_null() {
                continue;
            }
            let col = Com(p);
            let mut n = 0u32;
            col.f::<Count>(3)(col.0, &mut n);
            for i in 0..n {
                let mut p: *mut c_void = std::ptr::null_mut();
                if col.f::<Item>(4)(col.0, i, &mut p) != 0 || p.is_null() {
                    continue;
                }
                let d = Com(p);
                let mut state = 0u32;
                d.f::<Count>(6)(d.0, &mut state);
                let id = device_id(&d);
                let mut name = store_text(&d, &PK_FRIENDLY);
                if name.is_empty() {
                    name = tr!("Audio device").into();
                }
                let (vol, chans) = if state == ACTIVE { volume_of(&d) } else { (None, vec![]) };
                out.push(Dev { def: id == def, calls: id == calls, id, name, capture: flow == wca::CAPTURE, state, vol, chans });
            }
        }
    }
    out.sort_by_key(|d| (d.capture, d.state, d.name.to_lowercase()));
    out
}
fn read_props(d: &Dev) -> Props {
    let mut r = Props { id: d.id.clone(), short: d.name.clone(), format: None, formats: vec![], effects: true, exclusive: true, exclusive_first: true, spatial: None, listen: false, listen_on: String::new() };
    let dev = device_by_id(&d.id);
    if let Some(s) = dev.as_ref().map(|x| store_text(x, &PK_DESC)).filter(|s| !s.is_empty()) {
        r.short = s;
    }
    let Some(pc) = policy() else { return r };
    let num = |fx: bool, k: &PropKey| prop(&pc, &d.id, fx, k).and_then(|v| v.num());
    r.effects = num(true, &PK_NO_EFFECTS).unwrap_or(0) == 0;
    r.exclusive = num(false, &PK_EXCLUSIVE).unwrap_or(1) != 0;
    r.exclusive_first = num(false, &PK_EXCLUSIVE_FIRST).unwrap_or(1) != 0;
    if d.capture {
        r.listen = num(false, &PK_LISTEN).unwrap_or(0) != 0;
        r.listen_on = prop(&pc, &d.id, false, &PK_LISTEN_ON).and_then(|v| v.text()).unwrap_or_default();
    }
    if d.state == ACTIVE {
        r.format = device_format(&pc, &d.id);
        if let (Some(dev), Some(f)) = (&dev, &r.format) {
            r.formats = formats(dev, f, d.capture);
        }
        if !d.capture {
            let id = d.id.clone();
            r.spatial = mta(move || spatial(&id)).flatten();
        }
    }
    r
}

/// Do `f` to every sound session of these processes. True when there was one.
fn each_session(pids: &[u32], system: bool, f: impl Fn(&wca::Session)) -> bool {
    let devs = wca::devices(wca::RENDER);
    let all = wca::SessionSource::new().sessions(&devs);
    let mut any = false;
    for s in all.iter().filter(|s| if system { s.system } else { !s.system && pids.contains(&s.pid) }) {
        f(s);
        any = true;
    }
    any
}
fn read_apps() -> Vec<App> {
    let mut v: Vec<App> = vec![];
    let devs = wca::devices(wca::RENDER);
    for s in wca::SessionSource::new().sessions(&devs) {
        let exe = if s.system { String::new() } else { process_path(s.pid).unwrap_or_default() };
        let name = if s.system {
            tr!("System sounds").to_string()
        } else {
            let shown = wca::indirect_string(&s.display);
            wca::file_description(&exe).or_else(|| (!shown.is_empty()).then_some(shown)).unwrap_or_else(|| split_ext(file_name(&exe)).0.to_string())
        };
        let Some((vol, muted)) = s.get() else { continue };
        if name.is_empty() {
            continue;
        }
        if let Some(a) = v.iter_mut().find(|a| a.system == s.system && a.name == name) {
            if !a.pids.contains(&s.pid) {
                a.pids.push(s.pid);
            }
            continue;
        }
        let (out, inp) = if s.system { (None, None) } else { (wca::app_device(s.pid, wca::RENDER), wca::app_device(s.pid, wca::CAPTURE)) };
        v.push(App { name, pids: vec![s.pid], system: s.system, vol, muted, out, inp });
    }
    v.sort_by_key(|a| (!a.system, a.name.to_lowercase()));
    v
}

// ---------------------------------------------------------------- the pages

#[derive(Clone, Copy, PartialEq)]
enum View {
    Main,
    Devices,
    Mixer,
}

const MONO: u32 = 1;
const DUCKING: u32 = 2;
const RESTART: u32 = 3;
const RESET_APPS: u32 = 5;
const TEST: u32 = 6; // + 1 for the input
const PICK: u32 = 10;
const VOLUME: u32 = 12;
const MUTE: u32 = 14;
const OPEN: u32 = 16;
const P_NAME: u32 = 30;
const P_DEFAULT: u32 = 31;
const P_CALLS: u32 = 32;
const P_ALLOW: u32 = 33;
const P_FORMAT: u32 = 34;
const P_VOLUME: u32 = 35;
const P_MUTE: u32 = 36;
const P_EFFECTS: u32 = 37;
const P_EXCLUSIVE: u32 = 38;
const P_EXCLUSIVE_FIRST: u32 = 39;
const P_SPATIAL: u32 = 40;
const P_LISTEN: u32 = 41;
const P_LISTEN_ON: u32 = 42;
const P_TEST: u32 = 43;
const P_CHANNEL: u32 = 50; // + channel
const DEVICE: u32 = 100; // + index in devs
const APPS: u32 = 1000; // + index * 4 + (0 volume, 1 mute, 2 output, 3 input)

const DUCK: [&str; 4] = ["Mute all other sounds", "Reduce the volume of other sounds by 80%", "Reduce the volume of other sounds by 50%", "Do nothing"];

struct Sound {
    view: View,
    /// Device whose properties are open.
    open: Arc<Mutex<Option<String>>>,
    live: Live<Snd>,
    levels: levels::Levels,
}
impl Sound {
    fn new(hwnd: HWND, view: View) -> Sound {
        let open = Arc::new(Mutex::new(None::<String>));
        let o = open.clone();
        let live = Live::new(hwnd, 4, move |all, before: Option<Snd>| {
            if all && before.is_some() {
                // the audio service takes a moment to apply a change
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            let devs = if all || view != View::Mixer { read_devices() } else { before.as_ref().map(|b| b.devs.clone()).unwrap_or_default() };
            let open = o.lock().unwrap().clone();
            let props = if all { open.and_then(|id| devs.iter().find(|d| d.id == id).map(read_props)) } else { before.and_then(|b| b.props) };
            let mixer = view == View::Mixer;
            Snd { devs, props, mono: mono(), ducking: reg_get_dword(HKEY_CURRENT_USER, AUDIO_KEY, "UserDuckingPreference").unwrap_or(1).min(3), apps: if mixer { read_apps() } else { vec![] }, per_app: mixer && wca::per_app_supported() }
        });
        Sound { view, open, live, levels: levels::Levels::new(hwnd) }
    }

    fn draw_props(&self, p: &mut Pen, s: &Snd, d: &Dev) {
        let Some(r) = s.props.as_ref().filter(|r| r.id == d.id) else {
            p.set_row(tr!("Loading..."), "", 1, Ctl::None, true, &|_| Hot::Native(0, false), None);
            return;
        };
        let used = d.state == ACTIVE;
        p.native_row(tr!("Name"), "", 1, Ctl::Edit(r.short.clone()), true, P_NAME);
        if d.state != UNPLUGGED {
            p.native_row(if d.capture { tr!("Allow apps and Windows to use this device for recording") } else { tr!("Allow apps and Windows to use this device for audio") }, "", 1, Ctl::Button(if used { "Don't allow" } else { tr!("Allow") }.into()), true, P_ALLOW);
        }
        if !used {
            return;
        }
        for (name, is, id) in [(tr!("Default device for apps and Windows"), d.def, P_DEFAULT), (tr!("Default device for calls"), d.calls, P_CALLS)] {
            p.native_row(name, "", 1, if is { Ctl::Text(tr!("This device").into()) } else { Ctl::Button(tr!("Set as default").into()) }, true, id);
        }
        if let Some((v, m)) = d.vol {
            p.native_row(if d.capture { tr!("Input volume") } else { tr!("Output volume") }, "", 1, Ctl::Slider(pct(v), 0.0, 100.0), true, P_VOLUME);
            p.native_row(tr!("Mute"), "", 1, Ctl::Switch(m), true, P_MUTE);
        }
        if d.chans.len() > 1 {
            for (i, c) in d.chans.iter().enumerate() {
                let name = match (d.chans.len(), i) {
                    (2, 0) => tr!("Left channel").to_string(),
                    (2, _) => tr!("Right channel").to_string(),
                    _ => tf!("Channel {0}", i + 1),
                };
                p.native_row(&name, "", 1, Ctl::Slider(pct(*c), 0.0, 100.0), true, P_CHANNEL + i as u32);
            }
        }
        // the main page already has them above for the default devices
        if self.view != View::Main {
            self.levels.draw(p, &d.id, d.capture, 1, P_TEST);
        }
        if let Some(f) = &r.format {
            p.native_row(tr!("Format"), tr!("The sample rate and bit depth used when apps share the device"), 1, Ctl::Combo(f.label()), true, P_FORMAT);
        }
        p.native_row(tr!("Audio enhancements"), tr!("Effects from the device's manufacturer. Turn them off if you hear problems."), 1, Ctl::Switch(r.effects), true, P_EFFECTS);
        if let Some((list, cur)) = &r.spatial {
            let t = list.iter().find(|x| x.1.eq_ignore_ascii_case(cur)).map_or(tr!("Off"), |x| &x.0);
            p.native_row(tr!("Spatial sound"), tr!("Sound that seems to come from all around you"), 1, Ctl::Combo(if cur.is_empty() { tr!("Off") } else { t }.into()), true, P_SPATIAL);
        }
        if d.capture {
            p.native_row(tr!("Listen to this device"), tr!("Plays what it records"), 1, Ctl::Switch(r.listen), true, P_LISTEN);
            if r.listen {
                p.native_row(tr!("Play it on"), "", 1, Ctl::Combo(s.name(&r.listen_on).unwrap_or(tr!("Default output device").into())), true, P_LISTEN_ON);
            }
        }
        p.native_row(tr!("Let apps take exclusive control of this device"), "", 1, Ctl::Switch(r.exclusive), true, P_EXCLUSIVE);
        p.native_row(tr!("Give priority to apps in exclusive mode"), "", 1, Ctl::Switch(r.exclusive && r.exclusive_first), r.exclusive, P_EXCLUSIVE_FIRST);
        p.nav_row(tr!("More properties of this device"), "", 1, Hot::Act(parse_spec(&format!("cpl:mmsys.cpl,,{}", d.id))));
    }
    fn draw_device(&self, p: &mut Pen, s: &Snd, i: usize, open: &Option<String>) {
        let d = &s.devs[i];
        let state = match (d.state, d.def, d.calls) {
            (DISABLED, ..) => tr!("Not allowed"),
            (UNPLUGGED, ..) => tr!("Not plugged in"),
            (_, true, true) => tr!("Default device"),
            (_, true, _) => tr!("Default device for apps"),
            (_, _, true) => tr!("Default device for calls"),
            _ => "",
        };
        p.nav_row(&d.name, state, 0, Hot::Native(DEVICE + i as u32, false));
        if open.as_ref() == Some(&d.id) {
            self.draw_props(p, s, d);
        }
    }

    fn draw_main(&self, p: &mut Pen, s: &Snd, open: &Option<String>) {
        for (k, capture) in [(0, false), (1, true)] {
            p.section(if capture { tr!("Input") } else { tr!("Output") });
            if s.active(capture).is_empty() {
                p.para(if capture { tr!("No input devices found.") } else { tr!("No output devices found.") }, p.t.dim);
            } else {
                let d = s.default(capture);
                let (name, desc) = if capture { (tr!("Choose a device for speaking or recording"), tr!("Apps might have their own sound settings")) } else { (tr!("Choose where to play sound"), tr!("Apps might have their own sound settings")) };
                p.native_row(name, desc, 0, Ctl::Combo(d.map_or(tr!("Choose").into(), |d| d.name.clone())), true, PICK + k);
                if let Some(d) = d {
                    if let Some((v, m)) = d.vol {
                        p.native_row(tr!("Volume"), "", 0, Ctl::Slider(pct(v), 0.0, 100.0), true, VOLUME + k);
                        p.native_row(tr!("Mute"), "", 0, Ctl::Switch(m), true, MUTE + k);
                    }
                    self.levels.draw(p, &d.id, capture, 0, TEST + k);
                    p.nav_row(&tf!("Properties of {0}", d.name), tr!("Name, format, balance, enhancements"), 0, Hot::Native(OPEN + k, false));
                    if open.as_ref() == Some(&d.id) {
                        self.draw_props(p, s, d);
                    }
                }
            }
            if capture {
                p.nav_row(tr!("Microphone privacy"), tr!("Choose which apps can use the microphone"), 0, go("PrivacyMicrophone2"));
            } else {
                p.native_row(tr!("Mono audio"), tr!("Combine the left and right channels into one"), 0, Ctl::Switch(s.mono), true, MONO);
            }
        }
        p.section(tr!("Advanced"));
        p.nav_row(tr!("All sound devices"), tr!("Turn devices on and off, change their properties"), 0, go("AudioDevices2"));
        p.nav_row(tr!("Volume mixer"), tr!("The volume and devices of each app"), 0, go("AudioMixer2"));
        p.nav_row(tr!("Sound scheme"), tr!("The sounds of Windows and of programs, startup sound"), 0, go("AudioSoundscape"));
        p.nav_row(tr!("Add a Bluetooth device"), "", 0, go("PCSystemBluetooth"));
        p.native_row(tr!("During calls"), tr!("What Windows does with other sounds while you're in a call"), 0, Ctl::Combo(DUCK[s.ducking as usize].into()), true, DUCKING);
        p.native_row(tr!("Having sound problems?"), tr!("Restarts the Windows audio service. Sound stops for a moment."), 0, Ctl::Button(tr!("Restart").into()), true, RESTART);
        p.nav_row(tr!("More sound settings"), tr!("The classic Sound window"), 0, Hot::Act(parse_spec("cpl:mmsys.cpl")));
    }
    fn draw_mixer(&self, p: &mut Pen, s: &Snd) {
        p.section(tr!("System"));
        for (k, capture, name) in [(0, false, tr!("Output device")), (1, true, tr!("Input device"))] {
            let d = s.default(capture);
            p.native_row(name, "", 0, d.map_or(Ctl::Text(tr!("None").into()), |d| Ctl::Combo(d.name.clone())), d.is_some(), PICK + k);
            if let Some((v, m)) = d.filter(|_| !capture).and_then(|d| d.vol) {
                p.native_row(tr!("Volume"), "", 0, Ctl::Slider(pct(v), 0.0, 100.0), true, VOLUME);
                p.native_row(tr!("Mute"), "", 0, Ctl::Switch(m), true, MUTE);
            }
        }
        p.section(tr!("Apps"));
        if s.apps.is_empty() {
            p.para(tr!("No app is playing sound."), p.t.dim);
        }
        let dev = |id: &Option<String>| Ctl::Combo(id.as_ref().and_then(|i| s.name(i)).unwrap_or(tr!("Default").into()));
        for (i, a) in s.apps.iter().enumerate() {
            let id = APPS + i as u32 * 4;
            p.native_row(&a.name, "", 0, Ctl::Slider(pct(a.vol), 0.0, 100.0), true, id);
            p.native_row(tr!("Mute"), "", 1, Ctl::Switch(a.muted), true, id + 1);
            if s.per_app && !a.system {
                p.native_row(tr!("Output device"), "", 1, dev(&a.out), true, id + 2);
                p.native_row(tr!("Input device"), "", 1, dev(&a.inp), true, id + 3);
            }
        }
        if s.per_app {
            p.gap(8);
            p.native_row(tr!("Reset the devices and volumes of all apps"), tr!("Every app follows the default devices again, at full volume"), 0, Ctl::Button(tr!("Reset").into()), true, RESET_APPS);
        }
    }

    fn toggle_open(&self, hwnd: HWND, id: String) {
        let mut o = self.open.lock().unwrap();
        *o = if o.as_ref() == Some(&id) { None } else { Some(id) };
        drop(o);
        self.live.change(hwnd, || true);
    }
    /// Menu of the devices in use; `first` is an extra choice above them.
    fn pick(&self, s: &Snd, capture: bool, first: Option<&str>, cur: &str, hwnd: HWND, x: i32, y: i32) -> Option<Option<String>> {
        let devs = s.active(capture);
        let mut names: Vec<String> = first.iter().map(|s| s.to_string()).collect();
        let skip = names.len();
        names.extend(devs.iter().map(|d| d.name.clone()));
        let at = devs.iter().position(|d| d.id.eq_ignore_ascii_case(cur)).map(|i| i + skip).or((skip > 0).then_some(0));
        let i = choose(hwnd, x, y, &names, at)?;
        Some(i.checked_sub(skip).and_then(|i| devs.get(i)).map(|d| d.id.clone()))
    }
    /// A control of the open device's properties.
    fn act_props(&self, id: u32, s: &Snd, hwnd: HWND, x: i32, y: i32) {
        let Some(r) = &s.props else { return };
        let Some(d) = s.devs.iter().find(|d| d.id == r.id) else { return };
        let dev = d.id.clone();
        match id {
            P_NAME => {
                let Some(n) = dialogs::prompt(hwnd, tr!("Rename device"), tr!("Name"), &r.short).map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && *n != r.short) else { return };
                self.live.change(hwnd, move || set_prop_text(&dev, &PK_DESC, &n));
            }
            P_ALLOW => {
                let on = d.state != ACTIVE;
                self.live.change(hwnd, move || set_visible(&dev, on));
            }
            P_DEFAULT => self.live.change(hwnd, move || set_default(&dev, &[0, 1])),
            P_CALLS => self.live.change(hwnd, move || set_default(&dev, &[2])),
            P_TEST => self.levels.test(hwnd, dev, d.capture),
            P_MUTE => {
                let m = d.vol.is_some_and(|v| v.1);
                self.live.change(hwnd, move || set_mute(&dev, !m));
            }
            P_FORMAT => {
                let Some(cur) = &r.format else { return };
                let names: Vec<String> = r.formats.iter().map(|f| f.label()).collect();
                if let Some(f) = choose(hwnd, x, y, &names, r.formats.iter().position(|f| f.same(cur))).map(|i| r.formats[i]) {
                    self.live.change(hwnd, move || set_format(&dev, &f));
                }
            }
            P_EFFECTS => {
                let off = r.effects as u32;
                self.live.change(hwnd, move || set_prop_num(&dev, true, &PK_NO_EFFECTS, off));
            }
            P_EXCLUSIVE => {
                let on = !r.exclusive as u32;
                self.live.change(hwnd, move || set_prop_num(&dev, false, &PK_EXCLUSIVE, on));
            }
            P_EXCLUSIVE_FIRST => {
                let on = !r.exclusive_first as u32;
                self.live.change(hwnd, move || set_prop_num(&dev, false, &PK_EXCLUSIVE_FIRST, on));
            }
            P_SPATIAL => {
                let Some((list, cur)) = &r.spatial else { return };
                let names: Vec<String> = std::iter::once(tr!("Off").to_string()).chain(list.iter().map(|l| l.0.clone())).collect();
                let at = list.iter().position(|l| l.1.eq_ignore_ascii_case(cur)).map_or(0, |i| i + 1);
                if let Some(i) = choose(hwnd, x, y, &names, Some(at)) {
                    let sub = if i == 0 { String::new() } else { list[i - 1].1.clone() };
                    self.live.change(hwnd, move || mta(move || set_spatial(&dev, &sub)).unwrap_or(false));
                }
            }
            P_LISTEN => {
                let on = !r.listen;
                self.live.change(hwnd, move || set_prop_bool(&dev, &PK_LISTEN, on));
            }
            P_LISTEN_ON => {
                if let Some(to) = self.pick(s, false, Some(tr!("Default output device")), &r.listen_on, hwnd, x, y) {
                    // an empty value is the default device
                    self.live.change(hwnd, move || match to {
                        Some(t) => set_prop_text(&dev, &PK_LISTEN_ON, &t),
                        None => set_prop(&dev, false, &PK_LISTEN_ON, [0; 3]),
                    });
                }
            }
            _ => {}
        }
    }
    fn act_app(&self, i: usize, what: u32, s: &Snd, hwnd: HWND, x: i32, y: i32) {
        let Some(a) = s.apps.get(i) else { return };
        let (pids, system, muted) = (a.pids.clone(), a.system, a.muted);
        if what == 1 {
            return self.live.change(hwnd, move || each_session(&pids, system, |s| s.set_mute(!muted)));
        }
        let capture = what == 3;
        let cur = if capture { &a.inp } else { &a.out };
        if let Some(to) = self.pick(s, capture, Some(tr!("Default")), cur.as_deref().unwrap_or(""), hwnd, x, y) {
            let flow = if capture { wca::CAPTURE } else { wca::RENDER };
            self.live.change(hwnd, move || pids.iter().fold(true, |ok, &p| wca::set_app_device(p, flow, to.as_deref()) && ok));
        }
    }
}
impl Native for Sound {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        self.levels.begin();
        let Some(s) = self.live.draw(p) else { return };
        let open = self.open.lock().unwrap().clone();
        match self.view {
            View::Main => self.draw_main(p, &s, &open),
            View::Mixer => self.draw_mixer(p, &s),
            View::Devices => {
                for capture in [false, true] {
                    p.section(if capture { tr!("Input devices") } else { tr!("Output devices") });
                    let y = p.y;
                    for i in (0..s.devs.len()).filter(|&i| s.devs[i].capture == capture) {
                        self.draw_device(p, &s, i, &open);
                    }
                    if p.y == y {
                        p.para(tr!("No devices found."), p.t.dim);
                    }
                }
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(s) = self.live.get() else { return };
        match id {
            MONO => self.live.change(hwnd, move || set_mono(!s.mono)),
            DUCKING => {
                if let Some(i) = choose(hwnd, x, y, &DUCK.map(String::from), Some(s.ducking as usize)) {
                    self.live.change(hwnd, move || set_dword(HKEY_CURRENT_USER, AUDIO_KEY, "UserDuckingPreference", i as u32));
                }
            }
            RESTART => {
                if dialogs::confirm(hwnd, tr!("Sound"), tr!("Restart the Windows audio service? Sound stops for a moment, and some apps may have to be opened again to play.")) {
                    self.live.change(hwnd, || run_elevated(AREA, &["restart-audio"]));
                }
            }
            TEST | 7 => {
                if let Some(d) = s.default(id != TEST) {
                    self.levels.test(hwnd, d.id.clone(), d.capture);
                }
            }
            RESET_APPS => {
                if dialogs::confirm(hwnd, tr!("Volume mixer"), tr!("Send every app back to the default devices and set their volume to 100%?")) {
                    let pids: Vec<u32> = s.apps.iter().flat_map(|a| a.pids.clone()).collect();
                    let full = |s: &wca::Session| {
                        s.set_level(1.0);
                        s.set_mute(false);
                    };
                    self.live.change(hwnd, move || {
                        each_session(&pids, false, full);
                        each_session(&[], true, full);
                        wca::clear_app_devices()
                    });
                }
            }
            PICK | 11 => {
                let capture = id != PICK;
                let cur = s.default(capture).map(|d| d.id.clone()).unwrap_or_default();
                if let Some(Some(to)) = self.pick(&s, capture, None, &cur, hwnd, x, y) {
                    self.live.change(hwnd, move || set_default(&to, &[0, 1, 2]));
                }
            }
            MUTE | 15 => {
                if let Some((dev, Some((_, m)))) = s.default(id != MUTE).map(|d| (d.id.clone(), d.vol)) {
                    self.live.change(hwnd, move || set_mute(&dev, !m));
                }
            }
            OPEN | 17 => {
                if let Some(d) = s.default(id != OPEN) {
                    self.toggle_open(hwnd, d.id.clone());
                }
            }
            P_NAME..=P_TEST => self.act_props(id, &s, hwnd, x, y),
            DEVICE..=999 => {
                if let Some(d) = s.devs.get((id - DEVICE) as usize) {
                    self.toggle_open(hwnd, d.id.clone());
                }
            }
            APPS.. => self.act_app(((id - APPS) / 4) as usize, (id - APPS) % 4, &s, hwnd, x, y),
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, f: f64, hwnd: HWND) {
        let Some(s) = self.live.get() else { return };
        let v = f.clamp(0.0, 1.0) as f32;
        let opened = s.props.as_ref().map(|r| r.id.clone());
        match id {
            VOLUME | 13 => {
                if let Some(dev) = s.default(id != VOLUME).map(|d| d.id.clone()) {
                    self.live.change(hwnd, move || set_volume(&dev, v));
                }
            }
            P_VOLUME => {
                if let Some(dev) = opened {
                    self.live.change(hwnd, move || set_volume(&dev, v));
                }
            }
            P_CHANNEL..=57 => {
                if let Some(dev) = opened {
                    self.live.change(hwnd, move || set_channel(&dev, id - P_CHANNEL, v));
                }
            }
            APPS.. => {
                if let Some((pids, system)) = s.apps.get(((id - APPS) / 4) as usize).map(|a| (a.pids.clone(), a.system)) {
                    self.live.change(hwnd, move || each_session(&pids, system, |s| s.set_level(v)));
                }
            }
            _ => {}
        }
    }
}

/// Play a .wav file on a thread.
fn play(path: String) {
    std::thread::spawn(move || {
        type Play = unsafe extern "system" fn(*const u16, isize, u32) -> BOOL;
        if let Some(p) = dynproc("winmm.dll", b"PlaySoundW\0") {
            unsafe { std::mem::transmute::<*const c_void, Play>(p)(wz(&path).as_ptr(), 0, 0x20000 /*SND_FILENAME*/ | 2 /*SND_NODEFAULT*/) };
        }
    });
}

// ================================================================== SOUND SCHEME

const SCHEMES: &str = "AppEvents\\Schemes";

#[derive(Clone, PartialEq)]
struct Event {
    app: String,
    app_name: String,
    /// Key under Schemes\Apps\<app>.
    key: String,
    label: String,
    file: String,
}
#[derive(Clone, PartialEq)]
struct SchemeData {
    /// (key, name)
    names: Vec<(String, String)>,
    current: String,
    startup: bool,
    events: Vec<Event>,
}
struct Scheme {
    live: Live<SchemeData>,
}

fn subkeys(path: &str) -> Vec<String> {
    sysdata::Key::open(HKEY_CURRENT_USER, path, 0).map(|k| k.subkeys().into_iter().map(|s| s.0).collect()).unwrap_or_default()
}
fn event_key(app: &str, ev: &str, scheme: &str) -> String {
    format!("{SCHEMES}\\Apps\\{app}\\{ev}\\{scheme}")
}
/// Name of a program or event: its translated text, or the plain one.
fn event_name(key: &str) -> Option<String> {
    let get = |v: &str| reg_get_string(HKEY_CURRENT_USER, key, v).map(|s| wca::indirect_string(&s)).filter(|s| !s.trim().is_empty());
    get("DispFileName").or_else(|| get(""))
}
fn load_scheme() -> SchemeData {
    let names = subkeys(&format!("{SCHEMES}\\Names"))
        .into_iter()
        .map(|k| {
            let n = event_name(&format!("{SCHEMES}\\Names\\{k}")).unwrap_or_else(|| match k.as_str() {
                ".Default" => tr!("Windows Default").into(),
                ".None" => tr!("No Sounds").into(),
                _ => k.clone(),
            });
            (k, n)
        })
        .collect();
    let mut events = vec![];
    for app in subkeys(&format!("{SCHEMES}\\Apps")) {
        let app_name = event_name(&format!("{SCHEMES}\\Apps\\{app}")).unwrap_or_else(|| app.clone());
        for key in subkeys(&format!("{SCHEMES}\\Apps\\{app}")) {
            // events without a label aren't meant to be shown
            let Some(label) = event_name(&format!("AppEvents\\EventLabels\\{key}")) else { continue };
            let file = reg_get_string(HKEY_CURRENT_USER, &event_key(&app, &key, ".Current"), "").unwrap_or_default();
            events.push(Event { app: app.clone(), app_name: app_name.clone(), key, label, file });
        }
    }
    events.sort_by_key(|e| (e.app != ".Default", e.app_name.to_lowercase(), e.label.to_lowercase()));
    SchemeData {
        names,
        current: reg_get_string(HKEY_CURRENT_USER, SCHEMES, "").unwrap_or_default(),
        startup: reg_get_dword(HKEY_LOCAL_MACHINE, BOOT_KEY, "DisableStartupSound").unwrap_or(0) == 0,
        events,
    }
}
/// Copy the sounds of every event from one scheme to another.
fn copy_scheme(from: &str, to: &str) -> bool {
    let mut ok = true;
    for app in subkeys(&format!("{SCHEMES}\\Apps")) {
        for ev in subkeys(&format!("{SCHEMES}\\Apps\\{app}")) {
            let file = reg_get_string(HKEY_CURRENT_USER, &event_key(&app, &ev, from), "").unwrap_or_default();
            ok &= reg_set_string(HKEY_CURRENT_USER, &event_key(&app, &ev, to), "", &file);
        }
    }
    ok
}
fn set_event(app: &str, ev: &str, file: &str) -> bool {
    // ".Current": the scheme isn't one of the saved ones any more
    reg_set_string(HKEY_CURRENT_USER, &event_key(app, ev, ".Current"), "", file) && reg_set_string(HKEY_CURRENT_USER, SCHEMES, "", ".Current")
}

#[repr(C)]
struct OpenFileName {
    size: u32,
    owner: HWND,
    instance: isize,
    filter: *const u16,
    custom: *mut u16,
    max_custom: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    title_out: *mut u16,
    max_title: u32,
    dir: *const u16,
    title: *const u16,
    flags: u32,
    offset: u16,
    ext: u16,
    def_ext: *const u16,
    data: isize,
    hook: isize,
    template: *const u16,
    reserved: *mut c_void,
    reserved2: u32,
    flags_ex: u32,
}
fn browse_wav(hwnd: HWND) -> Option<String> {
    type Get = unsafe extern "system" fn(*mut OpenFileName) -> BOOL;
    let get: Get = unsafe { std::mem::transmute(dynproc("comdlg32.dll", b"GetOpenFileNameW\0")?) };
    let (filter, dir, title) = (wz("Sound files (*.wav)\0*.wav\0"), wz(&expand_env("%SystemRoot%\\Media")), wz(tr!("Choose a sound")));
    let mut file = [0u16; 1024];
    unsafe {
        let mut o: OpenFileName = std::mem::zeroed();
        o.size = std::mem::size_of::<OpenFileName>() as u32;
        o.owner = hwnd;
        o.filter = filter.as_ptr();
        o.file = file.as_mut_ptr();
        o.max_file = file.len() as u32;
        o.dir = dir.as_ptr();
        o.title = title.as_ptr();
        o.flags = 0x1000 | 0x800 | 0x8 | 0x4 | 0x80000; // FILEMUSTEXIST | PATHMUSTEXIST | NOCHANGEDIR | HIDEREADONLY | EXPLORER
        (get(&mut o) != 0).then(|| from_wz(&file)).filter(|s| !s.is_empty())
    }
}

const S_SCHEME: u32 = 1;
const S_STARTUP: u32 = 2;
const S_SAVE: u32 = 3;
const S_EVENT: u32 = 100;

impl Native for Scheme {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let Some(d) = self.live.draw(p) else { return };
        let cur = d.names.iter().find(|n| n.0 == d.current).map_or(tr!("Modified").to_string(), |n| n.1.clone());
        p.native_row(tr!("Sound scheme"), tr!("The sounds Windows and programs play for their events"), 0, Ctl::Combo(cur), true, S_SCHEME);
        p.native_row(tr!("Save the sounds below as a scheme"), "", 0, Ctl::Button(tr!("Save as...").into()), true, S_SAVE);
        p.native_row(tr!("Play the Windows startup sound"), "", 0, Ctl::Switch(d.startup), true, S_STARTUP);
        let mut app = "";
        for (i, e) in d.events.iter().enumerate() {
            if app != e.app {
                p.section(&e.app_name);
                app = &e.app;
            }
            let t = if e.file.is_empty() { "(None)" } else { split_ext(file_name(&e.file)).0 };
            p.native_row(&e.label, "", 0, Ctl::Combo(t.into()), true, S_EVENT + i as u32);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(d) = self.live.get() else { return };
        match id {
            S_SCHEME => {
                let names: Vec<String> = d.names.iter().map(|n| n.1.clone()).collect();
                let Some(i) = choose(hwnd, x, y, &names, d.names.iter().position(|n| n.0 == d.current)) else { return };
                if d.current == ".Current" && !dialogs::confirm(hwnd, tr!("Sound scheme"), tr!("You changed some sounds without saving them as a scheme. Replace them with the ones of the scheme you chose?")) {
                    return;
                }
                let k = d.names[i].0.clone();
                self.live.change(hwnd, move || copy_scheme(&k, ".Current") && reg_set_string(HKEY_CURRENT_USER, SCHEMES, "", &k));
            }
            S_SAVE => {
                let Some(name) = dialogs::prompt(hwnd, tr!("Save sound scheme"), tr!("Name"), "").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) else { return };
                let same = d.names.iter().find(|n| n.1.eq_ignore_ascii_case(&name)).map(|n| n.0.clone());
                if same.as_ref().is_some_and(|k| k.starts_with('.')) {
                    return dialogs::error(hwnd, tr!("That is the name of a scheme of Windows. Choose another one."));
                }
                if same.is_some() && !dialogs::confirm(hwnd, tr!("Save sound scheme"), &tf!("Replace the scheme \"{0}\"?", name)) {
                    return;
                }
                let key = same.unwrap_or_else(|| (0..).map(|i| format!("Rusty{0}", i)).find(|k| !d.names.iter().any(|n| n.0.eq_ignore_ascii_case(k))).unwrap_or_default());
                self.live.change(hwnd, move || {
                    copy_scheme(".Current", &key) && reg_set_string(HKEY_CURRENT_USER, &format!("{SCHEMES}\\Names\\{key}"), "", &name) && reg_set_string(HKEY_CURRENT_USER, SCHEMES, "", &key)
                });
            }
            S_STARTUP => {
                let v = if d.startup { "0" } else { "1" };
                self.live.change(hwnd, move || run_elevated(AREA, &["startup-sound", v]));
            }
            _ => {
                let Some(e) = d.events.get(id.wrapping_sub(S_EVENT) as usize).cloned() else { return };
                let mut v = vec![tr!("Choose a file..."), "(None)", tr!("Windows default")];
                if !e.file.is_empty() {
                    v.push(tr!("Play"));
                }
                let v: Vec<String> = v.into_iter().map(String::from).collect();
                let file = match choose(hwnd, x, y, &v, None) {
                    Some(0) => match browse_wav(hwnd) {
                        Some(f) => f,
                        None => return,
                    },
                    Some(1) => String::new(),
                    Some(2) => reg_get_string(HKEY_CURRENT_USER, &event_key(&e.app, &e.key, ".Default"), "").unwrap_or_default(),
                    Some(3) => return play(e.file),
                    _ => return,
                };
                self.live.change(hwnd, move || set_event(&e.app, &e.key, &file));
            }
        }
    }
}

// ================================================================== POWER

#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    fn PowerGetActiveScheme(root: isize, active: *mut *mut GUID) -> u32;
    fn PowerSetActiveScheme(root: isize, scheme: *const GUID) -> u32;
    fn PowerReadACValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerReadDCValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerWriteACValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
    fn PowerWriteDCValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
    fn GetPwrCapabilities(caps: *mut [u32; 19]) -> u8;
}
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(len: *mut u32, class: *const GUID, dev: *const u16, flags: u32) -> u32;
    fn CM_Get_Device_Interface_ListW(class: *const GUID, dev: *const u16, buf: *mut u16, len: u32, flags: u32) -> u32;
}

const SESSION_POWER: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Power";
const USB_KEY: &str = "SYSTEM\\CurrentControlSet\\Control\\usb\\AutomaticSurpriseRemoval";
const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const THEMES: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

const SUB_VIDEO: GUID = guid(0x7516B95F, 0xF776, 0x4464, [0x8C, 0x53, 0x06, 0x16, 0x7F, 0x40, 0xCC, 0x99]);
const SUB_SLEEP: GUID = guid(0x238C9FA8, 0x0AAD, 0x41ED, [0x83, 0xF4, 0x97, 0xBE, 0x24, 0x2C, 0x8F, 0x20]);
const SUB_BUTTONS: GUID = guid(0x4F971E89, 0xEEBD, 0x4455, [0xA8, 0xDE, 0x9E, 0x59, 0x04, 0x0E, 0x73, 0x47]);
const SUB_SAVER: GUID = guid(0xDE830923, 0xA562, 0x41AF, [0xA0, 0x86, 0xE3, 0xA2, 0xC6, 0xBA, 0xD2, 0xDA]);
const SUB_WIFI: GUID = guid(0x19CBB8FA, 0x5279, 0x450E, [0x9F, 0xAC, 0x8A, 0x3D, 0x5F, 0xED, 0xD0, 0xC1]);
/// The settings of the power plan these pages show: (subgroup, setting).
const PS: [(GUID, GUID); 11] = [
    (SUB_VIDEO, guid(0x3C0BC021, 0xC8A8, 0x4E07, [0xA9, 0x73, 0x6B, 0x14, 0xCB, 0xCB, 0x2B, 0x7E])),
    (SUB_SLEEP, guid(0x29F6C1DB, 0x86DA, 0x48C5, [0x9F, 0xDB, 0xF2, 0xB6, 0x7B, 0x1F, 0x44, 0xDA])),
    (SUB_SLEEP, guid(0x9D7815A6, 0x7EE4, 0x497E, [0x88, 0x88, 0x51, 0x5A, 0x05, 0xF0, 0x23, 0x64])),
    (SUB_BUTTONS, guid(0x7648EFA3, 0xDD9C, 0x4E3E, [0xB5, 0x66, 0x50, 0xF9, 0x29, 0x38, 0x62, 0x80])),
    (SUB_BUTTONS, guid(0x96996BC0, 0xAD50, 0x47EC, [0x92, 0x3B, 0x6F, 0x41, 0x87, 0x4D, 0xD9, 0xEB])),
    (SUB_BUTTONS, guid(0x5CA83367, 0x6E45, 0x459F, [0xA2, 0x7B, 0x47, 0x6B, 0x1D, 0x01, 0xC9, 0x36])),
    (SUB_SAVER, guid(0xE69653CA, 0xCF7F, 0x4F05, [0xAA, 0x73, 0xCB, 0x83, 0x3F, 0xA9, 0x0A, 0xD4])),
    (SUB_SAVER, guid(0x13D09884, 0xF74E, 0x474A, [0xA8, 0x52, 0xB6, 0xBD, 0xE8, 0xAD, 0x03, 0xA8])),
    (SUB_VIDEO, guid(0xADED5E82, 0xB909, 0x4619, [0x99, 0x49, 0xF5, 0xD7, 0x1D, 0xAC, 0x0B, 0xCB])),
    (SUB_WIFI, guid(0x12BBEBE6, 0x58D6, 0x4636, [0x95, 0xBB, 0x32, 0x17, 0xEF, 0x86, 0x7C, 0x1A])),
    // GUID_VIDEO_ADAPTIVE_DISPLAY_BRIGHTNESS
    (SUB_VIDEO, guid(0xFBD9AA66, 0x9553, 0x4097, [0xBA, 0x44, 0xED, 0x6E, 0x9D, 0x65, 0xEA, 0xB8])),
];
const SCREEN: usize = 0;
const SLEEP: usize = 1;
const HIBERNATE: usize = 2;
const POWER_BUTTON: usize = 3;
const SLEEP_BUTTON: usize = 4;
const LID: usize = 5;
/// Charge (percent) under which energy saver turns on.
const SAVER_AT: usize = 6;
/// Brightness (percent of the normal one) while energy saver is on.
const SAVER_DIM: usize = 7;
const BRIGHTNESS: usize = 8;
const WIFI: usize = 9;
const ADAPTIVE: usize = 10;

fn active_plan() -> Option<GUID> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let g = *p;
        LocalFree(p as isize);
        Some(g)
    }
}
fn read_ps(plan: &GUID, i: usize, dc: bool) -> Option<u32> {
    let (sub, set) = &PS[i];
    let mut v = 0u32;
    let r = unsafe { if dc { PowerReadDCValueIndex(0, plan, sub, set, &mut v) } else { PowerReadACValueIndex(0, plan, sub, set, &mut v) } };
    (r == 0).then_some(v)
}
/// Change a setting of the active plan; returns the Win32 error.
fn write_ps(i: usize, dc: bool, v: u32) -> u32 {
    let Some(plan) = active_plan() else { return 1 };
    let (sub, set) = &PS[i];
    unsafe {
        let r = if dc { PowerWriteDCValueIndex(0, &plan, sub, set, v) } else { PowerWriteACValueIndex(0, &plan, sub, set, v) };
        // selecting the plan again applies it
        if r == 0 { PowerSetActiveScheme(0, &plan) } else { r }
    }
}
/// The same, with administrator rights when Windows asks for them.
fn set_ps(i: usize, dc: bool, v: u32) -> bool {
    match write_ps(i, dc, v) {
        0 => true,
        5 /*ERROR_ACCESS_DENIED*/ => run_elevated(AREA, &["power", &i.to_string(), if dc { "1" } else { "0" }, &v.to_string()]),
        e => {
            warn!("power setting {i}: error {e}");
            false
        }
    }
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlPublishWnfStateData(state: u64, tag: *const c_void, data: *const u32, len: u32, scope: *const c_void) -> i32;
    fn NtQueryWnfStateData(state: *const u64, tag: *const c_void, scope: *const c_void, stamp: *mut u32, data: *mut u32, len: *mut u32) -> i32;
}
/// WNF_PO_ENERGY_SAVER_OVERRIDE, what the Settings app's "Always use energy saver" writes:
/// 1 = always on, 2 = not (0 = never set). It works with and without a battery, on Windows 11 24H2 and later.
const SAVER_OVERRIDE: u64 = 0x41C6_013D_A3BC_3075;

fn saver_override() -> u32 {
    let (mut stamp, mut v, mut len) = (0u32, 0u32, 4u32);
    let r = unsafe { NtQueryWnfStateData(&SAVER_OVERRIDE, std::ptr::null(), std::ptr::null(), &mut stamp, &mut v, &mut len) };
    if r == 0 && len == 4 { v } else { 0 }
}
fn build() -> u32 {
    reg_get_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "CurrentBuildNumber").and_then(|s| s.parse().ok()).unwrap_or(0)
}
/// True on an older Windows, where there is nothing to do.
fn set_saver_override(v: u32) -> bool {
    if build() < 26100 {
        return true;
    }
    let r = unsafe { RtlPublishWnfStateData(SAVER_OVERRIDE, std::ptr::null(), &v, 4, std::ptr::null()) };
    if r < 0 {
        warn!("energy saver override: {r:#x}");
    }
    r >= 0
}

/// Keep energy saver on, or go back to the automatic threshold. Older Windows don't have
/// the override: there the threshold does it, as energy saver is on while the charge is under
/// it (100% is also what Windows itself writes for "always").
pub fn set_energy_saver(on: bool) -> bool {
    const KEY: &str = "Software\\RustyExplorer";
    let Some(plan) = active_plan() else { return false };
    let (ac, dc) = (read_ps(&plan, SAVER_AT, false).unwrap_or(0), read_ps(&plan, SAVER_AT, true).unwrap_or(20));
    if on {
        if build() >= 26100 {
            return set_saver_override(1);
        }
        if dc < 100 {
            reg_set_string(HKEY_CURRENT_USER, KEY, "EnergySaverBefore", &format!("{ac},{dc}"));
        }
        return set_ps(SAVER_AT, true, 100);
    }
    let mut ok = set_saver_override(2);
    if ac >= 100 || dc >= 100 {
        let old = reg_get_string(HKEY_CURRENT_USER, KEY, "EnergySaverBefore").unwrap_or_default();
        let mut it = old.split(',').map(|x| x.parse::<u32>().ok().filter(|&v| v < 100));
        let (old_ac, old_dc) = (it.next().flatten().unwrap_or(0), it.next().flatten().unwrap_or(20));
        ok = (ac < 100 || set_ps(SAVER_AT, false, old_ac)) && (dc < 100 || set_ps(SAVER_AT, true, old_dc));
    }
    ok
}

// ---------------------------------------------------------------- power mode

const MODES: [(GUID, &str); 3] = [
    (guid(0x961CC777, 0x2547, 0x4F9D, [0x81, 0x74, 0x7D, 0x86, 0x18, 0x1B, 0x8A, 0x7A]), "Best power efficiency"),
    (guid(0, 0, 0, [0; 8]), "Balanced"),
    (guid(0xDED574B5, 0x45A0, 0x4F42, [0x87, 0x37, 0x46, 0x34, 0x5C, 0x09, 0xC2, 0x38]), "Best performance"),
];
const BALANCED: GUID = guid(0x381B4222, 0xF694, 0x41F0, [0x96, 0x85, 0xFF, 0x5B, 0xB2, 0x60, 0xDF, 0x2E]);

/// Windows 11 keeps a mode for each power source; before, there is one for the current source.
fn mode(dc: bool) -> Option<GUID> {
    type Get = unsafe extern "system" fn(*mut GUID) -> u32;
    let f = dynproc("powrprof.dll", if dc { b"PowerGetUserConfiguredDCPowerMode\0" } else { b"PowerGetUserConfiguredACPowerMode\0" }).or_else(|| dynproc("powrprof.dll", b"PowerGetActualOverlayScheme\0"))?;
    let mut g = GUID::default();
    (unsafe { std::mem::transmute::<*const c_void, Get>(f)(&mut g) } == 0).then_some(g)
}
fn set_mode(dc: bool, g: GUID) -> bool {
    // a GUID passed by value (PowerSetActiveOverlayScheme) is a pointer too on x64
    type Set = unsafe extern "system" fn(*const GUID) -> u32;
    let f = dynproc("powrprof.dll", if dc { b"PowerSetUserConfiguredDCPowerMode\0" } else { b"PowerSetUserConfiguredACPowerMode\0" }).or_else(|| dynproc("powrprof.dll", b"PowerSetActiveOverlayScheme\0"));
    f.is_some_and(|f| unsafe { std::mem::transmute::<*const c_void, Set>(f)(&g) } == 0)
}

// ---------------------------------------------------------------- battery

/// Capacities in mWh (or in the battery's own unit when `relative`).
#[derive(Clone, PartialEq)]
struct Pack {
    design: u32,
    full: u32,
    cycles: u32,
    now: Option<u32>,
    /// mW, negative while discharging.
    rate: Option<i32>,
    relative: bool,
}
fn packs() -> Vec<Pack> {
    const CLASS: GUID = guid(0x72631E54, 0x78A4, 0x11D0, [0xBC, 0xF7, 0x00, 0xAA, 0x00, 0xB7, 0xB3, 0x2A]);
    const UNKNOWN: u32 = 0xffff_ffff;
    let mut out = vec![];
    unsafe {
        let mut n = 0u32;
        if CM_Get_Device_Interface_List_SizeW(&mut n, &CLASS, std::ptr::null(), 0) != 0 || n < 2 {
            return out;
        }
        let mut buf = vec![0u16; n as usize];
        if CM_Get_Device_Interface_ListW(&CLASS, std::ptr::null(), buf.as_mut_ptr(), n, 0) != 0 {
            return out;
        }
        for path in buf.split(|&c| c == 0).filter(|s| !s.is_empty()) {
            let path: Vec<u16> = path.iter().copied().chain(Some(0)).collect();
            let h = CreateFileW(path.as_ptr(), GENERIC_READ | 0x4000_0000 /*GENERIC_WRITE*/, 3, std::ptr::null_mut(), 3 /*OPEN_EXISTING*/, 0x80, 0);
            if h == INVALID_HANDLE_VALUE {
                continue;
            }
            let ask = |code: u32, q: &[u32], a: &mut [u32]| {
                let mut got = 0u32;
                DeviceIoControl(h, code, q.as_ptr() as *const c_void, q.len() as u32 * 4, a.as_mut_ptr() as *mut c_void, a.len() as u32 * 4, &mut got, std::ptr::null_mut()) != 0
            };
            let mut tag = [0u32];
            // BATTERY_INFORMATION: capabilities, technology, chemistry, designed, full, alerts, bias, cycles
            let mut info = [0u32; 9];
            if ask(0x29_4040 /*IOCTL_BATTERY_QUERY_TAG*/, &[0], &mut tag) && tag[0] != 0 && ask(0x29_4044 /*IOCTL_BATTERY_QUERY_INFORMATION*/, &[tag[0], 0, 0], &mut info) {
                // BATTERY_STATUS: state, capacity, voltage, rate
                let mut st = [0u32; 4];
                let ok = ask(0x29_404C /*IOCTL_BATTERY_QUERY_STATUS*/, &[tag[0], 0, 0, 0, 0], &mut st);
                // a system battery, not the one of a mouse
                if info[0] & 0x8000_0000 != 0 {
                    out.push(Pack { design: info[3], full: info[4], cycles: info[8], now: (ok && st[1] != UNKNOWN).then_some(st[1]), rate: (ok && st[3] != 0x8000_0000).then_some(st[3] as i32), relative: info[0] & 0x4000_0000 != 0 });
                }
            }
            CloseHandle(h);
        }
    }
    out
}

// ---------------------------------------------------------------- reading it all

#[derive(Clone, PartialEq, Default)]
struct Caps {
    power_button: bool,
    sleep_button: bool,
    lid: bool,
    sleep: bool,
    /// The hardware and Windows can hibernate; `hiber_file`: it is turned on.
    s4: bool,
    hiber_file: bool,
    battery: bool,
}
fn caps() -> Caps {
    // SYSTEM_POWER_CAPABILITIES (76 bytes)
    let mut c = [0u32; 19];
    if unsafe { GetPwrCapabilities(&mut c) } == 0 {
        return Caps::default();
    }
    let b = |i: usize| (c[i / 4] >> (i % 4 * 8)) as u8 != 0;
    Caps { power_button: b(0), sleep_button: b(1), lid: b(2), sleep: b(3) || b(4) || b(5) || b(20), s4: b(6), hiber_file: b(8), battery: b(30) && !b(31) }
}
/// This PC can hibernate, and it is turned on.
pub fn can_hibernate() -> bool {
    let c = caps();
    c.s4 && c.hiber_file
}

#[derive(Clone, PartialEq)]
struct Pow {
    caps: Caps,
    build: u32,
    plugged: bool,
    charging: bool,
    charge: Option<u8>,
    /// Seconds left on battery.
    left: Option<u32>,
    saver_on: bool,
    /// Kept on by the user, not by the battery's level.
    saver_always: bool,
    packs: Vec<Pack>,
    /// (id, name, active)
    plans: Vec<(GUID, String, bool)>,
    /// Plugged in, on battery.
    modes: [Option<GUID>; 2],
    vals: [[Option<u32>; 2]; PS.len()],
    fast_startup: bool,
    percent: bool,
    /// Apps, Windows.
    dark: [bool; 2],
    screen_saver: bool,
    usb_saver: bool,
    wifi: bool,
    light_sensor: bool,
    presence: Option<PresenceData>,
    /// Recommendations applied here, with what they replaced.
    before: Vec<(Tip, String)>,
}
impl Pow {
    fn val(&self, i: usize, dc: bool) -> Option<u32> {
        self.vals[i][dc as usize]
    }
    fn balanced(&self) -> bool {
        self.plans.iter().any(|p| p.2 && p.0 == BALANCED)
    }
    fn hibernates(&self) -> bool {
        self.caps.s4 && self.caps.hiber_file
    }
    fn status(&self) -> String {
        let Some(c) = self.charge else { return String::new() };
        let more = match (self.charging, self.plugged, self.left) {
            (true, ..) => "charging".into(),
            (_, true, _) => tr!("plugged in").into(),
            (_, _, Some(s)) => tf!("about {0} left", span(s)),
            _ => tr!("on battery").into(),
        };
        format!("{c}%, {more}")
    }
}
fn load_power(all: bool, before: Option<Pow>) -> Pow {
    let mut st = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut st) };
    let caps = caps();
    let battery = caps.battery;
    let mut vals = [[None; 2]; PS.len()];
    if let Some(plan) = active_plan() {
        for (i, v) in vals.iter_mut().enumerate() {
            *v = [read_ps(&plan, i, false), read_ps(&plan, i, true)];
        }
    }
    // these don't change by themselves
    let (wifi, light_sensor, presence) = match before {
        Some(b) if !all => (b.wifi, b.light_sensor, b.presence),
        _ => (sysdata::net_info().adapters.iter().any(|a| a.kind == "Wi-Fi"), mta(light_sensor).unwrap_or(false), load_presence()),
    };
    let light = |v: &str| reg_get_dword(HKEY_CURRENT_USER, THEMES, v).unwrap_or(1) != 0;
    let mut saver: BOOL = 0;
    unsafe { SystemParametersInfoW(16 /*SPI_GETSCREENSAVEACTIVE*/, 0, &mut saver as *mut BOOL as *mut c_void, 0) };
    Pow {
        build: build(),
        plugged: st.ACLineStatus != 0,
        charging: st.BatteryFlag != 255 && st.BatteryFlag & 8 != 0,
        charge: (battery && st.BatteryLifePercent <= 100).then_some(st.BatteryLifePercent),
        left: (st.BatteryLifeTime != u32::MAX).then_some(st.BatteryLifeTime),
        saver_on: st.SystemStatusFlag == 1,
        saver_always: saver_override() == 1 || vals[SAVER_AT][battery as usize].is_some_and(|v| v >= 100),
        packs: if battery { packs() } else { vec![] },
        plans: sysdata::power_plans().into_iter().map(|p| (p.id, p.name, p.active)).collect(),
        modes: [mode(false), mode(true)],
        vals,
        fast_startup: reg_get_dword(HKEY_LOCAL_MACHINE, SESSION_POWER, "HiberbootEnabled").unwrap_or(1) != 0,
        percent: reg_get_dword(HKEY_CURRENT_USER, ADVANCED, "IsBatteryPercentageEnabled").unwrap_or(0) != 0,
        dark: [!light("AppsUseLightTheme"), !light("SystemUsesLightTheme")],
        screen_saver: saver != 0 && reg_get_string(HKEY_CURRENT_USER, "Control Panel\\Desktop", "SCRNSAVE.EXE").is_some_and(|s| !s.is_empty()),
        usb_saver: reg_get_dword(HKEY_LOCAL_MACHINE, USB_KEY, "AttemptRecoveryFromUsbPowerDrain").unwrap_or(1) != 0,
        wifi,
        light_sensor,
        presence,
        before: TIPS.iter().filter_map(|t| Some((t.0, reg_get_string(HKEY_CURRENT_USER, APP_KEY, t.0.key())?))).collect(),
        caps,
    }
}

fn light_sensor() -> bool {
    // ILightSensorStatics::GetDefault
    winrt::factory("Windows.Devices.Sensors.LightSensor", &winrt::iid("45db8c84-c3a8-471e-9a53-6457fad87c0e")).and_then(|f| winrt::get_obj(&f, 6)).is_some()
}

/// "3 minutes", "1 hour 30 minutes"
fn span(secs: u32) -> String {
    let unit = |n: u32, s: &str| format!("{n} {s}{}", if n == 1 { "" } else { "s" });
    match (secs / 3600, secs % 3600 / 60) {
        (0, 0) => unit(secs, "second"),
        (0, m) => unit(m, "minute"),
        (h, 0) => unit(h, "hour"),
        (h, m) => format!("{} {}", unit(h, "hour"), unit(m, "minute")),
    }
}
fn timeout(v: u32) -> String {
    if v == 0 { tr!("Never").into() } else { span(v) }
}
const TIMEOUTS: [u32; 16] = [60, 120, 180, 300, 600, 900, 1200, 1500, 1800, 2700, 3600, 7200, 10800, 14400, 18000, 0];
const ACTIONS: [&str; 5] = ["Do nothing", "Sleep", "Hibernate", "Shut down", "Turn off the display"];

#[derive(Clone, Copy, PartialEq)]
enum PView {
    Main,
    Saving,
    Usage,
}
struct Power {
    view: PView,
    live: Live<Pow>,
    /// Only on the usage page.
    usage: Option<energy::Page>,
}

const W_PLAN: u32 = 1;
const W_MODE: u32 = 2; // + 1 on battery
const W_SAVER: u32 = 4;
const W_SAVER_AT: u32 = 5;
const W_SAVER_DIM: u32 = 6;
const W_PERCENT: u32 = 7;
const W_HIBERNATE: u32 = 8;
const W_FAST: u32 = 9;
const W_REPORT: u32 = 10;
const W_ALL: u32 = 11;
const W_UNDO: u32 = 12;
const W_VALUE: u32 = 100; // + setting * 2 + (on battery)
const W_TIP: u32 = 200; // + Tip

/// The recommendations of the Energy page.
#[derive(Clone, Copy, PartialEq)]
enum Tip {
    Mode,
    Screen,
    Sleep,
    Dark,
    Dim,
    Adaptive,
    ScreenSaver,
    Usb,
    Wifi,
    Leave,
    Away,
}
const TIPS: [(Tip, &str, &str); 11] = [
    (Tip::Mode, "Set the power mode for best power efficiency", "Uses less energy, with a little less performance"),
    (Tip::Screen, "Turn my screen off after 3 minutes", "The screen is one of the parts that use the most energy"),
    (Tip::Sleep, "Put my device to sleep after 3 minutes", "A sleeping device uses very little energy"),
    (Tip::Dark, "Use dark mode", "Dark colors use less energy on some screens"),
    (Tip::Dim, "Set the screen brightness to 70%", "Lower brightness uses less energy"),
    (Tip::Adaptive, "Change brightness automatically when lighting changes", "The screen isn't brighter than it has to be"),
    (Tip::ScreenSaver, "Turn off the screen saver", "Screen savers keep the screen on"),
    (Tip::Usb, "Stop USB devices when my screen is off", "Helps save battery"),
    (Tip::Wifi, "Let Wi-Fi save the most energy while plugged in", "The connection can be a little slower"),
    (Tip::Leave, "Turn off my screen when I leave", "The presence sensor notices when you're gone"),
    (Tip::Away, "Dim my screen when I'm away", "The presence sensor notices when nobody looks at the screen"),
];
const APP_KEY: &str = "Software\\RustyExplorer";

/// "1,,3" as numbers; what can't be read is None.
fn numbers(s: &str) -> [Option<u32>; 2] {
    let mut it = s.split(',').map(|x| x.trim().parse().ok());
    [it.next().flatten(), it.next().flatten()]
}
impl Tip {
    /// Registry value with what it replaced.
    fn key(self) -> &'static str {
        match self {
            Tip::Mode => "EnergyTipMode",
            Tip::Screen => "EnergyTipScreen",
            Tip::Sleep => "EnergyTipSleep",
            Tip::Dark => "EnergyTipDark",
            Tip::Dim => "EnergyTipDim",
            Tip::Adaptive => "EnergyTipAdaptive",
            Tip::ScreenSaver => "EnergyTipScreenSaver",
            Tip::Usb => "EnergyTipUsb",
            Tip::Wifi => "EnergyTipWifi",
            Tip::Leave => "EnergyTipLeave",
            Tip::Away => "EnergyTipAway",
        }
    }
    /// The setting of the power plan it changes, and to what.
    fn plan_value(self) -> Option<(usize, u32)> {
        match self {
            Tip::Screen => Some((SCREEN, 180)),
            Tip::Sleep => Some((SLEEP, 180)),
            Tip::Dim => Some((BRIGHTNESS, 70)),
            Tip::Adaptive => Some((ADAPTIVE, 1)),
            Tip::Wifi => Some((WIFI, 3)),
            _ => None,
        }
    }
    /// Wi-Fi saves energy on battery already.
    fn on_battery(self, battery: bool) -> bool {
        battery && self != Tip::Wifi
    }
    fn applies(self, d: &Pow) -> bool {
        let there = self.plan_value().is_none_or(|(i, _)| d.val(i, false).is_some());
        let laptop = d.caps.lid || d.caps.battery;
        there
            && match self {
                Tip::Mode => d.balanced() && d.modes[0].is_some(),
                Tip::Screen | Tip::Dark => true,
                Tip::Sleep => d.caps.sleep,
                Tip::Dim => laptop,
                Tip::Adaptive => laptop && d.light_sensor,
                Tip::ScreenSaver => d.screen_saver || self.before(d).is_some(),
                Tip::Usb => d.caps.battery,
                Tip::Wifi => d.wifi,
                Tip::Leave => d.presence.as_ref().is_some_and(|p| p.lock.is_some()),
                Tip::Away => d.presence.as_ref().is_some_and(|p| p.adaptive.is_some()),
            }
    }
    /// The plan's value for a power source is as good as the recommended one.
    fn good(self, d: &Pow, dc: bool) -> bool {
        self.plan_value().is_some_and(|(i, to)| {
            d.val(i, dc).is_some_and(|v| match self {
                Tip::Screen | Tip::Sleep => (1..=to).contains(&v),
                Tip::Dim => v <= to,
                _ => v == to,
            })
        })
    }
    fn done(self, d: &Pow) -> bool {
        // both sources when there is a battery
        let all = |f: &dyn Fn(bool) -> bool| f(false) && (!self.on_battery(d.caps.battery) || f(true));
        if self.plan_value().is_some() {
            return all(&|dc| self.good(d, dc));
        }
        match self {
            Tip::Mode => all(&|dc| d.modes[dc as usize] == Some(MODES[0].0)),
            Tip::Dark => d.dark == [true; 2],
            Tip::ScreenSaver => !d.screen_saver,
            Tip::Usb => d.usb_saver,
            Tip::Leave => d.presence.as_ref().is_some_and(|p| p.lock == Some(true)),
            Tip::Away => d.presence.as_ref().is_some_and(|p| p.adaptive == Some(true)),
            _ => false,
        }
    }
    /// What it replaced, if it was applied here.
    fn before(self, d: &Pow) -> Option<&String> {
        d.before.iter().find(|b| b.0 == self).map(|b| &b.1)
    }
    /// The values it is about to replace, as `undo` reads them.
    fn current(self, d: &Pow) -> String {
        let v: [Option<u32>; 2] = if let Some((i, _)) = self.plan_value() {
            [d.val(i, false), d.val(i, true)]
        } else {
            match self {
                Tip::Mode => d.modes.map(|g| g.and_then(|g| MODES.iter().position(|m| m.0 == g)).map(|i| i as u32)),
                Tip::Dark => d.dark.map(|v| Some(v as u32)),
                _ => [Some(0), None],
            }
        };
        v.map(|v| v.map_or(String::new(), |v| v.to_string())).join(",")
    }
    /// Set it for the mains and, with a battery, for the battery; None = leave that one alone.
    fn set(self, v: [Option<u32>; 2], battery: bool) -> bool {
        let both = |f: &dyn Fn(bool, u32) -> bool| v[0].is_none_or(|v| f(false, v)) && (!self.on_battery(battery) || v[1].is_none_or(|v| f(true, v)));
        if let Some((i, _)) = self.plan_value() {
            return both(&|dc, v| set_ps(i, dc, v));
        }
        let on = v[0] == Some(1);
        match self {
            Tip::Mode => both(&|dc, v| set_mode(dc, MODES[(v as usize).min(2)].0)),
            Tip::Dark => {
                let ok = ["AppsUseLightTheme", "SystemUsesLightTheme"].iter().zip(v).all(|(name, v)| v.is_none_or(|v| set_dword(HKEY_CURRENT_USER, THEMES, name, (v == 0) as u32)));
                announce("ImmersiveColorSet");
                ok
            }
            // on = the screen saver is off
            Tip::ScreenSaver => unsafe { SystemParametersInfoW(17 /*SPI_SETSCREENSAVEACTIVE*/, !on as u32, std::ptr::null_mut(), 3 /*save and tell*/) != 0 },
            Tip::Usb => run_elevated(AREA, &["usb-saver", if on { "1" } else { "0" }]),
            Tip::Leave => set_presence(PresenceOption::Lock, on as u32),
            Tip::Away => set_presence(PresenceOption::Adaptive, on as u32),
            _ => false,
        }
    }
    /// What `apply` sets; a power source that is fine already stays as it is.
    fn target(self, d: &Pow) -> [Option<u32>; 2] {
        match (self, self.plan_value()) {
            (Tip::Mode, _) => [Some(0); 2],
            (_, Some((_, to))) => [false, true].map(|dc| (!self.good(d, dc)).then_some(to)),
            _ => [Some(1); 2],
        }
    }
    fn apply(self, before: &str, to: [Option<u32>; 2], battery: bool) -> bool {
        reg_set_string(HKEY_CURRENT_USER, APP_KEY, self.key(), before);
        let ok = self.set(to, battery);
        if !ok {
            reg_delete_value(HKEY_CURRENT_USER, APP_KEY, self.key());
        }
        ok
    }
    fn undo(self, before: &str, battery: bool) -> bool {
        let ok = self.set(numbers(before), battery);
        if ok {
            reg_delete_value(HKEY_CURRENT_USER, APP_KEY, self.key());
        }
        ok
    }
}

impl Power {
    fn new(hwnd: HWND, view: PView) -> Power {
        Power { view, live: Live::new(hwnd, 5, load_power), usage: (view == PView::Usage).then(|| energy::Page::new(hwnd)) }
    }

    fn draw_battery(&self, p: &mut Pen, d: &Pow) {
        if let Some(c) = d.charge {
            p.section(tr!("Battery"));
            p.native_row(tr!("Battery level"), &d.status(), 0, Ctl::Text(format!("{c}%")), true, 0);
            let bar = crate::gfx::rcw(p.x, p.y, p.w, p.s(6));
            crate::gfx::round_fill(p.dc, &bar, p.s(3), p.t.border);
            let low = c <= 20 && !d.plugged;
            crate::gfx::round_fill(p.dc, &crate::gfx::rcw(p.x, p.y, (p.w * c as i32 / 100).max(p.s(6)), p.s(6)), p.s(3), if low { p.t.danger } else { p.t.accent });
            p.gap(14);
        }
    }
    fn draw_packs(&self, p: &mut Pen, d: &Pow) {
        const UNKNOWN: u32 = 0xffff_ffff;
        for (i, b) in d.packs.iter().enumerate() {
            p.section(&if d.packs.len() > 1 { tf!("Battery {0}", i + 1) } else { tr!("Battery capacity").into() });
            let cap = |v: u32| match v {
                0 | UNKNOWN => tr!("Not known").to_string(),
                v if b.relative => v.to_string(),
                v => format!("{:.1} Wh", v as f64 / 1000.0),
            };
            p.kv(tr!("Capacity when new"), &cap(b.design));
            p.kv(tr!("Full charge now"), &cap(b.full));
            if ![0, UNKNOWN].contains(&b.design) && ![0, UNKNOWN].contains(&b.full) {
                p.kv(tr!("Health"), &tf!("{0}% of the capacity when new", (b.full as u64 * 100 / b.design as u64).min(100)));
            }
            if let Some(n) = b.now {
                p.kv(tr!("Charge"), &cap(n));
            }
            if b.cycles != 0 {
                p.kv(tr!("Charge cycles"), &b.cycles.to_string());
            }
            if let Some(r) = b.rate.filter(|&r| r != 0 && !b.relative) {
                p.kv(if r < 0 { tr!("Using") } else { tr!("Charging at") }, &format!("{:.1} W", r.unsigned_abs() as f64 / 1000.0));
            }
        }
    }
    /// The rows of some settings of the plan, for each power source.
    fn draw_values(&self, p: &mut Pen, d: &Pow, rows: &[(usize, &str)], text: &dyn Fn(u32) -> String) {
        for dc in [false, true] {
            if dc && !d.caps.battery {
                break;
            }
            if d.caps.battery {
                p.gap(4);
                p.sub_heading(if dc { tr!("On battery") } else { tr!("Plugged in") }, "");
            }
            for &(i, name) in rows {
                if let Some(v) = d.val(i, dc) {
                    p.native_row(name, "", 0, Ctl::Combo(text(v)), true, W_VALUE + i as u32 * 2 + dc as u32);
                }
            }
        }
    }

    fn draw_main(&self, p: &mut Pen, d: &Pow) {
        self.draw_battery(p, d);
        p.section(tr!("Power"));
        p.nav_row(tr!("Energy recommendations"), tr!("Lower your carbon footprint and electricity use with these settings"), 0, go("EnergySaving"));
        let plan = d.plans.iter().find(|x| x.2).map_or(tr!("Choose").to_string(), |x| x.1.clone());
        if d.modes[0].is_some() {
            let on = d.balanced();
            let desc = if on { tr!("Get the performance you need while saving power") } else { tr!("The power plan in use decides this. Choose the Balanced plan to set it.") };
            for dc in [false, true] {
                if dc && (!d.caps.battery || d.modes[1].is_none()) {
                    break;
                }
                let name = match (d.caps.battery, dc) {
                    (false, _) => tr!("Power mode"),
                    (_, false) => tr!("Power mode while plugged in"),
                    _ => tr!("Power mode on battery"),
                };
                let cur = d.modes[dc as usize].and_then(|g| MODES.iter().find(|m| m.0 == g)).map_or(tr!("Balanced"), |m| m.1);
                p.native_row(name, if dc { "" } else { desc }, 0, Ctl::Combo(cur.into()), on, W_MODE + dc as u32);
            }
        }
        p.native_row(tr!("Power plan"), tr!("A set of power settings. The ones below are saved in the plan in use."), 0, Ctl::Combo(plan), true, W_PLAN);

        let mut rows = vec![(SCREEN, tr!("Turn my screen off after"))];
        if d.caps.sleep {
            rows.push((SLEEP, tr!("Make my device sleep after")));
        }
        if d.hibernates() {
            rows.push((HIBERNATE, tr!("Make my device hibernate after")));
        }
        p.section(if rows.len() > 2 { tr!("Screen, sleep and hibernate timeouts") } else { tr!("Screen and sleep timeouts") });
        self.draw_values(p, d, &rows, &timeout);

        let mut rows = vec![];
        if d.caps.power_button {
            rows.push((POWER_BUTTON, tr!("Pressing the power button will make my PC")));
        }
        if d.caps.sleep_button {
            rows.push((SLEEP_BUTTON, tr!("Pressing the sleep button will make my PC")));
        }
        if d.caps.lid {
            rows.push((LID, tr!("Closing the lid will make my PC")));
        }
        if !rows.is_empty() {
            p.section(if d.caps.lid { tr!("Lid, power and sleep button controls") } else { tr!("Power and sleep button controls") });
            self.draw_values(p, d, &rows, &|v| ACTIONS.get(v as usize).map_or(tr!("Choose").into(), |s| s.to_string()));
        }

        // without a battery only Windows 11 24H2 has it
        if d.caps.battery || d.build >= 26100 {
            p.section(tr!("Energy saver"));
            let at = d.val(SAVER_AT, d.caps.battery).unwrap_or(0);
            let always = d.saver_always;
            let desc = if d.saver_on { tr!("Energy saver is on now") } else { tr!("Limits some notifications and background activity, and lowers performance a little") };
            p.native_row(tr!("Always use energy saver"), desc, 0, Ctl::Switch(always), true, W_SAVER);
            if d.caps.battery {
                let t = if at == 0 { tr!("Never").into() } else if always { tr!("Always").into() } else { format!("{at}%") };
                p.native_row(tr!("Turn energy saver on automatically when battery level is at"), "", 0, Ctl::Combo(t), !always, W_SAVER_AT);
                if let Some(v) = d.val(SAVER_DIM, true) {
                    p.native_row(tr!("Lower screen brightness when using energy saver"), "", 0, Ctl::Switch(v < 100), true, W_SAVER_DIM);
                }
            }
        }
        if d.caps.battery {
            self.draw_packs(p, d);
            p.gap(8);
            p.native_row(tr!("Battery percentage"), tr!("Next to the battery icon of Windows' own taskbar"), 0, Ctl::Switch(d.percent), true, W_PERCENT);
        }
        p.section(tr!("More"));
        p.nav_row(if d.caps.battery { tr!("Battery usage and report") } else { tr!("Energy usage") }, "", 0, go("EmissionMonitor"));
        if d.presence.is_some() {
            p.nav_row(tr!("Presence sensing"), tr!("Lock or wake the device when you leave or come back"), 0, go("HumanPresence"));
        }
        if d.caps.s4 {
            p.native_row(tr!("Hibernate"), tr!("Saves your open apps to disk and turns the device off completely"), 0, Ctl::Switch(d.caps.hiber_file), true, W_HIBERNATE);
            p.native_row(tr!("Fast startup"), if d.caps.hiber_file { tr!("Starts faster after a shutdown by saving part of Windows to disk. Doesn't affect a restart.") } else { tr!("Needs hibernate to be on") }, 0, Ctl::Switch(d.caps.hiber_file && d.fast_startup), d.caps.hiber_file, W_FAST);
        }
        p.nav_row(tr!("Change advanced power settings"), tr!("Every setting of the power plans"), 0, Hot::Act(parse_spec("cpl:powercfg.cpl,,3")));
    }
    fn draw_saving(&self, p: &mut Pen, d: &Pow) {
        let tips: Vec<_> = TIPS.iter().enumerate().filter(|(_, t)| t.0.applies(d)).map(|(i, t)| (i, t, t.0.done(d))).collect();
        let done = tips.iter().filter(|t| t.2).count();
        p.para(tr!("These settings make your PC use less energy, which lowers its carbon emissions."), p.t.dim);
        p.native_row(&tf!("{0} of {1} recommendations applied", done, tips.len()), "", 0, if done < tips.len() { Ctl::Button(tr!("Apply all").into()) } else { Ctl::None }, true, W_ALL);
        if tips.iter().any(|t| t.2 && t.1.0.before(d).is_some()) {
            p.native_row(tr!("Undo the recommendations applied here"), tr!("Goes back to the settings you had before"), 0, Ctl::Button(tr!("Undo all").into()), true, W_UNDO);
        }
        for (title, want) in [(tr!("Recommendations"), false), (tr!("Already applied"), true)] {
            if tips.iter().any(|t| t.2 == want) {
                p.section(title);
            }
            for (i, t, _) in tips.iter().filter(|t| t.2 == want) {
                let ctl = match (want, t.0.before(d)) {
                    (false, _) => Ctl::Button(tr!("Apply").into()),
                    (_, Some(_)) => Ctl::Button(tr!("Undo").into()),
                    _ => Ctl::Text(tr!("Applied").into()),
                };
                p.native_row(t.1, t.2, 0, ctl, true, W_TIP + *i as u32);
            }
        }
        p.section(tr!("More ways to save energy"));
        p.nav_row(tr!("Display"), tr!("HDR, a high refresh rate and a high brightness use more energy"), 0, go("PCSystemDisplay2"));
        p.nav_row(tr!("Energy usage"), tr!("Which apps use the most"), 0, go("EmissionMonitor"));
        p.nav_row(tr!("Power"), tr!("Set other values, and turn energy saver on"), 0, go("PowerAndBattery"));
    }
    fn draw_usage(&self, p: &mut Pen, d: &Pow) {
        self.draw_battery(p, d);
        if let Some(u) = &self.usage {
            u.draw(p, d.caps.battery);
        }
        self.draw_packs(p, d);
        p.section(tr!("More"));
        if d.caps.battery {
            p.native_row(tr!("Battery report"), tr!("How much the battery was used in the last days, its capacity over time and how long it lasts"), 0, Ctl::Button(tr!("Create").into()), true, W_REPORT);
        }
        p.nav_row(tr!("Energy recommendations"), tr!("Settings that make your PC use less energy"), 0, go("EnergySaving"));
    }
}
impl Native for Power {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let Some(d) = self.live.draw(p) else { return };
        match self.view {
            PView::Main => self.draw_main(p, &d),
            PView::Saving => self.draw_saving(p, &d),
            PView::Usage => self.draw_usage(p, &d),
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(d) = self.live.get() else { return };
        let battery = d.caps.battery;
        if energy::IDS.contains(&id) {
            if let Some(u) = &mut self.usage {
                u.act(id, battery, hwnd, x, y);
            }
            return;
        }
        match id {
            W_PLAN => {
                let names: Vec<String> = d.plans.iter().map(|p| p.1.clone()).collect();
                if let Some(g) = choose(hwnd, x, y, &names, d.plans.iter().position(|p| p.2)).map(|i| d.plans[i].0) {
                    self.live.change(hwnd, move || sysdata::select_power_plan(&g));
                }
            }
            W_MODE | 3 => {
                let dc = id != W_MODE;
                let at = d.modes[dc as usize].and_then(|g| MODES.iter().position(|m| m.0 == g));
                if let Some(i) = choose(hwnd, x, y, &MODES.map(|m| m.1.to_string()), at) {
                    self.live.change(hwnd, move || set_mode(dc, MODES[i].0));
                }
            }
            W_SAVER => {
                let on = !d.saver_always;
                self.live.change(hwnd, move || set_energy_saver(on));
            }
            W_SAVER_AT => {
                let v = [0u32, 10, 20, 30, 40, 50];
                let names = v.map(|v| if v == 0 { tr!("Never").to_string() } else { format!("{v}%") });
                if let Some(i) = choose(hwnd, x, y, &names, v.iter().position(|&v| Some(v) == d.val(SAVER_AT, true))) {
                    // as Settings does: a new threshold ends an older override
                    self.live.change(hwnd, move || set_ps(SAVER_AT, true, v[i]) && set_saver_override(2));
                }
            }
            W_SAVER_DIM => {
                // 70 is Windows' own value
                let v = if d.val(SAVER_DIM, true).unwrap_or(100) < 100 { 100 } else { 70 };
                self.live.change(hwnd, move || set_ps(SAVER_DIM, true, v));
            }
            W_PERCENT => self.live.change(hwnd, move || {
                let ok = set_dword(HKEY_CURRENT_USER, ADVANCED, "IsBatteryPercentageEnabled", !d.percent as u32);
                announce("TraySettings");
                ok
            }),
            W_HIBERNATE => {
                let on = !d.caps.hiber_file;
                if on || dialogs::confirm(hwnd, tr!("Hibernate"), tr!("Turn hibernate off? This also turns off fast startup, and frees the space of the hibernation file.")) {
                    self.live.change(hwnd, move || run_elevated(AREA, &["hibernate", if on { "1" } else { "0" }]));
                }
            }
            W_FAST => self.live.change(hwnd, move || run_elevated(AREA, &["fast-startup", if d.fast_startup { "0" } else { "1" }])),
            W_REPORT => self.live.change(hwnd, || {
                let out = join_path(&temp_dir(), "battery-report.html");
                run_tool("powercfg.exe", &["/batteryreport", "/output", &out]) && shell_exec(0, &out, "", None, None)
            }),
            W_ALL => {
                let todo: Vec<_> = TIPS.iter().map(|t| t.0).filter(|t| t.applies(&d) && !t.done(&d)).map(|t| (t, t.current(&d), t.target(&d))).collect();
                self.live.change(hwnd, move || todo.iter().fold(true, |ok, (t, old, to)| t.apply(old, *to, battery) && ok));
            }
            W_UNDO => {
                let todo: Vec<(Tip, String)> = d.before.iter().filter(|b| b.0.applies(&d) && b.0.done(&d)).cloned().collect();
                self.live.change(hwnd, move || todo.iter().fold(true, |ok, (t, old)| t.undo(old, battery) && ok));
            }
            W_VALUE..=199 => {
                let (i, dc) = ((id - W_VALUE) as usize / 2, id % 2 == 1);
                let cur = d.val(i, dc);
                let list: Vec<(u32, String)> = if i <= HIBERNATE {
                    TIMEOUTS.iter().map(|&t| (t, timeout(t))).collect()
                } else {
                    let ok = |a: usize| match a {
                        1 => d.caps.sleep,
                        2 => d.hibernates(),
                        4 => i != LID,
                        _ => true,
                    };
                    (0..ACTIONS.len()).filter(|&a| ok(a)).map(|a| (a as u32, ACTIONS[a].to_string())).collect()
                };
                let names: Vec<String> = list.iter().map(|l| l.1.clone()).collect();
                if let Some(v) = choose(hwnd, x, y, &names, list.iter().position(|l| Some(l.0) == cur)).map(|k| list[k].0) {
                    self.live.change(hwnd, move || set_ps(i, dc, v));
                }
            }
            _ => {
                if let Some(t) = TIPS.get(id.wrapping_sub(W_TIP) as usize).map(|t| t.0) {
                    match (t.done(&d), t.before(&d).cloned()) {
                        (false, _) => {
                            let (old, to) = (t.current(&d), t.target(&d));
                            self.live.change(hwnd, move || t.apply(&old, to, battery));
                        }
                        (_, Some(old)) => self.live.change(hwnd, move || t.undo(&old, battery)),
                        _ => {}
                    }
                }
            }
        }
    }
}

// ================================================================== PRESENCE SENSING

const IID_SENSOR_STATICS2: GUID = winrt::iid("5de35843-d260-5a87-995e-ace91326e1c4");
const IID_PRESENCE_STATICS: GUID = winrt::iid("7f343202-e010-52c4-af0c-04a8f1e033da");
const IID_PRESENCE_SETTINGS2: GUID = winrt::iid("a26f705e-8696-5eb4-b9e1-26a508de1cd4");
const IID_PRESENCE_FEATURES2: GUID = winrt::iid("08a9cdda-d929-5ec2-81e2-940bafa089cf");

/// Id of the presence sensor, if this PC has one.
fn presence_sensor() -> Option<String> {
    let st = winrt::factory("Windows.Devices.Sensors.HumanPresenceSensor", &IID_SENSOR_STATICS2)?;
    Some(winrt::get_string(&winrt::get_obj(&st, 7)?, 6)).filter(|s| !s.is_empty())
}

const IID_PRESENCE_SETTINGS3: GUID = winrt::iid("89757226-acc1-4f58-81df-47f1d69537f2");
const IID_PRESENCE_FEATURES3: GUID = winrt::iid("ed4e03aa-5ca2-5c02-b783-262e91295619");
const IID_PROPERTY_VALUES: GUID = winrt::iid("629bdbc8-d932-4ff4-96b9-8d96c5c1e858");
/// IReference<UInt32>
const IID_REF_U32: GUID = winrt::iid("513ef3af-e784-5325-a91e-97c2b8111cf3");

/// None: the device or this Windows can't do it.
#[derive(Clone, PartialEq, Default)]
struct PresenceData {
    lock: Option<bool>,
    lock_external: Option<bool>,
    /// Millimeters.
    lock_distance: Option<u32>,
    wake: Option<bool>,
    wake_external: Option<bool>,
    /// Doesn't wake while energy saver is on.
    wake_saver: Option<bool>,
    wake_distance: Option<u32>,
    /// Dim when looking away.
    attention: Option<bool>,
    /// Dim when away.
    adaptive: Option<bool>,
    adaptive_external: Option<bool>,
    /// Someone else looks at the screen.
    onlooker: Option<bool>,
    onlooker_action: Option<i32>,
    onlooker_back: Option<i32>,
    /// Distances that can be chosen, in millimeters.
    distances: Vec<u32>,
    /// 100 ns units, as TimeSpan.
    lock_after: i64,
    timeouts: Vec<i64>,
}
fn presence_statics() -> Option<Com> {
    winrt::factory("Windows.Devices.Sensors.HumanPresenceSettings", &IID_PRESENCE_STATICS)
}
type GetI64 = unsafe extern "system" fn(*mut c_void, *mut i64) -> HRESULT;
/// The numbers of an IVectorView of TimeSpan or UInt32.
fn view_numbers<T: Default>(v: &Com) -> Vec<T> {
    type GetAt<T> = unsafe extern "system" fn(*mut c_void, u32, *mut T) -> HRESULT;
    let mut out = vec![];
    for i in 0..winrt::get_i32(v, 7).unwrap_or(0).clamp(0, 32) as u32 {
        let mut t = T::default();
        if unsafe { v.f::<GetAt<T>>(6)(v.0, i, &mut t) } == 0 {
            out.push(t);
        }
    }
    out
}
fn read_presence() -> Option<PresenceData> {
    let id = presence_sensor()?;
    let st = presence_statics()?;
    let h = winrt::HStr::new(&id);
    let feat = winrt::get_obj_with(&st, 11, h.0)?;
    let set = winrt::get_obj(&st, 7)?;
    let ask = |o: &Com, iid: &GUID| unsafe { o.query(iid) };
    let (feat2, feat3) = (ask(&feat, &IID_PRESENCE_FEATURES2), ask(&feat, &IID_PRESENCE_FEATURES3));
    let (set2, set3) = (ask(&set, &IID_PRESENCE_SETTINGS2), ask(&set, &IID_PRESENCE_SETTINGS3));
    let can = |o: Option<&Com>, slot| o.and_then(|o| winrt::get_bool(o, slot)) == Some(true);
    // a value of an object with options (WakeOptions 8, DimmingOptions 9, LockOptions 10)
    let option = |obj: usize, slot: usize| set2.as_ref().and_then(|s| winrt::get_obj(s, obj)).and_then(|o| winrt::get_bool(&o, slot));
    let distance = |slot: usize| winrt::get_obj(&set, slot).and_then(|r| winrt::get_i32(&r, 6)).map(|v| v as u32);
    let mut d = PresenceData { distances: winrt::get_obj(&feat, 7).map(|v| view_numbers(&v)).unwrap_or_default(), ..Default::default() };
    if can(Some(&feat), 8) {
        d.wake = winrt::get_bool(&set, 8);
        (d.wake_external, d.wake_saver, d.wake_distance) = (option(8, 6), option(8, 8), distance(10));
    }
    if can(Some(&feat), 9) {
        d.lock = winrt::get_bool(&set, 12);
        (d.lock_external, d.lock_distance) = (option(10, 6), distance(14));
    }
    if can(Some(&feat), 10) {
        d.attention = winrt::get_bool(&set, 18);
    }
    if can(feat2.as_ref(), 6) {
        d.adaptive = set2.as_ref().and_then(|s| winrt::get_bool(s, 6));
        d.adaptive_external = option(9, 6);
    }
    if can(feat3.as_ref(), 6) {
        d.onlooker = set3.as_ref().and_then(|s| winrt::get_bool(s, 6));
        let o = set3.as_ref().and_then(|s| winrt::get_obj(s, 8));
        d.onlooker_action = o.as_ref().and_then(|o| winrt::get_i32(o, 6));
        d.onlooker_back = o.as_ref().and_then(|o| winrt::get_i32(o, 8));
    }
    unsafe { set.f::<GetI64>(16)(set.0, &mut d.lock_after) };
    d.timeouts = winrt::get_obj(&st, 12).map(|v| view_numbers(&v)).unwrap_or_default();
    Some(d)
}
fn load_presence() -> Option<PresenceData> {
    mta(read_presence).flatten()
}
/// Change the settings with `f` and save them.
fn change_presence(f: impl FnOnce(&Com) -> Option<HRESULT> + Send + 'static) -> bool {
    mta(move || {
        let Some((st, set)) = presence_statics().and_then(|st| winrt::get_obj(&st, 7).map(|s| (st, s))) else { return false };
        type Update = unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT;
        f(&set) == Some(0) && unsafe { st.f::<Update>(9)(st.0, set.0) } == 0
    })
    .unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq)]
enum PresenceOption {
    Lock,
    LockExternal,
    LockDistance,
    Wake,
    WakeExternal,
    WakeSaver,
    WakeDistance,
    Attention,
    Adaptive,
    AdaptiveExternal,
    Onlooker,
    OnlookerAction,
    OnlookerBack,
}
fn set_presence(what: PresenceOption, v: u32) -> bool {
    use PresenceOption::*;
    change_presence(move |s| unsafe {
        let flag = |o: &Com, slot: usize| o.f::<unsafe extern "system" fn(*mut c_void, u8) -> HRESULT>(slot)(o.0, (v != 0) as u8);
        let choice = |o: &Com, slot: usize| o.f::<unsafe extern "system" fn(*mut c_void, i32) -> HRESULT>(slot)(o.0, v as i32);
        let option = |obj: usize, slot: usize| Some(flag(&winrt::get_obj(&s.query(&IID_PRESENCE_SETTINGS2)?, obj)?, slot));
        let onlooker = |slot: usize| Some(choice(&winrt::get_obj(&s.query(&IID_PRESENCE_SETTINGS3)?, 8)?, slot));
        let distance = |slot: usize| {
            // IPropertyValueStatics::CreateUInt32
            let pv = winrt::factory("Windows.Foundation.PropertyValue", &IID_PROPERTY_VALUES)?;
            let mut p: *mut c_void = std::ptr::null_mut();
            if pv.f::<unsafe extern "system" fn(*mut c_void, u32, Out) -> HRESULT>(11)(pv.0, v, &mut p) != 0 || p.is_null() {
                return None;
            }
            let r = Com(p).query(&IID_REF_U32)?;
            Some(s.f::<unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT>(slot)(s.0, r.0))
        };
        match what {
            Lock => Some(flag(s, 13)),
            LockExternal => option(10, 7),
            LockDistance => distance(15),
            Wake => Some(flag(s, 9)),
            WakeExternal => option(8, 7),
            WakeSaver => option(8, 9),
            WakeDistance => distance(11),
            Attention => Some(flag(s, 19)),
            Adaptive => Some(flag(&s.query(&IID_PRESENCE_SETTINGS2)?, 7)),
            AdaptiveExternal => option(9, 7),
            Onlooker => Some(flag(&s.query(&IID_PRESENCE_SETTINGS3)?, 7)),
            OnlookerAction => onlooker(7),
            OnlookerBack => onlooker(9),
        }
    })
}

struct Presence {
    live: Live<Option<PresenceData>>,
}
const H_LOCK_AFTER: u32 = 50;
const H_OPTION: u32 = 100; // + PresenceOption
/// OnlookerDetectionAction, OnlookerDetectionBackOnMode
const ONLOOKER_ACTIONS: [&str; 3] = ["Dim my screen", "Notify me", "Dim my screen and notify me"];
const ONLOOKER_BACK: [&str; 4] = ["Only when I turn it on", "After 1 hour", "After 4 hours", "After 1 day"];

fn ticks(t: i64) -> String {
    match t / 10_000_000 {
        0 => tr!("Immediately").into(),
        s => span(s.clamp(0, u32::MAX as i64) as u32),
    }
}
fn meters(mm: u32) -> String {
    format!("{:.1} m ({:.1} ft)", mm as f64 / 1000.0, mm as f64 / 304.8)
}
impl PresenceData {
    fn flag(&self, o: PresenceOption) -> Option<bool> {
        use PresenceOption::*;
        match o {
            Lock => self.lock,
            LockExternal => self.lock_external,
            Wake => self.wake,
            WakeExternal => self.wake_external,
            WakeSaver => self.wake_saver,
            Attention => self.attention,
            Adaptive => self.adaptive,
            AdaptiveExternal => self.adaptive_external,
            Onlooker => self.onlooker,
            _ => None,
        }
    }
}
impl Native for Presence {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        use PresenceOption::*;
        let Some(d) = self.live.draw(p) else { return };
        let Some(d) = d else {
            p.para(tr!("This PC doesn't have a presence sensor that Windows can use."), p.t.dim);
            return;
        };
        let flag = |p: &mut Pen, name: &str, desc: &str, level: i32, o: PresenceOption| {
            let v = d.flag(o);
            if let Some(on) = v {
                p.native_row(name, desc, level, Ctl::Switch(on), true, H_OPTION + o as u32);
            }
            v == Some(true)
        };
        let distance = |p: &mut Pen, name: &str, v: Option<u32>, o: PresenceOption| {
            if !d.distances.is_empty() {
                p.native_row(name, "", 1, Ctl::Combo(v.map_or(tr!("Default").into(), meters)), true, H_OPTION + o as u32);
            }
        };
        const EXTERNAL: &str = "Also when an external display is connected";
        if flag(p, tr!("Turn off my screen when I leave"), tr!("Also locks the device"), 0, Lock) {
            if !d.timeouts.is_empty() {
                p.native_row(tr!("When I'm away for this long"), "", 1, Ctl::Combo(ticks(d.lock_after)), true, H_LOCK_AFTER);
            }
            distance(p, tr!("I've left when I'm farther than"), d.lock_distance, LockDistance);
            flag(p, EXTERNAL, "", 1, LockExternal);
        }
        if flag(p, tr!("Wake my device when I approach"), "", 0, Wake) {
            distance(p, tr!("Wake when I'm closer than"), d.wake_distance, WakeDistance);
            flag(p, EXTERNAL, "", 1, WakeExternal);
            flag(p, tr!("Don't do it while energy saver is on"), "", 1, WakeSaver);
        }
        flag(p, tr!("Dim my screen when I look away"), "", 0, Attention);
        if flag(p, tr!("Dim my screen when I'm away"), "", 0, Adaptive) {
            flag(p, EXTERNAL, "", 1, AdaptiveExternal);
        }
        if flag(p, tr!("Tell me when someone else looks at my screen"), "", 0, Onlooker) {
            if let Some(a) = d.onlooker_action {
                p.native_row(tr!("What to do"), "", 1, Ctl::Combo(ONLOOKER_ACTIONS.get(a as usize).unwrap_or(&tr!("Choose")).to_string()), true, H_OPTION + OnlookerAction as u32);
            }
            if let Some(b) = d.onlooker_back {
                p.native_row(tr!("Turn it back on after I turn it off"), "", 1, Ctl::Combo(ONLOOKER_BACK.get(b as usize).unwrap_or(&tr!("Choose")).to_string()), true, H_OPTION + OnlookerBack as u32);
            }
        }
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Presence sensing privacy"), tr!("Choose which apps can use the sensor"), 0, go("PrivacyHumanPresence"));
        p.nav_row(tr!("Sign-in options"), "", 0, go("SignInOptions2"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        use PresenceOption::*;
        let Some(Some(d)) = self.live.get() else { return };
        if id == H_LOCK_AFTER {
            let names: Vec<String> = d.timeouts.iter().map(|&t| ticks(t)).collect();
            if let Some(t) = choose(hwnd, x, y, &names, d.timeouts.iter().position(|&t| t == d.lock_after)).map(|i| d.timeouts[i]) {
                type PutI64 = unsafe extern "system" fn(*mut c_void, i64) -> HRESULT;
                self.live.change(hwnd, move || change_presence(move |s| Some(unsafe { s.f::<PutI64>(17)(s.0, t) })));
            }
            return;
        }
        let all = [Lock, LockExternal, LockDistance, Wake, WakeExternal, WakeSaver, WakeDistance, Attention, Adaptive, AdaptiveExternal, Onlooker, OnlookerAction, OnlookerBack];
        let Some(o) = all.into_iter().find(|&o| H_OPTION + o as u32 == id) else { return };
        let pick = |names: Vec<String>, at: Option<usize>| choose(hwnd, x, y, &names, at);
        let texts = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let v = match o {
            LockDistance | WakeDistance => {
                let cur = if o == LockDistance { d.lock_distance } else { d.wake_distance };
                pick(d.distances.iter().map(|&m| meters(m)).collect(), d.distances.iter().position(|&m| Some(m) == cur)).map(|i| d.distances[i])
            }
            OnlookerAction => pick(texts(&ONLOOKER_ACTIONS), d.onlooker_action.map(|v| v as usize)).map(|i| i as u32),
            OnlookerBack => pick(texts(&ONLOOKER_BACK), d.onlooker_back.map(|v| v as usize)).map(|i| i as u32),
            _ => d.flag(o).map(|on| !on as u32),
        };
        if let Some(v) = v {
            self.live.change(hwnd, move || set_presence(o, v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_values() {
        assert_eq!(numbers("180,"), [Some(180), None]);
        assert_eq!(numbers(",0"), [None, Some(0)]);
        assert_eq!(numbers(""), [None, None]);
        let mut keys: Vec<_> = TIPS.iter().map(|t| t.0.key()).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), TIPS.len());
    }
}
