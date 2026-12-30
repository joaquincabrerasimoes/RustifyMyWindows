//! The HID devices of the PC, for plugins that talk with them: what each collection is, and reports in and out.
//! Reports have their number in the first byte. Only the devices of the asked maker are ever opened.
#![allow(dead_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

const BAD: isize = -1;
const READ: u32 = 0x8000_0000;
const WRITE: u32 = 0x4000_0000;
const OVERLAPPED: u32 = 0x4000_0000;
const ERROR_IO_PENDING: u32 = 997;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct Guid(u32, u16, u16, [u8; 8]);
#[repr(C)]
struct PropKey(Guid, u32);
/// DEVPKEY_Device_ContainerId: the same for all that is one thing on the desk.
const CONTAINER: PropKey = PropKey(Guid(0x8c7e_d206, 0x3f8a, 0x4827, [0xb3, 0xab, 0xae, 0x9e, 0x1f, 0xae, 0xfc, 0x6c]), 2);
#[repr(C)]
struct Interface {
    size: u32,
    class: Guid,
    flags: u32,
    reserved: usize,
}
#[repr(C)]
struct DevInfo {
    size: u32,
    class: Guid,
    inst: u32,
    reserved: usize,
}
#[repr(C)]
struct Attributes {
    size: u32,
    vid: u16,
    pid: u16,
    version: u16,
}
#[repr(C)]
#[derive(Default)]
struct Ov {
    internal: usize,
    high: usize,
    offset: u32,
    offset_high: u32,
    event: isize,
}
#[repr(C)]
#[derive(Default)]
struct Caps {
    usage: u16,
    page: u16,
    input: u16,
    output: u16,
    feature: u16,
    rest: [u16; 27],
}
const _: () = assert!(std::mem::size_of::<Caps>() == 64);

#[link(name = "hid", kind = "raw-dylib")]
extern "system" {
    fn HidD_GetHidGuid(g: *mut Guid);
    fn HidD_GetAttributes(h: isize, a: *mut Attributes) -> u8;
    fn HidD_GetPreparsedData(h: isize, d: *mut *mut c_void) -> u8;
    fn HidD_FreePreparsedData(d: *mut c_void) -> u8;
    fn HidD_SetFeature(h: isize, d: *mut c_void, n: u32) -> u8;
    fn HidD_GetFeature(h: isize, d: *mut c_void, n: u32) -> u8;
    fn HidD_GetProductString(h: isize, d: *mut c_void, n: u32) -> u8;
    fn HidD_FlushQueue(h: isize) -> u8;
    fn HidP_GetCaps(d: *mut c_void, c: *mut Caps) -> i32;
}
#[link(name = "setupapi", kind = "raw-dylib")]
extern "system" {
    fn SetupDiGetClassDevsW(g: *const Guid, e: *const u16, parent: isize, flags: u32) -> isize;
    fn SetupDiEnumDeviceInterfaces(set: isize, info: *const c_void, g: *const Guid, i: u32, d: *mut Interface) -> i32;
    fn SetupDiGetDeviceInterfaceDetailW(set: isize, d: *const Interface, detail: *mut c_void, n: u32, need: *mut u32, info: *mut DevInfo) -> i32;
    fn SetupDiGetDevicePropertyW(set: isize, info: *mut DevInfo, key: *const PropKey, ty: *mut u32, buf: *mut u8, n: u32, need: *mut u32, flags: u32) -> i32;
    fn SetupDiDestroyDeviceInfoList(set: isize) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateFileW(p: *const u16, access: u32, share: u32, sec: *const c_void, how: u32, flags: u32, t: isize) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn CreateEventW(sec: *const c_void, manual: i32, on: i32, name: *const u16) -> isize;
    fn ReadFile(h: isize, b: *mut c_void, n: u32, got: *mut u32, o: *mut Ov) -> i32;
    fn WriteFile(h: isize, b: *const c_void, n: u32, got: *mut u32, o: *mut Ov) -> i32;
    fn GetLastError() -> u32;
    fn WaitForSingleObject(h: isize, ms: u32) -> u32;
    fn GetOverlappedResult(h: isize, o: *mut Ov, n: *mut u32, wait: i32) -> i32;
    fn CancelIoEx(h: isize, o: *mut Ov) -> i32;
}

