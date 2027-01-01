//! Scoped saved-Wi-Fi-key repair. The profile is restored when this command ends.
use std::ffi::c_void;
use std::collections::HashSet;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

type Handle = *mut c_void;
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Guid { a: u32, b: u16, c: u16, d: [u8; 8] }
#[repr(C)]
struct Interface { id: Guid, description: [u16; 256], state: u32 }
#[repr(C)]
struct InterfaceList { count: u32, index: u32, first: Interface }
#[repr(C)]
struct Notification { source: u32, code: u32, interface: Guid, bytes: u32, data: *const c_void }
#[repr(C)]
struct ConnectionNotice {
    mode: u32, profile: [u16; 256], ssid_len: u32, ssid: [u8; 32],
    bss: u32, security: i32, reason: u32, flags: u32,
}
#[repr(C)]
struct ConnectParams {
    mode: u32, profile: *const u16, ssid: *const c_void, bssids: *const c_void, bss: u32, flags: u32,
}
#[repr(C)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct Message { hwnd: Handle, code: u32, wparam: usize, lparam: isize, time: u32, point: Point, private: u32 }
#[repr(C)]
struct WindowClass {
    style: u32, proc: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
    class_extra: i32, window_extra: i32, instance: Handle, icon: Handle, cursor: Handle, brush: Handle,
    menu: *const u16, name: *const u16,
}
#[repr(C)]
struct CreateStruct {
    params: *mut c_void, instance: Handle, menu: Handle, parent: Handle, cy: i32, cx: i32, y: i32, x: i32,
    style: i32, name: *const u16, class: *const u16, extended: u32,
}
struct PromptState { edit: Handle, password: Vec<u16>, accepted: bool, allow_empty: bool }
struct Failure { interface: Guid, profile: String, reason: u32 }
#[repr(C)]
struct Variant { kind: u16, reserved: [u16; 3], value: [u64; 2] }
#[repr(C)]
struct Com { vt: *const UnknownVtable }
#[repr(C)]
struct UnknownVtable {
    query: unsafe extern "system" fn(*mut Com, *const Guid, *mut *mut Com) -> i32,
    add_ref: unsafe extern "system" fn(*mut Com) -> u32,
    release: unsafe extern "system" fn(*mut Com) -> u32,
}
#[repr(C)]
struct ManagerVtable {
    base: UnknownVtable, dispatch: [usize; 4],
    get_networks: unsafe extern "system" fn(*mut Com, u32, *mut *mut Com) -> i32,
}
#[repr(C)]
struct NetworksVtable {
    base: UnknownVtable, dispatch: [usize; 4], new_enum: usize,
    next: unsafe extern "system" fn(*mut Com, u32, *mut *mut Com, *mut u32) -> i32,
}
#[repr(C)]
struct NetworkVtable {
    base: UnknownVtable, dispatch: [usize; 4], name: usize, set_name: usize, description: usize, set_description: usize,
    get_id: unsafe extern "system" fn(*mut Com, *mut Guid) -> i32,
}
#[repr(C)]
struct PropertyBagVtable {
    base: UnknownVtable,
    read: unsafe extern "system" fn(*mut Com, *const u16, *mut Variant, *mut c_void) -> i32,
}
const CLSID_NETWORK_LIST_MANAGER: Guid = Guid {
    a: 0xdcb00c01, b: 0x570f, c: 0x4a9b, d: [0x8d, 0x69, 0x19, 0x9f, 0xdb, 0xa5, 0x72, 0x3b],
};
const IID_NETWORK_LIST_MANAGER: Guid = Guid {
    a: 0xdcb00000, b: 0x570f, c: 0x4a9b, d: [0x8d, 0x69, 0x19, 0x9f, 0xdb, 0xa5, 0x72, 0x3b],
};
const IID_PROPERTY_BAG: Guid = Guid {
    a: 0x55272a00, b: 0x42cb, c: 0x11ce, d: [0x81, 0x35, 0x00, 0xaa, 0x00, 0x4b, 0xb8, 0x51],
};

