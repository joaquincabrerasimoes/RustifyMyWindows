//! Temporary desktop automation entry for a disposable shell session.
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> Guid {
    Guid(a, b, c, d)
}
const IUNKNOWN: Guid = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IDISPATCH: Guid = guid(0x20400, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IOLE_WINDOW: Guid = guid(0x114, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const ISERVICE_PROVIDER: Guid = guid(0x6d5140c1, 0x7436, 0x11ce, [0x80, 0x34, 0, 0xaa, 0, 0x60, 0x09, 0xfa]);
const SID_TOP_BROWSER: Guid = guid(0x4c96be40, 0x915c, 0x11cf, [0x99, 0xd3, 0, 0xaa, 0, 0x4a, 0xe8, 0x37]);
const ISHELL_BROWSER: Guid = guid(0x214e2, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const ISHELL_VIEW: Guid = guid(0x214e3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IFOLDER_DUAL: Guid = guid(0xe7a1af80, 0x4d96, 0x11cf, [0x96, 0x0c, 0, 0x80, 0xc7, 0xf4, 0xee, 0x85]);
const ISHELL_DISPATCH2: Guid = guid(0xa4c6892c, 0x3ba9, 0x11d2, [0x9d, 0xea, 0, 0xc0, 0x4f, 0xb1, 0x61, 0x62]);
const CLSID_SHELL: Guid = guid(0x13709620, 0xc279, 0x11ce, [0xa4, 0x9e, 0x44, 0x45, 0x53, 0x54, 0, 0]);
const CLSID_WINDOWS: Guid = guid(0x9ba05972, 0xf6a8, 0x11cf, [0xa4, 0x42, 0, 0xa0, 0xc9, 0x0a, 0x8f, 0x39]);
const ISHELL_WINDOWS: Guid = guid(0x85cb6900, 0x4d95, 0x11cf, [0x96, 0x0c, 0, 0x80, 0xc7, 0xf4, 0xee, 0x85]);
const E_NOINTERFACE: i32 = 0x80004002u32 as i32;
const E_NOTIMPL: i32 = 0x80004001u32 as i32;
const E_POINTER: i32 = 0x80004003u32 as i32;
const DISP_UNKNOWN: i32 = 0x80020006u32 as i32;
const DISP_MEMBER: i32 = 0x80020003u32 as i32;
#[repr(C)]
#[derive(Default)]
struct Variant {
    vt: u16,
    reserved: [u16; 3],
    data: [u64; 2],
}
#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
#[repr(C)]
struct Face {
    vt: *const c_void,
    owner: *mut Desktop,
}
#[repr(C)]
struct Desktop {
    dispatch: Face,
    provider: Face,
    browser: Face,
    view: Face,
    dual: Face,
    refs: AtomicU32,
    hwnd: isize,
}
#[repr(C)]
struct Unknown {
    qi: unsafe extern "system" fn(*mut Face, *const Guid, *mut *mut c_void) -> i32,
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
struct Service {
    base: Unknown,
    query: unsafe extern "system" fn(*mut Face, *const Guid, *const Guid, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct Browser {
    base: Unknown,
    window: unsafe extern "system" fn(*mut Face, *mut isize) -> i32,
    help: unsafe extern "system" fn(*mut Face, i32) -> i32,
    insert: unsafe extern "system" fn(*mut Face, isize, *mut c_void) -> i32,
    menu: unsafe extern "system" fn(*mut Face, isize, isize, isize) -> i32,
    remove: unsafe extern "system" fn(*mut Face, isize) -> i32,
    status: unsafe extern "system" fn(*mut Face, *const u16) -> i32,
    modeless: unsafe extern "system" fn(*mut Face, i32) -> i32,
    accel: unsafe extern "system" fn(*mut Face, *mut Msg, u16) -> i32,
    browse: unsafe extern "system" fn(*mut Face, *const c_void, u32) -> i32,
    stream: unsafe extern "system" fn(*mut Face, u32, *mut *mut c_void) -> i32,
    control: unsafe extern "system" fn(*mut Face, u32, *mut isize) -> i32,
    send: unsafe extern "system" fn(*mut Face, u32, u32, usize, isize, *mut isize) -> i32,
    active: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
    activated: unsafe extern "system" fn(*mut Face, *mut Face) -> i32,
    toolbar: unsafe extern "system" fn(*mut Face, *mut c_void, u32, u32) -> i32,
}
#[repr(C)]
struct View {
    base: Unknown,
    window: unsafe extern "system" fn(*mut Face, *mut isize) -> i32,
    help: unsafe extern "system" fn(*mut Face, i32) -> i32,
    accel: unsafe extern "system" fn(*mut Face, *mut Msg) -> i32,
    modeless: unsafe extern "system" fn(*mut Face, i32) -> i32,
    activate: unsafe extern "system" fn(*mut Face, u32) -> i32,
    refresh: unsafe extern "system" fn(*mut Face) -> i32,
    create: unsafe extern "system" fn(*mut Face, *mut Face, *mut c_void, *mut c_void, *mut c_void, *mut isize) -> i32,
    destroy: unsafe extern "system" fn(*mut Face) -> i32,
    info: unsafe extern "system" fn(*mut Face, *mut c_void) -> i32,
    pages: unsafe extern "system" fn(*mut Face, u32, *mut c_void, isize) -> i32,
    save: unsafe extern "system" fn(*mut Face) -> i32,
    select: unsafe extern "system" fn(*mut Face, *const c_void, u32) -> i32,
    item: unsafe extern "system" fn(*mut Face, u32, *const Guid, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct Dual {
    dispatch: Dispatch,
    application: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
    parent: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
    folder: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> i32,
    selected: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> i32,
    focused: unsafe extern "system" fn(*mut Face, *mut *mut c_void) -> i32,
    select: unsafe extern "system" fn(*mut Face, *mut Variant, i32) -> i32,
    popup: unsafe extern "system" fn(*mut Face, *mut c_void, Variant, Variant, *mut *mut u16) -> i32,
    script: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
    options: unsafe extern "system" fn(*mut Face, *mut i32) -> i32,
}
#[repr(C)]
struct Windows {
    dispatch: Dispatch,
    count: usize,
    item: usize,
    enum_: usize,
    register: unsafe extern "system" fn(*mut c_void, *mut Face, i32, i32, *mut i32) -> i32,
    pending: usize,
    revoke: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    navigate: usize,
    activated: usize,
    find: unsafe extern "system" fn(*mut c_void, *mut Variant, *mut Variant, i32, *mut i32, i32, *mut *mut Face) -> i32,
    created: usize,
    attach: usize,
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(p: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> isize;
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *mut c_void,
    ) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn SetTimer(hwnd: isize, id: usize, ms: u32, callback: *const c_void) -> usize;
    fn KillTimer(hwnd: isize, id: usize) -> i32;
}
unsafe fn owner(face: *mut Face) -> *mut Desktop {
    (*face).owner
}
unsafe extern "system" fn qi(face: *mut Face, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    let d = owner(face);
    let p = if *iid == IUNKNOWN {
        &mut (*d).dispatch as *mut Face
    } else if *iid == IDISPATCH && (face == std::ptr::addr_of_mut!((*d).dispatch) || face == std::ptr::addr_of_mut!((*d).dual)) {
        face
    } else if *iid == ISERVICE_PROVIDER {
        &mut (*d).provider as *mut Face
    } else if *iid == ISHELL_BROWSER {
        &mut (*d).browser as *mut Face
    } else if *iid == ISHELL_VIEW {
        &mut (*d).view as *mut Face
    } else if *iid == IOLE_WINDOW && (face == std::ptr::addr_of_mut!((*d).browser) || face == std::ptr::addr_of_mut!((*d).view)) {
        face
    } else if *iid == IFOLDER_DUAL {
        &mut (*d).dual as *mut Face
    } else {
        return E_NOINTERFACE;
    };
    *out = p.cast();
    add(face);
    0
}
unsafe extern "system" fn add(face: *mut Face) -> u32 {
    (*owner(face)).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(face: *mut Face) -> u32 {
    let d = owner(face);
    let n = (*d).refs.fetch_sub(1, Ordering::Release) - 1;
    if n == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(d))
    }
    n
}
const fn unknown() -> Unknown {
    Unknown { qi, add, release }
}
unsafe extern "system" fn type_count(_: *mut Face, out: *mut u32) -> i32 {
    if out.is_null() {
        E_POINTER
    } else {
        *out = 0;
        0
    }
}
unsafe extern "system" fn type_info(_: *mut Face, _: u32, _: u32, out: *mut *mut c_void) -> i32 {
    if !out.is_null() {
        *out = null_mut()
    }
    E_NOTIMPL
}
unsafe extern "system" fn ids(_: *mut Face, _: *const Guid, names: *const *const u16, count: u32, _: u32, out: *mut i32) -> i32 {
    if names.is_null() || out.is_null() {
        return E_POINTER;
    }
    if count != 1 {
        return DISP_UNKNOWN;
    }
    let p = *names;
    if p.is_null() {
        return E_POINTER;
    }
    let mut n = 0;
    while n < 64 && *p.add(n) != 0 {
        n += 1
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
    if s.eq_ignore_ascii_case("Application") {
        *out = 0x60020000;
        0
    } else {
        DISP_UNKNOWN
    }
}
unsafe extern "system" fn invoke(
    face: *mut Face,
    id: i32,
    _: *const Guid,
    _: u32,
    flags: u16,
    _: *mut c_void,
    out: *mut Variant,
    _: *mut c_void,
    _: *mut u32,
) -> i32 {
    if id != 0x60020000 || flags & 2 == 0 {
        return DISP_MEMBER;
    }
    if out.is_null() {
        return E_POINTER;
    }
    let mut app = null_mut();
    let hr = application(face, &mut app);
    if hr >= 0 {
        *out = Variant::default();
        (*out).vt = 9;
        (*out).data[0] = app as u64
    }
    hr
}
const fn dispatch() -> Dispatch {
    Dispatch {
        base: unknown(),
        count: type_count,
        info: type_info,
        ids,
        invoke,
    }
}
unsafe extern "system" fn service(face: *mut Face, sid: *const Guid, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if sid.is_null() || iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if *sid != SID_TOP_BROWSER {
        return E_NOINTERFACE;
    }
    qi(&mut (*owner(face)).browser, iid, out)
}
unsafe extern "system" fn window(face: *mut Face, out: *mut isize) -> i32 {
    if out.is_null() {
        E_POINTER
    } else {
        *out = (*owner(face)).hwnd;
        0
    }
}
unsafe extern "system" fn help(_: *mut Face, _: i32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn insert(_: *mut Face, _: isize, _: *mut c_void) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn menu(_: *mut Face, _: isize, _: isize, _: isize) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn remove(_: *mut Face, _: isize) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn status(_: *mut Face, _: *const u16) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn modeless(_: *mut Face, _: i32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn baccel(_: *mut Face, _: *mut Msg, _: u16) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn browse(_: *mut Face, _: *const c_void, _: u32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn stream(_: *mut Face, _: u32, out: *mut *mut c_void) -> i32 {
    if !out.is_null() {
        *out = null_mut()
    }
    E_NOTIMPL
}
unsafe extern "system" fn control(_: *mut Face, _: u32, out: *mut isize) -> i32 {
    if !out.is_null() {
        *out = 0
    }
    E_NOTIMPL
}
unsafe extern "system" fn send(_: *mut Face, _: u32, _: u32, _: usize, _: isize, out: *mut isize) -> i32 {
    if !out.is_null() {
        *out = 0
    }
    E_NOTIMPL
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
unsafe extern "system" fn activated(_: *mut Face, _: *mut Face) -> i32 {
    0
}
unsafe extern "system" fn toolbar(_: *mut Face, _: *mut c_void, _: u32, _: u32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn vaccel(_: *mut Face, _: *mut Msg) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn activate(_: *mut Face, _: u32) -> i32 {
    0
}
unsafe extern "system" fn refresh(_: *mut Face) -> i32 {
    0
}
unsafe extern "system" fn create(_: *mut Face, _: *mut Face, _: *mut c_void, _: *mut c_void, _: *mut c_void, out: *mut isize) -> i32 {
    if !out.is_null() {
        *out = 0
    }
    E_NOTIMPL
}
unsafe extern "system" fn destroy(_: *mut Face) -> i32 {
    0
}
unsafe extern "system" fn info(_: *mut Face, _: *mut c_void) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn pages(_: *mut Face, _: u32, _: *mut c_void, _: isize) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn save(_: *mut Face) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn select(_: *mut Face, _: *const c_void, _: u32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn item(face: *mut Face, which: u32, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if which != 0 || iid.is_null() {
        return E_NOINTERFACE;
    }
    qi(&mut (*owner(face)).dual, iid, out)
}
unsafe extern "system" fn application(_: *mut Face, out: *mut *mut Face) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    CoCreateInstance(&CLSID_SHELL, null_mut(), 1, &IDISPATCH, out.cast())
}
unsafe extern "system" fn empty_face(_: *mut Face, out: *mut *mut Face) -> i32 {
    if !out.is_null() {
        *out = null_mut()
    }
    E_NOTIMPL
}
unsafe extern "system" fn empty_void(_: *mut Face, out: *mut *mut c_void) -> i32 {
    if !out.is_null() {
        *out = null_mut()
    }
    E_NOTIMPL
}
unsafe extern "system" fn dselect(_: *mut Face, _: *mut Variant, _: i32) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn popup(_: *mut Face, _: *mut c_void, _: Variant, _: Variant, out: *mut *mut u16) -> i32 {
    if !out.is_null() {
        *out = null_mut()
    }
    E_NOTIMPL
}
unsafe extern "system" fn options(_: *mut Face, out: *mut i32) -> i32 {
    if !out.is_null() {
        *out = 0
    }
    E_NOTIMPL
}
static DISPATCH: Dispatch = dispatch();
static SERVICE: Service = Service {
    base: unknown(),
    query: service,
};
static BROWSER: Browser = Browser {
    base: unknown(),
    window,
    help,
    insert,
    menu,
    remove,
    status,
    modeless,
    accel: baccel,
    browse,
    stream,
    control,
    send,
    active,
    activated,
    toolbar,
};
static VIEW: View = View {
    base: unknown(),
    window,
    help,
    accel: vaccel,
    modeless,
    activate,
    refresh,
    create,
    destroy,
    info,
    pages,
    save,
    select,
    item,
};
static DUAL: Dual = Dual {
    dispatch: dispatch(),
    application,
    parent: empty_face,
    folder: empty_void,
    selected: empty_void,
    focused: empty_void,
    select: dselect,
    popup,
    script: empty_face,
    options,
};
unsafe fn desktop(hwnd: isize) -> *mut Desktop {
    let d = Box::into_raw(Box::new(Desktop {
        dispatch: Face {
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
        dual: Face {
            vt: null(),
            owner: null_mut(),
        },
        refs: AtomicU32::new(1),
        hwnd,
    }));
    (*d).dispatch = Face {
        vt: &DISPATCH as *const _ as _,
        owner: d,
    };
    (*d).provider = Face {
        vt: &SERVICE as *const _ as _,
        owner: d,
    };
    (*d).browser = Face {
        vt: &BROWSER as *const _ as _,
        owner: d,
    };
    (*d).view = Face {
        vt: &VIEW as *const _ as _,
        owner: d,
    };
    (*d).dual = Face {
        vt: &DUAL as *const _ as _,
        owner: d,
    };
    d
}
unsafe fn release_any(p: *mut c_void) {
    if !p.is_null() {
        let vt = *(p as *mut *const Unknown);
        ((*vt).release)(p.cast());
    }
}
fn error(what: &str, hr: i32) -> String {
    format!("{what}: HRESULT {:08X}", hr as u32)
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
struct Apartment;
impl Apartment {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), 2) };
        if hr < 0 {
            Err(error("CoInitializeEx", hr))
        } else {
            Ok(Self)
        }
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Collection(*mut c_void);
impl Collection {
    fn new() -> Result<Self, String> {
        let mut p = null_mut();
        let hr = unsafe { CoCreateInstance(&CLSID_WINDOWS, null_mut(), 0x17, &ISHELL_WINDOWS, &mut p) };
        if hr < 0 || p.is_null() {
            Err(error("CLSID_ShellWindows", hr))
        } else {
            Ok(Self(p))
        }
    }
    fn vt(&self) -> &Windows {
        unsafe { &*(*(self.0 as *mut *const Windows)) }
    }
    fn find(&self) -> Result<Option<*mut Face>, String> {
        let mut hwnd = 0;
        let mut p = null_mut();
        let mut loc = Variant::default();
        let mut root = Variant::default();
        let hr = unsafe { (self.vt().find)(self.0, &mut loc, &mut root, 8, &mut hwnd, 1, &mut p) };
        if hr == 0 && !p.is_null() {
            return Ok(Some(p));
        }
        unsafe { release_any(p.cast()) }
        if hr == 1 || hr == 0x80070490u32 as i32 || hr == 0x80004005u32 as i32 || hr == 0 {
            return Ok(None);
        }
        Err(error("FindWindowSW", hr))
    }
}
impl Drop for Collection {
    fn drop(&mut self) {
        unsafe { release_any(self.0) }
    }
}
unsafe fn query(p: *mut Face, iid: &Guid) -> Result<*mut Face, i32> {
    let mut out = null_mut();
    let vt = &*((*p).vt as *const Unknown);
    let hr = (vt.qi)(p, iid, &mut out);
    if hr < 0 {
        Err(hr)
    } else {
        Ok(out.cast())
    }
}
fn ask(c: &Collection) -> Result<(), String> {
    let Some(d) = c.find()? else {
        println!("desktop: absent");
        return Ok(());
    };
    unsafe {
        println!("desktop: found");
        let p = match query(d, &ISERVICE_PROVIDER) {
            Ok(p) => p,
            Err(hr) => {
                release_any(d.cast());
                return Err(error("IServiceProvider", hr));
            }
        };
        release_any(d.cast());
        println!("IServiceProvider: found");
        let mut b = null_mut();
        let hr = ((&*((*p).vt as *const Service)).query)(p, &SID_TOP_BROWSER, &ISHELL_BROWSER, &mut b);
        release_any(p.cast());
        if hr < 0 {
            return Err(error("SID_STopLevelBrowser", hr));
        }
        let b = b.cast::<Face>();
        println!("IShellBrowser: found");
        let mut v = null_mut();
        let hr = ((&*((*b).vt as *const Browser)).active)(b, &mut v);
        release_any(b.cast());
        if hr < 0 {
            return Err(error("QueryActiveShellView", hr));
        }
        println!("IShellView: found");
        let mut f = null_mut();
        let hr = ((&*((*v).vt as *const View)).item)(v, 0, &IDISPATCH, &mut f);
        release_any(v.cast());
        if hr < 0 {
            return Err(error("GetItemObject", hr));
        }
        let f = f.cast::<Face>();
        println!("background IDispatch: found");
        let fd = match query(f, &IFOLDER_DUAL) {
            Ok(p) => p,
            Err(hr) => {
                release_any(f.cast());
                return Err(error("IShellFolderViewDual", hr));
            }
        };
        release_any(f.cast());
        println!("IShellFolderViewDual: found");
        let mut a = null_mut();
        let hr = ((&*((*fd).vt as *const Dual)).application)(fd, &mut a);
        release_any(fd.cast());
        if hr < 0 {
            return Err(error("get_Application", hr));
        }
        println!("Application: found");
        let shell = query(a, &ISHELL_DISPATCH2);
        release_any(a.cast());
        let shell = shell.map_err(|hr| error("IShellDispatch2", hr))?;
        release_any(shell.cast());
        println!("IShellDispatch2: found; nothing executed");
    }
    Ok(())
}
fn serve(seconds: u32, also: bool) -> Result<(), String> {
    if seconds == 0 || seconds > 4_294_967 {
        return Err("seconds must be 1..4294967".into());
    }
    let _apartment = Apartment::new()?;
    let collection = Collection::new()?;
    if !also {
        if let Some(existing) = collection.find()? {
            unsafe {
                release_any(existing.cast());
            }
            return Err("desktop already registered; use --also only in a VM".into());
        }
    }
    let class = wide("STATIC");
    let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, 0, 0, 0, null_mut()) };
    if hwnd == 0 {
        return Err("CreateWindowExW failed".into());
    }
    let desktop = unsafe { desktop(hwnd) };
    let mut cookie = 0;
    let result = unsafe { (collection.vt().register)(collection.0, &mut (*desktop).dispatch, hwnd as u32 as i32, 8, &mut cookie) };
    if result < 0 {
        unsafe {
            release(&mut (*desktop).dispatch);
            DestroyWindow(hwnd);
        }
        return Err(error("Register", result));
    }
    let timer = unsafe { SetTimer(hwnd, 1, seconds * 1000, null()) };
    if timer == 0 {
        unsafe {
            (collection.vt().revoke)(collection.0, cookie);
            release(&mut (*desktop).dispatch);
            DestroyWindow(hwnd);
        }
        return Err("SetTimer failed".into());
    }
    println!("desktop registered for {seconds} seconds");
    let mut msg = Msg {
        hwnd: 0,
        message: 0,
        wparam: 0,
        lparam: 0,
        time: 0,
        x: 0,
        y: 0,
        private: 0,
    };
    let mut loop_error = false;
    loop {
        let result = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if result < 0 {
            loop_error = true;
            break;
        }
        if result == 0 || (msg.hwnd == hwnd && msg.message == 0x113 && msg.wparam == 1) {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let revoke = unsafe {
        KillTimer(hwnd, 1);
        let result = (collection.vt().revoke)(collection.0, cookie);
        release(&mut (*desktop).dispatch);
        DestroyWindow(hwnd);
        result
    };
    if revoke < 0 {
        return Err(error("Revoke", revoke));
    }
    if loop_error {
        return Err("GetMessageW failed".into());
    }
    println!("registration revoked");
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => {
            println!(
                "GetShellWindow: {}",
                if unsafe { GetShellWindow() } == 0 { "absent" } else { "present" }
            );
            for name in ["Progman", "Shell_TrayWnd"] {
                let class = wide(name);
                println!(
                    "{name}: {}",
                    if unsafe { FindWindowW(class.as_ptr(), null()) } == 0 {
                        "absent"
                    } else {
                        "present"
                    }
                );
            }
            Ok(())
        }
        [a] if a == "ask" => {
            let _apartment = Apartment::new()?;
            ask(&Collection::new()?)
        }
        [a, b, n] if a == "serve" && b == "--seconds" => serve(n.parse().map_err(|_| "invalid seconds".to_string())?, false),
        [a, b, n, c] if a == "serve" && b == "--seconds" && c == "--also" => {
            serve(n.parse().map_err(|_| "invalid seconds".to_string())?, true)
        }
        _ => Err("usage: session [ask | serve --seconds <n> [--also]]".into()),
    }
}
