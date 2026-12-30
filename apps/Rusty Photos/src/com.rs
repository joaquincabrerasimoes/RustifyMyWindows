//! Calling COM objects through their vtables. Indexes and GUIDs are from the Windows SDK headers
//! (10.0.26100).

use crate::gui::HRESULT;
use std::ffi::c_void;
use std::ptr::null_mut;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(r: *mut c_void, flags: u32) -> HRESULT;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> HRESULT;
    fn PropVariantClear(p: *mut PropVariant) -> HRESULT;
    pub fn CoTaskMemFree(p: *mut c_void);
}

/// A failed call: what it was, and its HRESULT.
#[derive(Debug, Clone)]
pub struct Error(pub String, pub u32);

impl Error {
    pub fn new(s: impl Into<String>) -> Error {
        Error(s.into(), 0)
    }
}

pub fn check(hr: HRESULT, what: &str) -> Result<(), Error> {
    if hr < 0 {
        Err(Error(tf!("{0} failed (0x{1})", what, format!("{:08X}", hr as u32)), hr as u32))
    } else {
        Ok(())
    }
}

/// An owned COM pointer.
pub struct Com(pub *mut c_void);

/// Call the method at a vtable index: call!(object, index, value => type, ...). Gives its HRESULT.
#[macro_export]
macro_rules! call {
    ($o:expr, $i:expr $(, $a:expr => $t:ty)* $(,)?) => {{
        let this: *mut std::ffi::c_void = $o.0;
        let method = $crate::com::method(this, $i);
        let f: unsafe extern "system" fn(*mut std::ffi::c_void $(, $t)*) -> i32 = std::mem::transmute(method);
        f(this $(, $a)*)
    }};
}

/// # Safety
/// `this` must be a live COM object whose vtable has that many methods.
pub unsafe fn method(this: *mut c_void, i: usize) -> *const c_void {
    let vtable = *(this as *const *const *const c_void);
    *vtable.add(i)
}

impl Com {
    pub fn query(&self, iid: &Guid) -> Option<Com> {
        create("QueryInterface", |p| unsafe { call!(self, 0, iid => *const Guid, p => *mut *mut c_void) }).ok()
    }
}

impl Clone for Com {
    fn clone(&self) -> Com {
        unsafe { call!(self, 1) };
        Com(self.0)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { call!(self, 2) };
        }
    }
}

/// Call a function that returns a COM object through its last parameter.
pub fn create(what: &str, f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, Error> {
    let mut p = null_mut();
    check(f(&mut p), what)?;
    if p.is_null() {
        return Err(Error(tf!("{0} returned nothing", what), 0));
    }
    Ok(Com(p))
}

/// A new in-process object.
pub fn instance(what: &str, clsid: &Guid, iid: &Guid) -> Result<Com, Error> {
    create(what, |p| unsafe { CoCreateInstance(clsid, null_mut(), 1, iid, p) })
}

/// COM for the current thread, until dropped.
pub struct Apartment(bool);
impl Apartment {
    /// For decoding threads.
    pub fn multi() -> Apartment {
        Apartment(unsafe { CoInitializeEx(null_mut(), 0) } >= 0)
    }
    /// For threads that show the shell's dialogs.
    pub fn single() -> Apartment {
        Apartment(unsafe { CoInitializeEx(null_mut(), 2) } >= 0)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// PROPVARIANT, 24 bytes on 64-bit Windows.
#[repr(C)]
pub struct PropVariant {
    pub vt: u16,
    reserved: [u16; 3],
    /// The value, or for a string its pointer, or for a vector its count and pointer.
    pub value: u64,
    pub value2: u64,
}
const _: () = assert!(std::mem::size_of::<PropVariant>() == 24);

impl PropVariant {
    pub fn empty() -> PropVariant {
        PropVariant::new(0, 0)
    }
    /// A number that owns no memory.
    pub fn new(vt: u16, value: u64) -> PropVariant {
        PropVariant { vt, reserved: [0; 3], value, value2: 0 }
    }
    pub fn number(&self) -> Option<f64> {
        let v = self.value;
        Some(match self.vt {
            2 => v as i16 as f64,
            3 => v as i32 as f64,
            4 => f32::from_bits(v as u32) as f64,
            5 => f64::from_bits(v),
            17 => v as u8 as f64,
            18 => v as u16 as f64,
            19 => v as u32 as f64,
            20 => v as i64 as f64,
            21 => v as f64,
            // a vector of VT_UI2 (ISO speed is one in some files): its first number
            0x1012 if v as u32 > 0 && self.value2 != 0 => unsafe { *(self.value2 as *const u16) as f64 },
            _ => return None,
        })
    }
    pub fn text(&self) -> Option<String> {
        if self.value == 0 {
            return None;
        }
        let s = unsafe {
            match self.vt {
                31 => wide(self.value as *const u16),
                30 => std::ffi::CStr::from_ptr(self.value as *const std::ffi::c_char).to_string_lossy().into_owned(),
                _ => return None,
            }
        };
        let s = s.trim().to_string();
        (!s.is_empty()).then_some(s)
    }
    /// VT_FILETIME
    pub fn filetime(&self) -> Option<u64> {
        (self.vt == 64).then_some(self.value)
    }
}
impl Drop for PropVariant {
    fn drop(&mut self) {
        unsafe { PropVariantClear(self) };
    }
}

/// A NUL-terminated string.
///
/// # Safety
/// `p` must be null or point to one.
pub unsafe fn wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let n = (0..).take_while(|&i| *p.add(i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}