/// A collection: one of the ways into a device.
#[derive(Clone, Debug, PartialEq)]
pub struct Coll {
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub page: u16,
    pub usage: u16,
    /// Bytes of its reports, with the one of their number. 0: it has none.
    pub input: u16,
    pub output: u16,
    pub feature: u16,
    pub bluetooth: bool,
    /// The same for all the collections of one device.
    pub group: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn create(path: &str, access: u32, flags: u32) -> Option<isize> {
    // (shared, and it has to be there)
    let h = unsafe { CreateFileW(wide(path).as_ptr(), access, 3, null(), 3, flags, 0) };
    (h != BAD).then_some(h)
}
/// "vid_046d", or "vid&02046d" over Bluetooth.
fn maker(path: &str) -> Option<u16> {
    let rest = &path[path.find("vid")? + 3..];
    let long = rest.starts_with('&');
    let digits = rest.get(1..if long { 7 } else { 5 })?;
    u16::from_str_radix(digits.get(digits.len() - 4..)?, 16).ok()
}
/// Of a path, what its other collections have too.
fn same_part(path: &str) -> String {
    let mut parts = path.split('#').skip(1);
    let (hardware, instance) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let hardware = hardware.split("&col").next().unwrap_or("").split("&mi_").next().unwrap_or("");
    format!("{hardware}#{}", instance.split('&').take(2).collect::<Vec<_>>().join("&"))
}

/// The collections of the devices of these makers.
pub fn list(makers: &[u16]) -> Vec<Coll> {
    let mut out = vec![];
    unsafe {
        let mut class = Guid::default();
        HidD_GetHidGuid(&mut class);
        // DIGCF_PRESENT | DIGCF_DEVICEINTERFACE
        let set = SetupDiGetClassDevsW(&class, null(), 0, 0x12);
        if set == BAD {
            return out;
        }
        for i in 0.. {
            let mut face = Interface { size: std::mem::size_of::<Interface>() as u32, class: Guid::default(), flags: 0, reserved: 0 };
            if SetupDiEnumDeviceInterfaces(set, null(), &class, i, &mut face) == 0 {
                break;
            }
            let mut need = 0;
            SetupDiGetDeviceInterfaceDetailW(set, &face, null_mut(), 0, &mut need, null_mut());
            if need < 6 {
                continue;
            }
            // (u64: it has to be aligned; its first field is the size of the fixed part)
            let mut detail = vec![0u64; (need as usize).div_ceil(8)];
            let p = detail.as_mut_ptr() as *mut u32;
            *p = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
            let mut info = DevInfo { size: std::mem::size_of::<DevInfo>() as u32, class: Guid::default(), inst: 0, reserved: 0 };
            if SetupDiGetDeviceInterfaceDetailW(set, &face, p.cast(), need, null_mut(), &mut info) == 0 {
                continue;
            }
            let text = std::slice::from_raw_parts(p.add(1) as *const u16, (need as usize - 4) / 2);
            let path = String::from_utf16_lossy(text.split(|c| *c == 0).next().unwrap_or(&[])).to_lowercase();
            let Some(vid) = maker(&path).filter(|v| makers.contains(v)) else { continue };
            let Some(h) = create(&path, 0, 0) else { continue };
            let mut a = Attributes { size: std::mem::size_of::<Attributes>() as u32, vid: 0, pid: 0, version: 0 };
            HidD_GetAttributes(h, &mut a);
            let mut caps = Caps::default();
            let mut data = null_mut();
            if HidD_GetPreparsedData(h, &mut data) != 0 {
                HidP_GetCaps(data, &mut caps);
                HidD_FreePreparsedData(data);
            }
            CloseHandle(h);
            let (mut id, mut ty) = (Guid::default(), 0);
            let known = SetupDiGetDevicePropertyW(set, &mut info, &CONTAINER, &mut ty, (&mut id as *mut Guid).cast(), 16, null_mut(), 0) != 0;
            // (none, or the one of everything inside of the PC)
            let shared = id == Guid::default() || id == Guid(0, 0, 0, [0, 0, 255, 255, 255, 255, 255, 255]) || id == Guid(0, 0, 0, [255; 8]);
            let group = if known && !shared { format!("{:08x}{:04x}{:04x}{:02x?}", id.0, id.1, id.2, id.3) } else { same_part(&path) };
            let bluetooth = ["bthle", "bthenum", "00001812", "00001124"].iter().any(|b| path.contains(b));
            out.push(Coll { path, vid, pid: a.pid, page: caps.page, usage: caps.usage, input: caps.input, output: caps.output, feature: caps.feature, bluetooth, group });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

pub struct Dev {
    h: isize,
    pub coll: Coll,
}
impl Drop for Dev {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.h) };
    }
}
impl Dev {
    /// For `read` and `write`.
    pub fn open(c: &Coll) -> Option<Dev> {
        Some(Dev { h: create(&c.path, READ | WRITE, OVERLAPPED)?, coll: c.clone() })
    }
    /// For `set_feature` and `get_feature`.
    pub fn open_features(c: &Coll) -> Option<Dev> {
        let h = create(&c.path, READ | WRITE, 0).or_else(|| create(&c.path, 0, 0))?;
        Some(Dev { h, coll: c.clone() })
    }

