//! Minimal hand-written Windows Runtime plumbing: HSTRINGs, activation
//! factories, IAsyncOperation / IAsyncAction waiting (by polling IAsyncInfo,
//! so no completion handler object is needed) and IVectorView access.
//!
//! Everything here is meant to run on the Quick Settings worker thread, which
//! is a multithreaded apartment: blocking on an async operation is fine there.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

pub type HSTRING = *mut c_void;

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn WindowsCreateString(src: *const u16, len: u32, out: *mut HSTRING) -> HRESULT;
    fn WindowsDeleteString(s: HSTRING) -> HRESULT;
    fn WindowsGetStringRawBuffer(s: HSTRING, len: *mut u32) -> *const u16;
    fn RoGetActivationFactory(class: HSTRING, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

/// A GUID from its registry form ("2050c4ee-11a0-57de-aed7-c97c70338245"),
/// parsed at compile time.
pub const fn iid(s: &str) -> GUID {
    let b = s.as_bytes();
    const fn hex(c: u8) -> u32 {
        match c {
            b'0'..=b'9' => (c - b'0') as u32,
            b'a'..=b'f' => (c - b'a' + 10) as u32,
            b'A'..=b'F' => (c - b'A' + 10) as u32,
            _ => panic!("bad hex digit"),
        }
    }
    const fn num(b: &[u8], from: usize, n: usize) -> u32 {
        let mut v = 0u32;
        let mut i = 0;
        while i < n {
            v = (v << 4) | hex(b[from + i]);
            i += 1;
        }
        v
    }
    assert!(b.len() == 36 && b[8] == b'-' && b[13] == b'-' && b[18] == b'-' && b[23] == b'-');
    let mut d4 = [0u8; 8];
    d4[0] = num(b, 19, 2) as u8;
    d4[1] = num(b, 21, 2) as u8;
    let mut i = 0;
    while i < 6 {
        d4[2 + i] = num(b, 24 + i * 2, 2) as u8;
        i += 1;
    }
    guid(num(b, 0, 8), num(b, 9, 4) as u16, num(b, 14, 4) as u16, d4)
}

pub const IID_IASYNCINFO: GUID = iid("00000036-0000-0000-c000-000000000046");

/// Owned HSTRING.
pub struct HStr(pub HSTRING);
impl HStr {
    pub fn new(s: &str) -> HStr {
        let v = w(s);
        let mut h: HSTRING = std::ptr::null_mut();
        unsafe { WindowsCreateString(v.as_ptr(), v.len() as u32, &mut h) };
        HStr(h)
    }
}
impl Drop for HStr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WindowsDeleteString(self.0) };
        }
    }
}
/// Take ownership of an HSTRING returned by a WinRT method and convert it.
pub fn take_hstring(h: HSTRING) -> String {
    if h.is_null() {
        return String::new();
    }
    let mut n = 0u32;
    let p = unsafe { WindowsGetStringRawBuffer(h, &mut n) };
    let s = if p.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n as usize) }) };
    unsafe { WindowsDeleteString(h) };
    s
}

/// The activation factory (or a statics interface) of a runtime class.
pub fn factory(class: &str, iid: &GUID) -> Option<Com> {
    let name = HStr::new(class);
    let mut p: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { RoGetActivationFactory(name.0, iid, &mut p) };
    if hr == 0 && !p.is_null() {
        Some(Com(p))
    } else {
        None
    }
}

// ---- getters for IInspectable methods (slot numbers count IUnknown + IInspectable: first method is 6)

