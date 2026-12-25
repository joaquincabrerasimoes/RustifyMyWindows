//! Windows' SystemRestore management class, called directly. Windows PowerShell's commands for it
//! need .NET Framework, which a stripped-down Windows may not have.

use crate::ffi::*;
use std::ffi::c_void;

const CLSID_WBEM_LOCATOR: GUID = GUID { data1: 0x4590F811, data2: 0x1D3A, data3: 0x11D0, data4: [0x89, 0x1F, 0x00, 0xAA, 0x00, 0x4B, 0x2E, 0x24] };
const IID_IWBEM_LOCATOR: GUID = GUID { data1: 0xDC12A687, data2: 0x737F, data3: 0x11CF, data4: [0x88, 0x4D, 0x00, 0xAA, 0x00, 0x4B, 0x2E, 0x24] };

type Obj = *mut c_void;
type FnRelease = unsafe extern "system" fn(Obj) -> u32;
type FnConnect = unsafe extern "system" fn(Obj, *const u16, *const u16, *const u16, *const u16, i32, *const u16, Obj, *mut Obj) -> HRESULT;
type FnGetObject = unsafe extern "system" fn(Obj, *const u16, i32, Obj, *mut Obj, *mut Obj) -> HRESULT;
type FnExec = unsafe extern "system" fn(Obj, *const u16, *const u16, i32, Obj, Obj, *mut Obj, *mut Obj) -> HRESULT;
type FnGet = unsafe extern "system" fn(Obj, *const u16, i32, *mut VARIANT, *mut i32, *mut i32) -> HRESULT;
type FnPut = unsafe extern "system" fn(Obj, *const u16, i32, *const VARIANT, i32) -> HRESULT;
type FnSpawn = unsafe extern "system" fn(Obj, i32, *mut Obj) -> HRESULT;
type FnGetMethod = unsafe extern "system" fn(Obj, *const u16, i32, *mut Obj, *mut Obj) -> HRESULT;

/// Only the plain values this uses: VT_I4 (3) and VT_BSTR (8).
#[repr(C)]
struct VARIANT {
    vt: u16,
    reserved: [u16; 3],
    value: u64,
    more: u64,
}

struct Com(Obj);
impl Com {
    unsafe fn f<T: Copy>(&self, i: usize) -> T {
        std::mem::transmute_copy(&*(*(self.0 as *const *const usize)).add(i))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { self.f::<FnRelease>(2)(self.0) };
        }
    }
}
struct Bstr(*mut u16);
impl Bstr {
    fn new(s: &str) -> Bstr {
        Bstr(unsafe { SysAllocString(wz(s).as_ptr()) })
    }
}
impl Drop for Bstr {
    fn drop(&mut self) {
        unsafe { SysFreeString(self.0) };
    }
}

pub enum Arg<'a> {
    Text(&'a str),
    Number(i32),
}

/// Turn on every privilege this (administrator) process holds; System Restore refuses otherwise.
fn enable_privileges() {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES, &mut tok) == 0 {
            return;
        }
        // TOKEN_PRIVILEGES: a count, then a LUID (two u32) and attributes for each
        let mut buf = [0u32; 512];
        let mut n = 0u32;
        if GetTokenInformation(tok, TOKEN_PRIVILEGES_CLASS, buf.as_mut_ptr() as *mut c_void, 2048, &mut n) != 0 {
            for i in 0..buf[0] as usize {
                buf[1 + i * 3 + 2] = 2; // SE_PRIVILEGE_ENABLED
            }
            AdjustTokenPrivileges(tok, 0, buf.as_ptr() as *const c_void, 0, std::ptr::null_mut(), std::ptr::null_mut());
        }
        CloseHandle(tok);
    }
}

/// Call a method of the SystemRestore class; the error says which step failed.
fn system_restore(method: &str, args: &[(&str, Arg)]) -> Result<(), String> {
    let check = |hr: HRESULT, what: &str| if hr < 0 { Err(format!("{what}: {hr:#010x}")) } else { Ok(()) };
    let null = std::ptr::null_mut::<c_void>();
    enable_privileges();
    unsafe {
        CoInitializeEx(null, COINIT_APARTMENTTHREADED);
        let mut o: Obj = null;
        check(CoCreateInstance(&CLSID_WBEM_LOCATOR, null, CLSCTX_INPROC_SERVER, &IID_IWBEM_LOCATOR, &mut o), "WMI")?;
        let locator = Com(o);
        let (ns, class, name) = (Bstr::new(r"root\default"), Bstr::new("SystemRestore"), Bstr::new(method));
        let none = std::ptr::null::<u16>();
        let mut o: Obj = null;
        check(locator.f::<FnConnect>(3)(locator.0, ns.0, none, none, none, 0, none, null, &mut o), "connect")?;
        let services = Com(o);
        // NTLM, call level, impersonate, dynamic cloaking (passes the privileges on)
        check(CoSetProxyBlanket(services.0, 10, 0, std::ptr::null(), 3, 3, null, 0x40), "security")?;
        let mut o: Obj = null;
        check(services.f::<FnGetObject>(6)(services.0, class.0, 0, null, &mut o, std::ptr::null_mut()), "class")?;
        let def = Com(o);
        let mut o: Obj = null;
        check(def.f::<FnGetMethod>(19)(def.0, name.0, 0, &mut o, std::ptr::null_mut()), "method")?;
        let sig = Com(o);
        let mut o: Obj = null;
        check(sig.f::<FnSpawn>(15)(sig.0, 0, &mut o), "arguments")?;
        let input = Com(o);
        for (key, arg) in args {
            let text = Bstr::new(if let Arg::Text(t) = arg { t } else { "" });
            let (vt, value) = match arg {
                Arg::Text(_) => (8, text.0 as u64),
                Arg::Number(n) => (3, *n as u32 as u64),
            };
            let v = VARIANT { vt, reserved: [0; 3], value, more: 0 };
            check(input.f::<FnPut>(5)(input.0, wz(key).as_ptr(), 0, &v, 0), key)?;
        }
        let mut o: Obj = null;
        check(services.f::<FnExec>(24)(services.0, class.0, name.0, 0, null, input.0, &mut o, std::ptr::null_mut()), method)?;
        let output = Com(o);
        let mut v = VARIANT { vt: 0, reserved: [0; 3], value: 0, more: 0 };
        check(output.f::<FnGet>(4)(output.0, wz("ReturnValue").as_ptr(), 0, &mut v, std::ptr::null_mut(), std::ptr::null_mut()), "result")?;
        match v.value as u32 {
            0 => Ok(()),
            e => Err(format!("{method}: error {e}")),
        }
    }
}

/// Turn System Restore on for a drive ("C:\").
pub fn enable(drive: &str) -> Result<(), String> {
    system_restore("Enable", &[("Drive", Arg::Text(drive))])
}

/// Prepare going back to a restore point and restart Windows, which does it.
pub fn restore(seq: i64) -> Result<(), String> {
    system_restore("Restore", &[("SequenceNumber", Arg::Number(seq as i32))])?;
    // SHTDN_REASON: planned, operating system
    if unsafe { InitiateSystemShutdownExW(std::ptr::null(), std::ptr::null(), 0, 0, 1, 0x8002_0000) } == 0 {
        return Err(format!("restart: error {}", unsafe { GetLastError() }));
    }
    Ok(())
}