const _: [(); 532] = [(); std::mem::size_of::<Interface>()];
const _: [(); 40] = [(); std::mem::size_of::<Notification>()];
const _: [(); 568] = [(); std::mem::size_of::<ConnectionNotice>()];
const _: [(); 24] = [(); std::mem::size_of::<Variant>()];

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, model: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(class: *const Guid, outer: *mut c_void, context: u32, interface: *const Guid, out: *mut *mut Com) -> i32;
}
#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" { fn VariantClear(value: *mut Variant) -> i32; }
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn ShellExecuteW(hwnd: Handle, verb: *const u16, file: *const u16, params: *const u16, directory: *const u16, show: i32) -> Handle;
}

#[link(name = "wlanapi", kind = "raw-dylib")]
extern "system" {
    fn WlanOpenHandle(version: u32, reserved: *const c_void, negotiated: *mut u32, handle: *mut Handle) -> u32;
    fn WlanCloseHandle(handle: Handle, reserved: *const c_void) -> u32;
    fn WlanEnumInterfaces(handle: Handle, reserved: *const c_void, result: *mut *mut InterfaceList) -> u32;
    fn WlanGetProfile(handle: Handle, interface: *const Guid, name: *const u16, reserved: *const c_void,
        xml: *mut *mut u16, flags: *mut u32, access: *mut u32) -> u32;
    fn WlanSetProfile(handle: Handle, interface: *const Guid, flags: u32, xml: *const u16, security: *const u16,
        overwrite: i32, reserved: *const c_void, reason: *mut u32) -> u32;
    fn WlanConnect(handle: Handle, interface: *const Guid, params: *const ConnectParams, reserved: *const c_void) -> u32;
    fn WlanFreeMemory(pointer: *mut c_void);
    fn WlanRegisterNotification(handle: Handle, source: u32, ignore_duplicates: i32,
        callback: Option<unsafe extern "system" fn(*const Notification, *mut c_void)>, context: *mut c_void,
        reserved: *const c_void, previous: *mut u32) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn Sleep(milliseconds: u32);
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterClassW(class: *const WindowClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32,
        x: i32, y: i32, cx: i32, cy: i32, parent: Handle, menu: Handle, instance: Handle, params: *mut c_void) -> Handle;
    fn DefWindowProcW(hwnd: Handle, code: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn IsWindow(hwnd: Handle) -> i32;
    fn GetMessageW(message: *mut Message, hwnd: Handle, min: u32, max: u32) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, capacity: i32) -> i32;
    fn SetWindowLongPtrW(hwnd: Handle, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    fn ShowWindow(hwnd: Handle, command: i32) -> i32;
    fn UpdateWindow(hwnd: Handle) -> i32;
    fn SetFocus(hwnd: Handle) -> Handle;
}

fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain([0]).collect() }
fn value(words: &[u16]) -> String {
    String::from_utf16_lossy(&words[..words.iter().position(|&c| c == 0).unwrap_or(words.len())])
}
fn wipe(words: &mut [u16]) {
    for word in words { unsafe { std::ptr::write_volatile(word, 0); } }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}
struct Client(Handle);
impl Client {
    fn open() -> Result<Self, String> {
        let mut handle = null_mut();
        let mut negotiated = 0;
        let error = unsafe { WlanOpenHandle(2, null(), &mut negotiated, &mut handle) };
        if error != 0 || handle.is_null() { Err(format!("WlanOpenHandle failed: {error}")) } else { Ok(Self(handle)) }
    }
}
impl Drop for Client { fn drop(&mut self) { unsafe { WlanCloseHandle(self.0, null()); } } }

