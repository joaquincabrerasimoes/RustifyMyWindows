//! What screen readers see of the windows we draw (UI Automation): each element is one of the places the window's last
//! painting left to click. A window answers `WM_GETOBJECT`, calls `update` when it paints, and `forget` when it is destroyed.
//! Names never go to the log.
#![allow(non_snake_case)]
use crate::sys::*;
use crate::util::wz;
use core::ffi::c_void;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

pub const WM_GETOBJECT: u32 = 0x003d;
/// wp = the key of what a screen reader pressed, or moved to.
pub const WM_INVOKE: u32 = WM_APP + 118;
pub const WM_SELECT: u32 = WM_APP + 119;
const UIA_ROOT_OBJECT_ID: isize = -25;
const S_OK: HRESULT = 0;
const E_NOINTERFACE: HRESULT = 0x80004002u32 as i32;
const E_INVALIDARG: HRESULT = 0x80070057u32 as i32;
const E_FAIL: HRESULT = 0x80004005u32 as i32;
/// UIA_E_ELEMENTNOTAVAILABLE: what it was is gone.
const GONE: HRESULT = 0x80040201u32 as i32;

#[derive(Clone)]
pub struct Item {
    /// From `key`: what it is, not where, so that nobody presses what took its place.
    pub key: usize,
    pub name: String,
    pub role: i32,
    pub rect: RECT,
    pub pressed: bool,
    pub toggle: bool,
    pub focused: bool,
    pub selected: bool,
    pub invoke: bool,
}
pub const BUTTON: i32 = 50000;
pub const LIST_ITEM: i32 = 50007;
const PANE: i32 = 50033;

/// The number of an element, from what it is.
pub fn key(what: &str) -> usize {
    let h = what.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    (h & 0x7fff_ffff) as usize
}

struct Snapshot {
    name: String,
    items: Vec<Item>,
    focused: Option<usize>,
}
static WINDOWS: OnceLock<Mutex<HashMap<HWND, Snapshot>>> = OnceLock::new();
fn windows() -> MutexGuard<'static, HashMap<HWND, Snapshot>> {
    WINDOWS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub fn requested(hwnd: HWND) -> bool {
    WINDOWS
        .get()
        .is_some_and(|w| w.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&hwnd))
}
pub fn wants(lp: LPARAM) -> bool {
    lp == UIA_ROOT_OBJECT_ID
}
pub fn update(hwnd: HWND, name: &str, items: Vec<Item>) {
    let events = {
        let mut w = windows();
        if let Some(s) = w.get_mut(&hwnd) {
            let old = s.focused;
            let new = items.iter().find(|i| i.focused).map(|i| i.key);
            let changed = s.items.len() != items.len() || s.items.iter().zip(&items).any(|(a, b)| a.key != b.key);
            s.name = name.into();
            s.items = items;
            s.focused = new;
            (changed, if old != new { new } else { None })
        } else {
            (false, None)
        }
    };
    if events.0 {
        structure(hwnd);
    }
    if events.1.is_some() {
        focus(hwnd, events.1);
    }
}
pub fn forget(hwnd: HWND) {
    if requested(hwnd) {
        windows().remove(&hwnd);
        // (Windows lets go of what it kept of this window)
        if let Some(f) = api::<Return>(b"UiaReturnRawElementProvider\0") {
            unsafe { f(hwnd, 0, 0, std::ptr::null_mut()) };
        }
    }
}

