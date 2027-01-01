//! The messages for a Scarlett of the 4th generation, through Focusrite's driver for Windows.
//!
//! `[token: 8 bytes][command: 4][0: 4][values]` goes in with one call, and 8 bytes and what was asked come back.
//!
//! **A message of another shape can stop Windows with a blue screen**: the driver divides by what is in it. So only the
//! commands named here are ever sent, always with exactly these values and room for the answer; all of them have been
//! seen from Focusrite's own program or used by FocusMute with a real interface. The ones for its mixer and routing
//! haven't, and are left out.

use crate::gear::Fail;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

#[repr(C)]
#[allow(dead_code)]
struct Guid(u32, u16, u16, [u8; 8]);
const DRIVER: Guid = Guid(0xAC4D_0455, 0x50D7, 0x4498, [0xB3, 0xCD, 0x9A, 0x41, 0xD1, 0x30, 0xB7, 0x59]);
#[repr(C)]
#[allow(dead_code)]
#[derive(Default)]
struct Ov {
    internal: usize,
    high: usize,
    offset: u32,
    offset_high: u32,
    event: isize,
}
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Get_Device_ID_List_SizeW(n: *mut u32, filter: *const u16, flags: u32) -> u32;
    fn CM_Get_Device_ID_ListW(filter: *const u16, list: *mut u16, n: u32, flags: u32) -> u32;
    fn CM_Get_Device_Interface_List_SizeW(n: *mut u32, class: *const Guid, id: *const u16, flags: u32) -> u32;
    fn CM_Get_Device_Interface_ListW(class: *const Guid, id: *const u16, list: *mut u16, n: u32, flags: u32) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateFileW(p: *const u16, access: u32, share: u32, sec: *const c_void, how: u32, flags: u32, t: isize) -> isize;
    fn CloseHandle(h: isize) -> i32;
    fn CreateEventW(sec: *const c_void, manual: i32, on: i32, name: *const u16) -> isize;
    fn DeviceIoControl(h: isize, code: u32, input: *const c_void, n: u32, out: *mut c_void, m: u32, got: *mut u32, o: *mut Ov) -> i32;
    fn GetLastError() -> u32;
    fn WaitForSingleObject(h: isize, ms: u32) -> u32;
    fn GetOverlappedResult(h: isize, o: *mut Ov, n: *mut u32, wait: i32) -> i32;
    fn CancelIoEx(h: isize, o: *mut Ov) -> i32;
}

const FOCUSRITE: u32 = 0x1235;
/// Solo, 2i2 and 4i4 of the 4th generation. The larger ones are asked in another way.
pub const MODELS: [u16; 3] = [0x8218, 0x8219, 0x821A];

const INIT: u32 = 0x0022_2000;
const TRANSACT: u32 = 0x0022_2008;

const USB_INIT: u32 = 0x0001_0400;
const GET_CONFIG: u32 = 0x0004_0400;
const DRIVER_INFO: u32 = 0x0012_0401;
const GET_DATA: u32 = 0x0000_0800;
const SET_DATA: u32 = 0x0001_0800;
const NOTIFY: u32 = 0x0002_0800;
const MAP_INFO: u32 = 0x000C_0800;
const MAP_PAGE: u32 = 0x000D_0800;
const METER_INFO: u32 = 0x0000_0001;
const GET_METER: u32 = 0x0001_0001;
const RATE: u32 = 0x0005_0006;

const PAGE: usize = 1024;
/// Before what was asked.
const HEAD: usize = 8;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
/// Texts one after the other, each with a 0 at its end.
fn texts(size: impl Fn(*mut u32) -> u32, list: impl Fn(*mut u16, u32) -> u32) -> Vec<String> {
    let mut n = 0;
    if size(&mut n) != 0 || n == 0 {
        return vec![];
    }
    let mut b = vec![0u16; n as usize];
    if list(b.as_mut_ptr(), n) != 0 {
        return vec![];
    }
    b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}
/// The ones of Focusrite that are plugged in, by their number.
fn plugged() -> Vec<u16> {
    let usb = wide("USB");
    // CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT
    let ids = unsafe { texts(|n| CM_Get_Device_ID_List_SizeW(n, usb.as_ptr(), 0x101), |b, n| CM_Get_Device_ID_ListW(usb.as_ptr(), b, n, 0x101)) };
    let number = |id: &String| {
        let id = id.to_uppercase();
        let at = id.find("VID_1235&PID_")? + 13;
        u16::from_str_radix(id.get(at..at + 4)?, 16).ok()
    };
    ids.iter().filter_map(number).collect()
}

