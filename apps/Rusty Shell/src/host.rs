//! Observations and an opt-in immersive shell experiment for a disposable VM.
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Handle = *mut c_void;
type Hwnd = Handle;
type Hkey = Handle;

const TH32CS_SNAPPROCESS: u32 = 2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const RRF_RT_STRING: u32 = 0x0000_0002 | 0x0000_0004; // REG_SZ or REG_EXPAND_SZ.
const HKCR: Hkey = 0x8000_0000usize as Hkey;
const HKLM: Hkey = 0x8000_0002usize as Hkey;
const INVALID_HANDLE_VALUE: Handle = usize::MAX as Handle;

#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    base_priority: i32,
    flags: u32,
    exe_file: [u16; 260],
}

impl ProcessEntry32W {
    fn new() -> Self {
        Self {
            size: size_of::<Self>() as u32,
            usage: 0,
            process_id: 0,
            default_heap_id: 0,
            module_id: 0,
            threads: 0,
            parent_process_id: 0,
            base_priority: 0,
            flags: 0,
            exe_file: [0; 260],
        }
    }
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    fn OpenProcess(access: u32, inherit: i32, process_id: u32) -> Handle;
    fn QueryFullProcessImageNameW(process: Handle, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
    fn GetCurrentProcessId() -> u32;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLastError() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Hwnd;
    fn GetWindowThreadProcessId(window: Hwnd, process_id: *mut u32) -> u32;
    fn GetClassNameW(window: Hwnd, name: *mut u16, count: i32) -> i32;
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn UnregisterClassW(class: *const u16, instance: Handle) -> i32;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: Handle,
        instance: Handle,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(window: Hwnd, message: u32, wp: usize, lp: isize) -> isize;
    fn DestroyWindow(window: Hwnd) -> i32;
    fn PeekMessageW(message: *mut Message, window: Hwnd, first: u32, last: u32, remove: u32) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(
        key: Hkey,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        bytes: *mut u32,
    ) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(class: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, result: *mut *mut c_void) -> i32;
    fn CoCreateFreeThreadedMarshaler(outer: *mut c_void, marshal: *mut *mut c_void) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}
impl Guid {
    const fn new(a: u32, b: u16, c: u16, d: [u8; 8]) -> Self {
        Self { a, b, c, d }
    }
    fn bytes(b: &[u8]) -> Self {
        Self {
            a: u32::from_le_bytes(b[0..4].try_into().unwrap()),
            b: u16::from_le_bytes(b[4..6].try_into().unwrap()),
            c: u16::from_le_bytes(b[6..8].try_into().unwrap()),
            d: b[8..16].try_into().unwrap(),
        }
    }
}
impl std::fmt::Display for Guid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-",
            self.a, self.b, self.c, self.d[0], self.d[1]
        )?;
        for b in &self.d[2..] {
            write!(f, "{b:02X}")?;
        }
        write!(f, "}}")
    }
}

