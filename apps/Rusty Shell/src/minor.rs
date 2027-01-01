//! Small services requested by programs outside the desktop shell.
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

type Hr = i32;
type Ptr = *mut c_void;
const S_OK: Hr = 0;
const E_POINTER: Hr = 0x8000_4003u32 as Hr;
const E_NOINTERFACE: Hr = 0x8000_4002u32 as Hr;
const E_OUTOFMEMORY: Hr = 0x8007_000eu32 as Hr;
const E_NOTIMPL: Hr = 0x8000_4001u32 as Hr;
const E_INVALIDARG: Hr = 0x8007_0057u32 as Hr;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const MARSHAL: Guid = Guid(3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const AGILE: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const DESKTOP_NAME: Guid = Guid(0x9975b71d, 0x0a84, 0x4909, [0xbd, 0xde, 0xb4, 0x55, 0xbb, 0xfa, 0x55, 0xc6]);
const VOLUME_FLYOUT: Guid = Guid(0x41f9d2fb, 0x7834, 0x4ab6, [0x8b, 0x1b, 0x73, 0xe7, 0x40, 0x64, 0xb4, 0x65]);
const PIN_SERVICE: Guid = Guid(0xa5c8d635, 0xb4ed, 0x452b, [0x81, 0x09, 0x95, 0x01, 0x78, 0x10, 0x96, 0xd1]);
const PIN_INTEROP: Guid = Guid(0xd75f625f, 0x6df9, 0x4874, [0x97, 0x0d, 0x17, 0xcb, 0xf8, 0x46, 0xf0, 0x0d]);
const PIN_INTEROP3: Guid = Guid(0x27216d91, 0x78b8, 0x406d, [0x85, 0xc4, 0x5f, 0xdb, 0xf5, 0x1c, 0xd1, 0x6b]);
const ERROR_POPUP: Guid = Guid(0x848eaf0a, 0x4435, 0x4d6f, [0xbc, 0xdf, 0x8f, 0x42, 0xff, 0xb3, 0x84, 0x00]);
const ERROR_POPUP_INSTANCE: Guid = Guid(0xa8ba8f26, 0x1af0, 0x4ffa, [0xa7, 0x5b, 0x9d, 0x71, 0xde, 0x60, 0xae, 0x80]);
const ICON_SERVICE: Guid = Guid(0x00a32e21, 0x5d89, 0x4b45, [0x80, 0xe8, 0x43, 0xcc, 0xf5, 0x36, 0x5b, 0x83]);
const ICON_LOADER: Guid = Guid(0xf622d8ac, 0x35d3, 0x4374, [0x91, 0x48, 0x66, 0xf1, 0xf7, 0x89, 0x41, 0x91]);
const WIN32_VIEW: Guid = Guid(0xf3527610, 0xc76d, 0x4316, [0xac, 0x8e, 0x28, 0x65, 0x1a, 0xcf, 0x3d, 0xf3]);

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" { fn CoCreateFreeThreadedMarshaler(outer: Ptr, result: *mut Ptr) -> Hr; }
#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" { fn SysAllocStringLen(source: *const u16, length: u32) -> *mut u16; }
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" { fn SHGetNameFromIDList(pidl: Ptr, kind: u32, name: *mut *mut u16) -> Hr; }
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" { fn CoTaskMemFree(value: Ptr); }
#[link(name = "user32", kind = "raw-dylib")]
extern "system" { fn MessageBoxW(owner: Ptr, text: *const u16, title: *const u16, style: u32) -> i32; }
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SendMessageTimeoutW(window: Ptr, message: u32, wparam: usize, lparam: isize,
        flags: u32, timeout: u32, result: *mut usize) -> usize;
    fn GetClassLongPtrW(window: Ptr, index: i32) -> usize;
    fn DrawIconEx(dc: Ptr, x: i32, y: i32, icon: Ptr, width: i32, height: i32, step: u32, brush: Ptr, flags: u32) -> i32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateCompatibleDC(dc: Ptr) -> Ptr;
    fn DeleteDC(dc: Ptr) -> i32;
    fn CreateDIBSection(dc: Ptr, info: *const BitmapInfo, usage: u32, bits: *mut Ptr, section: Ptr, offset: u32) -> Ptr;
    fn SelectObject(dc: Ptr, object: Ptr) -> Ptr;
    fn DeleteObject(object: Ptr) -> i32;
}
#[repr(C)]
struct BitmapInfo { size: u32, width: i32, height: i32, planes: u16, depth: u16, compression: u32,
    image_size: u32, xppm: i32, yppm: i32, used: u32, important: u32, colors: [u32; 1] }
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" { fn RtlGetVersion(version: *mut OsVersion) -> Hr; }