pub struct Driver {
    h: isize,
    token: [u8; 8],
    pub model: u16,
}
impl Drop for Driver {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.h) };
    }
}
impl Driver {
    pub fn open() -> Result<Driver, Fail> {
        // (nothing is sent to one that isn't known, nor when it isn't clear which one would hear it)
        let there = plugged();
        let model = *there.first().ok_or(Fail::Gone)?;
        if !MODELS.contains(&model) || there.iter().any(|m| *m != model) {
            return Err(Fail::Gone);
        }
        let paths = unsafe { texts(|n| CM_Get_Device_Interface_List_SizeW(n, &DRIVER, null(), 0), |b, n| CM_Get_Device_Interface_ListW(&DRIVER, null(), b, n, 0)) };
        let path = paths.iter().find(|p| p.to_lowercase().ends_with(r"\pal")).ok_or(Fail::Gone)?;
        // (to read and write, shared, it has to be there, FILE_FLAG_OVERLAPPED)
        let h = unsafe { CreateFileW(wide(path).as_ptr(), 0xC000_0000, 3, null(), 3, 0x4000_0000, 0) };
        if h == -1 {
            return Err(Fail::Gone);
        }
        let mut d = Driver { h, token: [0; 8], model };
        d.call(INIT, &[], 16)?;
        d.ask(USB_INIT, &[], 100)?;
        let r = d.ask(GET_CONFIG, &[], 96)?;
        d.token = r.get(8..16).and_then(|t| t.try_into().ok()).ok_or(Fail::Refused)?;
        let r = d.ask(DRIVER_INFO, &[], 228)?;
        if (u32_at(&r, HEAD), u32_at(&r, HEAD + 4)) != (Some(FOCUSRITE), Some(model as u32)) {
            return Err(Fail::Gone);
        }
        Ok(d)
    }

    fn call(&self, code: u32, input: &[u8], room: usize) -> Result<Vec<u8>, Fail> {
        let mut out = vec![0u8; room];
        unsafe {
            let mut o = Ov { event: CreateEventW(null(), 1, 0, null()), ..Ov::default() };
            if o.event == 0 {
                return Err(Fail::Gone);
            }
            let mut n = 0u32;
            let p: *mut Ov = &mut o;
            let from = if input.is_empty() { null() } else { input.as_ptr().cast() };
            let started = DeviceIoControl(self.h, code, from, input.len() as u32, out.as_mut_ptr().cast(), room as u32, null_mut(), p) != 0;
            let mut late = false;
            // (997: it goes on)
            let done = (started || GetLastError() == 997) && {
                if WaitForSingleObject((*p).event, 3000) != 0 {
                    late = true;
                    CancelIoEx(self.h, p);
                }
                // (waits for the end of it, also of what was canceled: Windows writes to `o` and `out` until then)
                GetOverlappedResult(self.h, p, &mut n, 1) != 0
            };
            CloseHandle((*p).event);
            if !done {
                return Err(if late { Fail::Silent } else { Fail::Gone });
            }
            out.truncate(n as usize);
        }
        Ok(out)
    }
    fn ask(&self, command: u32, values: &[u8], room: usize) -> Result<Vec<u8>, Fail> {
        let mut m = self.token.to_vec();
        m.extend(command.to_le_bytes());
        m.extend([0; 4]);
        m.extend(values);
        self.call(TRANSACT, &m, room)
    }

    /// `n` bytes of its settings.
    pub fn read(&self, at: usize, n: usize) -> Result<Vec<u8>, Fail> {
        let mut out = vec![];
        while out.len() < n {
            let (from, part) = ((at + out.len()) as u32, (n - out.len()).min(512));
            let r = self.ask(GET_DATA, &[from.to_le_bytes(), (part as u32).to_le_bytes()].concat(), HEAD + part)?;
            out.extend(r.get(HEAD..HEAD + part).ok_or(Fail::Refused)?);
        }
        Ok(out)
    }
    /// One byte of them. It does nothing until `notify` says which setting was changed.
    pub fn write(&self, at: usize, value: u8) -> Result<(), Fail> {
        let m = [&(at as u32).to_le_bytes()[..], &1u32.to_le_bytes(), &[value]].concat();
        self.ask(SET_DATA, &m, HEAD).map(|_| ())
    }
    pub fn notify(&self, event: u32) -> Result<(), Fail> {
        self.ask(NOTIFY, &event.to_le_bytes(), HEAD).map(|_| ())
    }
    /// The description of its settings: packed JSON, see `schema.rs`.
    pub fn map(&self) -> Result<Vec<u8>, Fail> {
        let r = self.ask(MAP_INFO, &[], 12)?;
        let size = r.get(10..12).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
        if size == 0 {
            return Err(Fail::Refused);
        }
        let mut out = vec![];
        for page in 0..size.div_ceil(PAGE) as u32 {
            out.extend(self.ask(MAP_PAGE, &page.to_le_bytes(), HEAD + PAGE)?.get(HEAD..).ok_or(Fail::Refused)?);
        }
        out.truncate(size);
        Ok(out)
    }
    /// How many levels it measures.
    pub fn meters(&self) -> Result<u16, Fail> {
        let r = self.ask(METER_INFO, &[], 12)?;
        r.get(HEAD..HEAD + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).filter(|n| (2..=512).contains(n)).ok_or(Fail::Refused)
    }
    /// All of them (`n` is what `meters` said), 0..4095. The first two are the inputs 1 and 2.
    pub fn levels(&self, n: u16) -> Result<Vec<u32>, Fail> {
        let [a, b] = n.to_le_bytes();
        let r = self.ask(GET_METER, &[0, 0, a, b, 1, 0, 0, 0], HEAD + 4 * n as usize)?;
        // (it starts with 0 when they are levels)
        if u32_at(&r, 0) != Some(0) || r.len() < HEAD + 8 {
            return Err(Fail::Refused);
        }
        Ok(r[HEAD..].chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }
    /// Samples a second.
    pub fn rate(&self) -> Result<u32, Fail> {
        u32_at(&self.ask(RATE, &[], 12)?, HEAD).ok_or(Fail::Refused)
    }
}