const IID_IUNKNOWN: Guid = Guid::new(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IMARSHAL: Guid = Guid::new(3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IAGILE_OBJECT: Guid = Guid::new(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const IID_CONTROLLER: Guid = Guid::new(0xd6948331, 0xeaf5, 0x4365, [0x86, 0xac, 0xd8, 0xd1, 0xd0, 0x3b, 0x46, 0]);
const CLSID_CONTROLLER: Guid = Guid::new(0x23650f94, 0x13b8, 0x4f39, [0xb2, 0xc3, 0x81, 0x7e, 0x65, 0x64, 0xa7, 0x56]);
const IID_BEHAVIOR: Guid = Guid::new(0xac46f07f, 0x3544, 0x48d9, [0xb2, 0xd3, 0xf5, 0x7b, 0x38, 0x8a, 0xe3, 0x61]);
const IID_CREATOR: Guid = Guid::new(0x329e4902, 0xae76, 0x4a2c, [0xa5, 0x57, 0xe9, 0xc4, 0xaa, 0x2a, 0xb9, 0xd8]);
const CREATOR_APPCORE: Guid = Guid::new(0x65a04334, 0x9dd4, 0x4fa2, [0x94, 0xdb, 0xa6, 0x29, 0x22, 0xb8, 0xba, 0x24]);
const CREATOR_TWINUI: Guid = Guid::new(0xd2d94e72, 0xdcdd, 0x420a, [0xb7, 0x79, 0x19, 0x7e, 0xf7, 0x96, 0xcc, 0x85]);
const CREATOR_PCSHELL: Guid = Guid::new(0x1e35b0d0, 0x49f2, 0x4acb, [0xa9, 0xa5, 0x4d, 0x2d, 0xa8, 0x33, 0x1b, 0x02]);

#[repr(C)]
struct UnknownVtable {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct ControllerVtable {
    base: UnknownVtable,
    start: unsafe extern "system" fn(*mut c_void) -> i32,
    stop: unsafe extern "system" fn(*mut c_void) -> i32,
    set_behavior: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}
#[repr(C)]
struct CreatorVtable {
    base: UnknownVtable,
    create: unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct BehaviorVtable {
    base: UnknownVtable,
    thread_start: unsafe extern "system" fn(*mut Behavior) -> i32,
    thread_stop: unsafe extern "system" fn(*mut Behavior) -> i32,
    shell_created: unsafe extern "system" fn(*mut Behavior, *mut c_void) -> i32,
    count: unsafe extern "system" fn(*mut Behavior, *mut u32) -> i32,
    create: unsafe extern "system" fn(*mut Behavior, u32, *const Guid, *mut *mut c_void) -> i32,
    should: unsafe extern "system" fn(*mut Behavior, u32, *mut i32, *mut Guid) -> i32,
    monitor_count: unsafe extern "system" fn(*mut Behavior, i32, *mut u32) -> i32,
    monitor_create: unsafe extern "system" fn(*mut Behavior, i32, u32, *const Guid, *mut *mut c_void) -> i32,
    monitor_should: unsafe extern "system" fn(*mut Behavior, i32, u32, *mut i32) -> i32,
}

unsafe fn release(p: *mut c_void) {
    if !p.is_null() {
        ((**(p as *mut *const UnknownVtable)).release)(p);
    }
}
fn hr(label: &str, code: i32) -> String {
    format!("{label}: HRESULT 0x{:08X}", code as u32)
}

#[derive(Clone, Copy)]
struct Component {
    clsid: Guid,
    flags: u32,
}
struct Parts {
    global: Vec<Component>,
    no_monitor: Vec<Component>,
    monitor: Vec<Component>,
}

fn u16_at(b: &[u8], n: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(n..n + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], n: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(n..n + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], n: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(n..n + 8)?.try_into().ok()?))
}
fn rva_offset(b: &[u8], section: usize, count: usize, rva: u32) -> Option<usize> {
    for i in 0..count {
        let s = section.checked_add(i.checked_mul(40)?)?;
        let va = u32_at(b, s + 12)?;
        let raw_size = u32_at(b, s + 16)?;
        let raw = u32_at(b, s + 20)?;
        if rva >= va && rva - va < raw_size {
            return usize::try_from(raw.checked_add(rva - va)?).ok().filter(|&o| o < b.len());
        }
    }
    None
}
fn read_table(b: &[u8], section: usize, sections: usize, base: u64, rva: u32, count: usize) -> Result<Vec<Component>, String> {
    let mut result = Vec::with_capacity(count);
    for i in 0..count {
        let entry = rva
            .checked_add(u32::try_from(i * 32).map_err(|_| "table overflow")?)
            .ok_or("table overflow")?;
        let o = rva_offset(b, section, sections, entry).ok_or("component entry outside file")?;
        let va = u64_at(b, o).ok_or("short component entry")?;
        let guid_rva = u32::try_from(va.checked_sub(base).ok_or("invalid GUID pointer")?).map_err(|_| "invalid GUID pointer")?;
        let g = rva_offset(b, section, sections, guid_rva).ok_or("GUID outside file")?;
        let clsid = Guid::bytes(b.get(g..g + 16).ok_or("short GUID")?);
        let flags = u32_at(b, o + 8).ok_or("short component flags")?;
        if ![0, 1, 2, 4, 8].contains(&flags) || clsid == Guid::new(0, 0, 0, [0; 8]) {
            return Err(format!("unrecognized component at {i}"));
        }
        result.push(Component { clsid, flags });
    }
    Ok(result)
}
fn parts() -> Result<Parts, String> {
    let root = std::env::var_os("SystemRoot").ok_or("SystemRoot is unset")?;
    let path = std::path::Path::new(&root).join("System32").join("twinui.pcshell.dll");
    let b = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if b.get(0..2) != Some(&b"MZ"[..]) {
        return Err("not a PE file".into());
    }
    let pe = usize::try_from(u32_at(&b, 0x3c).ok_or("short DOS header")?).map_err(|_| "PE offset")?;
    if b.get(pe..pe + 4) != Some(&b"PE\0\0"[..]) {
        return Err("invalid PE signature".into());
    }
    let sections = usize::from(u16_at(&b, pe + 6).ok_or("short PE header")?);
    let timestamp = u32_at(&b, pe + 8).ok_or("short PE timestamp")?;
    let optional = pe + 24;
    let image_size = u32_at(&b, optional + 56).ok_or("short optional header")?;
    let base = u64_at(&b, optional + 24).ok_or("short image base")?;
    if b.len() != 10_268_672
        || u16_at(&b, pe + 4) != Some(0x8664)
        || u16_at(&b, optional) != Some(0x20b)
        || timestamp != 0x59290a19
        || image_size != 0x9d3000
        || base != 0x180000000
    {
        return Err("unknown twinui.pcshell.dll build; component RVAs are not trusted".into());
    }
    let section = optional + usize::from(u16_at(&b, pe + 20).ok_or("short optional size")?);
    let global = read_table(&b, section, sections, base, 0x76f5e0, 149)?;
    let no_monitor = read_table(&b, section, sections, base, 0x940f30, 2)?;
    let monitor = read_table(&b, section, sections, base, 0x940a60, 9)?;
    if global[4].clsid != Guid::new(0x50fdbb99, 0x5c92, 0x495e, [0x9e, 0x81, 0xe2, 0xc2, 0xf4, 0x8c, 0xdd, 0xae])
        || no_monitor[0].clsid != monitor[0].clsid
    {
        return Err("component table anchors differ".into());
    }
    Ok(Parts {
        global,
        no_monitor,
        monitor,
    })
}

fn known_controller_file() -> Result<(), String> {
    let root = std::env::var_os("SystemRoot").ok_or("SystemRoot is unset")?;
    let path = std::path::Path::new(&root)
        .join("System32")
        .join("windows.immersiveshell.serviceprovider.dll");
    let b = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pe = usize::try_from(u32_at(&b, 0x3c).ok_or("short controller PE header")?).map_err(|_| "PE offset")?;
    if b.len() != 987_136
        || b.get(pe..pe + 4) != Some(&b"PE\0\0"[..])
        || u32_at(&b, pe + 8) != Some(0xf21897a2)
        || u32_at(&b, pe + 24 + 56) != Some(0xf3000)
    {
        return Err("unknown controller DLL build; refusing private COM interface".into());
    }
    Ok(())
}

fn list_parts() -> Result<(), String> {
    let p = parts()?;
    for (group, list) in [("global", &p.global), ("no-monitor", &p.no_monitor), ("monitor", &p.monitor)] {
        for (i, c) in list.iter().enumerate() {
            let key = format!(r"CLSID\{}", c.clsid);
            let name = registry_string(HKCR, &key, "").unwrap_or_else(|| "<unnamed>".into());
            let dll = registry_string(HKCR, &format!(r"{key}\InprocServer32"), "").unwrap_or_else(|| "<no HKCR in-process server>".into());
            println!("{group} {i:3} {} flags {:02X} {name} [{dll}]", c.clsid, c.flags);
        }
    }
    Ok(())
}

// What the window managers of modern apps ask for before they start, and what those parts ask for in turn
// (docs/shell/1-app-host.md). Start, its hotkeys and the notifications aren't among them; snapping, Task View and the
// virtual desktops are: the part that places windows gives up without them.
const NEEDED: [usize; 44] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 13, 17, 21, 23, 24, 29, 35, 39, 40, 42, 44, 45, 58, 60, 66, 67, 68, 75, 78, 79, 80, 85, 86, 89, 90,
    96, 98, 99, 100, 101, 102, 115, 138,
];

fn selected_global(i: usize) -> bool {
    NEEDED.contains(&i)
}
fn selected_monitor(monitor: i32, i: usize) -> bool {
    if monitor == 0 {
        matches!(i, 0 | 1)
    } else {
        matches!(i, 0 | 2 | 4 | 5)
    }
}

struct Workers {
    thread: u32,
    com_init: bool,
    creators: [usize; 3],
}
#[repr(C)]
struct Behavior {
    vtable: *const BehaviorVtable,
    refs: AtomicU32,
    parts: Parts,
    workers: Mutex<Workers>,
    marshal: Mutex<usize>,
}
impl Drop for Behavior {
    fn drop(&mut self) {
        let raw = *self.marshal.get_mut().unwrap_or_else(|e| e.into_inner());
        unsafe {
            release(raw as *mut c_void);
        }
    }
}
unsafe extern "system" fn behavior_query(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() {
        return 0x80004003u32 as i32;
    }
    *out = null_mut();
    if *iid == IID_IMARSHAL {
        let marshal = match (*(this as *mut Behavior)).marshal.lock() {
            Ok(v) => *v as *mut c_void,
            Err(_) => return 0x80004005u32 as i32,
        };
        if marshal.is_null() {
            return 0x80004002u32 as i32;
        }
        let vt = *(marshal as *mut *const UnknownVtable);
        return ((*vt).query)(marshal, iid, out);
    }
    if *iid != IID_IUNKNOWN && *iid != IID_BEHAVIOR && *iid != IID_IAGILE_OBJECT {
        return 0x80004002u32 as i32;
    }
    *out = this;
    behavior_add_ref(this);
    0
}
unsafe extern "system" fn behavior_add_ref(this: *mut c_void) -> u32 {
    (*(this as *mut Behavior)).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn behavior_release(this: *mut c_void) -> u32 {
    let b = &*(this as *mut Behavior);
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut Behavior));
    }
    left
}
unsafe extern "system" fn behavior_thread_start(this: *mut Behavior) -> i32 {
    let b = &*this;
    let w = match b.workers.lock() {
        Ok(v) => v,
        Err(_) => return 0x80004005u32 as i32,
    };
    if w.thread != 0 {
        return 0x80004005u32 as i32;
    }
    drop(w);
    let init = CoInitializeEx(null_mut(), 2);
    if init < 0 && init != 0x80010106u32 as i32 {
        return init;
    }
    let mut creators = [0usize; 3];
    let classes = [CREATOR_APPCORE, CREATOR_TWINUI, CREATOR_PCSHELL];
    for (i, class) in classes.iter().enumerate() {
        let mut p = null_mut();
        let h = CoCreateInstance(class, null_mut(), 1, &IID_CREATOR, &mut p);
        if h < 0 {
            for raw in creators {
                release(raw as *mut c_void);
            }
            if init >= 0 {
                CoUninitialize();
            }
            return h;
        }
        creators[i] = p as usize;
    }
    let mut w = match b.workers.lock() {
        Ok(v) => v,
        Err(_) => {
            for raw in creators {
                release(raw as *mut c_void);
            }
            if init >= 0 {
                CoUninitialize();
            }
            return 0x80004005u32 as i32;
        }
    };
    w.creators = creators;
    w.com_init = init >= 0;
    w.thread = GetCurrentThreadId();
    0
}
unsafe extern "system" fn behavior_thread_stop(this: *mut Behavior) -> i32 {
    let b = &*this;
    let mut w = match b.workers.lock() {
        Ok(v) => v,
        Err(_) => return 0x80004005u32 as i32,
    };
    if w.thread != GetCurrentThreadId() {
        return 0x8001010eu32 as i32;
    }
    let creators = std::mem::replace(&mut w.creators, [0; 3]);
    let com_init = std::mem::replace(&mut w.com_init, false);
    w.thread = 0;
    drop(w);
    for raw in creators {
        release(raw as *mut c_void);
    }
    if com_init {
        CoUninitialize();
    }
    0
}
unsafe extern "system" fn behavior_shell_created(_: *mut Behavior, _: *mut c_void) -> i32 {
    0
}
unsafe extern "system" fn behavior_count(this: *mut Behavior, out: *mut u32) -> i32 {
    if out.is_null() {
        return 0x80004003u32 as i32;
    }
    let b = &*this;
    *out = b.parts.global.len() as u32;
    0
}
unsafe extern "system" fn behavior_should(this: *mut Behavior, index: u32, enabled: *mut i32, clsid: *mut Guid) -> i32 {
    if enabled.is_null() || clsid.is_null() {
        return 0x80004003u32 as i32;
    }
    *enabled = 0;
    *clsid = Guid::new(0, 0, 0, [0; 8]);
    let b = &*this;
    let Some(c) = b.parts.global.get(index as usize) else {
        return 0x8000000bu32 as i32;
    };
    *clsid = c.clsid;
    *enabled = if selected_global(index as usize) { 1 } else { 0 };
    0
}
unsafe fn create_component(this: *mut Behavior, c: Component, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() {
        return 0x80004003u32 as i32;
    }
    *out = null_mut();
    let w = match (*this).workers.lock() {
        Ok(v) => v,
        Err(_) => return 0x80004005u32 as i32,
    };
    if w.thread != GetCurrentThreadId() {
        return 0x8001010eu32 as i32;
    }
    let slot = match c.flags {
        2 => Some(1),
        4 => Some(0),
        8 => Some(2),
        0 => None,
        _ => return 0x80004005u32 as i32,
    };
    let p = slot.map(|i| w.creators[i] as *mut c_void);
    drop(w); // A creator may call back into the behavior.
    match p {
        Some(p) => {
            if p.is_null() {
                return 0x80004005u32 as i32;
            }
            let vt = *(p as *mut *const CreatorVtable);
            ((*vt).create)(p, &c.clsid, iid, out)
        }
        None => CoCreateInstance(&c.clsid, null_mut(), 1, iid, out),
    }
}
unsafe extern "system" fn behavior_create(this: *mut Behavior, index: u32, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    let b = &*this;
    let Some(c) = b.parts.global.get(index as usize).copied() else {
        return 0x8000000bu32 as i32;
    };
    if !selected_global(index as usize) {
        return 0x80004005u32 as i32;
    }
    create_component(this, c, iid, out)
}
unsafe extern "system" fn behavior_monitor_count(_: *mut Behavior, monitor: i32, out: *mut u32) -> i32 {
    if out.is_null() {
        return 0x80004003u32 as i32;
    }
    *out = if monitor == 0 { 2 } else { 9 };
    0
}
unsafe extern "system" fn behavior_monitor_should(this: *mut Behavior, monitor: i32, index: u32, enabled: *mut i32) -> i32 {
    if enabled.is_null() {
        return 0x80004003u32 as i32;
    }
    *enabled = 0;
    let list = if monitor == 0 {
        &(*this).parts.no_monitor
    } else {
        &(*this).parts.monitor
    };
    if index as usize >= list.len() {
        return 0x8000000bu32 as i32;
    }
    *enabled = if selected_monitor(monitor, index as usize) { 1 } else { 0 };
    0
}
unsafe extern "system" fn behavior_monitor_create(
    this: *mut Behavior,
    monitor: i32,
    index: u32,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> i32 {
    let list = if monitor == 0 {
        &(*this).parts.no_monitor
    } else {
        &(*this).parts.monitor
    };
    let Some(c) = list.get(index as usize).copied() else {
        return 0x8000000bu32 as i32;
    };
    if !selected_monitor(monitor, index as usize) {
        return 0x80004005u32 as i32;
    }
    create_component(this, c, iid, out)
}
static BEHAVIOR_VTABLE: BehaviorVtable = BehaviorVtable {
    base: UnknownVtable {
        query: behavior_query,
        add_ref: behavior_add_ref,
        release: behavior_release,
    },
    thread_start: behavior_thread_start,
    thread_stop: behavior_thread_stop,
    shell_created: behavior_shell_created,
    count: behavior_count,
    create: behavior_create,
    should: behavior_should,
    monitor_count: behavior_monitor_count,
    monitor_create: behavior_monitor_create,
    monitor_should: behavior_monitor_should,
};

#[repr(C)]
struct WndClassW {
    style: u32,
    proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    extra_class: i32,
    extra_window: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu_name: *const u16,
    class_name: *const u16,
}
#[repr(C)]
struct Message {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    x: i32,
    y: i32,
    private: u32,
}
unsafe extern "system" fn window_proc(h: Hwnd, m: u32, w: usize, l: isize) -> isize {
    DefWindowProcW(h, m, w, l)
}
struct HostWindow {
    hwnd: Hwnd,
    class: Vec<u16>,
    instance: Handle,
}
impl HostWindow {
    fn new() -> Result<Self, String> {
        let class = wide("RustyShellImmersiveHostVM");
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if instance.is_null() {
            return Err("GetModuleHandleW failed".into());
        }
        let wc = WndClassW {
            style: 0,
            proc: Some(window_proc),
            extra_class: 0,
            extra_window: 0,
            instance,
            icon: null_mut(),
            cursor: null_mut(),
            background: null_mut(),
            menu_name: std::ptr::null(),
            class_name: class.as_ptr(),
        };
        if unsafe { RegisterClassW(&wc) } == 0 {
            return Err(format!("RegisterClassW: {}", unsafe { GetLastError() }));
        }
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0x8000_0000,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            )
        };
        if hwnd.is_null() {
            let error = unsafe { GetLastError() };
            unsafe {
                UnregisterClassW(class.as_ptr(), instance);
            }
            return Err(format!("CreateWindowExW: {error}"));
        }
        Ok(Self { hwnd, class, instance })
    }
    fn claim(&self) -> Result<(), String> {
        let module = unsafe { GetModuleHandleW(wide("user32.dll").as_ptr()) };
        if module.is_null() {
            return Err("user32.dll is unavailable".into());
        }
        let address = unsafe { GetProcAddress(module, b"SetShellWindow\0".as_ptr()) };
        if address.is_null() {
            return Err("SetShellWindow export is unavailable".into());
        }
        let set: unsafe extern "system" fn(Hwnd) -> i32 = unsafe { std::mem::transmute(address) };
        if unsafe { set(self.hwnd) } == 0 {
            return Err(format!("SetShellWindow: {}", unsafe { GetLastError() }));
        }
        if unsafe { GetShellWindow() } != self.hwnd {
            return Err("shell window ownership did not change".into());
        }
        Ok(())
    }
}
impl Drop for HostWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), self.instance);
        }
    }
}
struct ComApartment;
impl ComApartment {
    fn new() -> Result<Self, String> {
        let h = unsafe { CoInitializeEx(null_mut(), 2) };
        if h < 0 {
            Err(hr("CoInitializeEx", h))
        } else {
            Ok(Self)
        }
    }
}
impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn serve(seconds: u64) -> Result<(), String> {
    if seconds == 0 || seconds > 300 {
        return Err("--seconds must be 1..300".into());
    }
    let p = parts()?;
    known_controller_file()?;
    if !unsafe { GetShellWindow() }.is_null() {
        return Err("a shell window already exists; refusing to compete with its host".into());
    }
    println!("VM experiment: claiming the shell window for {seconds} seconds");
    let _apartment = ComApartment::new()?;
    let window = HostWindow::new()?;
    window.claim()?;
    let b = Box::into_raw(Box::new(Behavior {
        vtable: &BEHAVIOR_VTABLE,
        refs: AtomicU32::new(1),
        parts: p,
        workers: Mutex::new(Workers {
            thread: 0,
            com_init: false,
            creators: [0; 3],
        }),
        marshal: Mutex::new(0),
    }));
    let mut marshal = null_mut();
    let h = unsafe { CoCreateFreeThreadedMarshaler(b.cast(), &mut marshal) };
    if h < 0 {
        unsafe {
            behavior_release(b.cast());
        }
        return Err(hr("free-threaded marshaler", h));
    }
    unsafe {
        *(*b).marshal.get_mut().unwrap() = marshal as usize;
    }
    let mut controller: *mut c_void = null_mut();
    let h = unsafe { CoCreateInstance(&CLSID_CONTROLLER, null_mut(), 1, &IID_CONTROLLER, &mut controller) };
    if h < 0 {
        unsafe {
            behavior_release(b.cast());
        }
        return Err(hr("controller activation", h));
    }
    let vt = unsafe { *(controller as *mut *const ControllerVtable) };
    let h = unsafe { ((*vt).set_behavior)(controller, b.cast()) };
    unsafe {
        behavior_release(b.cast());
    }
    if h < 0 {
        unsafe {
            release(controller);
        }
        return Err(hr("SetCreationBehavior", h));
    }
    let started = unsafe { ((*vt).start)(controller) };
    if started >= 0 {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            let mut message = Message {
                hwnd: null_mut(),
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                x: 0,
                y: 0,
                private: 0,
            };
            while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, 1) } != 0 {
                if message.message == 0x12 {
                    break;
                }
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            if message.message == 0x12 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let stopped = unsafe { ((*vt).stop)(controller) };
    unsafe {
        release(controller);
    }
    if started < 0 {
        return Err(hr("controller Start", started));
    }
    if stopped < 0 {
        return Err(hr("controller Stop", stopped));
    }
    Ok(())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn from_wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

fn registry_string(root: Hkey, subkey: &str, value: &str) -> Option<String> {
    let (subkey, value) = (wide(subkey), wide(value));
    let mut data = [0u16; 1024];
    let mut bytes = size_of::<[u16; 1024]>() as u32;
    let result = unsafe {
        RegGetValueW(
            root,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_STRING,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != 0 {
        return None;
    }
    let len = (bytes as usize / 2).min(data.len());
    Some(from_wide(&data[..len]))
}

fn session(pid: u32) -> Option<u32> {
    let mut id = 0;
    (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
}

fn process_path(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut name = [0u16; 32768];
    let mut size = name.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut size) };
    unsafe {
        CloseHandle(process);
    }
    (ok != 0).then(|| String::from_utf16_lossy(&name[..size as usize]))
}

fn processes(our_session: u32) -> Result<(), String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(format!("process snapshot failed: {}", unsafe { GetLastError() }));
    }
    let mut entry = ProcessEntry32W::new();
    let mut found = false;
    if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
        loop {
            let name = from_wide(&entry.exe_file);
            if [
                "ShellAppRuntime.exe",
                "explorer.exe",
                "CustomShellHost.exe",
                "ShellExperienceHost.exe",
                "StartMenuExperienceHost.exe",
                "ApplicationFrameHost.exe",
                "sihost.exe",
            ]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
                && session(entry.process_id) == Some(our_session)
            {
                found = true;
                println!(
                    "  {}: pid {}, parent {}, path {}",
                    name,
                    entry.process_id,
                    entry.parent_process_id,
                    process_path(entry.process_id).unwrap_or_else(|| "<access denied or exited>".into())
                );
            }
            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                let error = unsafe { GetLastError() };
                unsafe {
                    CloseHandle(snapshot);
                }
                if error != 18 {
                    return Err(format!("process enumeration failed: {error}"));
                }
                if !found {
                    println!("  no known shell processes found in this session");
                }
                return Ok(());
            }
        }
    } else {
        let error = unsafe { GetLastError() };
        unsafe {
            CloseHandle(snapshot);
        }
        if error != 18 {
            return Err(format!("process enumeration failed: {error}"));
        }
        println!("  no processes in snapshot");
        return Ok(());
    }
}