#[repr(C)]
struct OsVersion { size: u32, major: u32, minor: u32, build: u32, platform: u32, csd: [u16; 128] }
fn known_build() -> bool {
    unsafe {
        let mut version = OsVersion { size: std::mem::size_of::<OsVersion>() as u32, major: 0, minor: 0,
            build: 0, platform: 0, csd: [0; 128] };
        RtlGetVersion(&mut version) == S_OK && crate::known_build(version.build)
    }
}

#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct NameVt {
    base: UnknownVt,
    current: unsafe extern "system" fn(Ptr, *mut *mut u16) -> Hr,
}
#[repr(C)]
struct Name { vt: *const NameVt, refs: AtomicU32, marshal: Ptr }
#[repr(C)]
struct VolumeVt {
    base: UnknownVt,
    show: unsafe extern "system" fn(Ptr, i32, u32) -> Hr,
}
#[repr(C)]
struct Volume { vt: *const VolumeVt, refs: AtomicU32, marshal: Ptr }

#[derive(Clone)]
pub enum PinRequest {
    Pin { item: String, caller: u32 },
    Unpin { item: String, caller: u32 },
    Replace { old: String, new: String, caller: u32 },
    Move { item: String, index: i32, caller: u32 },
    Layout { operation: u32, layout: u32, index: i32 },
}
#[repr(C)]
struct PinVt {
    base: UnknownVt,
    restricted: unsafe extern "system" fn(Ptr) -> i32,
    pin: unsafe extern "system" fn(Ptr, Ptr, u32) -> Hr,
    prepend: unsafe extern "system" fn(Ptr) -> Hr,
    append: unsafe extern "system" fn(Ptr) -> Hr,
    in_place: unsafe extern "system" fn(Ptr, u32) -> Hr,
    reorder: unsafe extern "system" fn(Ptr, u32, i32) -> Hr,
    unpin: unsafe extern "system" fn(Ptr, Ptr, u32) -> Hr,
    replace: unsafe extern "system" fn(Ptr, Ptr, Ptr, u32) -> Hr,
    move_item: unsafe extern "system" fn(Ptr, Ptr, i32, u32) -> Hr,
}
#[repr(C)]
struct PopupFactoryVt { base: UnknownVt, create: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct PopupVt { base: UnknownVt, show: unsafe extern "system" fn(Ptr, Hr, u32, *const u16, u32, *mut u32) -> Hr }
#[repr(C)]
#[derive(Clone, Copy)]
struct Size { width: i32, height: i32 }
#[repr(C)]
struct IconLoaderVt {
    base: UnknownVt,
    load: unsafe extern "system" fn(Ptr, Ptr, Size, Size, u32, Ptr) -> Hr,
}
#[repr(C)]
struct Win32ViewVt { base: UnknownVt, get_window: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct IconSinkVt { base: UnknownVt, loaded: unsafe extern "system" fn(Ptr, Ptr) }
#[repr(C)]
struct SmallObject { vt: Ptr, refs: AtomicU32, marshal: Ptr, iid: Guid }

// A desktop implementation can install a cheap, thread-safe reader before serving COM.
static NAME_READER: Mutex<Option<fn() -> String>> = Mutex::new(None);
static VOLUME_HANDLER: Mutex<Option<fn(i32, u32) -> Hr>> = Mutex::new(None);
static PIN_HANDLER: Mutex<Option<fn(PinRequest) -> Hr>> = Mutex::new(None);
pub fn set_pin_handler(handler: fn(PinRequest) -> Hr) {
    *PIN_HANDLER.lock().unwrap_or_else(|e| e.into_inner()) = Some(handler);
}
pub fn set_desktop_name_reader(reader: fn() -> String) {
    *NAME_READER.lock().unwrap_or_else(|e| e.into_inner()) = Some(reader);
}
pub fn set_volume_handler(handler: fn(i32, u32) -> Hr) {
    *VOLUME_HANDLER.lock().unwrap_or_else(|e| e.into_inner()) = Some(handler);
}
unsafe extern "system" fn query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*(this as *mut Name);
    if *iid == MARSHAL {
        let vt = *(b.marshal as *mut *const UnknownVt);
        return ((*vt).query)(b.marshal, iid, out);
    }
    if *iid != UNKNOWN && *iid != AGILE && *iid != DESKTOP_NAME { return E_NOINTERFACE; }
    add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn add(this: Ptr) -> u32 {
    let b = &*(this as *mut Name);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(this: Ptr) -> u32 {
    let b = &*(this as *mut Name);
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let vt = *(b.marshal as *mut *const UnknownVt);
        ((*vt).release)(b.marshal);
        drop(Box::from_raw(this as *mut Name));
    }
    left
}
unsafe extern "system" fn current(_: Ptr, out: *mut *mut u16) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    let reader = *NAME_READER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(reader) = reader else { return E_NOTIMPL; };
    let Ok(name) = std::panic::catch_unwind(reader) else { return E_NOTIMPL; };
    let text: Vec<u16> = name.encode_utf16().collect();
    let Ok(length) = u32::try_from(text.len()) else { return E_OUTOFMEMORY; };
    let value = SysAllocStringLen(text.as_ptr(), length);
    if value.is_null() { return E_OUTOFMEMORY; }
    *out = value;
    S_OK
}
static NAME_VT: NameVt = NameVt { base: UnknownVt { query, add, release }, current };

unsafe extern "system" fn volume_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*(this as *mut Volume);
    if *iid == MARSHAL {
        let vt = *(b.marshal as *mut *const UnknownVt);
        return ((*vt).query)(b.marshal, iid, out);
    }
    if *iid != UNKNOWN && *iid != AGILE && *iid != VOLUME_FLYOUT { return E_NOINTERFACE; }
    volume_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn volume_add(this: Ptr) -> u32 {
    let b = &*(this as *mut Volume);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn volume_release(this: Ptr) -> u32 {
    let b = &*(this as *mut Volume);
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let vt = *(b.marshal as *mut *const UnknownVt);
        ((*vt).release)(b.marshal);
        drop(Box::from_raw(this as *mut Volume));
    }
    left
}
unsafe extern "system" fn volume_show(_: Ptr, reason: i32, value: u32) -> Hr {
    let handler = *VOLUME_HANDLER.lock().unwrap_or_else(|e| e.into_inner());
    match handler {
        Some(handler) => std::panic::catch_unwind(|| handler(reason, value)).unwrap_or(E_NOTIMPL),
        None => E_NOTIMPL,
    }
}
static VOLUME_VT: VolumeVt = VolumeVt {
    base: UnknownVt { query: volume_query, add: volume_add, release: volume_release }, show: volume_show,
};

unsafe extern "system" fn small_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*(this as *mut SmallObject);
    if *iid == MARSHAL {
        let vt = *(b.marshal as *mut *const UnknownVt);
        return ((*vt).query)(b.marshal, iid, out);
    }
    let pin = b.iid == PIN_INTEROP3 && (*iid == PIN_INTEROP || *iid == PIN_INTEROP3);
    if *iid != UNKNOWN && *iid != AGILE && *iid != b.iid && !pin { return E_NOINTERFACE; }
    small_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn small_add(this: Ptr) -> u32 {
    let b = &*(this as *mut SmallObject);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn small_release(this: Ptr) -> u32 {
    let b = &*(this as *mut SmallObject);
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let vt = *(b.marshal as *mut *const UnknownVt);
        ((*vt).release)(b.marshal);
        drop(Box::from_raw(this as *mut SmallObject));
    }
    left
}
unsafe fn make_small(vt: Ptr, iid: Guid, out: *mut Ptr) -> Hr {
    let mut b = Box::new(SmallObject { vt, refs: AtomicU32::new(1), marshal: null_mut(), iid });
    let owner = (&mut *b as *mut SmallObject).cast();
    let hr = CoCreateFreeThreadedMarshaler(owner, &mut b.marshal);
    if hr < 0 { return hr; }
    *out = Box::into_raw(b).cast();
    S_OK
}
unsafe fn pidl_name(pidl: Ptr) -> Result<String, Hr> {
    if pidl.is_null() { return Err(E_POINTER); }
    let mut text: *mut u16 = null_mut();
    let hr = SHGetNameFromIDList(pidl, 0x8002_8000, &mut text);
    if hr < 0 { return Err(hr); }
    if text.is_null() { return Err(E_POINTER); }
    let mut len = 0;
    while len < 32767 && *text.add(len) != 0 { len += 1; }
    let result = if len == 32767 { Err(E_INVALIDARG) } else {
        let parsing = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        let prefix = "shell:AppsFolder\\";
        if parsing.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix)) {
            Ok(parsing[prefix.len()..].to_string())
        } else { Ok(parsing) }
    };
    CoTaskMemFree(text.cast());
    result
}
fn submit_pin(request: PinRequest) -> Hr {
    let handler = *PIN_HANDLER.lock().unwrap_or_else(|e| e.into_inner());
    match handler {
        Some(handler) => std::panic::catch_unwind(|| handler(request)).unwrap_or(E_NOTIMPL),
        None => E_NOTIMPL,
    }
}
unsafe extern "system" fn pin_restricted(_: Ptr) -> i32 {
    i32::from(PIN_HANDLER.lock().unwrap_or_else(|e| e.into_inner()).is_none())
}
unsafe extern "system" fn pin_item(_: Ptr, item: Ptr, caller: u32) -> Hr {
    match pidl_name(item) { Ok(item) => submit_pin(PinRequest::Pin { item, caller }), Err(hr) => hr }
}
unsafe extern "system" fn unpin_item(_: Ptr, item: Ptr, caller: u32) -> Hr {
    match pidl_name(item) { Ok(item) => submit_pin(PinRequest::Unpin { item, caller }), Err(hr) => hr }
}
unsafe extern "system" fn replace_item(_: Ptr, old: Ptr, new: Ptr, caller: u32) -> Hr {
    let old = match pidl_name(old) { Ok(v) => v, Err(hr) => return hr };
    let new = match pidl_name(new) { Ok(v) => v, Err(hr) => return hr };
    submit_pin(PinRequest::Replace { old, new, caller })
}
unsafe extern "system" fn move_item(_: Ptr, item: Ptr, index: i32, caller: u32) -> Hr {
    match pidl_name(item) { Ok(item) => submit_pin(PinRequest::Move { item, index, caller }), Err(hr) => hr }
}
unsafe extern "system" fn prepend(_: Ptr) -> Hr { submit_pin(PinRequest::Layout { operation: 0, layout: 0, index: 0 }) }
unsafe extern "system" fn append(_: Ptr) -> Hr { submit_pin(PinRequest::Layout { operation: 1, layout: 0, index: 0 }) }
unsafe extern "system" fn in_place(_: Ptr, layout: u32) -> Hr {
    submit_pin(PinRequest::Layout { operation: 2, layout, index: 0 })
}
unsafe extern "system" fn reorder(_: Ptr, layout: u32, index: i32) -> Hr {
    submit_pin(PinRequest::Layout { operation: 3, layout, index })
}
static PIN_VT: PinVt = PinVt {
    base: UnknownVt { query: small_query, add: small_add, release: small_release },
    restricted: pin_restricted, pin: pin_item, prepend, append, in_place, reorder,
    unpin: unpin_item, replace: replace_item, move_item,
};
unsafe extern "system" fn create_popup(_: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    make_small((&POPUP_VT as *const PopupVt).cast_mut().cast(), ERROR_POPUP_INSTANCE, out)
}
unsafe extern "system" fn show_popup(_: Ptr, error: Hr, origin: u32, name: *const u16, phase: u32, dismiss: *mut u32) -> Hr {
    if dismiss.is_null() { return E_POINTER; }
    *dismiss = 0;
    if error >= 0 { return S_OK; }
    let app = if name.is_null() { String::from("Application") } else {
        let mut length = 0;
        while length < 32767 && *name.add(length) != 0 { length += 1; }
        if length == 32767 { return E_INVALIDARG; }
        String::from_utf16_lossy(std::slice::from_raw_parts(name, length))
    };
    let message = format!("{app} could not start (0x{:08X}; origin {origin}; phase {phase}).", error as u32);
    let worker = match std::thread::Builder::new().name("activation-error".into()).spawn(move || {
        let text: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        let title: Vec<u16> = "Application error\0".encode_utf16().collect();
        unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), 0x10) }
    }) { Ok(worker) => worker, Err(_) => return E_OUTOFMEMORY };
    match worker.join() { Ok(0) | Err(_) => E_NOTIMPL, Ok(_) => S_OK }
}
static POPUP_FACTORY_VT: PopupFactoryVt = PopupFactoryVt {
    base: UnknownVt { query: small_query, add: small_add, release: small_release }, create: create_popup,
};
static POPUP_VT: PopupVt = PopupVt {
    base: UnknownVt { query: small_query, add: small_add, release: small_release }, show: show_popup,
};
unsafe extern "system" fn load_icon(_: Ptr, view: Ptr, size: Size, _fallback: Size, _flags: u32, sink: Ptr) -> Hr {
    if view.is_null() || sink.is_null() { return E_POINTER; }
    let view_vt = *(view as *mut *const UnknownVt);
    let mut win32: Ptr = null_mut();
    let hr = ((*view_vt).query)(view, &WIN32_VIEW, &mut win32);
    if hr < 0 { return hr; }
    let win32_vt = *(win32 as *mut *const Win32ViewVt);
    let mut window: Ptr = null_mut();
    let hr = ((*win32_vt).get_window)(win32, &mut window);
    ((*win32_vt).base.release)(win32);
    if hr < 0 { return hr; }
    if window.is_null() { return E_INVALIDARG; }
    let mut icon = 0usize;
    let _ = SendMessageTimeoutW(window, 0x7f, 2, 0, 2, 100, &mut icon);
    if icon == 0 { let _ = SendMessageTimeoutW(window, 0x7f, 0, 0, 2, 100, &mut icon); }
    if icon == 0 { icon = GetClassLongPtrW(window, -34); }
    if icon == 0 { icon = GetClassLongPtrW(window, -14); }
    if icon == 0 { return E_NOTIMPL; }
    let width = size.width.clamp(1, 256);
    let height = size.height.clamp(1, 256);
    let info = BitmapInfo { size: 40, width, height: -height, planes: 1, depth: 32, compression: 0,
        image_size: 0, xppm: 0, yppm: 0, used: 0, important: 0, colors: [0] };
    let mut pixels: Ptr = null_mut();
    let bitmap = CreateDIBSection(null_mut(), &info, 0, &mut pixels, null_mut(), 0);
    if bitmap.is_null() { return E_OUTOFMEMORY; }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() { DeleteObject(bitmap); return E_OUTOFMEMORY; }
    let previous = SelectObject(dc, bitmap);
    if previous.is_null() || previous as isize == -1 { DeleteDC(dc); DeleteObject(bitmap); return E_NOTIMPL; }
    let drawn = DrawIconEx(dc, 0, 0, icon as Ptr, width, height, 0, null_mut(), 3);
    SelectObject(dc, previous);
    DeleteDC(dc);
    if drawn == 0 { DeleteObject(bitmap); return E_NOTIMPL; }
    let sink_vt = *(sink as *mut *const IconSinkVt);
    ((*sink_vt).loaded)(sink, bitmap);
    S_OK
}
static ICON_LOADER_VT: IconLoaderVt = IconLoaderVt {
    base: UnknownVt { query: small_query, add: small_add, release: small_release }, load: load_icon,
};

pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut Ptr) -> Option<Hr> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    let service = &*(sid as *const Guid);
    if *service != DESKTOP_NAME && *service != VOLUME_FLYOUT && *service != PIN_SERVICE
        && *service != ERROR_POPUP && *service != ICON_SERVICE { return None; }
    *out = null_mut();
    if !known_build() { return Some(E_NOTIMPL); }
    if *service == PIN_SERVICE {
        let requested = *(iid as *const Guid);
        if requested != PIN_INTEROP && requested != PIN_INTEROP3 { return Some(E_NOINTERFACE); }
        return Some(make_small((&PIN_VT as *const PinVt).cast_mut().cast(), PIN_INTEROP3, out));
    }
    if *service == ERROR_POPUP {
        if *(iid as *const Guid) != ERROR_POPUP { return Some(E_NOINTERFACE); }
        return Some(make_small((&POPUP_FACTORY_VT as *const PopupFactoryVt).cast_mut().cast(), ERROR_POPUP, out));
    }
    if *service == ICON_SERVICE {
        if *(iid as *const Guid) != ICON_LOADER { return Some(E_NOINTERFACE); }
        return Some(make_small((&ICON_LOADER_VT as *const IconLoaderVt).cast_mut().cast(), ICON_LOADER, out));
    }
    if *service == VOLUME_FLYOUT {
        if *(iid as *const Guid) != VOLUME_FLYOUT && *(iid as *const Guid) != UNKNOWN { return Some(E_NOINTERFACE); }
        if VOLUME_HANDLER.lock().unwrap_or_else(|e| e.into_inner()).is_none() { return Some(E_NOTIMPL); }
        let mut volume = Box::new(Volume { vt: &VOLUME_VT, refs: AtomicU32::new(1), marshal: null_mut() });
        let owner = (&mut *volume as *mut Volume).cast();
        let hr = CoCreateFreeThreadedMarshaler(owner, &mut volume.marshal);
        if hr < 0 { return Some(hr); }
        *out = Box::into_raw(volume).cast();
        return Some(S_OK);
    }
    if *(iid as *const Guid) != DESKTOP_NAME { return Some(E_NOINTERFACE); }
    let mut name = Box::new(Name { vt: &NAME_VT, refs: AtomicU32::new(1), marshal: null_mut() });
    let owner = (&mut *name as *mut Name).cast();
    let hr = CoCreateFreeThreadedMarshaler(owner, &mut name.marshal);
    if hr < 0 { return Some(hr); }
    *out = Box::into_raw(name).cast();
    Some(S_OK)
}

pub unsafe fn answer_broker(_id: *const c_void, _iid: *const c_void, out: *mut Ptr) -> Option<Hr> {
    if !out.is_null() { *out = null_mut(); }
    None
}

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() { return Err("minor has no standalone commands".into()); }
    println!("minor services: build 26200: {}; name: {}; volume: {}; pins: {}; popup: ready; Win32 icons: ready",
        known_build(), NAME_READER.lock().unwrap_or_else(|e| e.into_inner()).is_some(),
        VOLUME_HANDLER.lock().unwrap_or_else(|e| e.into_inner()).is_some(),
        PIN_HANDLER.lock().unwrap_or_else(|e| e.into_inner()).is_some());
    Ok(())
}