fn interfaces(client: &Client) -> Result<Vec<Guid>, String> {
    let mut list: *mut InterfaceList = null_mut();
    let error = unsafe { WlanEnumInterfaces(client.0, null(), &mut list) };
    if error != 0 { return Err(format!("WlanEnumInterfaces failed: {error}")); }
    if list.is_null() { return Ok(Vec::new()); }
    let mut ids = Vec::new();
    unsafe {
        let header = &*list;
        if header.count <= 128 {
            let first = &header.first as *const Interface;
            let entries = std::slice::from_raw_parts(first, header.count as usize);
            for entry in entries {
                println!("Wi-Fi adapter: {}, {}", value(&entry.description), if entry.state == 1 { "connected" } else { "not connected" });
                ids.push(entry.id);
            }
        }
        WlanFreeMemory(list.cast());
    }
    Ok(ids)
}

unsafe extern "system" fn window_proc(hwnd: Handle, code: u32, wparam: usize, lparam: isize) -> isize {
    if code == 1 {
        let create = &*(lparam as *const CreateStruct);
        SetWindowLongPtrW(hwnd, -21, create.params as isize);
        return 0;
    }
    let pointer = GetWindowLongPtrW(hwnd, -21) as *mut PromptState;
    if !pointer.is_null() {
        let state = &mut *pointer;
        if code == 0x111 && (wparam & 0xffff) == 1 {
            let mut text = vec![0u16; 128];
            let length = GetWindowTextW(state.edit, text.as_mut_ptr(), text.len() as i32);
            if length > 0 || state.allow_empty {
                text.truncate(length.max(0) as usize);
                state.password = text;
                state.accepted = true;
            } else { wipe(&mut text); }
            DestroyWindow(hwnd);
            return 0;
        }
        if code == 0x10 || (code == 0x111 && (wparam & 0xffff) == 2) {
            DestroyWindow(hwnd);
            return 0;
        }
    }
    DefWindowProcW(hwnd, code, wparam, lparam)
}

fn password_window(title: &str, allow_empty: bool) -> Result<Option<Vec<u16>>, String> {
    let class_name = wide("RustyShellWifiKey");
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = WindowClass {
        style: 0, proc: window_proc, class_extra: 0, window_extra: 0, instance,
        icon: null_mut(), cursor: null_mut(), brush: 6usize as Handle, menu: null(), name: class_name.as_ptr(),
    };
    unsafe { RegisterClassW(&class); }
    let title = wide(title);
    let mut state = PromptState { edit: null_mut(), password: Vec::new(), accepted: false, allow_empty };
    let hwnd = unsafe { CreateWindowExW(0, class_name.as_ptr(), title.as_ptr(), 0x10ca0000,
        200, 200, 390, 160, null_mut(), null_mut(), instance, (&mut state as *mut PromptState).cast()) };
    if hwnd.is_null() { return Err("could not create Wi-Fi password window".into()); }
    let edit_class = wide("EDIT");
    let button_class = wide("BUTTON");
    let empty = wide("");
    let ok = wide("Connect");
    let cancel = wide("Cancel");
    state.edit = unsafe { CreateWindowExW(0x200, edit_class.as_ptr(), empty.as_ptr(), 0x508000a0,
        16, 20, 350, 28, hwnd, null_mut(), instance, null_mut()) };
    unsafe {
        CreateWindowExW(0, button_class.as_ptr(), ok.as_ptr(), 0x50010000,
            190, 65, 84, 28, hwnd, 1usize as Handle, instance, null_mut());
        CreateWindowExW(0, button_class.as_ptr(), cancel.as_ptr(), 0x50010000,
            282, 65, 84, 28, hwnd, 2usize as Handle, instance, null_mut());
        ShowWindow(hwnd, 5);
        UpdateWindow(hwnd);
        SetFocus(state.edit);
    }
    let mut message: Message = unsafe { zeroed() };
    while unsafe { IsWindow(hwnd) } != 0 {
        let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if result <= 0 { unsafe { DestroyWindow(hwnd); } break; }
        unsafe { TranslateMessage(&message); DispatchMessageW(&message); }
    }
    if state.accepted { Ok(Some(state.password)) } else { wipe(&mut state.password); Ok(None) }
}

