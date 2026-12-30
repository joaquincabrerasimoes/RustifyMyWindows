//! Start menu shortcuts through IShellLinkW + IPersistFile, declared by hand.

use crate::ffi::*;
use std::ffi::c_void;

const CLSID_SHELL_LINK: GUID = GUID { data1: 0x00021401, data2: 0, data3: 0, data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_ISHELL_LINK_W: GUID = GUID { data1: 0x000214F9, data2: 0, data3: 0, data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_IPERSIST_FILE: GUID = GUID { data1: 0x0000010B, data2: 0, data3: 0, data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46] };

type Fn0 = unsafe extern "system" fn(*mut c_void) -> u32;
type FnQi = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type FnStr = unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT;
type FnIcon = unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT;
type FnSave = unsafe extern "system" fn(*mut c_void, PCWSTR, BOOL) -> HRESULT;

/// Slot of a COM vtable.
unsafe fn slot<T: Copy>(obj: *mut c_void, i: usize) -> T {
    let vtbl = *(obj as *const *const usize);
    std::mem::transmute_copy(&*vtbl.add(i))
}

// IUnknown: 0 QueryInterface, 1 AddRef, 2 Release
// IShellLinkW: 7 SetDescription, 9 SetWorkingDirectory, 11 SetArguments, 17 SetIconLocation, 20 SetPath
// IPersistFile: 6 Save
pub fn create(lnk: &str, target: &str, args: &str, desc: &str) -> Result<(), String> {
    unsafe {
        CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let mut link: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(&CLSID_SHELL_LINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELL_LINK_W, &mut link);
        if hr < 0 || link.is_null() {
            return Err(tf!("ShellLink unavailable ({0})", format!("{:#x}", hr)));
        }
        let dir = std::path::Path::new(target).parent().map(|p| p.display().to_string()).unwrap_or_default();
        slot::<FnStr>(link, 20)(link, wz(target).as_ptr());
        slot::<FnStr>(link, 11)(link, wz(args).as_ptr());
        slot::<FnStr>(link, 9)(link, wz(&dir).as_ptr());
        slot::<FnStr>(link, 7)(link, wz(desc).as_ptr());
        slot::<FnIcon>(link, 17)(link, wz(target).as_ptr(), 0);
        let mut pf: *mut c_void = std::ptr::null_mut();
        let hr = slot::<FnQi>(link, 0)(link, &IID_IPERSIST_FILE, &mut pf);
        let r = if hr >= 0 && !pf.is_null() {
            let hr = slot::<FnSave>(pf, 6)(pf, wz(lnk).as_ptr(), 1);
            slot::<Fn0>(pf, 2)(pf);
            if hr >= 0 {
                Ok(())
            } else {
                Err(tf!("could not save {0} ({1})", lnk, format!("{:#x}", hr)))
            }
        } else {
            Err(tr!("IPersistFile unavailable").into())
        };
        slot::<Fn0>(link, 2)(link);
        r
    }
}
