//! Logitech's cameras: the settings of the picture and of the lens, through DirectShow, as any program can ask for them,
//! and the field of view of a BRIO, which only Logitech's programs know (its extension unit, through kernel streaming).
//!
//! No picture is asked for: other programs can use the camera meanwhile. How large the video is and how many pictures it
//! has isn't kept in the camera, each program chooses that when it starts it; here it is chosen for Rusty Camera.

use crate::gear::{self, choice, Fail};
use crate::panel::{Canvas, Content, Font, Item, Opt, Slider, What};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut, NonNull};

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Guid(u32, u16, u16, [u8; 8]);
const DEVICE_ENUM: Guid = Guid(0x62BE_5D10, 0x60EB, 0x11D0, [0xBD, 0x3B, 0x00, 0xA0, 0xC9, 0x11, 0xCE, 0x86]);
const CREATE_ENUM: Guid = Guid(0x2984_0822, 0x5B84, 0x11D0, [0xBD, 0x3B, 0x00, 0xA0, 0xC9, 0x11, 0xCE, 0x86]);
const CAMERAS: Guid = Guid(0x860B_B310, 0x5D01, 0x11D0, [0xBD, 0x3B, 0x00, 0xA0, 0xC9, 0x11, 0xCE, 0x86]);
const PROPERTY_BAG: Guid = Guid(0x5527_2A00, 0x42CB, 0x11CE, [0x81, 0x35, 0x00, 0xAA, 0x00, 0x4B, 0xB8, 0x51]);
const BASE_FILTER: Guid = Guid(0x56A8_6895, 0x0AD4, 0x11CE, [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70]);
const PROC_AMP: Guid = Guid(0xC6E1_3360, 0x30AC, 0x11D0, [0xA1, 0x8C, 0x00, 0xA0, 0xC9, 0x11, 0x89, 0x56]);
const CAMERA_CONTROL: Guid = Guid(0xC6E1_3370, 0x30AC, 0x11D0, [0xA1, 0x8C, 0x00, 0xA0, 0xC9, 0x11, 0x89, 0x56]);
const STREAM_CONFIG: Guid = Guid(0xC6E1_3340, 0x30AC, 0x11D0, [0xA1, 0x8C, 0x00, 0xA0, 0xC9, 0x11, 0x89, 0x56]);
const TOPOLOGY: Guid = Guid(0x720D_4AC0, 0x7533, 0x11D0, [0xA5, 0xD6, 0x28, 0xDB, 0x04, 0xC1, 0x00, 0x00]);
const KS_CONTROL: Guid = Guid(0x28F5_4685, 0x06FD, 0x11D2, [0xB2, 0x7A, 0x00, 0xA0, 0xC9, 0x22, 0x31, 0x96]);
const VIDEO_INFO: Guid = Guid(0x0558_9F80, 0xC356, 0x11CE, [0xBF, 0x01, 0x00, 0xAA, 0x00, 0x55, 0x59, 0x5A]);
/// The extension unit of a BRIO, and the setting of it that is the field of view. No other one of it is ever asked for.
const BRIO_UNIT: Guid = Guid(0x49E4_0215, 0xF434, 0x47FE, [0xB1, 0x58, 0x0E, 0x88, 0x50, 0x23, 0xE5, 0x1B]);
const BRIO_FOV: u32 = 5;
/// The cameras that have it: BRIO, 500, 501, 505, 4K Stream Edition, MX Brio.
const WITH_FOV: [u16; 6] = [0x085E, 0x0943, 0x0946, 0x0919, 0x086B, 0x0944];
/// In the order of its values.
const DEGREES: [&str; 3] = ["90°", "78°", "65°"];
/// The ones that look like the picture we have, and whose compensation of the backlight is HDR.
const BRIO: [u16; 2] = [0x085E, 0x086B];

