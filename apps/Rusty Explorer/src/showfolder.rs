//! The per-user ShellWindows class and folder automation for Show in folder.
use crate::sys::{DispatchMessageW, GetCurrentThreadId, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG};
use crate::{app, config};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{mpsc, Mutex, OnceLock};

const WAKE: u32 = 0x8000 + 0x612;
pub const WM_SYNC: u32 = 0x8000 + 0x613;
enum Request {
    Window(isize, Option<String>),
    Desktop(isize),
    Stop,
}
static CHANNEL: OnceLock<Mutex<Option<(mpsc::Sender<Request>, u32)>>> = OnceLock::new();

/// Only the shell owns the collection. File-manager windows send their changes without waiting.
pub fn start() {
    if !app::is_shell() || app::test_mode() || !config::snapshot().show_folder {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let slot = CHANNEL.get_or_init(|| Mutex::new(None));
    if slot.lock().map_or(true, |s| s.is_some()) {
        return;
    }
    if let Ok(mut slot) = slot.lock() {
        *slot = Some((tx, 0));
    }
    if std::thread::Builder::new()
        .name("show-folder-com".into())
        .spawn(move || serve(rx))
        .is_err()
    {
        if let Ok(mut slot) = slot.lock() {
            *slot = None;
        }
    }
}

pub fn stop() {
    if let Some(slot) = CHANNEL.get() {
        if let Ok(mut slot) = slot.lock() {
            if let Some((tx, tid)) = slot.take() {
                let _ = tx.send(Request::Stop);
                unsafe {
                    PostThreadMessageW(tid, WAKE, 0, 0);
                }
            }
        }
    }
}

pub fn window(hwnd: isize, folder: Option<String>) {
    if let Some(slot) = CHANNEL.get() {
        if let Ok(slot) = slot.lock() {
            if let Some((tx, tid)) = &*slot {
                if tx.send(Request::Window(hwnd, folder)).is_ok() {
                    unsafe {
                        PostThreadMessageW(*tid, WAKE, 0, 0);
                    }
                }
            }
        }
    }
}
pub fn desktop(hwnd: isize) {
    if let Some(slot) = CHANNEL.get() {
        if let Ok(slot) = slot.lock() {
            if let Some((tx, tid)) = &*slot {
                if tx.send(Request::Desktop(hwnd)).is_ok() {
                    unsafe {
                        PostThreadMessageW(*tid, WAKE, 0, 0);
                    }
                }
            }
        }
    }
}

pub fn repair() {
    let _ = collection::remove_orphaned_key();
}
pub fn remove_key() {
    let _ = collection::remove_own_key();
}
pub fn sync() {
    if config::snapshot().show_folder {
        start();
        app::broadcast(WM_SYNC, 0, 0);
    } else {
        stop();
    }
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(_: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
}

fn serve(rx: mpsc::Receiver<Request>) {
    unsafe {
        if CoInitializeEx(null_mut(), 2) < 0 {
            clear_failed_start();
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, 0, 0, 0, 0);
        let mut own = match collection::start() {
            Ok(v) => v,
            Err(_) => {
                clear_failed_start();
                CoUninitialize();
                return;
            }
        };
        let desktop = crate::desktop::hwnd();
        if desktop != 0 {
            own.set_window(desktop, None, true);
        }
        if let Some(slot) = CHANNEL.get() {
            if let Ok(mut slot) = slot.lock() {
                if let Some((_, tid)) = slot.as_mut() {
                    *tid = GetCurrentThreadId();
                }
            }
        }
        let mut running = true;
        for req in rx.try_iter() {
            match req {
                Request::Window(hwnd, folder) => own.set_window(hwnd, folder, false),
                Request::Desktop(hwnd) => own.set_window(hwnd, None, true),
                Request::Stop => {
                    running = false;
                    break;
                }
            }
        }
        while running && GetMessageW(&mut msg, 0, 0, 0) > 0 {
            if msg.message == WAKE {
                while let Ok(req) = rx.try_recv() {
                    match req {
                        Request::Window(hwnd, folder) => own.set_window(hwnd, folder, false),
                        Request::Desktop(hwnd) => own.set_window(hwnd, None, true),
                        Request::Stop => {
                            running = false;
                            break;
                        }
                    }
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        drop(own);
        CoUninitialize();
    }
}
fn clear_failed_start() {
    if let Some(slot) = CHANNEL.get() {
        if let Ok(mut slot) = slot.lock() {
            if slot.as_ref().is_some_and(|(_, tid)| *tid == 0) {
                *slot = None;
            }
        }
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn show_folder_com_client_in_process() {
    collection::test_client();
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

mod collection {
    use super::folders;
    // Per-user ShellWindows collection.
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    type Hr = i32;
    type Hkey = isize;
    const HKCU: Hkey = 0x8000_0001u32 as i32 as isize;
    const S_OK: Hr = 0;
    const S_FALSE: Hr = 1;
    const E_POINTER: Hr = 0x80004003u32 as i32;
    const E_NOINTERFACE: Hr = 0x80004002u32 as i32;
    const E_INVALIDARG: Hr = 0x80070057u32 as i32;
    const E_NOTIMPL: Hr = 0x80004001u32 as i32;
    const E_PENDING: Hr = 0x8000000au32 as i32;
    const CLASS_E_NOAGGREGATION: Hr = 0x80040110u32 as i32;
    const REG_PATH: &str = r"Software\Classes\CLSID\{9BA05972-F6A8-11CF-A442-00A0C90A8F39}";
    const MARK: &str = "RustyExplorerShowFolder";

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const CLSID: Guid = Guid(0x9ba05972, 0xf6a8, 0x11cf, [0xa4, 0x42, 0, 0xa0, 0xc9, 0x0a, 0x8f, 0x39]);
    const UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const DISPATCH: Guid = Guid(0x20400, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const WINDOWS: Guid = Guid(0x85cb6900, 0x4d95, 0x11cf, [0x96, 0x0c, 0, 0x80, 0xc7, 0xf4, 0xee, 0x85]);
    const FACTORY: Guid = Guid(1, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const CPC: Guid = Guid(0xb196b284, 0xbab4, 0x101a, [0xb6, 0x9c, 0, 0xaa, 0, 0x34, 0x1d, 0x07]);
    const CP: Guid = Guid(0xb196b286, 0xbab4, 0x101a, [0xb6, 0x9c, 0, 0xaa, 0, 0x34, 0x1d, 0x07]);
    const EVENTS: Guid = Guid(0xfe4106e0, 0x399a, 0x11d0, [0xa4, 0x8c, 0, 0xa0, 0xc9, 0x0a, 0x8f, 0x39]);
    const ENUM_VARIANT: Guid = Guid(0x20404, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Variant {
        vt: u16,
        reserved: [u16; 3],
        data: [u64; 2],
    }
    #[repr(C)]
    struct DispParams {
        args: *mut Variant,
        named: *mut i32,
        count: u32,
        named_count: u32,
    }
    #[repr(C)]
    struct UnknownVt {
        qi: unsafe extern "system" fn(*mut Face, *const Guid, *mut *mut c_void) -> Hr,
        add: unsafe extern "system" fn(*mut Face) -> u32,
        release: unsafe extern "system" fn(*mut Face) -> u32,
    }
    #[repr(C)]
    struct DispatchVt {
        base: UnknownVt,
        count: unsafe extern "system" fn(*mut Face, *mut u32) -> Hr,
        info: unsafe extern "system" fn(*mut Face, u32, u32, *mut *mut c_void) -> Hr,
        ids: unsafe extern "system" fn(*mut Face, *const Guid, *const *const u16, u32, u32, *mut i32) -> Hr,
        invoke:
            unsafe extern "system" fn(*mut Face, i32, *const Guid, u32, u16, *mut DispParams, *mut Variant, *mut c_void, *mut u32) -> Hr,
    }
    #[repr(C)]
    struct WindowsVt {
        dispatch: DispatchVt,
        count: unsafe extern "system" fn(*mut Face, *mut i32) -> Hr,
        item: unsafe extern "system" fn(*mut Face, Variant, *mut *mut c_void) -> Hr,
        enum_: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> Hr,
        register: unsafe extern "system" fn(*mut Face, *mut c_void, i32, i32, *mut i32) -> Hr,
        pending: unsafe extern "system" fn(*mut Face, i32, *mut Variant, *mut Variant, i32, *mut i32) -> Hr,
        revoke: unsafe extern "system" fn(*mut Face, i32) -> Hr,
        navigate: unsafe extern "system" fn(*mut Face, i32, *mut Variant) -> Hr,
        activated: unsafe extern "system" fn(*mut Face, i32, i16) -> Hr,
        find: unsafe extern "system" fn(*mut Face, *mut Variant, *mut Variant, i32, *mut i32, i32, *mut *mut c_void) -> Hr,
        created: unsafe extern "system" fn(*mut Face, i32, *mut c_void) -> Hr,
        attach: unsafe extern "system" fn(*mut Face, i16) -> Hr,
    }
    #[repr(C)]
    struct FactoryVt {
        base: UnknownVt,
        create: unsafe extern "system" fn(*mut Face, *mut c_void, *const Guid, *mut *mut c_void) -> Hr,
        lock: unsafe extern "system" fn(*mut Face, i32) -> Hr,
    }
    #[repr(C)]
    struct ContainerVt {
        base: UnknownVt,
        enumerate: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> Hr,
        find: unsafe extern "system" fn(*mut Face, *const Guid, *mut *mut c_void) -> Hr,
    }
    #[repr(C)]
    struct PointVt {
        base: UnknownVt,
        iid: unsafe extern "system" fn(*mut Face, *mut Guid) -> Hr,
        container: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> Hr,
        advise: unsafe extern "system" fn(*mut Face, *mut c_void, *mut u32) -> Hr,
        unadvise: unsafe extern "system" fn(*mut Face, u32) -> Hr,
        enumerate: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> Hr,
    }
    #[repr(C)]
    struct EnumVt {
        base: UnknownVt,
        next: unsafe extern "system" fn(*mut EnumObject, u32, *mut Variant, *mut u32) -> Hr,
        skip: unsafe extern "system" fn(*mut EnumObject, u32) -> Hr,
        reset: unsafe extern "system" fn(*mut EnumObject) -> Hr,
        clone: unsafe extern "system" fn(*mut EnumObject, *mut *mut c_void) -> Hr,
    }
    #[repr(C)]
    struct EnumObject {
        vt: *const EnumVt,
        refs: AtomicU32,
        items: Vec<usize>,
        at: usize,
    }
    #[repr(C)]
    struct Face {
        vt: *const c_void,
        server: *mut Server,
    }
    struct Entry {
        cookie: i32,
        hwnd: i32,
        class: i32,
        dispatch: usize,
        pidl: Vec<u8>,
        pending: bool,
        active: bool,
    }
    struct Sink {
        cookie: u32,
        dispatch: usize,
    }
    struct State {
        entries: Vec<Entry>,
        sinks: Vec<Sink>,
        next: i32,
        sink_next: u32,
    }
    struct Server {
        windows: Face,
        factory: Face,
        container: Face,
        point: Face,
        refs: AtomicU32,
        state: Mutex<State>,
    }

    #[link(name = "ole32", kind = "raw-dylib")]
    extern "system" {
        fn CoRegisterClassObject(clsid: *const Guid, factory: *mut c_void, context: u32, flags: u32, cookie: *mut u32) -> Hr;
        fn CoRevokeClassObject(cookie: u32) -> Hr;
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> Hr;
        fn CoUninitialize();
        fn CoMarshalInterThreadInterfaceInStream(iid: *const Guid, object: *mut c_void, stream: *mut *mut c_void) -> Hr;
        fn CoGetInterfaceAndReleaseStream(stream: *mut c_void, iid: *const Guid, object: *mut *mut c_void) -> Hr;
        fn CoReleaseMarshalData(stream: *mut c_void) -> Hr;
    }
    #[link(name = "kernel32", kind = "raw-dylib")]
    extern "system" {
        fn CreateMutexW(security: *const c_void, initial: i32, name: *const u16) -> isize;
        fn OpenThread(access: u32, inherit: i32, thread: u32) -> isize;
        fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
        fn GetLastError() -> u32;
        fn CloseHandle(handle: isize) -> i32;
    }
    #[link(name = "advapi32", kind = "raw-dylib")]
    extern "system" {
        fn RegOpenKeyExW(root: Hkey, path: *const u16, options: u32, access: u32, out: *mut Hkey) -> i32;
        fn RegCreateKeyExW(
            root: Hkey,
            path: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            access: u32,
            security: *mut c_void,
            out: *mut Hkey,
            disposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(key: Hkey, name: *const u16, reserved: u32, kind: u32, data: *const u8, size: u32) -> i32;
        fn RegQueryValueExW(key: Hkey, name: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, size: *mut u32) -> i32;
        fn RegDeleteTreeW(key: Hkey, sub: *const u16) -> i32;
        fn RegCloseKey(key: Hkey) -> i32;
    }
    #[link(name = "user32", kind = "raw-dylib")]
    extern "system" {
        fn IsWindow(hwnd: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, process: *mut u32) -> u32;
        fn GetForegroundWindow() -> isize;
        fn GetActiveWindow() -> isize;
    }
    #[link(name = "oleaut32", kind = "raw-dylib")]
    extern "system" {
        fn SafeArrayGetDim(array: *mut c_void) -> u32;
        fn SafeArrayCreateVector(kind: u16, lower: i32, count: u32) -> *mut c_void;
        fn SafeArrayGetLBound(array: *mut c_void, dim: u32, bound: *mut i32) -> Hr;
        fn SafeArrayGetUBound(array: *mut c_void, dim: u32, bound: *mut i32) -> Hr;
        fn SafeArrayAccessData(array: *mut c_void, out: *mut *mut c_void) -> Hr;
        fn SafeArrayUnaccessData(array: *mut c_void) -> Hr;
        fn SysStringLen(value: *const u16) -> u32;
        fn VariantClear(value: *mut c_void) -> Hr;
    }
    #[link(name = "shell32", kind = "raw-dylib")]
    extern "system" {
        fn ILCreateFromPathW(path: *const u16) -> *mut c_void;
        fn SHParseDisplayName(name: *const u16, bind: *mut c_void, pidl: *mut *mut c_void, attrs: u32, found: *mut u32) -> Hr;
        fn ILGetSize(pidl: *const c_void) -> u32;
        fn ILIsEqual(a: *const c_void, b: *const c_void) -> i32;
        fn ILFree(pidl: *mut c_void);
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    unsafe fn vt_unknown(ptr: usize) -> &'static UnknownVt {
        &**(ptr as *const *const UnknownVt)
    }
    unsafe fn add_ptr(ptr: usize) {
        if ptr != 0 {
            (vt_unknown(ptr).add)(ptr as *mut Face);
        }
    }
    unsafe fn release_ptr(ptr: usize) {
        if ptr != 0 {
            (vt_unknown(ptr).release)(ptr as *mut Face);
        }
    }
    unsafe fn owner(face: *mut Face) -> *mut Server {
        (*face).server
    }
    unsafe extern "system" fn query(face: *mut Face, iid: *const Guid, out: *mut *mut c_void) -> Hr {
        if iid.is_null() || out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        let s = owner(face);
        let target = if *iid == UNKNOWN {
            &mut (*s).windows
        } else if *iid == DISPATCH || *iid == WINDOWS {
            &mut (*s).windows
        } else if *iid == FACTORY {
            &mut (*s).factory
        } else if *iid == CPC {
            &mut (*s).container
        } else if *iid == CP {
            &mut (*s).point
        } else {
            return E_NOINTERFACE;
        };
        *out = target as *mut Face as *mut c_void;
        add(target);
        S_OK
    }
    unsafe extern "system" fn add(face: *mut Face) -> u32 {
        (*owner(face)).refs.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn release(face: *mut Face) -> u32 {
        let s = owner(face);
        let left = (*s).refs.fetch_sub(1, Ordering::Release) - 1;
        if left == 0 {
            std::sync::atomic::fence(Ordering::Acquire);
            let server = Box::from_raw(s);
            let (entries, sinks) = match server.state.lock() {
                Ok(mut state) => (std::mem::take(&mut state.entries), std::mem::take(&mut state.sinks)),
                Err(_) => (Vec::new(), Vec::new()),
            };
            for entry in entries {
                release_ptr(entry.dispatch);
            }
            for sink in sinks {
                release_ptr(sink.dispatch);
            }
        }
        left
    }
    unsafe extern "system" fn no_count(_: *mut Face, out: *mut u32) -> Hr {
        if out.is_null() {
            E_POINTER
        } else {
            *out = 0;
            S_OK
        }
    }
    unsafe extern "system" fn no_info(_: *mut Face, _: u32, _: u32, out: *mut *mut c_void) -> Hr {
        if !out.is_null() {
            *out = null_mut();
        }
        E_NOTIMPL
    }
    fn known_name(name: &[u16]) -> Option<i32> {
        let text = String::from_utf16_lossy(name);
        if text.eq_ignore_ascii_case("_NewEnum") {
            return Some(-4);
        }
        if text.eq_ignore_ascii_case("Item") {
            return Some(0);
        }
        if text.eq_ignore_ascii_case("index") {
            return Some(0);
        }
        [
            "Count",
            "Register",
            "RegisterPending",
            "Revoke",
            "OnNavigate",
            "OnActivated",
            "FindWindowSW",
            "OnCreated",
            "ProcessAttachDetach",
        ]
        .iter()
        .position(|s| s.eq_ignore_ascii_case(&text))
        .map(|i| i as i32 + 1)
    }
    unsafe extern "system" fn ids(_: *mut Face, _: *const Guid, names: *const *const u16, count: u32, _: u32, out: *mut i32) -> Hr {
        if names.is_null() || out.is_null() {
            return E_POINTER;
        }
        for i in 0..count as usize {
            let name = *names.add(i);
            if name.is_null() {
                return E_POINTER;
            }
            let mut len = 0usize;
            while len < 64 && *name.add(len) != 0 {
                len += 1;
            }
            let Some(id) = known_name(std::slice::from_raw_parts(name, len)) else {
                return 0x80020006u32 as i32;
            };
            *out.add(i) = id;
        }
        S_OK
    }
    unsafe extern "system" fn invoke(
        face: *mut Face,
        id: i32,
        _: *const Guid,
        _: u32,
        _: u16,
        params: *mut DispParams,
        result: *mut Variant,
        _: *mut c_void,
        _: *mut u32,
    ) -> Hr {
        if params.is_null() {
            return E_POINTER;
        }
        let p = &*params;
        if id == 1 && p.count == 0 && !result.is_null() {
            let mut count = 0;
            let hr = get_count(face, &mut count);
            if hr >= 0 {
                *result = Variant {
                    vt: 3,
                    data: [count as u32 as u64, 0],
                    ..Variant::default()
                };
            }
            return hr;
        }
        if id == 0 && p.count <= 1 && !result.is_null() {
            let index = if p.count == 0 {
                Variant::default()
            } else {
                if p.args.is_null() {
                    return E_POINTER;
                }
                *p.args
            };
            let mut dispatch = null_mut();
            let hr = item(face, index, &mut dispatch);
            if hr >= 0 {
                *result = Variant {
                    vt: 9,
                    data: [dispatch as u64, 0],
                    ..Variant::default()
                };
            }
            return hr;
        }
        if id == -4 && p.count == 0 && !result.is_null() {
            let mut value = null_mut();
            let hr = new_enum(face, &mut value);
            if hr >= 0 {
                *result = Variant {
                    vt: 13,
                    data: [value as u64, 0],
                    ..Variant::default()
                };
            }
            return hr;
        }
        0x80020003u32 as i32
    }
    unsafe fn variant_pidl(value: *const Variant) -> Result<Option<Vec<u8>>, Hr> {
        if value.is_null() {
            return Ok(None);
        }
        let v = &*value;
        if v.vt == 0 || v.vt == 10 {
            return Ok(None);
        }
        if v.vt == 8 {
            let string = v.data[0] as *const u16;
            if string.is_null() || SysStringLen(string) == 0 {
                return Err(E_INVALIDARG);
            }
            let mut pidl = ILCreateFromPathW(string);
            if pidl.is_null() {
                let _ = SHParseDisplayName(string, null_mut(), &mut pidl, 0, null_mut());
            }
            if pidl.is_null() {
                return Err(E_INVALIDARG);
            }
            let size = ILGetSize(pidl);
            let result = if (2..=65536).contains(&size) {
                Ok(Some(std::slice::from_raw_parts(pidl.cast::<u8>(), size as usize).to_vec()))
            } else {
                Err(E_INVALIDARG)
            };
            ILFree(pidl);
            return result;
        }
        if v.vt != 0x2011 {
            return Err(E_INVALIDARG);
        }
        let array = v.data[0] as *mut c_void;
        if array.is_null() || SafeArrayGetDim(array) != 1 {
            return Err(E_INVALIDARG);
        }
        let mut lo = 0;
        let mut hi = 0;
        if SafeArrayGetLBound(array, 1, &mut lo) < 0 || SafeArrayGetUBound(array, 1, &mut hi) < 0 {
            return Err(E_INVALIDARG);
        }
        let size = i64::from(hi) - i64::from(lo) + 1;
        if !(2..=65536).contains(&size) {
            return Err(E_INVALIDARG);
        }
        let mut ptr = null_mut();
        if SafeArrayAccessData(array, &mut ptr) < 0 || ptr.is_null() {
            return Err(E_INVALIDARG);
        }
        let data = std::slice::from_raw_parts(ptr.cast::<u8>(), size as usize).to_vec();
        SafeArrayUnaccessData(array);
        let mut offset = 0usize;
        loop {
            if offset + 2 > data.len() {
                return Err(E_INVALIDARG);
            }
            let next = u16::from_le_bytes([data[offset], data[offset + 1]]) as usize;
            if next == 0 {
                if offset + 2 != data.len() {
                    return Err(E_INVALIDARG);
                }
                break;
            }
            if next < 2 || offset + next > data.len() {
                return Err(E_INVALIDARG);
            }
            offset += next;
        }
        Ok(Some(data))
    }
    fn pidl_equal(a: &[u8], b: &[u8]) -> bool {
        a.len() >= 2 && b.len() >= 2 && unsafe { ILIsEqual(a.as_ptr().cast(), b.as_ptr().cast()) != 0 }
    }
    unsafe fn fire(s: *mut Server, id: i32, cookie: i32) {
        let sinks = match (*s).state.lock() {
            Ok(state) => state.sinks.iter().map(|x| x.dispatch).collect::<Vec<_>>(),
            Err(_) => return,
        };
        for sink in &sinks {
            add_ptr(*sink);
        }
        for sink in sinks {
            let mut stream = null_mut();
            let hr = CoMarshalInterThreadInterfaceInStream(&DISPATCH, sink as *mut c_void, &mut stream);
            release_ptr(sink);
            if hr < 0 || stream.is_null() {
                continue;
            }
            let stream_address = stream as usize;
            if std::thread::Builder::new()
                .name("show-folder-event".into())
                .spawn(move || unsafe {
                    if CoInitializeEx(null_mut(), 0) < 0 {
                        return;
                    }
                    let mut dispatch = null_mut();
                    if CoGetInterfaceAndReleaseStream(stream_address as *mut c_void, &DISPATCH, &mut dispatch) >= 0 && !dispatch.is_null() {
                        let mut arg = Variant {
                            vt: 3,
                            data: [cookie as u32 as u64, 0],
                            ..Variant::default()
                        };
                        let mut params = DispParams {
                            args: &mut arg,
                            named: null_mut(),
                            count: 1,
                            named_count: 0,
                        };
                        let v = &**(dispatch as *const *const DispatchVt);
                        ((*v).invoke)(dispatch.cast(), id, &UNKNOWN, 0, 1, &mut params, null_mut(), null_mut(), null_mut());
                        release_ptr(dispatch as usize);
                    }
                    CoUninitialize();
                })
                .is_err()
            {
                CoReleaseMarshalData(stream);
                release_ptr(stream as usize);
            }
        }
    }
    unsafe fn prune(s: *mut Server) {
        let mut dead = Vec::new();
        if let Ok(mut state) = (*s).state.lock() {
            let mut i = 0;
            while i < state.entries.len() {
                let ended = if state.entries[i].pending {
                    let thread = OpenThread(0x0010_0000, 0, state.entries[i].hwnd as u32);
                    if thread == 0 {
                        GetLastError() == 87
                    } else {
                        let ended = WaitForSingleObject(thread, 0) == 0;
                        CloseHandle(thread);
                        ended
                    }
                } else {
                    IsWindow(state.entries[i].hwnd as u32 as isize) == 0
                };
                if ended {
                    dead.push(state.entries.remove(i));
                } else {
                    i += 1;
                }
            }
        }
        for entry in dead {
            release_ptr(entry.dispatch);
            fire(s, 201, entry.cookie);
        }
    }
    unsafe extern "system" fn get_count(face: *mut Face, out: *mut i32) -> Hr {
        if out.is_null() {
            return E_POINTER;
        }
        prune(owner(face));
        let Ok(state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        *out = state
            .entries
            .iter()
            .filter(|e| !e.pending && IsWindow(e.hwnd as u32 as isize) != 0)
            .count() as i32;
        S_OK
    }
    unsafe extern "system" fn item(face: *mut Face, index: Variant, out: *mut *mut c_void) -> Hr {
        if out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        let active_request = index.vt == 0 || index.vt == 10;
        let ordinal = match index.vt {
            2 => i16::from_ne_bytes((index.data[0] as u16).to_ne_bytes()) as i32,
            3 | 19 => index.data[0] as u32 as i32,
            0 | 10 => -1,
            _ => return E_INVALIDARG,
        };
        prune(owner(face));
        let dispatch = {
            let Ok(state) = (*owner(face)).state.lock() else {
                return E_INVALIDARG;
            };
            let active = if active_request {
                let hwnd = GetActiveWindow();
                if hwnd != 0 {
                    hwnd
                } else {
                    GetForegroundWindow()
                }
            } else {
                0
            };
            let mut entries = state.entries.iter().filter(|e| !e.pending && IsWindow(e.hwnd as u32 as isize) != 0);
            let found = if active_request {
                entries.find(|e| e.hwnd as u32 as isize == active)
            } else if ordinal >= 0 {
                entries.nth(ordinal as usize)
            } else {
                None
            };
            let Some(e) = found else {
                return S_FALSE;
            };
            e.dispatch
        };
        add_ptr(dispatch);
        *out = dispatch as *mut c_void;
        S_OK
    }
    unsafe extern "system" fn enum_qi(object: *mut Face, iid: *const Guid, out: *mut *mut c_void) -> Hr {
        if iid.is_null() || out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        if *iid != UNKNOWN && *iid != ENUM_VARIANT {
            return E_NOINTERFACE;
        }
        enum_add(object);
        *out = object.cast();
        S_OK
    }
    unsafe extern "system" fn enum_add(object: *mut Face) -> u32 {
        (*(object as *mut EnumObject)).refs.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn enum_release(object: *mut Face) -> u32 {
        let e = object as *mut EnumObject;
        let enum_object = &*e;
        let left = enum_object.refs.fetch_sub(1, Ordering::Release) - 1;
        if left == 0 {
            std::sync::atomic::fence(Ordering::Acquire);
            for item in &enum_object.items {
                release_ptr(*item);
            }
            drop(Box::from_raw(e));
        }
        left
    }
    unsafe extern "system" fn enum_next(e: *mut EnumObject, count: u32, out: *mut Variant, fetched: *mut u32) -> Hr {
        if out.is_null() || (count != 1 && fetched.is_null()) {
            return E_POINTER;
        }
        if !fetched.is_null() {
            *fetched = 0;
        }
        let object = &mut *e;
        let mut done = 0;
        while done < count && object.at < object.items.len() {
            let ptr = object.items[object.at];
            add_ptr(ptr);
            *out.add(done as usize) = Variant {
                vt: 9,
                data: [ptr as u64, 0],
                ..Variant::default()
            };
            object.at += 1;
            done += 1;
        }
        if !fetched.is_null() {
            *fetched = done;
        }
        if done == count {
            S_OK
        } else {
            S_FALSE
        }
    }
    unsafe extern "system" fn enum_skip(e: *mut EnumObject, count: u32) -> Hr {
        let object = &mut *e;
        let available = object.items.len() - object.at;
        object.at = object.at.saturating_add(count as usize).min(object.items.len());
        if count as usize <= available {
            S_OK
        } else {
            S_FALSE
        }
    }
    unsafe extern "system" fn enum_reset(e: *mut EnumObject) -> Hr {
        (*e).at = 0;
        S_OK
    }
    unsafe extern "system" fn enum_clone(e: *mut EnumObject, out: *mut *mut c_void) -> Hr {
        if out.is_null() {
            return E_POINTER;
        }
        let source = &*e;
        let items = source.items.clone();
        for item in &items {
            add_ptr(*item);
        }
        *out = Box::into_raw(Box::new(EnumObject {
            vt: &ENUM_VT,
            refs: AtomicU32::new(1),
            items,
            at: source.at,
        }))
        .cast();
        S_OK
    }
    unsafe extern "system" fn new_enum(face: *mut Face, out: *mut *mut c_void) -> Hr {
        if out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        prune(owner(face));
        let Ok(state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        let items: Vec<usize> = state.entries.iter().filter(|e| !e.pending).map(|e| e.dispatch).collect();
        drop(state);
        for item in &items {
            add_ptr(*item);
        }
        *out = Box::into_raw(Box::new(EnumObject {
            vt: &ENUM_VT,
            refs: AtomicU32::new(1),
            items,
            at: 0,
        }))
        .cast();
        S_OK
    }
    unsafe extern "system" fn register(face: *mut Face, dispatch: *mut c_void, hwnd: i32, class: i32, out: *mut i32) -> Hr {
        if out.is_null() || dispatch.is_null() || hwnd == 0 {
            return E_POINTER;
        }
        *out = 0;
        prune(owner(face));
        add_ptr(dispatch as usize);
        let s = owner(face);
        let Ok(mut state) = (*s).state.lock() else {
            release_ptr(dispatch as usize);
            return E_INVALIDARG;
        };
        let thread = GetWindowThreadProcessId(hwnd as u32 as isize, null_mut());
        if thread != 0 {
            if let Some(entry) = state
                .entries
                .iter_mut()
                .find(|e| e.pending && e.hwnd as u32 == thread && e.class == class)
            {
                entry.dispatch = dispatch as usize;
                entry.hwnd = hwnd;
                entry.pending = false;
                *out = entry.cookie;
                let cookie = entry.cookie;
                drop(state);
                fire(s, 200, cookie);
                return S_OK;
            }
        }
        state.next = state.next.wrapping_add(1).max(1);
        let cookie = state.next;
        state.entries.push(Entry {
            cookie,
            hwnd,
            class,
            dispatch: dispatch as usize,
            pidl: Vec::new(),
            pending: false,
            active: false,
        });
        *out = cookie;
        drop(state);
        fire(s, 200, cookie);
        S_OK
    }
    unsafe extern "system" fn pending(
        face: *mut Face,
        thread: i32,
        location: *mut Variant,
        _: *mut Variant,
        class: i32,
        out: *mut i32,
    ) -> Hr {
        if out.is_null() {
            return E_POINTER;
        }
        *out = 0;
        let pidl = match variant_pidl(location) {
            Ok(Some(p)) => p,
            Ok(None) => return E_INVALIDARG,
            Err(hr) => return hr,
        };
        let Ok(mut state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        state.next = state.next.wrapping_add(1).max(1);
        let cookie = state.next;
        state.entries.push(Entry {
            cookie,
            hwnd: thread,
            class,
            dispatch: 0,
            pidl,
            pending: true,
            active: false,
        });
        *out = cookie;
        S_OK
    }
    unsafe extern "system" fn revoke(face: *mut Face, cookie: i32) -> Hr {
        let s = owner(face);
        let Ok(mut state) = (*s).state.lock() else {
            return E_INVALIDARG;
        };
        let Some(index) = state.entries.iter().position(|e| e.cookie == cookie) else {
            return S_FALSE;
        };
        let entry = state.entries.remove(index);
        drop(state);
        release_ptr(entry.dispatch);
        fire(s, 201, cookie);
        S_OK
    }
    unsafe extern "system" fn navigate(face: *mut Face, cookie: i32, location: *mut Variant) -> Hr {
        let pidl = match variant_pidl(location) {
            Ok(Some(p)) => p,
            Ok(None) => return E_INVALIDARG,
            Err(hr) => return hr,
        };
        let Ok(mut state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        let Some(entry) = state.entries.iter_mut().find(|e| e.cookie == cookie) else {
            return E_INVALIDARG;
        };
        entry.pidl = pidl;
        S_OK
    }
    unsafe extern "system" fn activated(face: *mut Face, cookie: i32, active: i16) -> Hr {
        let Ok(mut state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        let Some(entry) = state.entries.iter_mut().find(|e| e.cookie == cookie) else {
            return E_INVALIDARG;
        };
        entry.active = active != 0;
        S_OK
    }
    unsafe extern "system" fn find(
        face: *mut Face,
        location: *mut Variant,
        _: *mut Variant,
        class: i32,
        hwnd: *mut i32,
        flags: i32,
        out: *mut *mut c_void,
    ) -> Hr {
        if !hwnd.is_null() {
            *hwnd = 0;
        }
        if !out.is_null() {
            *out = null_mut();
        }
        if flags & 1 != 0 && out.is_null() {
            return E_POINTER;
        }
        let requested_class = if !location.is_null() && (*location).vt == 19 {
            (*location).data[0] as u32 as i32
        } else {
            class
        };
        // (the desktop is asked for as the number of its folder, a VT_I4)
        let pidl = if !location.is_null() && matches!((*location).vt, 3 | 19) {
            None
        } else {
            match variant_pidl(location) {
                Ok(p) => p,
                Err(hr) => return hr,
            }
        };
        prune(owner(face));
        let Ok(state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        let match_entry = state.entries.iter().find_map(|e| {
            if (requested_class != -1 && e.class != requested_class) || pidl.as_ref().is_some_and(|p| !pidl_equal(p, &e.pidl)) {
                return None;
            }
            if e.pending {
                return (flags & 2 != 0).then_some((true, 0, 0));
            }
            (IsWindow(e.hwnd as u32 as isize) != 0).then_some((false, e.hwnd, e.dispatch))
        });
        drop(state);
        let Some((pending, window, dispatch)) = match_entry else {
            return S_FALSE;
        };
        if pending {
            return E_PENDING;
        }
        if !hwnd.is_null() {
            *hwnd = window;
        }
        if !out.is_null() {
            add_ptr(dispatch);
            *out = dispatch as *mut c_void;
        }
        S_OK
    }
    unsafe extern "system" fn created(face: *mut Face, cookie: i32, _: *mut c_void) -> Hr {
        let Ok(state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        if state.entries.iter().any(|e| e.cookie == cookie) {
            S_OK
        } else {
            E_INVALIDARG
        }
    }
    unsafe extern "system" fn attach(_: *mut Face, _: i16) -> Hr {
        S_OK
    }
    unsafe extern "system" fn create(face: *mut Face, outer: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr {
        if !outer.is_null() {
            return CLASS_E_NOAGGREGATION;
        }
        query(face, iid, out)
    }
    unsafe extern "system" fn lock(_: *mut Face, _: i32) -> Hr {
        S_OK
    }
    unsafe extern "system" fn enum_points(_: *mut Face, out: *mut *mut c_void) -> Hr {
        if !out.is_null() {
            *out = null_mut();
        }
        E_NOTIMPL
    }
    unsafe extern "system" fn find_point(face: *mut Face, iid: *const Guid, out: *mut *mut c_void) -> Hr {
        if iid.is_null() || out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        if *iid != EVENTS {
            return 0x80040200u32 as i32;
        }
        let point = &mut (*owner(face)).point;
        add(point);
        *out = point as *mut Face as *mut c_void;
        S_OK
    }
    unsafe extern "system" fn point_iid(_: *mut Face, out: *mut Guid) -> Hr {
        if out.is_null() {
            E_POINTER
        } else {
            *out = EVENTS;
            S_OK
        }
    }
    unsafe extern "system" fn point_container(face: *mut Face, out: *mut *mut c_void) -> Hr {
        if out.is_null() {
            return E_POINTER;
        }
        let target = &mut (*owner(face)).container;
        add(target);
        *out = target as *mut Face as *mut c_void;
        S_OK
    }
    unsafe extern "system" fn advise(face: *mut Face, sink: *mut c_void, out: *mut u32) -> Hr {
        if sink.is_null() || out.is_null() {
            return E_POINTER;
        }
        *out = 0;
        let vt = vt_unknown(sink as usize);
        let mut disp = null_mut();
        let hr = ((*vt).qi)(sink.cast(), &DISPATCH, &mut disp);
        if hr < 0 {
            return hr;
        }
        let Ok(mut state) = (*owner(face)).state.lock() else {
            release_ptr(disp as usize);
            return E_INVALIDARG;
        };
        state.sink_next = state.sink_next.wrapping_add(1).max(1);
        let cookie = state.sink_next;
        state.sinks.push(Sink {
            cookie,
            dispatch: disp as usize,
        });
        *out = cookie;
        S_OK
    }
    unsafe extern "system" fn unadvise(face: *mut Face, cookie: u32) -> Hr {
        let Ok(mut state) = (*owner(face)).state.lock() else {
            return E_INVALIDARG;
        };
        let Some(index) = state.sinks.iter().position(|s| s.cookie == cookie) else {
            return 0x80040200u32 as i32;
        };
        let sink = state.sinks.remove(index);
        drop(state);
        release_ptr(sink.dispatch);
        S_OK
    }

    const fn unknown() -> UnknownVt {
        UnknownVt { qi: query, add, release }
    }
    const fn dispatch() -> DispatchVt {
        DispatchVt {
            base: unknown(),
            count: no_count,
            info: no_info,
            ids,
            invoke,
        }
    }
    static WINDOWS_VT: WindowsVt = WindowsVt {
        dispatch: dispatch(),
        count: get_count,
        item,
        enum_: new_enum,
        register,
        pending,
        revoke,
        navigate,
        activated,
        find,
        created,
        attach,
    };
    static FACTORY_VT: FactoryVt = FactoryVt {
        base: unknown(),
        create,
        lock,
    };
    static CONTAINER_VT: ContainerVt = ContainerVt {
        base: unknown(),
        enumerate: enum_points,
        find: find_point,
    };
    static POINT_VT: PointVt = PointVt {
        base: unknown(),
        iid: point_iid,
        container: point_container,
        advise,
        unadvise,
        enumerate: enum_points,
    };
    static ENUM_VT: EnumVt = EnumVt {
        base: UnknownVt {
            qi: enum_qi,
            add: enum_add,
            release: enum_release,
        },
        next: enum_next,
        skip: enum_skip,
        reset: enum_reset,
        clone: enum_clone,
    };

    fn marker() -> bool {
        let mut key = 0;
        if unsafe { RegOpenKeyExW(HKCU, wide(REG_PATH).as_ptr(), 0, 0x20019, &mut key) } != 0 {
            return false;
        }
        let mut data = [0u16; 64];
        let mut size = (data.len() * 2) as u32;
        let mut kind = 0;
        let code = unsafe { RegQueryValueExW(key, wide(MARK).as_ptr(), null_mut(), &mut kind, data.as_mut_ptr().cast(), &mut size) };
        unsafe {
            RegCloseKey(key);
        }
        code == 0 && kind == 1 && String::from_utf16_lossy(&data[..size as usize / 2]).trim_end_matches('\0') == "1"
    }
    pub fn remove_own_key() -> Result<(), String> {
        if !marker() {
            return Ok(());
        }
        let code = unsafe { RegDeleteTreeW(HKCU, wide(REG_PATH).as_ptr()) };
        if code == 0 || code == 2 {
            Ok(())
        } else {
            Err(format!("remove own class: {code}"))
        }
    }
    pub fn remove_orphaned_key() -> Result<bool, String> {
        let mutex = unsafe { CreateMutexW(null_mut(), 1, wide("Local\\RustyExplorerShowFolder").as_ptr()) };
        if mutex == 0 {
            return Err("folder collection mutex failed".into());
        }
        let active = unsafe { GetLastError() } == 183;
        let result = if active { Ok(false) } else { remove_own_key().map(|_| true) };
        unsafe {
            CloseHandle(mutex);
        }
        result
    }
    fn register_key() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut old = 0;
        if unsafe { RegOpenKeyExW(HKCU, wide(REG_PATH).as_ptr(), 0, 0x20019, &mut old) } == 0 {
            unsafe {
                RegCloseKey(old);
            }
            if !marker() {
                return Err("per-user ShellWindows class already belongs to another registration".into());
            }
            remove_own_key()?;
        }
        let mut key = 0;
        let code = unsafe {
            RegCreateKeyExW(
                HKCU,
                wide(REG_PATH).as_ptr(),
                0,
                null(),
                0,
                0x20006,
                null_mut(),
                &mut key,
                null_mut(),
            )
        };
        if code != 0 {
            return Err(format!("create per-user class: {code}"));
        }
        let value = wide("1");
        let mark = unsafe { RegSetValueExW(key, wide(MARK).as_ptr(), 0, 1, value.as_ptr().cast(), (value.len() * 2) as u32) };
        unsafe {
            RegCloseKey(key);
        }
        if mark != 0 {
            unsafe {
                RegDeleteTreeW(HKCU, wide(REG_PATH).as_ptr());
            }
            return Err(format!("mark per-user class: {mark}"));
        }
        let mut local = 0;
        let path = format!(r"{REG_PATH}\LocalServer32");
        let code = unsafe {
            RegCreateKeyExW(
                HKCU,
                wide(&path).as_ptr(),
                0,
                null(),
                0,
                0x20006,
                null_mut(),
                &mut local,
                null_mut(),
            )
        };
        if code != 0 {
            remove_own_key()?;
            return Err(format!("create LocalServer32: {code}"));
        }
        let command = wide(&format!("\"{}\" --show-folder-server -Embedding", exe.display()));
        let set = unsafe { RegSetValueExW(local, null(), 0, 1, command.as_ptr().cast(), (command.len() * 2) as u32) };
        unsafe {
            RegCloseKey(local);
        }
        if set != 0 {
            remove_own_key()?;
            return Err(format!("write LocalServer32: {set}"));
        }
        Ok(())
    }

    struct Live {
        hwnd: isize,
        cookie: i32,
        dispatch: *mut c_void,
    }
    pub struct Registration {
        server: *mut Server,
        cookie: u32,
        mutex: isize,
        live: Vec<Live>,
    }
    impl Registration {
        pub fn set_window(&mut self, hwnd: isize, folder: Option<String>, desktop: bool) {
            if let Some(i) = self.live.iter().position(|e| e.hwnd == hwnd) {
                let old = self.live.remove(i);
                unsafe {
                    revoke(&mut (*self.server).windows, old.cookie);
                    folders::release_web(old.dispatch);
                }
            }
            if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 || (!desktop && folder.is_none()) {
                return;
            }
            let Some((dispatch, pidl)) = folders::make(hwnd, folder.as_deref()) else {
                return;
            };
            let mut cookie = 0;
            let face = unsafe { &mut (*self.server).windows };
            let class = if desktop { 8 } else { 0 };
            let pending = unsafe {
                if let Ok(mut state) = (*self.server).state.lock() {
                    if let Some(entry) = state
                        .entries
                        .iter_mut()
                        .find(|e| e.pending && e.class == class && pidl_equal(&e.pidl, &pidl))
                    {
                        add_ptr(dispatch as usize);
                        entry.dispatch = dispatch as usize;
                        entry.hwnd = hwnd as u32 as i32;
                        entry.pending = false;
                        Some(entry.cookie)
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            let hr = if let Some(found) = pending {
                cookie = found;
                unsafe {
                    fire(self.server, 200, cookie);
                }
                S_OK
            } else {
                unsafe { register(face, dispatch, hwnd as u32 as i32, class, &mut cookie) }
            };
            if hr < 0 {
                unsafe {
                    folders::release_web(dispatch);
                }
                return;
            }
            if let Some(mut location) = pidl_variant(&pidl) {
                unsafe {
                    navigate(face, cookie, &mut location);
                    VariantClear((&mut location as *mut Variant).cast());
                }
            }
            self.live.push(Live { hwnd, cookie, dispatch });
        }
    }
    fn pidl_variant(pidl: &[u8]) -> Option<Variant> {
        unsafe {
            let array = SafeArrayCreateVector(17, 0, pidl.len() as u32);
            if array.is_null() {
                return None;
            }
            let mut value = Variant {
                vt: 0x2011,
                data: [array as u64, 0],
                ..Variant::default()
            };
            let mut bytes = null_mut();
            if SafeArrayAccessData(array, &mut bytes) < 0 || bytes.is_null() {
                VariantClear((&mut value as *mut Variant).cast());
                return None;
            }
            std::ptr::copy_nonoverlapping(pidl.as_ptr(), bytes.cast::<u8>(), pidl.len());
            SafeArrayUnaccessData(array);
            Some(value)
        }
    }
    impl Drop for Registration {
        fn drop(&mut self) {
            for entry in self.live.drain(..) {
                unsafe {
                    revoke(&mut (*self.server).windows, entry.cookie);
                    folders::release_web(entry.dispatch);
                }
            }
            unsafe {
                CoRevokeClassObject(self.cookie);
                release(&mut (*self.server).windows);
            }
            if let Err(error) = remove_own_key() {
                eprintln!("{error}");
            }
            unsafe {
                CloseHandle(self.mutex);
            }
        }
    }
    pub fn start() -> Result<Registration, String> {
        let mutex = unsafe { CreateMutexW(null_mut(), 1, wide("Local\\RustyExplorerShowFolder").as_ptr()) };
        if mutex == 0 {
            return Err("folder collection mutex failed".into());
        }
        if unsafe { GetLastError() } == 183 {
            unsafe {
                CloseHandle(mutex);
            }
            return Err("another own folder collection is active".into());
        }
        if let Err(error) = register_key() {
            unsafe {
                CloseHandle(mutex);
            }
            return Err(error);
        }
        let ptr = new_server();
        let mut cookie = 0;
        let hr = unsafe { CoRegisterClassObject(&CLSID, &mut (*ptr).factory as *mut Face as *mut c_void, 4, 1, &mut cookie) };
        if hr < 0 {
            unsafe {
                release(&mut (*ptr).windows);
            }
            let cleanup = remove_own_key();
            unsafe {
                CloseHandle(mutex);
            }
            cleanup?;
            return Err(format!("CoRegisterClassObject: {hr:#x}"));
        }
        Ok(Registration {
            server: ptr,
            cookie,
            mutex,
            live: Vec::new(),
        })
    }

    fn new_server() -> *mut Server {
        let mut server = Box::new(Server {
            windows: Face {
                vt: &WINDOWS_VT as *const _ as *const c_void,
                server: null_mut(),
            },
            factory: Face {
                vt: &FACTORY_VT as *const _ as *const c_void,
                server: null_mut(),
            },
            container: Face {
                vt: &CONTAINER_VT as *const _ as *const c_void,
                server: null_mut(),
            },
            point: Face {
                vt: &POINT_VT as *const _ as *const c_void,
                server: null_mut(),
            },
            refs: AtomicU32::new(1),
            state: Mutex::new(State {
                entries: Vec::new(),
                sinks: Vec::new(),
                next: 0,
                sink_next: 0,
            }),
        });
        let ptr: *mut Server = &mut *server;
        server.windows.server = ptr;
        server.factory.server = ptr;
        server.container.server = ptr;
        server.point.server = ptr;
        Box::into_raw(server)
    }

    #[cfg(test)]
    pub(super) fn test_client() {
        unsafe {
            let server = new_server();
            let factory = &mut (*server).factory;
            let mut object = null_mut();
            assert_eq!(create(factory, null_mut(), &WINDOWS, &mut object), S_OK);
            assert!(!object.is_null());
            let mut count = -1;
            assert_eq!(get_count(object.cast(), &mut count), S_OK);
            assert_eq!(count, 0);
            let mut missing = null_mut();
            let mut class = Variant {
                vt: 19,
                data: [8, 0],
                ..Variant::default()
            };
            assert_eq!(find(object.cast(), &mut class, null_mut(), 8, null_mut(), 1, &mut missing), S_FALSE);
            assert!(missing.is_null());
            release(object.cast());
            release(factory);
        }
    }
    #[cfg(test)]
    #[test]
    fn show_folder_com_names() {
        assert_eq!(known_name(&"FindWindowSW".encode_utf16().collect::<Vec<_>>()), Some(7));
        assert_eq!(known_name(&"not-a-member".encode_utf16().collect::<Vec<_>>()), None);
    }
}
mod folders {
    use super::{wide, Guid};
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_DISPATCH: Guid = Guid(0x20400, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_WEB_APP: Guid = Guid(0x2df05, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_PROVIDER: Guid = Guid(0x6d5140c1, 0x7436, 0x11ce, [0x80, 0x34, 0, 0xaa, 0, 0x60, 0x09, 0xfa]);
    const SID_BROWSER: Guid = Guid(0x4c96be40, 0x915c, 0x11cf, [0x99, 0xd3, 0, 0xaa, 0, 0x4a, 0xe8, 0x37]);
    const IID_BROWSER: Guid = Guid(0x214e2, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_VIEW: Guid = Guid(0x214e3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_FOLDER_VIEW: Guid = Guid(0xcde725b0, 0xccc9, 0x4519, [0x91, 0x7e, 0x32, 0x5d, 0x72, 0xfa, 0xb4, 0xce]);
    const IID_DUAL: Guid = Guid(0xe7a1af80, 0x4d96, 0x11cf, [0x96, 0x0c, 0, 0x80, 0xc7, 0xf4, 0xee, 0x85]);
    const IID_SHELL_DISPATCH2: Guid = Guid(0xa4c6892c, 0x3ba9, 0x11d2, [0x9d, 0xea, 0, 0xc0, 0x4f, 0xb1, 0x61, 0x62]);
    const E_NOINTERFACE: i32 = 0x80004002u32 as i32;
    const E_NOTIMPL: i32 = 0x80004001u32 as i32;
    const E_POINTER: i32 = 0x80004003u32 as i32;

    #[repr(C)]
    #[derive(Default)]
    struct Variant {
        vt: u16,
        reserved: [u16; 3],
        data: [u64; 2],
    }
    #[repr(C)]
    struct Face {
        vt: *const c_void,
        owner: *mut Server,
    }
    struct Server {
        web: Face,
        dual: Face,
        provider: Face,
        browser: Face,
        view: Face,
        shell: Face,
        refs: AtomicU32,
        hwnd: isize,
        pidl: Vec<u16>,
        handler: Arc<dyn FolderHandler>,
    }
    pub trait FolderHandler: Send + Sync {
        fn select_name(&self, name: &str, flags: u32) -> Result<(), String>;
        fn run_program(&self, file: &str, arguments: &str, directory: Option<&str>, verb: Option<&str>, show: i32) -> Result<(), String>;
    }
    #[repr(C)]
    struct Unknown {
        query: unsafe extern "system" fn(*mut Face, *const Guid, *mut *mut c_void) -> i32,
        add: unsafe extern "system" fn(*mut Face) -> u32,
        release: unsafe extern "system" fn(*mut Face) -> u32,
    }
    #[repr(C)]
    struct Dispatch {
        base: Unknown,
        count: unsafe extern "system" fn(*mut Face, *mut u32) -> i32,
        info: unsafe extern "system" fn(*mut Face, u32, u32, *mut *mut c_void) -> i32,
        ids: unsafe extern "system" fn(*mut Face, *const Guid, *const *const u16, u32, u32, *mut i32) -> i32,
        invoke: unsafe extern "system" fn(*mut Face, i32, *const Guid, u32, u16, *mut c_void, *mut Variant, *mut c_void, *mut u32) -> i32,
    }
    #[repr(C)]
    struct Web {
        dispatch: Dispatch,
        before_document: [unsafe extern "system" fn(*mut Face) -> i32; 11],
        document: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
        before_hwnd: [unsafe extern "system" fn(*mut Face) -> i32; 18],
        hwnd: unsafe extern "system" fn(*mut Face, *mut isize) -> i32,
    }
    #[repr(C)]
    struct Provider {
        base: Unknown,
        service: unsafe extern "system" fn(*mut Face, *const Guid, *const Guid, *mut *mut c_void) -> i32,
    }
    #[repr(C)]
    struct Browser {
        base: Unknown,
        before_active: [unsafe extern "system" fn(*mut Face) -> i32; 12],
        active: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
    }
    #[repr(C)]
    struct View {
        base: Unknown,
        before_select: [unsafe extern "system" fn(*mut Face) -> i32; 11],
        select: unsafe extern "system" fn(*mut Face, *const c_void, u32) -> i32,
        item: unsafe extern "system" fn(*mut Face, u32, *const Guid, *mut *mut c_void) -> i32,
    }
    #[repr(C)]
    struct Dual {
        dispatch: Dispatch,
        application: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
    }
    #[repr(C)]
    struct Shell {
        dispatch: Dispatch,
        before_execute: [unsafe extern "system" fn(*mut Face) -> i32; 24],
        execute: unsafe extern "system" fn(*mut Face, *mut u16, Variant, Variant, Variant, Variant) -> i32,
    }
    #[repr(C)]
    struct DispParams {
        args: *mut Variant,
        named: *mut i32,
        count: u32,
        named_count: u32,
    }
    #[link(name = "ole32", kind = "raw-dylib")]
    extern "system" {
        fn CoTaskMemFree(ptr: *mut c_void);
    }
    #[link(name = "shell32", kind = "raw-dylib")]
    extern "system" {
        fn SHParseDisplayName(name: *const u16, bind: *mut c_void, pidl: *mut *mut c_void, attrs_in: u32, attrs_out: *mut u32) -> i32;
        fn ILGetSize(pidl: *const c_void) -> u32;
        fn ILCombine(parent: *const c_void, child: *const c_void) -> *mut c_void;
        fn ILFree(pidl: *mut c_void);
        fn SHGetNameFromIDList(pidl: *const c_void, kind: u32, name: *mut *mut u16) -> i32;
    }
    #[link(name = "oleaut32", kind = "raw-dylib")]
    extern "system" {
        fn SysStringLen(value: *const u16) -> u32;
    }
    unsafe fn owner(face: *mut Face) -> *mut Server {
        (*face).owner
    }
    unsafe extern "system" fn query(face: *mut Face, iid: *const Guid, out: *mut *mut c_void) -> i32 {
        if iid.is_null() || out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        let s = owner(face);
        let result: *mut Face = if *iid == IID_UNKNOWN {
            &mut (*s).web
        } else if *iid == IID_WEB_APP {
            &mut (*s).web
        } else if *iid == IID_DISPATCH {
            if face == &mut (*s).dual || face == &mut (*s).shell {
                face
            } else {
                &mut (*s).web
            }
        } else if *iid == IID_PROVIDER {
            &mut (*s).provider
        } else if *iid == IID_BROWSER {
            &mut (*s).browser
        } else if *iid == IID_VIEW {
            &mut (*s).view
        } else if *iid == IID_DUAL {
            &mut (*s).dual
        } else if *iid == IID_SHELL_DISPATCH2 {
            &mut (*s).shell
        } else {
            return E_NOINTERFACE;
        };
        *out = result.cast();
        add(result);
        0
    }
    unsafe extern "system" fn add(face: *mut Face) -> u32 {
        (*owner(face)).refs.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn release(face: *mut Face) -> u32 {
        let s = owner(face);
        let left = (*s).refs.fetch_sub(1, Ordering::Release) - 1;
        if left == 0 {
            std::sync::atomic::fence(Ordering::Acquire);
            drop(Box::from_raw(s));
        }
        left
    }
    unsafe extern "system" fn count(_: *mut Face, out: *mut u32) -> i32 {
        if out.is_null() {
            E_POINTER
        } else {
            *out = 0;
            0
        }
    }
    unsafe extern "system" fn info(_: *mut Face, _: u32, _: u32, out: *mut *mut c_void) -> i32 {
        if !out.is_null() {
            *out = null_mut();
        }
        E_NOTIMPL
    }
    unsafe extern "system" fn ids(face: *mut Face, _: *const Guid, names: *const *const u16, count: u32, _: u32, out: *mut i32) -> i32 {
        if names.is_null() || out.is_null() {
            return E_POINTER;
        }
        if count != 1 || face != &mut (*owner(face)).shell {
            return E_NOTIMPL;
        }
        let name = *names;
        if name.is_null() {
            return E_POINTER;
        }
        let mut len = 0;
        while len < 64 && *name.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        if !text.eq_ignore_ascii_case("ShellExecute") {
            return 0x80020006u32 as i32;
        }
        *out = 1;
        0
    }
    unsafe extern "system" fn invoke(
        face: *mut Face,
        id: i32,
        _: *const Guid,
        _: u32,
        flags: u16,
        params: *mut c_void,
        result: *mut Variant,
        _: *mut c_void,
        _: *mut u32,
    ) -> i32 {
        if face != &mut (*owner(face)).shell || id != 1 || flags & 1 == 0 {
            return 0x80020003u32 as i32;
        }
        if params.is_null() {
            return E_POINTER;
        }
        let params = &*(params as *const DispParams);
        if params.args.is_null() || params.count == 0 || params.count > 5 {
            return 0x8002000eu32 as i32;
        }
        let args = std::slice::from_raw_parts(params.args, params.count as usize);
        let Some(file) = variant_string(&args[args.len() - 1]) else {
            return 0x80020005u32 as i32;
        };
        let arguments = if args.len() > 1 {
            variant_string(&args[args.len() - 2]).unwrap_or_default()
        } else {
            String::new()
        };
        let directory = if args.len() > 2 {
            variant_string(&args[args.len() - 3])
        } else {
            None
        };
        let verb = if args.len() > 3 {
            variant_string(&args[args.len() - 4])
        } else {
            None
        };
        let show = if args.len() > 4 && args[0].vt == 3 {
            args[0].data[0] as u32 as i32
        } else {
            1
        };
        let hr = run(face, &file, &arguments, directory.as_deref(), verb.as_deref(), show);
        if hr >= 0 && !result.is_null() {
            *result = Variant::default();
        }
        hr
    }
    unsafe extern "system" fn unsupported(_: *mut Face) -> i32 {
        E_NOTIMPL
    }
    unsafe extern "system" fn document(face: *mut Face, out: *mut *mut Face) -> i32 {
        if out.is_null() {
            return E_POINTER;
        }
        let p = &mut (*owner(face)).dual;
        *out = p;
        add(p);
        0
    }
    unsafe extern "system" fn hwnd(face: *mut Face, out: *mut isize) -> i32 {
        if out.is_null() {
            E_POINTER
        } else {
            *out = (*owner(face)).hwnd;
            0
        }
    }
    unsafe extern "system" fn service(face: *mut Face, sid: *const Guid, iid: *const Guid, out: *mut *mut c_void) -> i32 {
        if sid.is_null() || iid.is_null() || out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        if *sid == SID_BROWSER {
            query(&mut (*owner(face)).browser, iid, out)
        } else if *sid == IID_FOLDER_VIEW || *sid == IID_VIEW {
            query(&mut (*owner(face)).view, iid, out)
        } else {
            E_NOINTERFACE
        }
    }
    unsafe extern "system" fn active(face: *mut Face, out: *mut *mut Face) -> i32 {
        if out.is_null() {
            return E_POINTER;
        }
        let p = &mut (*owner(face)).view;
        *out = p;
        add(p);
        0
    }
    unsafe extern "system" fn select(face: *mut Face, child: *const c_void, flags: u32) -> i32 {
        if child.is_null() {
            return E_POINTER;
        }
        let s = owner(face);
        let combined = ILCombine((*s).pidl.as_ptr().cast(), child);
        if combined.is_null() {
            return 0x8007000eu32 as i32;
        }
        let mut raw_name = null_mut();
        let hr = SHGetNameFromIDList(combined, 0x8005_8000, &mut raw_name);
        ILFree(combined);
        if hr < 0 {
            return hr;
        }
        if raw_name.is_null() {
            return E_NOINTERFACE;
        }
        let mut len = 0usize;
        while len < 32768 && *raw_name.add(len) != 0 {
            len += 1;
        }
        if len == 32768 {
            CoTaskMemFree(raw_name.cast());
            return E_NOINTERFACE;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(raw_name, len));
        CoTaskMemFree(raw_name.cast());
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (*s).handler.select_name(&name, flags))) {
            Ok(Ok(())) => 0,
            _ => 0x80004005u32 as i32,
        }
    }
    unsafe extern "system" fn item(face: *mut Face, which: u32, iid: *const Guid, out: *mut *mut c_void) -> i32 {
        if out.is_null() {
            return E_POINTER;
        }
        *out = null_mut();
        if which != 0 {
            return E_NOINTERFACE;
        }
        query(&mut (*owner(face)).dual, iid, out)
    }
    unsafe extern "system" fn application(face: *mut Face, out: *mut *mut Face) -> i32 {
        if out.is_null() {
            return E_POINTER;
        }
        let p = &mut (*owner(face)).shell;
        *out = p;
        add(p);
        0
    }
    unsafe fn bstr(value: *const u16) -> Option<String> {
        if value.is_null() {
            return None;
        }
        let len = SysStringLen(value) as usize;
        if len > 32768 {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(value, len)))
    }
    unsafe fn variant_string(value: &Variant) -> Option<String> {
        if value.vt == 8 {
            bstr(value.data[0] as *const u16)
        } else {
            None
        }
    }
    unsafe fn run(face: *mut Face, file: &str, arguments: &str, directory: Option<&str>, verb: Option<&str>, show: i32) -> i32 {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (*owner(face)).handler.run_program(file, arguments, directory, verb, show)
        })) {
            Ok(Ok(())) => 0,
            _ => 0x80004005u32 as i32,
        }
    }
    unsafe extern "system" fn shell_execute(
        face: *mut Face,
        file: *mut u16,
        arguments: Variant,
        directory: Variant,
        verb: Variant,
        show: Variant,
    ) -> i32 {
        let Some(file) = bstr(file) else {
            return E_POINTER;
        };
        let arguments = variant_string(&arguments).unwrap_or_default();
        let directory = variant_string(&directory);
        let verb = variant_string(&verb);
        let show = if show.vt == 3 { show.data[0] as u32 as i32 } else { 1 };
        run(face, &file, &arguments, directory.as_deref(), verb.as_deref(), show)
    }
    const fn unknown() -> Unknown {
        Unknown { query, add, release }
    }
    const fn dispatch() -> Dispatch {
        Dispatch {
            base: unknown(),
            count,
            info,
            ids,
            invoke,
        }
    }
    static WEB: Web = Web {
        dispatch: dispatch(),
        before_document: [unsupported; 11],
        document,
        before_hwnd: [unsupported; 18],
        hwnd,
    };
    static DUAL: Dual = Dual {
        dispatch: dispatch(),
        application,
    };
    static SHELL: Shell = Shell {
        dispatch: dispatch(),
        before_execute: [unsupported; 24],
        execute: shell_execute,
    };
    static PROVIDER: Provider = Provider { base: unknown(), service };
    static BROWSER: Browser = Browser {
        base: unknown(),
        before_active: [unsupported; 12],
        active,
    };
    static VIEW: View = View {
        base: unknown(),
        before_select: [unsupported; 11],
        select,
        item,
    };
    unsafe fn make_server(hwnd: isize, pidl: *const c_void, handler: Arc<dyn FolderHandler>) -> *mut Server {
        let size = ILGetSize(pidl) as usize;
        let mut owned = vec![0u16; (size + 1) / 2];
        std::ptr::copy_nonoverlapping(pidl.cast::<u8>(), owned.as_mut_ptr().cast::<u8>(), size);
        let s = Box::into_raw(Box::new(Server {
            web: Face {
                vt: null(),
                owner: null_mut(),
            },
            dual: Face {
                vt: null(),
                owner: null_mut(),
            },
            provider: Face {
                vt: null(),
                owner: null_mut(),
            },
            browser: Face {
                vt: null(),
                owner: null_mut(),
            },
            view: Face {
                vt: null(),
                owner: null_mut(),
            },
            shell: Face {
                vt: null(),
                owner: null_mut(),
            },
            refs: AtomicU32::new(1),
            hwnd,
            pidl: owned,
            handler,
        }));
        (*s).web = Face {
            vt: &WEB as *const _ as *const c_void,
            owner: s,
        };
        (*s).dual = Face {
            vt: &DUAL as *const _ as *const c_void,
            owner: s,
        };
        (*s).provider = Face {
            vt: &PROVIDER as *const _ as *const c_void,
            owner: s,
        };
        (*s).browser = Face {
            vt: &BROWSER as *const _ as *const c_void,
            owner: s,
        };
        (*s).view = Face {
            vt: &VIEW as *const _ as *const c_void,
            owner: s,
        };
        (*s).shell = Face {
            vt: &SHELL as *const _ as *const c_void,
            owner: s,
        };
        s
    }
    struct LiveHandler {
        hwnd: isize,
        folder: Option<String>,
    }
    impl FolderHandler for LiveHandler {
        fn select_name(&self, path: &str, flags: u32) -> Result<(), String> {
            let Some(folder) = &self.folder else {
                return Err("desktop selection unavailable".into());
            };
            let name = crate::util::file_name(path).to_string();
            if !crate::fm::post_showfolder_select(self.hwnd, folder.clone(), name, flags) {
                return Err("folder window closed".into());
            }
            Ok(())
        }
        fn run_program(&self, file: &str, arguments: &str, directory: Option<&str>, verb: Option<&str>, _show: i32) -> Result<(), String> {
            let (file, arguments, directory, verb) = (
                file.to_string(),
                arguments.to_string(),
                directory.map(str::to_string),
                verb.map(str::to_string),
            );
            std::thread::Builder::new()
                .name("show-folder-launch".into())
                .spawn(move || {
                    crate::util::shell_exec(0, &file, &arguments, verb.as_deref(), directory.as_deref());
                })
                .map_err(|_| "launch thread unavailable".to_string())?;
            Ok(())
        }
    }
    pub(super) fn make(hwnd: isize, folder: Option<&str>) -> Option<(*mut c_void, Vec<u8>)> {
        unsafe {
            let mut pidl = null_mut();
            if let Some(folder) = folder {
                if SHParseDisplayName(wide(folder).as_ptr(), null_mut(), &mut pidl, 0, null_mut()) < 0 || pidl.is_null() {
                    return None;
                }
            }
            let desktop = [0u8, 0];
            let source = if pidl.is_null() {
                desktop.as_ptr().cast()
            } else {
                pidl as *const c_void
            };
            let size = ILGetSize(source) as usize;
            if !(2..=65536).contains(&size) {
                if !pidl.is_null() {
                    CoTaskMemFree(pidl);
                }
                return None;
            }
            let bytes = std::slice::from_raw_parts(source.cast::<u8>(), size).to_vec();
            let handler = Arc::new(LiveHandler {
                hwnd,
                folder: folder.map(str::to_string),
            });
            let server = make_server(hwnd, source, handler);
            if !pidl.is_null() {
                CoTaskMemFree(pidl);
            }
            Some((&mut (*server).web as *mut Face as *mut c_void, bytes))
        }
    }
    pub(super) unsafe fn release_web(dispatch: *mut c_void) {
        release(dispatch.cast());
    }
}