    fn io(&self, ms: u32, start: impl FnOnce(*mut Ov) -> i32) -> Option<usize> {
        unsafe {
            let mut o = Ov { event: CreateEventW(null(), 1, 0, null()), ..Ov::default() };
            if o.event == 0 {
                return None;
            }
            let mut n = 0;
            let p: *mut Ov = &mut o;
            let done = (start(p) != 0 || GetLastError() == ERROR_IO_PENDING) && {
                if WaitForSingleObject((*p).event, ms) != 0 {
                    CancelIoEx(self.h, p);
                }
                // (waits for the end of it, also of what was canceled: Windows writes to `o` until then)
                GetOverlappedResult(self.h, p, &mut n, 1) != 0
            };
            CloseHandle((*p).event);
            done.then_some(n as usize)
        }
    }
    pub fn write(&self, data: &[u8]) -> bool {
        let mut b = vec![0u8; self.coll.output as usize];
        if b.is_empty() || data.len() > b.len() {
            return false;
        }
        b[..data.len()].copy_from_slice(data);
        self.io(500, |o| unsafe { WriteFile(self.h, b.as_ptr().cast(), b.len() as u32, null_mut(), o) }).is_some()
    }
    /// The next report, if one comes in time.
    pub fn read(&self, ms: u32) -> Option<Vec<u8>> {
        let mut b = vec![0u8; self.coll.input as usize];
        if b.is_empty() {
            return None;
        }
        let n = self.io(ms, |o| unsafe { ReadFile(self.h, b.as_mut_ptr().cast(), b.len() as u32, null_mut(), o) })?;
        b.truncate(n);
        (n > 0).then_some(b)
    }
    /// Forgets the reports that came before.
    pub fn flush(&self) {
        unsafe { HidD_FlushQueue(self.h) };
    }
    pub fn set_feature(&self, data: &[u8]) -> bool {
        let mut b = vec![0u8; self.coll.feature as usize];
        if b.is_empty() || data.len() > b.len() {
            return false;
        }
        b[..data.len()].copy_from_slice(data);
        unsafe { HidD_SetFeature(self.h, b.as_mut_ptr().cast(), b.len() as u32) != 0 }
    }
    pub fn get_feature(&self, id: u8) -> Option<Vec<u8>> {
        let mut b = vec![0u8; self.coll.feature as usize];
        *b.first_mut()? = id;
        (unsafe { HidD_GetFeature(self.h, b.as_mut_ptr().cast(), b.len() as u32) } != 0).then_some(b)
    }
}
/// The name it gives itself.
pub fn product(c: &Coll) -> String {
    let Some(h) = create(&c.path, 0, 0) else { return String::new() };
    let mut b = [0u16; 127];
    let ok = unsafe { HidD_GetProductString(h, b.as_mut_ptr().cast(), 252) } != 0;
    unsafe { CloseHandle(h) };
    if ok { String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).trim().to_string() } else { String::new() }
}