type Return = unsafe extern "system" fn(HWND, WPARAM, LPARAM, *mut c_void) -> LRESULT;
type Listening = unsafe extern "system" fn() -> BOOL;
type RaiseFocus = unsafe extern "system" fn(*mut c_void) -> HRESULT;
type RaiseStructure = unsafe extern "system" fn(*mut c_void, i32, *mut c_void) -> HRESULT;
fn api<T: Copy>(name: &'static [u8]) -> Option<T> {
    crate::sys::dynproc("uiautomationcore.dll", name).map(|p| unsafe { std::mem::transmute_copy(&p) })
}
fn listening() -> bool {
    api::<Listening>(b"UiaClientsAreListening\0").is_some_and(|f| unsafe { f() != 0 })
}
pub fn get_object(hwnd: HWND, wp: WPARAM, lp: LPARAM, name: &str, items: Vec<Item>) -> Option<LRESULT> {
    if !wants(lp) {
        return None;
    }
    let f = api::<Return>(b"UiaReturnRawElementProvider\0")?;
    {
        windows().insert(
            hwnd,
            Snapshot {
                name: name.into(),
                focused: items.iter().find(|i| i.focused).map(|i| i.key),
                items,
            },
        );
    }
    let p = provider(hwnd, None);
    let result = unsafe { f(hwnd, wp, lp, p) };
    unsafe {
        release(p as *mut Face);
    }
    Some(result)
}
fn focus(hwnd: HWND, key: Option<usize>) {
    if !listening() {
        return;
    }
    if let Some(f) = api::<RaiseFocus>(b"UiaRaiseAutomationFocusChangedEvent\0") {
        let p = provider(hwnd, key);
        unsafe {
            f(p);
            release(p as *mut Face);
        }
    }
}
fn structure(hwnd: HWND) {
    if !listening() {
        return;
    }
    if let Some(f) = api::<RaiseStructure>(b"UiaRaiseStructureChangedEvent\0") {
        let p = provider(hwnd, None);
        unsafe {
            f(p, 2, std::ptr::null_mut());
            release(p as *mut Face);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Id {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}
const UNKNOWN: Id = Id {
    a: 0,
    b: 0,
    c: 0,
    d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const SIMPLE: Id = Id {
    a: 0xd6dd68d1,
    b: 0x86fd,
    c: 0x4332,
    d: [0x86, 0x66, 0x9a, 0xbe, 0xde, 0xa2, 0xd2, 0x4c],
};
const FRAGMENT: Id = Id {
    a: 0xf7063da8,
    b: 0x8359,
    c: 0x439c,
    d: [0x92, 0x97, 0xbb, 0xc5, 0x29, 0x9a, 0x7d, 0x87],
};
const ROOT: Id = Id {
    a: 0x620ce2a5,
    b: 0xab8f,
    c: 0x40a9,
    d: [0x86, 0xcb, 0xde, 0x3c, 0x75, 0x59, 0x9b, 0x58],
};
const INVOKE: Id = Id {
    a: 0x54fcb24b,
    b: 0xe18e,
    c: 0x47a2,
    d: [0xb4, 0xd3, 0xec, 0xcb, 0xe7, 0x75, 0x99, 0xa2],
};
const TOGGLE: Id = Id {
    a: 0x56d00bd0,
    b: 0xc4f4,
    c: 0x433c,
    d: [0xa8, 0x36, 0x1a, 0x52, 0xa5, 0x7e, 0x08, 0x92],
};
const SELECT: Id = Id {
    a: 0x2acad808,
    b: 0xb2d4,
    c: 0x452d,
    d: [0xa4, 0x07, 0x91, 0xff, 0x1a, 0xd1, 0x67, 0xb2],
};
const IDS: [Id; 6] = [SIMPLE, FRAGMENT, ROOT, INVOKE, TOGGLE, SELECT];
#[repr(C)]
struct Face {
    vtbl: *const c_void,
    owner: *mut Provider,
}
#[repr(C)]
struct Provider {
    faces: [Face; 6],
    refs: AtomicU32,
    hwnd: HWND,
    key: Option<usize>,
}
unsafe fn node(f: *mut Face) -> &'static Provider {
    &*(*f).owner
}
fn item(p: &Provider) -> Option<Item> {
    windows().get(&p.hwnd)?.items.iter().find(|i| Some(i.key) == p.key).cloned()
}
fn keys(hwnd: HWND) -> Vec<usize> {
    {
        windows()
            .get(&hwnd)
            .map(|s| s.items.iter().map(|i| i.key).collect())
            .unwrap_or_default()
    }
}
fn provider(hwnd: HWND, key: Option<usize>) -> *mut c_void {
    provider_as(hwnd, key, 0)
}
fn provider_as(hwnd: HWND, key: Option<usize>, iface: usize) -> *mut c_void {
    let mut p = Box::new(Provider {
        faces: std::array::from_fn(|i| Face {
            vtbl: table(i),
            owner: std::ptr::null_mut(),
        }),
        refs: AtomicU32::new(1),
        hwnd,
        key,
    });
    let raw = &mut *p as *mut Provider;
    for f in &mut p.faces {
        f.owner = raw;
    }
    let out = &mut p.faces[iface] as *mut Face as *mut c_void;
    let _ = Box::into_raw(p);
    out
}
unsafe extern "system" fn query(f: *mut Face, iid: *const Id, out: *mut *mut c_void) -> HRESULT {
    if f.is_null() || iid.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    *out = std::ptr::null_mut();
    let p = node(f);
    let idx = if *iid == UNKNOWN {
        Some(0)
    } else {
        IDS.iter().position(|i| *i == *iid)
    };
    let Some(i) = idx.filter(|&i| match i {
        2 => p.key.is_none(),
        3 => item(p).is_some_and(|x| x.invoke),
        4 => item(p).is_some_and(|x| x.toggle),
        5 => item(p).is_some_and(|x| x.role == LIST_ITEM),
        _ => true,
    }) else {
        return E_NOINTERFACE;
    };
    *out = &p.faces[i] as *const Face as *mut c_void;
    addref(f);
    S_OK
}
unsafe extern "system" fn addref(f: *mut Face) -> u32 {
    node(f).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(f: *mut Face) -> u32 {
    let p = node(f);
    let left = p.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw((*f).owner));
    }
    left
}
#[repr(C)]
struct Variant {
    vt: u16,
    reserved: [u16; 3],
    value: u64,
}
#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    #[cfg(test)]
    fn SysFreeString(s: *mut u16);
    #[cfg(test)]
    fn SysStringLen(s: *const u16) -> u32;
    fn SafeArrayCreateVector(vt: u16, low: i32, count: u32) -> *mut c_void;
    fn SafeArrayPutElement(a: *mut c_void, index: *const i32, value: *const c_void) -> HRESULT;
}
unsafe fn string(v: *mut Variant, s: &str) {
    (*v).vt = 8;
    (*v).value = SysAllocString(wz(s).as_ptr()) as u64;
}
unsafe fn integer(v: *mut Variant, n: i32) {
    (*v).vt = 3;
    (*v).value = n as u32 as u64;
}
unsafe fn boolean(v: *mut Variant, b: bool) {
    (*v).vt = 11;
    (*v).value = if b { 0xffff } else { 0 };
}
unsafe extern "system" fn options(_: *mut Face, out: *mut i32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = 0x22;
    S_OK
} // server-side, COM threading
unsafe extern "system" fn pattern(f: *mut Face, id: i32, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = std::ptr::null_mut();
    let iid = match id {
        10000 => INVOKE,
        10015 => TOGGLE,
        10010 => SELECT,
        _ => return S_OK,
    };
    let _ = query(f, &iid, out);
    S_OK
}
unsafe extern "system" fn property(f: *mut Face, id: i32, out: *mut Variant) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = Variant {
        vt: 0,
        reserved: [0; 3],
        value: 0,
    };
    let p = node(f);
    let it = item(p);
    if p.key.is_some() && it.is_none() {
        return GONE;
    }
    match id {
        30003 => integer(out, it.as_ref().map_or(PANE, |x| x.role)),
        30005 => string(
            out,
            &it.as_ref()
                .map(|x| x.name.clone())
                .unwrap_or_else(|| windows().get(&p.hwnd).map(|s| s.name.clone()).unwrap_or_default()),
        ),
        30008 => boolean(out, it.as_ref().is_some_and(|x| x.focused)),
        30009 => boolean(out, it.is_some()),
        30010 => boolean(out, true),
        30020 if it.is_none() => integer(out, p.hwnd as i32),
        30079 => boolean(out, it.is_some_and(|x| x.selected)),
        _ => {}
    }
    S_OK
}
unsafe extern "system" fn host(f: *mut Face, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = std::ptr::null_mut();
    if node(f).key.is_none() {
        if let Some(g) = api::<unsafe extern "system" fn(HWND, *mut *mut c_void) -> HRESULT>(b"UiaHostProviderFromHwnd\0") {
            return g(node(f).hwnd, out);
        }
    }
    S_OK
}
unsafe extern "system" fn navigate(f: *mut Face, dir: i32, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = std::ptr::null_mut();
    let p = node(f);
    let ks = keys(p.hwnd);
    // parent, next, previous, first child, last child
    let key = match (p.key, dir) {
        (None, 3) => ks.first().copied(),
        (None, 4) => ks.last().copied(),
        (Some(_), 0) => {
            *out = provider_as(p.hwnd, None, 2);
            return S_OK;
        }
        (Some(k), 2) => ks
            .iter()
            .position(|x| *x == k)
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| ks.get(n))
            .copied(),
        (Some(k), 1) => ks.iter().position(|x| *x == k).and_then(|n| ks.get(n + 1)).copied(),
        _ => None,
    };
    if let Some(k) = key {
        *out = provider_as(p.hwnd, Some(k), 1);
    }
    S_OK
}
unsafe extern "system" fn runtime(f: *mut Face, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = std::ptr::null_mut();
    let p = node(f);
    if let Some(k) = p.key {
        let a = SafeArrayCreateVector(3, 0, 2);
        if a.is_null() {
            return E_FAIL;
        }
        for (n, val) in [3i32 /*UiaAppendRuntimeId*/, k as i32].iter().enumerate() {
            let i = n as i32;
            if SafeArrayPutElement(a, &i, val as *const _ as *const c_void) != S_OK {
                return E_FAIL;
            }
        }
        *out = a;
    }
    S_OK
}
#[repr(C)]
struct UiaRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}
unsafe extern "system" fn bounds(f: *mut Face, out: *mut UiaRect) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let p = node(f);
    let r = if let Some(it) = item(p) {
        let mut pt = POINT {
            x: it.rect.left,
            y: it.rect.top,
        };
        ClientToScreen(p.hwnd, &mut pt);
        RECT {
            left: pt.x,
            top: pt.y,
            right: pt.x + it.rect.right - it.rect.left,
            bottom: pt.y + it.rect.bottom - it.rect.top,
        }
    } else if p.key.is_some() {
        return GONE;
    } else {
        let mut r = RECT::default();
        GetWindowRect(p.hwnd, &mut r);
        r
    };
    *out = UiaRect {
        x: r.left as f64,
        y: r.top as f64,
        width: (r.right - r.left) as f64,
        height: (r.bottom - r.top) as f64,
    };
    S_OK
}
unsafe extern "system" fn embedded(_: *mut Face, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = std::ptr::null_mut();
    S_OK
}
unsafe extern "system" fn set_focus(f: *mut Face) -> HRESULT {
    let p = node(f);
    if let Some(k) = p.key {
        PostMessageW(p.hwnd, WM_SELECT, k, 0);
    }
    S_OK
}
unsafe extern "system" fn fragment_root(f: *mut Face, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = provider_as(node(f).hwnd, None, 2);
    S_OK
}
unsafe extern "system" fn from_point(f: *mut Face, x: f64, y: f64, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let p = node(f);
    let mut pt = POINT { x: x as i32, y: y as i32 };
    ScreenToClient(p.hwnd, &mut pt);
    let k = {
        windows().get(&p.hwnd).and_then(|s| {
            s.items
                .iter()
                .rev()
                .find(|i| pt.x >= i.rect.left && pt.x < i.rect.right && pt.y >= i.rect.top && pt.y < i.rect.bottom)
                .map(|i| i.key)
        })
    };
    *out = provider_as(p.hwnd, k, if k.is_some() { 1 } else { 2 });
    S_OK
}
unsafe extern "system" fn get_focus(f: *mut Face, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let p = node(f);
    let k = windows().get(&p.hwnd).and_then(|s| s.focused);
    *out = k.map_or(std::ptr::null_mut(), |k| provider_as(p.hwnd, Some(k), 1));
    S_OK
}
unsafe extern "system" fn invoke(f: *mut Face) -> HRESULT {
    let p = node(f);
    match item(p) {
        Some(i) => {
            PostMessageW(p.hwnd, WM_INVOKE, i.key, 0);
            S_OK
        }
        None => GONE,
    }
}
unsafe extern "system" fn toggle(f: *mut Face) -> HRESULT {
    invoke(f)
}
unsafe extern "system" fn toggle_state(f: *mut Face, out: *mut i32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = item(node(f)).is_some_and(|i| i.pressed) as i32;
    S_OK
}
unsafe extern "system" fn select(f: *mut Face) -> HRESULT {
    set_focus(f)
}
unsafe extern "system" fn remove_selection(_: *mut Face) -> HRESULT {
    E_FAIL
}
unsafe extern "system" fn selected(f: *mut Face, out: *mut i32) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    *out = item(node(f)).is_some_and(|i| i.selected) as i32;
    S_OK
}
unsafe extern "system" fn selection_container(f: *mut Face, out: *mut *mut c_void) -> HRESULT {
    fragment_root(f, out)
}
#[repr(C)]
struct Simple {
    qi: unsafe extern "system" fn(*mut Face, *const Id, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Face) -> u32,
    drop: unsafe extern "system" fn(*mut Face) -> u32,
    options: unsafe extern "system" fn(*mut Face, *mut i32) -> HRESULT,
    pattern: unsafe extern "system" fn(*mut Face, i32, *mut *mut c_void) -> HRESULT,
    property: unsafe extern "system" fn(*mut Face, i32, *mut Variant) -> HRESULT,
    host: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> HRESULT,
}
#[repr(C)]
struct Fragment {
    qi: unsafe extern "system" fn(*mut Face, *const Id, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Face) -> u32,
    drop: unsafe extern "system" fn(*mut Face) -> u32,
    navigate: unsafe extern "system" fn(*mut Face, i32, *mut *mut c_void) -> HRESULT,
    runtime: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> HRESULT,
    bounds: unsafe extern "system" fn(*mut Face, *mut UiaRect) -> HRESULT,
    embedded: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> HRESULT,
    focus: unsafe extern "system" fn(*mut Face) -> HRESULT,
    root: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> HRESULT,
}
#[repr(C)]
struct Root {
    base: Fragment,
    point: unsafe extern "system" fn(*mut Face, f64, f64, *mut *mut c_void) -> HRESULT,
    focus: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> HRESULT,
}
#[repr(C)]
struct Invoke {
    qi: unsafe extern "system" fn(*mut Face, *const Id, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Face) -> u32,
    drop: unsafe extern "system" fn(*mut Face) -> u32,
    invoke: unsafe extern "system" fn(*mut Face) -> HRESULT,
}
#[repr(C)]
struct Toggle {
    base: Invoke,
    state: unsafe extern "system" fn(*mut Face, *mut i32) -> HRESULT,
}
#[repr(C)]
struct Select {
    base: Invoke,
    add_selection: unsafe extern "system" fn(*mut Face) -> HRESULT,
    remove: unsafe extern "system" fn(*mut Face) -> HRESULT,
    selected: unsafe extern "system" fn(*mut Face, *mut i32) -> HRESULT,
    container: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> HRESULT,
}
static SIMPLE_V: Simple = Simple {
    qi: query,
    add: addref,
    drop: release,
    options,
    pattern,
    property,
    host,
};
static FRAGMENT_V: Fragment = Fragment {
    qi: query,
    add: addref,
    drop: release,
    navigate,
    runtime,
    bounds,
    embedded,
    focus: set_focus,
    root: fragment_root,
};
static ROOT_V: Root = Root {
    base: Fragment {
        qi: query,
        add: addref,
        drop: release,
        navigate,
        runtime,
        bounds,
        embedded,
        focus: set_focus,
        root: fragment_root,
    },
    point: from_point,
    focus: get_focus,
};
static INVOKE_V: Invoke = Invoke {
    qi: query,
    add: addref,
    drop: release,
    invoke,
};
static TOGGLE_V: Toggle = Toggle {
    base: Invoke {
        qi: query,
        add: addref,
        drop: release,
        invoke: toggle,
    },
    state: toggle_state,
};
static SELECT_V: Select = Select {
    base: Invoke {
        qi: query,
        add: addref,
        drop: release,
        invoke: select,
    },
    add_selection: select,
    remove: remove_selection,
    selected,
    container: selection_container,
};
fn table(i: usize) -> *const c_void {
    match i {
        0 => &SIMPLE_V as *const _ as *const c_void,
        1 => &FRAGMENT_V as *const _ as *const c_void,
        2 => &ROOT_V as *const _ as *const c_void,
        3 => &INVOKE_V as *const _ as *const c_void,
        4 => &TOGGLE_V as *const _ as *const c_void,
        _ => &SELECT_V as *const _ as *const c_void,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::hinst;
    use std::sync::mpsc;

    unsafe extern "system" fn window(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_GETOBJECT => get_object(
                hwnd,
                wp,
                lp,
                "Reader test",
                vec![Item {
                    key: 1,
                    name: "Test button".into(),
                    role: BUTTON,
                    rect: RECT {
                        left: 2,
                        top: 2,
                        right: 30,
                        bottom: 30,
                    },
                    pressed: false,
                    toggle: false,
                    focused: false,
                    selected: false,
                    invoke: true,
                }],
            )
            .unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp)),
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                forget(hwnd);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    unsafe fn release_com(p: *mut c_void) {
        if !p.is_null() {
            let vt = *(p as *mut *const *const c_void);
            let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vt.add(2));
            f(p);
        }
    }
    #[test]
    fn reader_walks_in_order() {
        let hwnd = 0x7fff_1234;
        let one = |n: &str| Item { key: key(n), name: n.into(), role: BUTTON, rect: RECT { left: 0, top: 0, right: 9, bottom: 9 }, pressed: false, toggle: false, focused: false, selected: false, invoke: true };
        windows().insert(hwnd, Snapshot { name: "w".into(), items: vec![one("a"), one("b"), one("c")], focused: None });
        unsafe {
            let root = provider_as(hwnd, None, 1) as *mut Face;
            let go = |from: *mut Face, dir: i32| {
                let mut out = std::ptr::null_mut();
                assert_eq!(navigate(from, dir, &mut out), 0);
                out as *mut Face
            };
            let a = go(root, 3);
            let b = go(a, 1);
            let c = go(b, 1);
            assert_eq!([a, b, c].map(|f| item(node(f)).unwrap().name), ["a", "b", "c"]);
            assert!(go(c, 1).is_null() && go(a, 2).is_null());
            let back = go(c, 2);
            assert_eq!(node(back).key, Some(key("b")));
            // what closed meanwhile isn't the one that took its place
            windows().get_mut(&hwnd).unwrap().items.remove(1);
            assert_eq!(invoke(b), GONE);
            for f in [root, a, b, c, back] {
                release(f);
            }
        }
        windows().remove(&hwnd);
    }
    #[test]
    fn reader_element_from_hidden_window() {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            CoInitializeEx(std::ptr::null_mut(), 2);
            let name = wz("RmwReaderTestOnly");
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(window);
            wc.hInstance = hinst();
            wc.lpszClassName = name.as_ptr();
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                0,
                name.as_ptr(),
                name.as_ptr(),
                WS_POPUP,
                -32000,
                -32000,
                100,
                60,
                0,
                0,
                hinst(),
                std::ptr::null_mut(),
            );
            tx.send(hwnd).unwrap();
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            CoUninitialize();
        });
        let hwnd = rx.recv().unwrap();
        assert_ne!(hwnd, 0);
        unsafe {
            let hr = CoInitializeEx(std::ptr::null_mut(), 2);
            assert!(hr >= 0);
            let clsid = guid(0xff48dba4, 0x60ef, 0x4201, [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e]);
            let iid = guid(0x30cbe57d, 0xd9d0, 0x452a, [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee]);
            let mut auto: *mut c_void = std::ptr::null_mut();
            let hr = CoCreateInstance(&clsid, std::ptr::null_mut(), 1, &iid, &mut auto);
            assert_eq!(hr, 0);
            let vt = *(auto as *mut *const *const c_void);
            let from: unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT = std::mem::transmute(*vt.add(6));
            let mut element: *mut c_void = std::ptr::null_mut();
            let hr = from(auto, hwnd, &mut element);
            assert_eq!(hr, 0);
            assert!(!element.is_null());
            let ev = *(element as *mut *const *const c_void);
            let get_name: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = std::mem::transmute(*ev.add(23));
            let mut name = std::ptr::null_mut();
            assert_eq!(get_name(element, &mut name), 0);
            assert!(!name.is_null());
            let len = SysStringLen(name) as usize;
            assert_eq!(String::from_utf16_lossy(std::slice::from_raw_parts(name, len)), "Reader test");
            SysFreeString(name);
            let raw_walker: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT = std::mem::transmute(*vt.add(16));
            let mut walker: *mut c_void = std::ptr::null_mut();
            assert_eq!(raw_walker(auto, &mut walker), 0);
            let wv = *(walker as *mut *const *const c_void);
            let first: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT = std::mem::transmute(*wv.add(4));
            let next: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT = std::mem::transmute(*wv.add(6));
            let mut pending = vec![(element, 0usize)];
            let mut found = false;
            let mut checked = 0;
            while let Some((current, depth)) = pending.pop() {
                checked += 1;
                if checked > 20 {
                    if current != element {
                        release_com(current);
                    }
                    break;
                }
                if depth > 0 {
                    let cv = *(current as *mut *const *const c_void);
                    let child_name: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = std::mem::transmute(*cv.add(23));
                    let mut name = std::ptr::null_mut();
                    if child_name(current, &mut name) == 0 && !name.is_null() {
                        found = String::from_utf16_lossy(std::slice::from_raw_parts(name, SysStringLen(name) as usize)) == "Test button";
                        SysFreeString(name);
                    }
                }
                if !found && depth > 0 {
                    let mut sibling: *mut c_void = std::ptr::null_mut();
                    if next(walker, current, &mut sibling) == 0 && !sibling.is_null() {
                        pending.push((sibling, depth));
                    }
                }
                let mut child: *mut c_void = std::ptr::null_mut();
                if !found && depth < 4 && first(walker, current, &mut child) == 0 && !child.is_null() {
                    pending.push((child, depth + 1));
                }
                if current != element {
                    release_com(current);
                }
                if found {
                    break;
                }
            }
            for (p, _) in pending {
                if p != element {
                    release_com(p);
                }
            }
            release_com(walker);
            release_com(element);
            release_com(auto);
            CoUninitialize();
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
            assert!(
                found,
                "the button was not reachable through the raw UI Automation tree ({checked} elements checked)"
            );
        }
        thread.join().unwrap();
    }
}