pub(crate) fn pairing_prompt(title: &str, needs_pin: bool) -> Result<Option<Vec<u16>>, String> {
    password_window(title, !needs_pin)
}

fn profile_xml(client: &Client, interface: &Guid, name: &str) -> Result<(Vec<u16>, u32), String> {
    let mut xml: *mut u16 = null_mut();
    let mut flags = 0u32;
    let error = unsafe { WlanGetProfile(client.0, interface, wide(name).as_ptr(), null(), &mut xml, &mut flags, null_mut()) };
    if error != 0 || xml.is_null() { return Err(format!("WlanGetProfile failed: {error}")); }
    let mut length = 0usize;
    unsafe { while length < 131072 && *xml.add(length) != 0 { length += 1; } }
    if length == 131072 { unsafe { WlanFreeMemory(xml.cast()); } return Err("Wi-Fi profile is too large".into()); }
    let copy = unsafe { std::slice::from_raw_parts(xml, length).to_vec() };
    unsafe { WlanFreeMemory(xml.cast()); }
    Ok((copy, flags & 2))
}

fn replace_tag(xml: &mut Vec<u16>, tag: &str, replacement: &[u16]) -> Result<(), String> {
    let open: Vec<u16> = format!("<{tag}>").encode_utf16().collect();
    let close: Vec<u16> = format!("</{tag}>").encode_utf16().collect();
    let start = xml.windows(open.len()).position(|part| part == open).ok_or_else(|| format!("missing {tag} in profile"))? + open.len();
    let end = xml[start..].windows(close.len()).position(|part| part == close).ok_or_else(|| format!("unclosed {tag}"))? + start;
    xml.splice(start..end, replacement.iter().copied());
    Ok(())
}
fn escaped_key(password: &[u16]) -> Vec<u16> {
    let mut result = Vec::new();
    for &word in password {
        let entity = match word {
            38 => Some("&amp;"), 60 => Some("&lt;"), 62 => Some("&gt;"),
            34 => Some("&quot;"), 39 => Some("&apos;"), _ => None,
        };
        if let Some(entity) = entity { result.extend(entity.encode_utf16()); } else { result.push(word); }
    }
    result
}
fn set_profile(client: &Client, interface: &Guid, xml: &[u16], flags: u32) -> Result<(), String> {
    let mut terminated = xml.to_vec();
    terminated.push(0);
    let mut reason = 0;
    let error = unsafe { WlanSetProfile(client.0, interface, flags, terminated.as_ptr(), null(), 1, null(), &mut reason) };
    wipe(&mut terminated);
    if error != 0 { Err(format!("WlanSetProfile failed: {error}, reason {reason:#x}")) } else { Ok(()) }
}

unsafe fn com_release(object: *mut Com) {
    if !object.is_null() {
        let vt = (*object).vt;
        ((*vt).release)(object);
    }
}
struct Apartment;
impl Apartment {
    fn open() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), 0) };
        if hr < 0 { Err(format!("CoInitializeEx failed: {hr:#x}")) } else { Ok(Self) }
    }
}
impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }

fn captive_networks() -> Result<Vec<Guid>, String> {
    let _apartment = Apartment::open()?;
    let mut manager: *mut Com = null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_NETWORK_LIST_MANAGER, null_mut(), 5, &IID_NETWORK_LIST_MANAGER, &mut manager) };
    if hr < 0 || manager.is_null() { return Err(format!("Network List Manager failed: {hr:#x}")); }
    let mut enumerator: *mut Com = null_mut();
    let vt = unsafe { (*manager).vt as *const ManagerVtable };
    let hr = unsafe { ((*vt).get_networks)(manager, 1, &mut enumerator) };
    unsafe { com_release(manager); }
    if hr < 0 || enumerator.is_null() { return Err(format!("GetNetworks failed: {hr:#x}")); }
    let mut found = Vec::new();
    let vt = unsafe { (*enumerator).vt as *const NetworksVtable };
    for _ in 0..128 {
        let mut network: *mut Com = null_mut();
        let mut count = 0u32;
        let hr = unsafe { ((*vt).next)(enumerator, 1, &mut network, &mut count) };
        if hr != 0 || count == 0 || network.is_null() {
            unsafe { com_release(network); }
            if hr < 0 { unsafe { com_release(enumerator); } return Err(format!("IEnumNetworks.Next failed: {hr:#x}")); }
            break;
        }
        let mut id = Guid { a: 0, b: 0, c: 0, d: [0; 8] };
        let network_vt = unsafe { (*network).vt as *const NetworkVtable };
        let id_hr = unsafe { ((*network_vt).get_id)(network, &mut id) };
        let mut bag: *mut Com = null_mut();
        let unknown = unsafe { (*network).vt };
        let bag_hr = unsafe { ((*unknown).query)(network, &IID_PROPERTY_BAG, &mut bag) };
        if id_hr >= 0 && bag_hr >= 0 && !bag.is_null() {
            let bag_vt = unsafe { (*bag).vt as *const PropertyBagVtable };
            for name in ["NA_InternetConnectivityV4", "NA_InternetConnectivityV6"] {
                let mut variant: Variant = unsafe { zeroed() };
                let hr = unsafe { ((*bag_vt).read)(bag, wide(name).as_ptr(), &mut variant, null_mut()) };
                if hr >= 0 && variant.kind == 23 && variant.value[0] as u32 & 1 != 0 {
                    found.push(id);
                }
                unsafe { VariantClear(&mut variant); }
            }
        }
        unsafe { com_release(bag); com_release(network); }
    }
    unsafe { com_release(enumerator); }
    found.sort_by_key(|id| (id.a, id.b, id.c, id.d));
    found.dedup();
    Ok(found)
}

fn portal_check(seen: &mut HashSet<Guid>, open: bool) -> Result<(), String> {
    for network in captive_networks()? {
        if !seen.insert(network) { continue; }
        println!("Captive portal reported by Network List Manager");
        if open {
            let launched = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(),
                wide("http://www.msftconnecttest.com/redirect").as_ptr(), null(), null(), 5) };
            if launched as usize <= 32 { return Err(format!("could not open captive portal in browser: {}", launched as usize)); }
        }
    }
    Ok(())
}
fn repair(client: &Client, failure: &Failure, seconds: u32) -> Result<(), String> {
    let (mut original, flags) = profile_xml(client, &failure.interface, &failure.profile)?;
    let mut changed = original.clone();
    let personal = ["WPA2PSK", "WPAPSK", "WPA3SAE"].iter().any(|name| {
        let marker: Vec<u16> = name.encode_utf16().collect();
        changed.windows(marker.len()).any(|part| part == marker)
    });
    if !personal {
        wipe(&mut original); wipe(&mut changed);
        return Err("this profile is not a supported personal-key profile".into());
    }
    let Some(mut password) = password_window(&format!("Update Wi-Fi password: {}", failure.profile), false)?
        else { wipe(&mut original); wipe(&mut changed); return Ok(()); };
    let mut escaped = escaped_key(&password);
    wipe(&mut password);
    let result = (|| {
        replace_tag(&mut changed, "keyMaterial", &escaped)?;
        replace_tag(&mut changed, "protected", &"false".encode_utf16().collect::<Vec<_>>())?;
        set_profile(client, &failure.interface, &changed, flags)?;
        let profile = wide(&failure.profile);
        let params = ConnectParams { mode: 0, profile: profile.as_ptr(), ssid: null(), bssids: null(), bss: 3, flags: 0 };
        let error = unsafe { WlanConnect(client.0, &failure.interface, &params, null()) };
        if error != 0 { return Err(format!("WlanConnect failed: {error}")); }
        println!("Wi-Fi connection requested; profile will be restored after {seconds} seconds");
        unsafe { Sleep(seconds * 1000); }
        Ok(())
    })();
    let restored = set_profile(client, &failure.interface, &original, flags);
    wipe(&mut original); wipe(&mut changed); wipe(&mut escaped);
    match (result, restored) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Err(error), Err(restore)) => Err(format!("{error}; profile restore: {restore}")),
    }
}

