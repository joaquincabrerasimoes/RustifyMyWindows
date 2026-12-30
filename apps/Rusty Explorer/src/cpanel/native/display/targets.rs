//! Displays as `Windows.Devices.Display.Core` (public) sees them, removed ones too, and adaptive
//! color, which only has an interface private to Windows. Parts a Windows doesn't have read as
//! "not supported". Blocks: call it on a thread with COM started.
use super::*;

const CORE_STATICS: GUID = winrt::iid("2b6b9446-b999-5535-9d69-53f092c780a1");
const CORE_PATH2: GUID = winrt::iid("f32459c5-e994-570b-9ec8-ef42c35a8547");
/// IReference<DisplayPresentationRate>
const RATE_REF: GUID = winrt::iid("08882ddb-a981-5887-b751-106993d66229");
/// Property of a path: the lowest rate the display can go down to. It has no public name; it is
/// where Windows' Settings reads it.
const LOWEST_RATE: GUID = winrt::iid("d2db8e11-6861-4d69-912c-eee5590e1980");

#[derive(Clone)]
pub(super) struct Target {
    pub adapter: Luid,
    pub id: u32,
    /// 0 a normal display, 1 a headset, 2 removed from the desktop.
    pub usage: i32,
    pub connected: bool,
    pub path: String,
    stable_id: String,
    pub lowest_rate: Option<f64>,
}
/// DisplayPresentationRate
#[repr(C)]
#[derive(Default)]
struct Rate {
    num: u32,
    den: u32,
    /// Refreshes of the screen for each new picture.
    per: i32,
}
impl Rate {
    fn hz(&self) -> f64 {
        self.num as f64 / self.den.max(1) as f64 / self.per.max(1) as f64
    }
}
fn rate(o: &Com, slot: usize) -> Option<Rate> {
    let f: unsafe extern "system" fn(*mut c_void, *mut Rate) -> HRESULT = unsafe { o.f(slot) };
    let mut r = Rate::default();
    (unsafe { f(o.0, &mut r) } == 0 && r.num > 0).then_some(r)
}
fn lowest_rate(path: &Com) -> Option<f64> {
    // only a path of a Windows with virtual refresh rates counts
    unsafe { path.query(&CORE_PATH2) }?;
    let props = winrt::get_obj(path, 29)?;
    // IMapView<GUID, IInspectable>: HasKey, then Lookup
    let has: unsafe extern "system" fn(*mut c_void, *const GUID, *mut u8) -> HRESULT = unsafe { props.f(8) };
    let mut there = 0u8;
    if unsafe { has(props.0, &LOWEST_RATE, &mut there) } != 0 || there == 0 {
        return None;
    }
    let find: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = unsafe { props.f(6) };
    let mut v = std::ptr::null_mut();
    if unsafe { find(props.0, &LOWEST_RATE, &mut v) } != 0 || v.is_null() {
        return None;
    }
    rate(&unsafe { Com(v).query(&RATE_REF) }?, 6).map(|r| r.hz())
}
pub(super) fn read() -> Vec<Target> {
    let Some(f) = winrt::factory("Windows.Devices.Display.Core.DisplayManager", &CORE_STATICS) else { return vec![] };
    // 2 = VirtualRefreshRateAware (Windows 11)
    let make: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { f.f(6) };
    let Some(manager) = [2u32, 0].iter().find_map(|&o| {
        let mut p = std::ptr::null_mut();
        (unsafe { make(f.0, o, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
    }) else {
        return vec![];
    };
    // the state as it is now; its error code is 0 when it could be read
    let state = winrt::get_obj(&manager, 10).filter(|r| winrt::get_i32(r, 6) == Some(0)).and_then(|r| winrt::get_obj(&r, 8));
    let Some(all) = winrt::get_obj(&manager, 6) else { return vec![] };
    winrt::vector_items(&all)
        .iter()
        .filter_map(|t| {
            let adapter = winrt::get_obj(t, 6)?;
            // get_Id: a DisplayAdapterId, laid out as a LUID
            let id: unsafe extern "system" fn(*mut c_void, *mut Luid) -> HRESULT = unsafe { adapter.f(6) };
            let mut luid = Luid::default();
            if unsafe { id(adapter.0, &mut luid) } != 0 {
                return None;
            }
            let path = state.as_ref().and_then(|s| winrt::get_obj_with(s, 15, t.0));
            Some(Target {
                adapter: luid,
                id: winrt::get_i32(t, 8)? as u32,
                usage: winrt::get_i32(t, 12).unwrap_or(0),
                connected: winrt::get_bool(t, 9) == Some(true),
                path: winrt::get_string(t, 7),
                stable_id: winrt::get_string(t, 14),
                lowest_rate: path.as_ref().and_then(lowest_rate),
            })
        })
        .collect()
}

// ------------------------------------------------------------------ removing a display from the desktop
/// GUID_MONITOR_OVERRIDE_PSEUDO_SPECIALIZED (ntddvdeo.h)
const PSEUDO_SPECIALIZED: GUID = winrt::iid("f196c02f-f86f-4f9a-aa15-e9cebdfe3b96");
/// Undocumented type, the one Windows' Settings uses: 48 bytes with the header.
const SET_REMOVED: i32 = -23;
#[repr(C)]
#[derive(Clone, Copy)]
struct Remove {
    kind: GUID,
    on: u32,
    /// Which monitor it is for, in two halves (no padding: the header is 20 bytes)
    key: [u32; 2],
}
const _: () = assert!(std::mem::size_of::<Packet<Remove>>() == 48);
#[repr(C)]
struct UnicodeString {
    len: u16,
    max: u16,
    s: *const u16,
}
/// The two hashes of a monitor's id and the kind of override, as Settings makes them.
fn removal_key(stable_id: &str) -> Option<[u32; 2]> {
    let s = w(&format!("{stable_id}{{F196C02F-F86F-4F9A-AA15-E9CEBDFE3B96}}"));
    // Settings has a buffer of 324 characters
    if stable_id.is_empty() || s.len() >= 324 {
        return None;
    }
    let f = dynproc("ntdll.dll", b"RtlHashUnicodeString\0")?;
    let f: unsafe extern "system" fn(*const UnicodeString, u8, u32, *mut u32) -> i32 = unsafe { std::mem::transmute(f) };
    let (a, b) = s.split_at(s.len() / 2);
    let hash = |p: &[u16]| {
        let u = UnicodeString { len: p.len() as u16 * 2, max: p.len() as u16 * 2, s: p.as_ptr() };
        let mut h = 0u32;
        (unsafe { f(&u, 1, 0, &mut h) } >= 0).then_some(h)
    };
    Some([hash(a)?, hash(b)?])
}
/// Take a display off the desktop, or give it back. Needs administrator rights.
pub(super) fn remove(adapter: Luid, id: u32, on: bool) -> Result<(), String> {
    let all = read();
    let t = all.iter().find(|t| t.adapter == adapter && t.id == id && t.connected).ok_or(tr!("This display is no longer connected."))?;
    if on && (t.usage != 0 || !all.iter().any(|o| o.connected && o.usage == 0 && (o.adapter, o.id) != (adapter, id))) {
        return Err(tr!("The only display of the desktop can't be removed.").into());
    }
    if !on && t.usage != 2 {
        return Err(tr!("This display isn't removed.").into());
    }
    let key = removal_key(&t.stable_id).ok_or(tr!("This display can't be told apart from others."))?;
    set_device_info(SET_REMOVED, adapter, id, Remove { kind: PSEUDO_SPECIALIZED, on: on as u32, key })
}

// ------------------------------------------------------------------ adaptive color
#[derive(Clone, Copy)]
pub(super) struct Adaptive {
    pub on: bool,
    /// 0 to 100; None when this display has no strength to choose.
    pub strength: Option<u32>,
    /// Set by the organization.
    pub locked: bool,
}
/// The object Windows' Settings uses, by the device path of a display that can do it.
fn enhancement(path: &str) -> Option<Com> {
    if path.is_empty() {
        return None;
    }
    let name = "Windows.Internal.Graphics.Display.DisplayEnhancementManagement.DisplayEnhancementManagement";
    let f = winrt::factory(name, &winrt::iid("22771028-1658-4e5e-ab77-303691a86fda"))?;
    let id = winrt::HStr::new(path);
    let o = winrt::await_obj(winrt::get_obj_with(&f, 6, id.0), 3000)?;
    // IsAdaptiveColorCapable
    (winrt::get_bool(&o, 12) == Some(true)).then_some(o)
}
pub(super) fn adaptive(path: &str) -> Option<Adaptive> {
    let o = enhancement(path)?;
    // the policy: 0 none, 1 always on, 2 always off
    let policy = winrt::get_i32(&o, 14).unwrap_or(0);
    let strength = (winrt::get_bool(&o, 13) == Some(true)).then(|| winrt::get_i32(&o, 18)).flatten().map(|v| v.clamp(0, 100) as u32);
    Some(Adaptive { on: if policy == 0 { winrt::get_bool(&o, 16)? } else { policy == 1 }, strength, locked: policy != 0 })
}
pub(super) fn set_adaptive(path: &str, on: Option<bool>, strength: Option<u32>) -> Result<(), String> {
    let o = enhancement(path).ok_or(tr!("This display no longer has adaptive color."))?;
    let mut r = 0;
    if let Some(on) = on {
        let f: unsafe extern "system" fn(*mut c_void, u8) -> HRESULT = unsafe { o.f(17) };
        r = unsafe { f(o.0, on as u8) };
    }
    if let Some(v) = strength.filter(|_| r >= 0) {
        let f: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = unsafe { o.f(19) };
        r = unsafe { f(o.0, v.min(100)) };
    }
    if r >= 0 { Ok(()) } else { Err(tf!("Adaptive color wasn't changed. {0}", error_text(r as u32))) }
}

// ------------------------------------------------------------------ stereoscopic 3D
/// DXGI_MODE_DESC1
#[repr(C)]
#[derive(Clone, Copy)]
struct Mode1 {
    size: [u32; 2],
    rate: [u32; 2],
    format: u32,
    scan: u32,
    scaling: u32,
    stereo: BOOL,
}
fn dxgi() -> Option<Com> {
    let mut p = std::ptr::null_mut();
    // IDXGIFactory1
    (unsafe { CreateDXGIFactory1(&winrt::iid("770aae78-f26f-4dba-a829-253c83d1b387"), &mut p) } >= 0 && !p.is_null()).then(|| Com(p))
}
fn stereo_control(f: &Com) -> Option<Com> {
    // IDXGIDisplayControl
    unsafe { f.query(&winrt::iid("ea9dbf1a-c88e-4486-854a-98aa0138f30c")) }
}
fn items(o: &Com, slot: usize) -> Vec<Com> {
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { o.f(slot) };
    (0..16)
        .map_while(|i| {
            let mut p = std::ptr::null_mut();
            (unsafe { f(o.0, i, &mut p) } >= 0 && !p.is_null()).then(|| Com(p))
        })
        .collect()
}
fn has_stereo_mode(output: &Com) -> bool {
    // IDXGIOutput1::GetDisplayModeList1
    let Some(o) = (unsafe { output.query(&winrt::iid("00cddea8-939b-4b83-a340-a685226666cc")) }) else { return false };
    let f: unsafe extern "system" fn(*mut c_void, u32, u32, *mut u32, *mut Mode1) -> HRESULT = unsafe { o.f(19) };
    let (format, flags) = (87 /*DXGI_FORMAT_B8G8R8A8_UNORM*/, 4 /*DXGI_ENUM_MODES_STEREO*/);
    let mut n = 0u32;
    if unsafe { f(o.0, format, flags, &mut n, std::ptr::null_mut()) } < 0 || n == 0 {
        return false;
    }
    let mut v = vec![zeroed::<Mode1>(); n as usize];
    unsafe { f(o.0, format, flags, &mut n, v.as_mut_ptr()) >= 0 && v.iter().any(|m| m.stereo != 0) }
}
/// Is stereoscopic 3D on? None when no display can show it.
pub(super) fn stereo() -> Option<bool> {
    let f = dxgi()?;
    // IDXGIFactory::EnumAdapters, IDXGIAdapter::EnumOutputs
    if !items(&f, 7).iter().any(|a| items(a, 7).iter().any(has_stereo_mode)) {
        return None;
    }
    let c = stereo_control(&f)?;
    let get: unsafe extern "system" fn(*mut c_void) -> BOOL = unsafe { c.f(3) };
    Some(unsafe { get(c.0) } != 0)
}
pub(super) fn set_stereo(on: bool) -> Result<(), String> {
    let c = dxgi().and_then(|f| stereo_control(&f)).ok_or(tr!("This Windows can't change stereoscopic 3D."))?;
    let set: unsafe extern "system" fn(*mut c_void, BOOL) = unsafe { c.f(4) };
    unsafe { set(c.0, on as BOOL) };
    Ok(())
}