/// Method returning an interface pointer (`[out, retval] T**`).
pub fn get_obj(o: &Com, slot: usize) -> Option<Com> {
    let mut p: *mut c_void = std::ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = unsafe { o.f(slot) };
    if unsafe { f(o.0, &mut p) } == 0 && !p.is_null() {
        Some(Com(p))
    } else {
        None
    }
}
/// Method taking one interface pointer and returning one.
pub fn get_obj_with(o: &Com, slot: usize, arg: *mut c_void) -> Option<Com> {
    let mut p: *mut c_void = std::ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT = unsafe { o.f(slot) };
    if unsafe { f(o.0, arg, &mut p) } == 0 && !p.is_null() {
        Some(Com(p))
    } else {
        None
    }
}
pub fn get_string(o: &Com, slot: usize) -> String {
    let mut h: HSTRING = std::ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut HSTRING) -> HRESULT = unsafe { o.f(slot) };
    if unsafe { f(o.0, &mut h) } == 0 {
        take_hstring(h)
    } else {
        String::new()
    }
}
pub fn get_i32(o: &Com, slot: usize) -> Option<i32> {
    let mut v = 0i32;
    let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT = unsafe { o.f(slot) };
    (unsafe { f(o.0, &mut v) } == 0).then_some(v)
}
pub fn get_bool(o: &Com, slot: usize) -> Option<bool> {
    let mut v = 0u8;
    let f: unsafe extern "system" fn(*mut c_void, *mut u8) -> HRESULT = unsafe { o.f(slot) };
    (unsafe { f(o.0, &mut v) } == 0).then_some(v != 0)
}

// ---- async

/// Status of an IAsyncInfo: 0 started, 1 completed, 2 canceled, 3 error.
fn async_status(op: &Com) -> Option<i32> {
    let info = unsafe { op.query(&IID_IASYNCINFO) }?;
    get_i32(&info, 7)
}

/// Wait (polling) until an IAsyncOperation / IAsyncAction finishes. True when it completed.
pub fn wait(op: &Com, timeout_ms: u64) -> bool {
    let t0 = std::time::Instant::now();
    let mut nap = 1;
    loop {
        match async_status(op) {
            Some(1) => return true,
            Some(0) => {}
            _ => return false,
        }
        if t0.elapsed().as_millis() as u64 >= timeout_ms {
            if let Some(info) = unsafe { op.query(&IID_IASYNCINFO) } {
                // IAsyncInfo::Cancel
                let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = unsafe { info.f(9) };
                unsafe { f(info.0) };
            }
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(nap));
        nap = (nap * 2).min(20);
    }
}

/// Result of an IAsyncOperation<T> where T is a runtime class / interface.
pub fn await_obj(op: Option<Com>, timeout_ms: u64) -> Option<Com> {
    let op = op?;
    if !wait(&op, timeout_ms) {
        return None;
    }
    get_obj(&op, 8)
}
/// Result of an IAsyncOperation<T> where T is an enum (i32).
pub fn await_i32(op: Option<Com>, timeout_ms: u64) -> Option<i32> {
    let op = op?;
    if !wait(&op, timeout_ms) {
        return None;
    }
    get_i32(&op, 8)
}
/// Result of an IAsyncOperation<bool>.
pub fn await_bool(op: Option<Com>, timeout_ms: u64) -> Option<bool> {
    let op = op?;
    if !wait(&op, timeout_ms) {
        return None;
    }
    get_bool(&op, 8)
}

// ---- IVectorView<T>

pub fn vector_items(v: &Com) -> Vec<Com> {
    let mut n = 0u32;
    let size: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT = unsafe { v.f(7) };
    if unsafe { size(v.0, &mut n) } != 0 {
        return vec![];
    }
    let get_at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { v.f(6) };
    (0..n.min(256))
        .filter_map(|i| {
            let mut p: *mut c_void = std::ptr::null_mut();
            (unsafe { get_at(v.0, i, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iid_parses_registry_form() {
        let g = iid("2050c4ee-11a0-57de-aed7-c97c70338245");
        assert_eq!(g, guid(0x2050c4ee, 0x11a0, 0x57de, [0xae, 0xd7, 0xc9, 0x7c, 0x70, 0x33, 0x82, 0x45]));
        assert_eq!(IID_IASYNCINFO, guid(0x36, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]));
    }
}