/// The default and `parts` paths never activate COM classes.
pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [command] if command == "parts" => return list_parts(),
        [command, flag, value] if command == "serve" && flag == "--seconds" => {
            let seconds = value.parse::<u64>().map_err(|_| "invalid seconds")?;
            return serve(seconds);
        }
        [] => {}
        _ => return Err("usage: host [parts | serve --seconds 1..300]".into()),
    }
    let our_pid = unsafe { GetCurrentProcessId() };
    let our_session = session(our_pid).ok_or("cannot read current session ID")?;
    let build =
        registry_string(HKLM, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").unwrap_or_else(|| "unknown".into());
    println!("Windows build {build}; session {our_session}");
    let shell = unsafe { GetShellWindow() };
    if shell.is_null() {
        println!("Shell desktop window: absent");
    } else {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(shell, &mut pid);
        }
        let mut class = [0u16; 256];
        unsafe {
            GetClassNameW(shell, class.as_mut_ptr(), class.len() as i32);
        }
        println!(
            "Shell desktop window: HWND {shell:p}, class {}, pid {}, path {}",
            from_wide(&class),
            pid,
            process_path(pid).unwrap_or_else(|| "<access denied or exited>".into())
        );
    }
    println!("Known shell processes in this session:");
    processes(our_session)?;
    for (name, clsid) in [
        ("ImmersiveShell", "{C2F03A33-21F5-47FA-B4BB-156362A2F239}"),
        ("Immersive Shell Builder", "{C71C41F1-DDAD-42DC-A8FC-F5BFC61DF957}"),
    ] {
        let key = format!(r"CLSID\{clsid}");
        let description = registry_string(HKCR, &key, "").unwrap_or_else(|| "<absent>".into());
        let server = registry_string(HKCR, &format!(r"{key}\InprocServer32"), "")
            .or_else(|| registry_string(HKCR, &format!(r"{key}\LocalServer32"), ""))
            .unwrap_or_else(|| "<no direct server registration>".into());
        println!("{name} COM registration: {description}; server {server}");
    }
    println!("ImmersiveShell QueryService: not queried (COM activation can change session state)");
    Ok(())
}
