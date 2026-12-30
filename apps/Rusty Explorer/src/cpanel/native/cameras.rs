//! Cameras: network cameras (found and paired through Windows.Devices.Enumeration, as
//! association endpoints of the WS-Discovery protocol) and the default image settings that
//! Windows gives a camera each time an app opens it (IMFCameraConfigurationManager, Windows 11).
use super::devices::{bt_unpair, devinfo_call, keep, listen, mta, pairing_of, IID_PAIRING2};
use super::recovery::export;
use crate::quick::winrt::{self, iid, HStr, HSTRING};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::mem::transmute;
use std::ptr::null_mut;

// ------------------------------------------------------------------ network cameras
pub(super) struct NetCamera {
    pub id: String,
    pub name: String,
}
/// The cameras added to this PC, or the ones on the network that aren't. None when Windows can't look.
pub(super) fn network(added: bool) -> Option<Vec<NetCamera>> {
    mta(move || {
        let is = |b: bool| if b { "True" } else { "False" };
        let mut q = format!("System.Devices.Aep.ProtocolId:=\"{{43cc0de4-8ca8-4a56-805a-86fc63f21602}}\" AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#{}", is(added));
        if !added {
            q.push_str(" AND System.Devices.Aep.IsPresent:=System.StructuredQueryType.Boolean#True");
        }
        let list = winrt::await_obj(devinfo_call(8, &q), if added { 8000 } else { 40000 })?;
        let mut v: Vec<NetCamera> = winrt::vector_items(&list).iter().map(|i| NetCamera { id: winrt::get_string(i, 6), name: winrt::get_string(i, 7) }).filter(|c| !c.id.is_empty()).collect();
        for c in &mut v {
            if c.name.trim().is_empty() {
                c.name = tr!("Network camera").into();
            }
        }
        v.sort_by_key(|c| c.name.to_lowercase());
        Some(v)
    })?
}
pub(super) fn network_remove(id: String) -> bool {
    mta(move || bt_unpair(&id)).unwrap_or(false)
}
fn credential(id: &str, user: &str, password: &str) -> Option<Com> {
    let f = winrt::factory("Windows.Security.Credentials.PasswordCredential", &iid("54ef13a1-bf26-47b5-97dd-de779b7cad58"))?;
    let (r, u, p) = (HStr::new(id), HStr::new(user), HStr::new(password));
    let mut out: *mut c_void = null_mut();
    let create: unsafe extern "system" fn(*mut c_void, HSTRING, HSTRING, HSTRING, *mut *mut c_void) -> HRESULT = unsafe { f.f(6) };
    (unsafe { create(f.0, r.0, u.0, p.0, &mut out) } == 0 && !out.is_null()).then(|| Com(out))
}
/// Add a camera, with its user name and password when it has them.
pub(super) fn network_add(id: String, name: String, login: Option<(String, String)>) -> Result<(), String> {
    let n = name.clone();
    mta(move || add(&id, &name, login)).unwrap_or_else(|| Err(tf!("Couldn't add {0}.", n)))
}
fn add(id: &str, name: &str, login: Option<(String, String)>) -> Result<(), String> {
    const REQUESTED: GUID = iid("fa65231f-4178-5de1-b2cc-03e22d7702b4");
    const ARGS2: GUID = iid("c83752d9-e4d3-4db0-a360-a105e437dbdc");
    const CONFIRM: u32 = 1;
    const PASSWORD: u32 = 0x10;
    let gone = || tf!("Couldn't find {0} any more. Look for cameras again.", name);
    let info = winrt::await_obj(devinfo_call(7, id), 10000).ok_or_else(gone)?;
    let custom = pairing_of(&info).and_then(|p| unsafe { p.query(&IID_PAIRING2) }).and_then(|p| winrt::get_obj(&p, 7)).ok_or_else(gone)?;
    let kinds = if login.is_some() { CONFIRM | PASSWORD } else { CONFIRM };
    let own = id.to_string();
    let heard = listen(&custom, 9, REQUESTED, move |args| {
        let args = unsafe { keep(args) };
        match winrt::get_i32(&args.0, 7).unwrap_or(0) as u32 {
            CONFIRM => unsafe {
                let accept: unsafe extern "system" fn(*mut c_void) -> HRESULT = args.0.f(9);
                accept(args.0 .0);
            },
            PASSWORD => {
                let (Some((u, p)), Some(a2)) = (&login, unsafe { args.0.query(&ARGS2) }) else { return };
                if let Some(c) = credential(&own, u, p) {
                    unsafe {
                        let accept: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = a2.f(6);
                        accept(a2.0, c.0);
                    }
                }
            }
            _ => {}
        }
    });
    if !heard {
        return Err(gone());
    }
    let pair: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { custom.f(6) };
    let mut op: *mut c_void = null_mut();
    let r = unsafe { pair(custom.0, kinds, &mut op) };
    let res = winrt::await_obj((r == 0 && !op.is_null()).then(|| Com(op)), 120_000);
    match res.and_then(|r| winrt::get_i32(&r, 6)) {
        Some(0 | 3) => Ok(()),
        Some(9) => Err(tr!("The user name or password wasn't right.").into()),
        _ if kinds == CONFIRM => Err(tf!("Couldn't add {0}. If it has a user name and password, choose \"Add with a password\".", name)),
        _ => Err(tf!("Couldn't add {0}. Check that it is on, and its user name and password.", name)),
    }
}