unsafe extern "system" fn on_notification(info: *const Notification, context: *mut c_void) {
    if info.is_null() || context.is_null() { return; }
    let notice = &*info;
    if notice.source != 8 || notice.code != 11 || notice.data.is_null() || notice.bytes < 568 { return; }
    let data = &*(notice.data as *const ConnectionNotice);
    // SDK wlanapi.h: KEY_MISMATCH and MSMSEC_PSK_MISMATCH_SUSPECTED.
    if !matches!(data.reason, 0x2800d | 0x48014) { return; }
    let profile = value(&data.profile);
    if profile.is_empty() { return; }
    let sender = &*(context as *const Sender<Failure>);
    let _ = sender.send(Failure { interface: notice.interface, profile, reason: data.reason });
}

pub fn run(args: &[String]) -> Result<(), String> {
    let client = Client::open()?;
    let ids = interfaces(&client)?;
    if args.is_empty() || args == ["list"] { return Ok(()); }
    if args == ["portal"] {
        return portal_check(&mut HashSet::new(), false);
    }
    if let [command, profile, flag, seconds] = args {
        if command == "repair" && flag == "--seconds" {
            let n: u32 = seconds.parse().map_err(|_| "seconds must be an integer")?;
            if !(1..=3600).contains(&n) { return Err("seconds must be in 1..3600".into()); }
            let interface = ids.first().ok_or("no Wi-Fi adapter")?;
            return repair(&client, &Failure { interface: *interface, profile: profile.clone(), reason: 0 }, n);
        }
    }
    if args.len() == 3 || args.len() == 4 {
        if args[0] == "serve" && args[1] == "--seconds"
            && (args.len() == 3 || args[3] == "--open-portals") {
            let seconds = &args[2];
            let open_portals = args.len() == 4;
            let n: u32 = seconds.parse().map_err(|_| "seconds must be an integer")?;
            if !(1..=3600).contains(&n) { return Err("seconds must be in 1..3600".into()); }
            let (sender, receiver) = mpsc::channel::<Failure>();
            let context = Box::into_raw(Box::new(sender));
            let error = unsafe { WlanRegisterNotification(client.0, 8, 1, Some(on_notification), context.cast(), null(), null_mut()) };
            if error != 0 { unsafe { drop(Box::from_raw(context)); } return Err(format!("WlanRegisterNotification failed: {error}")); }
            let end = Instant::now() + Duration::from_secs(n as u64);
            let mut result = Ok(());
            let mut portals = HashSet::new();
            let mut next_portal_check = Instant::now();
            while Instant::now() < end {
                if Instant::now() >= next_portal_check {
                    if let Err(error) = portal_check(&mut portals, open_portals) {
                        eprintln!("captive-portal check: {error}");
                    }
                    next_portal_check = Instant::now() + Duration::from_secs(2);
                }
                match receiver.recv_timeout(Duration::from_millis(200)) {
                    Ok(failure) => {
                        println!("Saved Wi-Fi key rejected (reason {:#x}); opening password window", failure.reason);
                        if let Err(error) = repair(&client, &failure, 10) { result = Err(error); break; }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
            let unsub = unsafe { WlanRegisterNotification(client.0, 0, 1, None, null_mut(), null(), null_mut()) };
            unsafe { drop(Box::from_raw(context)); }
            if unsub != 0 { return Err(format!("WLAN unsubscribe failed: {unsub}")); }
            return result;
        }
    }
    Err("usage: prompts [list | portal | serve --seconds 1..3600 [--open-portals] | repair <saved-profile> --seconds 1..3600]".into())
}