#[repr(C)]
#[allow(dead_code)]
struct Variant {
    kind: u16,
    pad: [u16; 3],
    value: usize,
    more: usize,
}
#[repr(C)]
#[allow(dead_code)]
struct MediaType {
    major: Guid,
    sub: Guid,
    fixed: i32,
    temporal: i32,
    sample: u32,
    format: Guid,
    unknown: *mut c_void,
    size: u32,
    data: *mut u8,
}
/// KSP_NODE.
#[repr(C)]
#[allow(dead_code)]
struct Node {
    set: Guid,
    id: u32,
    flags: u32,
    node: u32,
    reserved: u32,
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *const c_void, how: u32) -> i32;
    fn CoCreateInstance(class: *const Guid, outer: *mut c_void, how: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
    fn CoTaskMemFree(p: *mut c_void);
}
#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    fn VariantClear(v: *mut Variant) -> i32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A COM object of ours, given back when it goes. Only the thread of the panel has them.
struct Com(NonNull<c_void>);
unsafe impl Send for Com {}
impl Com {
    fn new(p: *mut c_void) -> Option<Com> {
        NonNull::new(p).map(Com)
    }
    fn p(&self) -> *mut c_void {
        self.0.as_ptr()
    }
    /// The function `i` of its table. `T` has to be what it is.
    unsafe fn f<T: Copy>(&self, i: usize) -> T {
        let table = *(self.p() as *const *const usize);
        std::mem::transmute_copy(&*table.add(i))
    }
    fn query(&self, iid: &Guid) -> Option<Com> {
        let mut out = null_mut();
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 = self.f(0);
            if f(self.p(), iid, &mut out) < 0 {
                return None;
            }
        }
        Com::new(out)
    }
    /// The next one of a list (`IEnumMoniker`, `IEnumPins`).
    fn next(&self) -> Option<Com> {
        let (mut out, mut got) = (null_mut(), 0u32);
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> i32 = self.f(3);
            if f(self.p(), 1, &mut out, &mut got) != 0 {
                return None;
            }
        }
        Com::new(out)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 = self.f(2);
            f(self.p());
        }
    }
}

/// `BindToObject` (8) or `BindToStorage` (9) of a moniker.
fn bind(moniker: &Com, how: usize, iid: &Guid) -> Option<Com> {
    let mut out = null_mut();
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *const Guid, *mut *mut c_void) -> i32 = moniker.f(how);
        if f(moniker.p(), null_mut(), null_mut(), iid, &mut out) < 0 {
            return None;
        }
    }
    Com::new(out)
}
fn text(bag: &Com, name: &str) -> Option<String> {
    let mut v = Variant { kind: 0, pad: [0; 3], value: 0, more: 0 };
    unsafe {
        let read: unsafe extern "system" fn(*mut c_void, *const u16, *mut Variant, *mut c_void) -> i32 = bag.f(3);
        if read(bag.p(), wide(name).as_ptr(), &mut v, null_mut()) < 0 {
            return None;
        }
        // (a BSTR has its length in bytes before it)
        let s = (v.kind == 8 && v.value != 0).then(|| {
            let n = *(v.value as *const u32).sub(1) as usize / 2;
            String::from_utf16_lossy(std::slice::from_raw_parts(v.value as *const u16, n))
        });
        VariantClear(&mut v);
        s
    }
}