// ------------------------------------------------------------------ default image settings
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(n: *mut u32, class: *const GUID, dev: *const u16, flags: u32) -> u32;
    fn CM_Get_Device_Interface_ListW(class: *const GUID, dev: *const u16, buf: *mut u16, n: u32, flags: u32) -> u32;
}
/// PROPSETID_VIDCAP_VIDEOPROCAMP
const PROCAMP: GUID = iid("c6e13360-30ac-11d0-a18c-00a0c9118956");
/// Name, KSPROPERTY_VIDEOPROCAMP number.
const CONTROLS: [(&str, u32); 7] = [("Brightness", 0), ("Contrast", 1), ("Saturation", 3), ("Sharpness", 4), ("Hue", 2), ("Gamma", 5), ("Backlight compensation", 8)];
/// KSPROPERTY_VIDEOPROCAMP_S
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct Prop {
    set: GUID,
    id: u32,
    op: u32,
    value: i32,
    flags: u32,
    caps: u32,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Range {
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub default: i32,
}
impl Range {
    /// The value at a place of the slider (0 to 1), on a step.
    pub fn at(&self, f: f64) -> i32 {
        let (min, max, step) = (self.min as f64, self.max as f64, self.step.max(1) as f64);
        let v = min + ((max - min) * f.clamp(0.0, 1.0) / step).round() * step;
        v.clamp(min, max) as i32
    }
}
#[derive(Clone)]
pub(super) struct Control {
    pub name: &'static str,
    pub id: u32,
    pub range: Range,
    /// The default saved in Windows; None: the camera's own.
    pub saved: Option<i32>,
}

/// The name Media Foundation knows the camera by.
fn symbolic_link(instance: &str) -> Option<String> {
    const VIDEO_CAMERA: GUID = iid("e5323777-f976-4f5b-9b55-b94699c46e44"); // KSCATEGORY_VIDEO_CAMERA
    let dev = wz(instance);
    let mut n = 0u32;
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut n, &VIDEO_CAMERA, dev.as_ptr(), 0) != 0 || n < 2 {
            return None;
        }
        let mut b = vec![0u16; n as usize];
        (CM_Get_Device_Interface_ListW(&VIDEO_CAMERA, dev.as_ptr(), b.as_mut_ptr(), n, 0) == 0).then(|| from_wz(&b)).filter(|s| !s.is_empty())
    }
}
/// Media Foundation, which the N editions lack.
struct Media(unsafe extern "system" fn() -> HRESULT);
impl Media {
    fn start() -> Option<Media> {
        let dll = expand_env("%SystemRoot%\\System32\\mfplat.dll");
        unsafe {
            let start: unsafe extern "system" fn(u32, u32) -> HRESULT = transmute(export(&dll, "MFStartup")?);
            let stop = transmute::<*const c_void, unsafe extern "system" fn() -> HRESULT>(export(&dll, "MFShutdown")?);
            (start(0x0002_0070, 1 /*MFSTARTUP_LITE*/) >= 0).then_some(Media(stop))
        }
    }
    fn attributes(&self) -> Option<Com> {
        let f = export(&expand_env("%SystemRoot%\\System32\\mfplat.dll"), "MFCreateAttributes")?;
        let mut p: *mut c_void = null_mut();
        unsafe {
            let f: unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT = transmute(f);
            (f(&mut p, 1) >= 0 && !p.is_null()).then(|| Com(p))
        }
    }
}
impl Drop for Media {
    fn drop(&mut self) {
        unsafe { (self.0)() };
    }
}
/// The saved defaults of a camera (IMFCameraControlDefaultsCollection), to look at or change.
struct Defaults {
    manager: Com,
    list: Com,
}
impl Drop for Defaults {
    fn drop(&mut self) {
        unsafe {
            let shutdown: unsafe extern "system" fn(*mut c_void) = self.manager.f(5);
            shutdown(self.manager.0);
        }
    }
}
type Lock = unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut u32, *mut *mut c_void, *mut u32) -> HRESULT;
type Plain = unsafe extern "system" fn(*mut c_void) -> HRESULT;
impl Defaults {
    fn load(mf: &Media, link: &str) -> Option<Defaults> {
        const LINK: GUID = iid("58f0aad8-22bf-4f8a-bb3d-d2c4978c6e2f"); // MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK
        unsafe {
            let mut p: *mut c_void = null_mut();
            // CLSID_CameraConfigurationManager, IMFCameraConfigurationManager
            if CoCreateInstance(&iid("6c92b540-5854-4a17-92b6-ac89c96e9683"), null_mut(), 1 /*CLSCTX_INPROC_SERVER*/, &iid("a624f617-4704-4206-8a6d-ebda4a093985"), &mut p) != 0 || p.is_null() {
                return None;
            }
            let manager = Com(p);
            let at = mf.attributes()?;
            let set: unsafe extern "system" fn(*mut c_void, *const GUID, *const u16) -> HRESULT = at.f(25);
            if set(at.0, &LINK, wz(link).as_ptr()) < 0 {
                return None;
            }
            let load: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT = manager.f(3);
            let mut p: *mut c_void = null_mut();
            (load(manager.0, at.0, &mut p) >= 0 && !p.is_null()).then(|| Defaults { list: Com(p), manager })
        }
    }
    fn save(&self) -> HRESULT {
        unsafe {
            let save: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = self.manager.f(4);
            save(self.manager.0, self.list.0)
        }
    }
    /// The controls that have a saved value: number, value.
    fn saved(&self) -> Vec<(u32, i32)> {
        let mut v = vec![];
        unsafe {
            let count: unsafe extern "system" fn(*mut c_void) -> u32 = self.list.f(33);
            let get: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = self.list.f(34);
            for i in 0..count(self.list.0).min(200) {
                let mut p: *mut c_void = null_mut();
                if get(self.list.0, i, &mut p) < 0 || p.is_null() {
                    continue;
                }
                let c = Com(p);
                let (mut ctl, mut nc, mut data, mut nd) = (null_mut::<c_void>(), 0u32, null_mut::<c_void>(), 0u32);
                if c.f::<Lock>(5)(c.0, &mut ctl, &mut nc, &mut data, &mut nd) < 0 {
                    continue;
                }
                // the property (24 bytes), then value and flags
                if !ctl.is_null() && nc >= 24 && !data.is_null() && nd >= 32 && *(ctl as *const GUID) == PROCAMP {
                    let id = (ctl as *const u32).add(4).read_unaligned();
                    let (value, flags) = ((data as *const i32).add(6).read_unaligned(), (data as *const u32).add(7).read_unaligned());
                    if flags & 1 /*KSPROPERTY_VIDEOPROCAMP_FLAGS_AUTO*/ == 0 {
                        v.push((id, value));
                    }
                }
                c.f::<Plain>(6)(c.0);
            }
        }
        v
    }
    fn control(&self, id: u32) -> Option<Com> {
        let size = std::mem::size_of::<Prop>() as u32;
        let mut p: *mut c_void = null_mut();
        unsafe {
            let add: unsafe extern "system" fn(*mut c_void, i32, *const GUID, u32, u32, u32, *mut *mut c_void) -> HRESULT = self.list.f(36);
            // set once the camera has started
            (add(self.list.0, 1 /*MF_CAMERA_CONTROL_CONFIGURATION_TYPE_POSTSTART*/, &PROCAMP, id, size, size, &mut p) >= 0 && !p.is_null()).then(|| Com(p))
        }
    }
}
fn range_of(c: &Com) -> Option<Range> {
    let mut r = [0i32; 4];
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT = c.f(4);
        (f(c.0, r.as_mut_ptr()) >= 0 && r[1] > r[0]).then_some(Range { min: r[0], max: r[1], step: r[2], default: r[3] })
    }
}
/// The image settings this camera has. None when Windows can't keep defaults for it.
pub(super) fn controls(instance: &str) -> Option<Vec<Control>> {
    let link = symbolic_link(instance)?;
    mta(move || {
        let mf = Media::start()?;
        let d = Defaults::load(&mf, &link)?;
        let saved = d.saved();
        // the ones added here to ask for their range are never saved
        Some(CONTROLS.iter().filter_map(|&(name, id)| Some(Control { name, id, range: range_of(&d.control(id)?)?, saved: saved.iter().find(|s| s.0 == id).map(|s| s.1) })).collect())
    })?
}
/// Save a default, or forget them all. True when Windows kept it.
pub(super) fn set_default(instance: &str, what: Option<(u32, i32)>) -> bool {
    let Some(link) = symbolic_link(instance) else { return false };
    if what.is_some_and(|(id, _)| !CONTROLS.iter().any(|c| c.1 == id)) {
        return false;
    }
    mta(move || {
        let Some(mf) = Media::start() else { return false };
        let Some(d) = Defaults::load(&mf, &link) else { return false };
        unsafe {
            match what {
                None => {
                    if d.list.f::<Plain>(38)(d.list.0) < 0 {
                        return false;
                    }
                }
                Some((id, value)) => {
                    let Some(c) = d.control(id) else { return false };
                    if range_of(&c).is_none_or(|r| value < r.min || value > r.max) {
                        return false;
                    }
                    let (mut ctl, mut nc, mut data, mut nd) = (null_mut::<c_void>(), 0u32, null_mut::<c_void>(), 0u32);
                    if c.f::<Lock>(5)(c.0, &mut ctl, &mut nc, &mut data, &mut nd) < 0 {
                        return false;
                    }
                    let p = Prop { set: PROCAMP, id, op: 2 /*KSPROPERTY_TYPE_SET*/, value, flags: 2 /*KSPROPERTY_VIDEOPROCAMP_FLAGS_MANUAL*/, caps: 0 };
                    let fits = !ctl.is_null() && !data.is_null() && nc >= 24 && nd >= 32;
                    if fits {
                        let size = std::mem::size_of::<Prop>();
                        for (to, n) in [(ctl, nc), (data, nd)] {
                            std::ptr::copy_nonoverlapping(&p as *const Prop as *const u8, to as *mut u8, size.min(n as usize));
                        }
                    }
                    if c.f::<Plain>(6)(c.0) < 0 || !fits {
                        return false;
                    }
                }
            }
        }
        d.save() >= 0
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slider_lands_on_steps() {
        let r = Range { min: -10, max: 10, step: 5, default: 0 };
        assert_eq!([0.0, 0.5, 0.6, 1.0, 9.0].map(|f| r.at(f)), [-10, 0, 0, 10, 10]);
        // a camera that says its step is 0
        assert_eq!(Range { step: 0, ..r }.at(0.55), 1);
        assert_eq!(std::mem::size_of::<Prop>(), 40);
    }
}