/// A camera of the PC.
#[derive(Clone)]
pub struct Found {
    pub name: String,
    path: String,
    pid: u16,
}
fn each(mut f: impl FnMut(Found, &Com) -> bool) {
    thread_local!(static COM: i32 = unsafe { CoInitializeEx(null(), 0) });
    COM.with(|_| ());
    let mut out = null_mut();
    let made = unsafe { CoCreateInstance(&DEVICE_ENUM, null_mut(), 1, &CREATE_ENUM, &mut out) };
    let Some(maker) = Com::new(out).filter(|_| made >= 0) else { return };
    let mut out = null_mut();
    unsafe {
        let list: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void, u32) -> i32 = maker.f(3);
        // (1: there are none)
        if list(maker.p(), &CAMERAS, &mut out, 0) != 0 {
            return;
        }
    }
    let Some(list) = Com::new(out) else { return };
    while let Some(m) = list.next() {
        let Some(bag) = bind(&m, 9, &PROPERTY_BAG) else { continue };
        // (one made by a program has no path)
        let Some(path) = text(&bag, "DevicePath").map(|p| p.to_lowercase()) else { continue };
        let Some(at) = path.find("vid_046d&pid_") else { continue };
        let Some(pid) = path.get(at + 13..at + 17).and_then(|p| u16::from_str_radix(p, 16).ok()) else { continue };
        let name = text(&bag, "FriendlyName").unwrap_or_else(|| tr!("Camera").into());
        if f(Found { name, path, pid }, &m) {
            return;
        }
    }
}
/// The ones of Logitech.
pub fn list() -> Vec<Found> {
    let mut v = vec![];
    each(|f, _| {
        v.push(f);
        false
    });
    v
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// `IAMVideoProcAmp`.
    Picture,
    /// `IAMCameraControl`.
    Lens,
}
/// A setting: id, part, its number there, name, unit.
struct Known(&'static str, Part, i32, &'static str, &'static str);
static KNOWN: [Known; 15] = [
    Known("bright", Part::Picture, 0, "Brightness", ""),
    Known("contrast", Part::Picture, 1, "Contrast", ""),
    Known("saturation", Part::Picture, 3, "Saturation", ""),
    Known("sharp", Part::Picture, 4, "Sharpness", ""),
    Known("white", Part::Picture, 7, "White balance", "K"),
    Known("gain", Part::Picture, 9, "Gain", ""),
    Known("exposure", Part::Lens, 4, "Exposure", ""),
    Known("focus", Part::Lens, 6, "Focus", ""),
    Known("zoom", Part::Lens, 3, "Zoom", ""),
    Known("pan", Part::Lens, 0, "To the side", ""),
    Known("tilt", Part::Lens, 1, "Up and down", ""),
    // (not sliders)
    Known("hdr", Part::Picture, 8, "HDR", ""),
    Known("flicker", Part::Picture, 13, "Against flicker", ""),
    Known("priority", Part::Lens, 19, "What matters more", ""),
    Known("gamma", Part::Picture, 5, "Gamma", ""),
];
const MANUAL: i32 = 2;
const AUTO: i32 = 1;

#[derive(Clone, Copy, PartialEq)]
struct Control {
    known: usize,
    min: i32,
    max: i32,
    step: i32,
    normal: i32,
    can_auto: bool,
    value: i32,
    auto: bool,
}

/// The way to the camera, while the panel is open.
struct Dev {
    picture: Option<Com>,
    lens: Option<Com>,
    filter: Com,
    /// The node of the extension unit.
    unit: Option<(Com, u32)>,
}
impl Dev {
    fn open(path: &str) -> Option<Dev> {
        let mut filter = None;
        each(|f, m| {
            if f.path == path {
                filter = bind(m, 8, &BASE_FILTER);
            }
            f.path == path
        });
        let filter = filter?;
        Some(Dev { picture: filter.query(&PROC_AMP), lens: filter.query(&CAMERA_CONTROL), filter, unit: None })
    }
    fn part(&self, p: Part) -> Option<&Com> {
        if p == Part::Picture { self.picture.as_ref() } else { self.lens.as_ref() }
    }
    fn range(&self, k: &Known) -> Option<[i32; 5]> {
        let c = self.part(k.1)?;
        let mut v = [0i32; 5];
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, i32, *mut i32, *mut i32, *mut i32, *mut i32, *mut i32) -> i32 = c.f(3);
            let p = v.as_mut_ptr();
            (f(c.p(), k.2, p, p.add(1), p.add(2), p.add(3), p.add(4)) >= 0).then_some(v)
        }
    }
    /// The value, and is it automatic.
    fn get(&self, k: &Known) -> Option<(i32, bool)> {
        let c = self.part(k.1)?;
        let (mut v, mut flags) = (0, 0);
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, i32, *mut i32, *mut i32) -> i32 = c.f(5);
            (f(c.p(), k.2, &mut v, &mut flags) >= 0).then_some((v, flags & AUTO != 0))
        }
    }
    fn set(&self, k: &Known, v: i32, auto: bool) -> Result<(), Fail> {
        let c = self.part(k.1).ok_or(Fail::Gone)?;
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, i32, i32, i32) -> i32 = c.f(4);
            if f(c.p(), k.2, v, if auto { AUTO } else { MANUAL }) >= 0 { Ok(()) } else { Err(Fail::Refused) }
        }
    }

    /// Reads the field of view (`to`: sets it) at a node.
    fn unit(ks: &Com, node: u32, to: Option<u8>) -> Option<u8> {
        // KSPROPERTY_TYPE_TOPOLOGY, with GET or SET
        let ask = Node { set: BRIO_UNIT, id: BRIO_FOV, flags: 0x1000_0000 | if to.is_some() { 2 } else { 1 }, node, reserved: 0 };
        let mut data = to.unwrap_or(0xFF);
        let mut got = 0u32;
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, *const Node, u32, *mut u8, u32, *mut u32) -> i32 = ks.f(3);
            (f(ks.p(), &ask, std::mem::size_of::<Node>() as u32, &mut data, 1, &mut got) >= 0).then_some(data)
        }
    }
    fn find_unit(&mut self) -> Option<u8> {
        let topology = self.filter.query(&TOPOLOGY)?;
        let mut n = 0u32;
        unsafe {
            let count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 = topology.f(8);
            if count(topology.p(), &mut n) < 0 {
                return None;
            }
            for node in 0..n.min(64) {
                let mut out = null_mut();
                let make: unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32 = topology.f(10);
                if make(topology.p(), node, &KS_CONTROL, &mut out) < 0 {
                    continue;
                }
                let Some(ks) = Com::new(out) else { continue };
                if let Some(v) = Dev::unit(&ks, node, None).filter(|v| (*v as usize) < DEGREES.len()) {
                    self.unit = Some((ks, node));
                    return Some(v);
                }
            }
        }
        None
    }

    /// Width, height, and the fewest and most pictures a second.
    fn sizes(&self) -> Vec<Size> {
        let mut v: Vec<Size> = vec![];
        let mut out = null_mut();
        unsafe {
            let pins: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = self.filter.f(10);
            if pins(self.filter.p(), &mut out) < 0 {
                return v;
            }
        }
        let Some(pins) = Com::new(out) else { return v };
        while let Some(pin) = pins.next() {
            let Some(config) = pin.query(&STREAM_CONFIG) else { continue };
            let (mut n, mut bytes) = (0i32, 0i32);
            unsafe {
                let count: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> i32 = config.f(5);
                // (VIDEO_STREAM_CONFIG_CAPS has 128 bytes)
                if count(config.p(), &mut n, &mut bytes) < 0 || bytes != 128 {
                    continue;
                }
                let get: unsafe extern "system" fn(*mut c_void, i32, *mut *mut MediaType, *mut i64) -> i32 = config.f(6);
                for i in 0..n.min(1000) {
                    let (mut t, mut caps) = (null_mut::<MediaType>(), [0i64; 16]);
                    if get(config.p(), i, &mut t, caps.as_mut_ptr()) != 0 || t.is_null() {
                        continue;
                    }
                    let m = &*t;
                    if m.format == VIDEO_INFO && m.size >= 88 && !m.data.is_null() {
                        // (biWidth and biHeight of the BITMAPINFOHEADER; the times between pictures, in 100 ns)
                        let at = |o: usize| (m.data.add(o) as *const i32).read_unaligned();
                        let (w, h, short, long) = (at(52), at(56).abs(), caps[13], caps[14]);
                        if w > 0 && h > 0 && short > 0 {
                            let rate = |t: i64| (10_000_000.0 / t as f64).round() as u32;
                            let s = Size { w: w as u32, h: h as u32, least: rate(long.max(short)), most: rate(short) };
                            match v.iter_mut().find(|o| (o.w, o.h) == (s.w, s.h)) {
                                Some(o) => (o.least, o.most) = (o.least.min(s.least), o.most.max(s.most)),
                                None => v.push(s),
                            }
                        }
                    }
                    if !m.data.is_null() {
                        CoTaskMemFree(m.data as *mut c_void);
                    }
                    drop(Com::new(m.unknown));
                    CoTaskMemFree(t as *mut c_void);
                }
            }
            if !v.is_empty() {
                break;
            }
        }
        v.sort_by_key(|s| std::cmp::Reverse(s.w as u64 * s.h as u64));
        v
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Size {
    w: u32,
    h: u32,
    least: u32,
    most: u32,
}
impl Size {
    fn text(&self) -> String {
        format!("{} × {}", self.w, self.h)
    }
    fn rates(&self) -> Vec<u32> {
        let mut v: Vec<u32> = [120, 90, 60, 50, 30, 25, 24, 20, 15, 10, 5].into_iter().filter(|r| (self.least..self.most).contains(r)).collect();
        v.insert(0, self.most);
        v
    }
}

pub struct Camera {
    found: Found,
    dev: Option<Dev>,
    list: Vec<Control>,
    fov: Option<u8>,
    sizes: Vec<Size>,
}

impl Camera {
    pub fn open(found: &Found) -> Result<Camera, Fail> {
        let mut c = Camera { found: found.clone(), dev: None, list: vec![], fov: None, sizes: vec![] };
        c.read(true)?;
        Ok(c)
    }
    pub fn name(&self) -> &str {
        &self.found.name
    }
    /// The panel was closed: nothing of it stays open.
    pub fn close(&mut self) {
        self.dev = None;
    }
    fn dev(&mut self) -> Result<&mut Dev, Fail> {
        if self.dev.is_none() {
            let mut d = Dev::open(&self.found.path).ok_or(Fail::Gone)?;
            if WITH_FOV.contains(&self.found.pid) {
                self.fov = d.find_unit();
            }
            self.dev = Some(d);
        }
        self.dev.as_mut().ok_or(Fail::Gone)
    }
    pub fn read(&mut self, all: bool) -> Result<(), Fail> {
        if all {
            self.dev = None;
        }
        let known = std::mem::take(&mut self.list);
        let d = self.dev()?;
        let mut list = vec![];
        for (i, k) in KNOWN.iter().enumerate() {
            let was = known.iter().find(|c| c.known == i).copied().filter(|_| !all);
            let c = match was {
                Some(c) => c,
                None if !all => continue,
                None => {
                    let Some([min, max, step, normal, caps]) = d.range(k).filter(|r| r[0] < r[1]) else { continue };
                    Control { known: i, min, max, step: step.max(1), normal, can_auto: caps & AUTO != 0, value: normal, auto: false }
                }
            };
            if let Some((value, auto)) = d.get(k) {
                list.push(Control { value, auto: auto && c.can_auto, ..c });
            }
        }
        // (it was unplugged: nothing answers)
        if list.is_empty() && !known.is_empty() {
            self.dev = None;
            return Err(Fail::Gone);
        }
        let sizes = if all { Some(d.sizes()) } else { None };
        let fov = d.unit.as_ref().and_then(|(ks, node)| Dev::unit(ks, *node, None));
        self.list = list;
        self.fov = fov;
        self.sizes = sizes.unwrap_or(std::mem::take(&mut self.sizes));
        Ok(())
    }
    fn control(&self, id: &str) -> Option<&Control> {
        self.list.iter().find(|c| KNOWN[c.known].0 == id)
    }
    fn set(&mut self, id: &str, value: i32, auto: bool) -> Result<(), Fail> {
        let c = *self.control(id).ok_or(Fail::Refused)?;
        let k = &KNOWN[c.known];
        let value = (c.min + (value.clamp(c.min, c.max) - c.min + c.step / 2) / c.step * c.step).min(c.max);
        let d = self.dev()?;
        d.set(k, value, auto && c.can_auto)?;
        // (what it made of it)
        let (value, auto) = d.get(k).ok_or(Fail::Gone)?;
        if let Some(c) = self.list.iter_mut().find(|x| x.known == c.known) {
            (c.value, c.auto) = (value, auto && c.can_auto);
        }
        Ok(())
    }
    fn set_fov(&mut self, v: u8) -> Result<(), Fail> {
        let d = self.dev()?;
        let (ks, node) = d.unit.as_ref().ok_or(Fail::Refused)?;
        Dev::unit(ks, *node, Some(v)).ok_or(Fail::Refused)?;
        let now = Dev::unit(ks, *node, None);
        self.fov = now;
        if now == Some(v) { Ok(()) } else { Err(Fail::Different) }
    }

    pub fn act(&mut self, item: &str, what: &What) -> Result<(), Fail> {
        match (item, what) {
            ("fov", What::Toggle(id, _)) => self.set_fov(id.parse::<u8>().ok().filter(|v| (*v as usize) < DEGREES.len()).ok_or(Fail::Refused)?),
            ("hdr", What::Toggle(_, on)) => {
                let v = self.control("hdr").map_or(0, |c| if *on { c.max } else { c.min });
                self.set("hdr", v, false)
            }
            ("flicker" | "priority", What::Toggle(id, _)) => self.set(item, id.parse().map_err(|_| Fail::Refused)?, false),
            ("normal", What::Click) => {
                let mut r = Ok(());
                for c in self.list.clone() {
                    // (one that refuses, such as the gain while the exposure is automatic, doesn't stop the others)
                    r = self.set(KNOWN[c.known].0, c.normal, c.can_auto).and(r);
                }
                r
            }
            ("format", What::Choose(id)) => {
                let n: Vec<u32> = id.split(['x', '@']).filter_map(|n| n.parse().ok()).collect();
                let [w, h, rate] = n[..] else { return Err(Fail::Refused) };
                rusty_camera_takes(&self.found.path, w, h, rate).map_err(|_| Fail::Refused)?;
                open_rusty_camera()
            }
            ("watch", What::Click) => open_rusty_camera(),
            (id, What::Slide(v)) => self.set(id, v.round() as i32, false),
            (id, What::Toggle(_, on)) => {
                let v = self.control(id).ok_or(Fail::Refused)?.value;
                self.set(id, v, *on)
            }
            _ => Ok(()),
        }
    }

    pub fn show(&self, mut c: Content, folder: &str, devices: Option<Item>) -> Content {
        c = c.canvas(self.picture(folder));
        let brio = BRIO.contains(&self.found.pid);
        let mut items: Vec<Item> = devices.into_iter().collect();
        if let Some(v) = self.fov {
            items.push(Item::new("fov", tr!("Field of view")).toggles(choice(DEGREES.iter().enumerate().map(|(i, d)| (i.to_string(), d.to_string())).collect(), &v.to_string())));
        }
        if let Some(x) = self.control("hdr") {
            let on = x.value > x.min;
            let name = if brio { "HDR" } else { tr!("Lighten what has light behind it") };
            items.push(Item::new("hdr", name).toggles(vec![("on".into(), if on { tr!("Yes") } else { tr!("No") }.into(), on)]));
        }
        if let Some(x) = self.control("flicker") {
            let list = [(0, tr!("Off")), (1, "50 Hz"), (2, "60 Hz")];
            let list = list.iter().filter(|l| (x.min..=x.max).contains(&l.0)).map(|l| (l.0.to_string(), l.1.to_string())).collect();
            items.push(Item::new("flicker", tr!("Against flicker")).toggles(choice(list, &x.value.to_string())));
        }
        if let Some(x) = self.control("priority") {
            let list = vec![("0".to_string(), tr!("Pictures each second").to_string()), ("1".to_string(), tr!("Exposure").to_string())];
            items.push(Item::new("priority", tr!("What matters more")).toggles(choice(list, &x.value.to_string())));
        }
        items.push(Item::new("normal", tr!("Everything as it came")).glyph("E7A7").click());
        c = c.section("", items);

        // ---- for the program of ours that shows it
        if let Some(largest) = self.sizes.first().filter(|_| rusty_camera().is_some()) {
            let now = rusty_camera_has(&self.found.path);
            let label = |w: u32, h: u32, r: u32| format!("{}, {}", Size { w, h, least: r, most: r }.text(), a_second(r));
            let text = now.map_or(tr!("Choose…").to_string(), |(w, h, r)| label(w, h, if r == 0 { self.sizes.iter().find(|s| (s.w, s.h) == (w, h)).map_or(largest.most, |s| s.most) } else { r }));
            let id = now.map_or(String::new(), |(w, h, r)| format!("{w}x{h}@{r}"));
            let options = self.sizes.iter().take(30).map(|s| Opt::sub(&s.text(), s.rates().iter().map(|r| Opt::new(&format!("{}x{}@{r}", s.w, s.h), &a_second(*r))).collect())).collect();
            c = c.section("Rusty Camera", vec![Item::new("format", tr!("Size of the video")).menu(&text, "formats", &id), Item::new("watch", tr!("See the picture")).glyph("E714").click()]).menu("formats", options);
        }

        let sliders = |ids: &[&str]| -> Vec<Item> {
            let one = |id: &&str| {
                let x = self.control(id)?;
                let k = &KNOWN[x.known];
                let i = Item::new(k.0, crate::i18n::tr(k.3)).slider(Slider::new(x.value as f32, x.min as f32, x.max as f32, x.step as f32, k.4));
                Some(if x.can_auto { i.toggles(vec![("auto".into(), tr!("Automatic").into(), x.auto)]) } else { i })
            };
            ids.iter().filter_map(one).collect()
        };
        c = c.column().section(tr!("Picture"), sliders(&["bright", "contrast", "saturation", "sharp", "gamma", "white", "gain"]));
        c = c.column().section(tr!("Lens"), sliders(&["exposure", "focus", "zoom", "pan", "tilt"]));
        c.link("again", tr!("Read again"))
    }

    fn picture(&self, folder: &str) -> Canvas {
        let mut c = Canvas::new(gear::WIDTH, 178.0);
        let photo = BRIO.contains(&self.found.pid).then(|| gear::art(folder, "brio", include_bytes!("../art/brio.png"))).flatten();
        match photo {
            Some(p) => c.picture([31.0, 4.0, 274.0, 119.8], &p, [0.0, 0.0, 1.0, 1.0]),
            None => {
                c.fill([88.0, 22.0, 160.0, 56.0], 28.0, "border");
                c.fill([90.0, 24.0, 156.0, 52.0], 26.0, "card");
                c.disc((168.0, 50.0), 19.0, "border");
                c.disc((168.0, 50.0), 15.0, "#15181B");
                c.disc((163.0, 45.0), 4.0, "#5A6068");
                c.fill([150.0, 78.0, 36.0, 30.0], 5.0, "border");
            }
        }
        c.text([0.0, 128.0, gear::WIDTH, 26.0], &self.found.name, Font { size: 17.0, weight: 600, align: "center", color: "text" });
        if let Some(s) = self.sizes.first() {
            c.text([0.0, 154.0, gear::WIDTH, 18.0], &tf!("Up to {0}, {1}", s.text(), a_second(s.most)), Font { size: 12.0, weight: 400, align: "center", color: "dim" });
        }
        c
    }

    /// A made-up one, to look at.
    pub fn sample() -> Camera {
        let make = |id: &str, [min, max, normal, value]: [i32; 4], can_auto: bool, auto: bool| Control { known: KNOWN.iter().position(|k| k.0 == id).unwrap_or(0), min, max, step: 1, normal, can_auto, value, auto };
        let list = vec![
            make("bright", [0, 255, 128, 128], false, false),
            make("contrast", [0, 255, 128, 140], false, false),
            make("saturation", [0, 255, 128, 128], false, false),
            make("sharp", [0, 255, 128, 128], false, false),
            make("white", [2000, 7500, 4000, 4600], true, true),
            make("gain", [0, 255, 0, 40], false, false),
            make("exposure", [-11, -2, -5, -6], true, true),
            make("focus", [0, 255, 0, 20], true, true),
            make("zoom", [100, 500, 100, 100], false, false),
            make("hdr", [0, 1, 0, 1], false, false),
            make("flicker", [0, 2, 2, 1], false, false),
            make("priority", [0, 1, 0, 0], false, false),
        ];
        let size = |w, h, most| Size { w, h, least: 5, most };
        Camera { found: Found { name: "Logitech BRIO".into(), path: String::new(), pid: 0x085E }, dev: None, list, fov: Some(1), sizes: vec![size(4096, 2160, 30), size(1920, 1080, 60), size(1280, 720, 90)] }
    }
}

fn a_second(rate: u32) -> String {
    tn!(rate, "{0} picture a second", "{0} pictures a second", rate)
}

// ------------------------------------------------------------------ Rusty Camera

fn rusty_camera() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"Rustify My Windows\Rusty Camera\rusty-camera.exe");
    p.exists().then_some(p)
}
fn open_rusty_camera() -> Result<(), Fail> {
    let p = rusty_camera().ok_or(Fail::Refused)?;
    std::process::Command::new(p).spawn().map(|_| ()).map_err(|_| Fail::Refused)
}
fn its_settings() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"RustyCamera\settings.ini"))
}
/// The part of a path that is the camera; the rest says what a program wants of it.
fn camera_of(path: &str) -> String {
    path.split("#{").next().unwrap_or("").to_lowercase()
}
/// The size and pictures a second it has chosen for this camera (0: as many as there are).
fn rusty_camera_has(path: &str) -> Option<(u32, u32, u32)> {
    let s = std::fs::read_to_string(its_settings()?).ok()?;
    let get = |k: &str| s.lines().filter_map(|l| l.split_once('=')).find(|l| l.0.trim() == k).map(|l| l.1.trim());
    if camera_of(get("camera")?) != camera_of(path) {
        return None;
    }
    let (w, h) = get("size")?.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, get("rate").and_then(|r| r.parse().ok()).unwrap_or(0)))
}
fn rusty_camera_takes(path: &str, w: u32, h: u32, rate: u32) -> std::io::Result<()> {
    let file = its_settings().ok_or(std::io::ErrorKind::NotFound)?;
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let mut s: String = old.lines().filter(|l| !l.split_once('=').is_some_and(|(k, _)| matches!(k.trim(), "camera" | "size" | "rate"))).map(|l| format!("{l}\n")).collect();
    s += &format!("camera={path}\nsize={w}x{h}\nrate={rate}\n");
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&file, s)?;
    // (to all windows: the one that is open reads it again)
    unsafe { PostMessageW(0xFFFF, RegisterWindowMessageW(wide("RustifyMyWindows.Camera").as_ptr()), 0, 0) };
    Ok(())
}
