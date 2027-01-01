//! Safely remove a drive or device. Device I/O stays off the UI thread.
use crate::notify::{self, Action};
use crate::popmenu::{self, Icon, PItem};
use crate::sys::*;
use crate::util::{file_name, from_wz, window_pid, wz};
use core::ffi::c_void;
use std::sync::{Mutex, OnceLock};

pub const WM_READY: u32 = WM_APP + 917;
const DISK: GUID = crate::sys::guid(0x53f56307, 0xb6bf, 0x11d0, [0x94, 0xf2, 0, 0xa0, 0xc9, 0x1e, 0xfb, 0x8b]);
const NUMBER: u32 = 0x002d1080;
const QUERY: u32 = 0x002d1400;
const EJECT_MEDIA: u32 = 0x002d4808;
const LOCK: u32 = 0x00090018;
const DISMOUNT: u32 = 0x00090020;
fn external_bus(bus: u32) -> bool {
    matches!(bus, 4 | 7 | 12 | 13)
}
#[repr(C)]
struct DevInfo {
    size: u32,
    class: GUID,
    instance: u32,
    reserved: usize,
}
#[repr(C)]
struct Interface {
    size: u32,
    class: GUID,
    flags: u32,
    reserved: usize,
}
#[repr(C)]
struct DiskNumber {
    kind: u32,
    number: u32,
    partition: u32,
}
#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(class: *const GUID, enumerator: *const u16, parent: HWND, flags: u32) -> isize;
    fn SetupDiEnumDeviceInterfaces(set: isize, data: *const DevInfo, class: *const GUID, index: u32, out: *mut Interface) -> BOOL;
    fn SetupDiGetDeviceInterfaceDetailW(
        set: isize,
        iface: *const Interface,
        detail: *mut u8,
        bytes: u32,
        needed: *mut u32,
        info: *mut DevInfo,
    ) -> BOOL;
    fn SetupDiDestroyDeviceInfoList(set: isize) -> BOOL;
}
#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Get_Parent(parent: *mut u32, node: u32, flags: u32) -> u32;
    fn CM_Get_DevNode_Registry_PropertyW(node: u32, prop: u32, typ: *mut u32, data: *mut c_void, len: *mut u32, flags: u32) -> u32;
    fn CM_Request_Device_EjectW(node: u32, veto: *mut u32, name: *mut u16, len: u32, flags: u32) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetWindowsDirectoryW(path: *mut u16, len: u32) -> u32;
}
#[derive(Clone)]
pub struct Device {
    pub root: String,
    pub name: String,
    node: u32,
    optical: bool,
}
static LIST: OnceLock<Mutex<Vec<Device>>> = OnceLock::new();
fn cache() -> &'static Mutex<Vec<Device>> {
    LIST.get_or_init(|| Mutex::new(Vec::new()))
}
pub fn present() -> bool {
    cache().lock().unwrap().iter().any(|d| !d.optical)
}
/// The letter of the drive when it is made of a disc image (`diskimage.rs`).
fn image(root: &str) -> Option<char> {
    let b = root.as_bytes();
    (b.len() == 3 && b[1] == b':' && b[2] == b'\\').then(|| b[0] as char).filter(|c| crate::diskimage::is_image_drive(*c))
}
pub fn offered(root: &str) -> bool {
    image(root).is_some() || cache().lock().unwrap().iter().any(|d| d.root.eq_ignore_ascii_case(root))
}
pub fn contains(root: &str, path: &str) -> bool {
    path.get(..root.len()).is_some_and(|p| p.eq_ignore_ascii_case(root))
}
struct Handle(HANDLE);
impl Handle {
    fn open(path: &str, access: u32) -> Option<Self> {
        let h = unsafe {
            CreateFileW(
                wz(path).as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                0,
            )
        };
        (h != INVALID_HANDLE_VALUE).then_some(Self(h))
    }
    fn number(&self) -> Option<u32> {
        let mut n = DiskNumber {
            kind: 0,
            number: 0,
            partition: 0,
        };
        let mut got = 0;
        (unsafe {
            DeviceIoControl(
                self.0,
                NUMBER,
                std::ptr::null(),
                0,
                &mut n as *mut _ as *mut _,
                12,
                &mut got,
                std::ptr::null_mut(),
            )
        } != 0
            && n.kind == 7)
            .then_some(n.number)
    }
    fn external_bus(&self) -> bool {
        let query = [0u32; 3]; // StorageDeviceProperty, PropertyStandardQuery, and the byte the structure ends with
        let mut data = [0u8; 64];
        let mut got = 0;
        if unsafe {
            DeviceIoControl(
                self.0,
                QUERY,
                query.as_ptr() as *const _,
                12,
                data.as_mut_ptr() as *mut _,
                64,
                &mut got,
                std::ptr::null_mut(),
            )
        } == 0
            || got < 32
        {
            return false;
        }
        let bus = u32::from_ne_bytes(data[28..32].try_into().unwrap());
        external_bus(bus) // 1394, USB, SD, MMC
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn removable(mut node: u32) -> Option<u32> {
    for _ in 0..12 {
        let mut caps = 0u32;
        let mut len = 4;
        let mut typ = 0;
        if unsafe { CM_Get_DevNode_Registry_PropertyW(node, 0x10, &mut typ, &mut caps as *mut _ as *mut _, &mut len, 0) } == 0
            && caps & 4 != 0 // CM_DEVCAP_REMOVABLE
        {
            return Some(node);
        }
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != 0 {
            break;
        }
        node = parent;
    }
    None
}
fn disks() -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    unsafe {
        let set = SetupDiGetClassDevsW(&DISK, std::ptr::null(), 0, 0x12);
        if set == INVALID_HANDLE_VALUE {
            return out;
        }
        for i in 0..256 {
            let mut iface = Interface {
                size: std::mem::size_of::<Interface>() as u32,
                class: GUID::default(),
                flags: 0,
                reserved: 0,
            };
            if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &DISK, i, &mut iface) == 0 {
                break;
            }
            let mut needed = 0;
            SetupDiGetDeviceInterfaceDetailW(set, &iface, std::ptr::null_mut(), 0, &mut needed, std::ptr::null_mut());
            if needed < 8 || needed > 8192 {
                continue;
            }
            let mut buf = vec![0u64; (needed as usize + 7) / 8];
            *(buf.as_mut_ptr() as *mut u32) = 8;
            let mut info = DevInfo {
                size: std::mem::size_of::<DevInfo>() as u32,
                class: GUID::default(),
                instance: 0,
                reserved: 0,
            };
            if SetupDiGetDeviceInterfaceDetailW(set, &iface, buf.as_mut_ptr() as *mut u8, needed, &mut needed, &mut info) == 0 {
                continue;
            }
            let path = from_wz(std::slice::from_raw_parts(
                (buf.as_ptr() as *const u8).add(4) as *const u16,
                (needed as usize - 4) / 2,
            ));
            if let Some(h) = Handle::open(&path, 0) {
                if let Some(n) = h.number().filter(|_| h.external_bus()) {
                    out.push((n, info.instance));
                }
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}
fn label(root: &str) -> String {
    let mut buf = [0u16; 128];
    let ok = unsafe {
        GetVolumeInformationW(
            wz(root).as_ptr(),
            buf.as_mut_ptr(),
            128,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    } != 0;
    let name = if ok { from_wz(&buf) } else { String::new() };
    if name.is_empty() {
        root[..2].into()
    } else {
        format!("{} ({})", name, &root[..2])
    }
}
/// Read-only inventory. Unknown disks are never offered.
pub fn list() -> Vec<Device> {
    let nodes = disks();
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    let mut windows = [0u16; 512];
    let n = unsafe { GetWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) };
    let system = if n > 2 && (n as usize) < windows.len() {
        let dir = from_wz(&windows);
        dir.get(..2).filter(|s| s.as_bytes()[1] == b':').unwrap_or("").to_string()
    } else {
        String::new()
    };
    if system.is_empty() {
        return out;
    }
    let Some(system_number) = Handle::open(&format!(r"\\.\{}", system), 0).and_then(|h| h.number()) else {
        return out;
    };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        if root[..2].eq_ignore_ascii_case(&system) {
            continue;
        }
        let kind = unsafe { GetDriveTypeW(wz(&root).as_ptr()) };
        if kind == DRIVE_CDROM {
            out.push(Device {
                name: label(&root),
                root,
                node: 0,
                optical: true,
            });
            continue;
        }
        if kind != DRIVE_REMOVABLE && kind != DRIVE_FIXED {
            continue;
        }
        let Some(h) = Handle::open(&format!(r"\\.\{}", &root[..2]), 0) else {
            continue;
        };
        let Some(number) = h.number() else { continue };
        if number == system_number {
            continue;
        }
        if let Some(node) = nodes.iter().find(|(n, _)| *n == number).and_then(|(_, n)| removable(*n)) {
            out.push(Device {
                name: label(&root),
                root,
                node,
                optical: false,
            });
        }
    }
    out
}
/// Look again, and tell `hwnd`. Windows says several times that something changed: one look answers them all.
pub fn refresh(hwnd: HWND) {
    static ASKED: Mutex<(bool, Vec<HWND>)> = Mutex::new((false, Vec::new()));
    let mut a = ASKED.lock().unwrap();
    if !a.1.contains(&hwnd) {
        a.1.push(hwnd);
    }
    if std::mem::replace(&mut a.0, true) {
        return;
    }
    drop(a);
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let who = std::mem::take(&mut ASKED.lock().unwrap().1);
        let devices = list();
        *cache().lock().unwrap() = devices;
        for h in who {
            unsafe { PostMessageW(h, WM_READY, 0, 0) };
        }
        let mut a = ASKED.lock().unwrap();
        if a.1.is_empty() {
            a.0 = false;
            return;
        }
    });
}
pub fn menu(hwnd: HWND, x: i32, y: i32) {
    let devices = cache().lock().unwrap().clone();
    let items = devices
        .iter()
        .enumerate()
        .map(|(i, d)| PItem::new(i as u32 + 1, &d.name, Icon::Glyph('\u{E74C}')))
        .collect();
    if let Some(id) = popmenu::track(hwnd, x, y, items, &mut |_| vec![], false) {
        if let Some(d) = devices.get(id as usize - 1) {
            eject(&d.root);
        }
    }
}
/// The processes that may have a folder window on the drive.
const ROLES: [&str; 3] = ["Rusty Explorer Shell", "Rusty Explorer Files", "Rusty Explorer Standalone"];
fn release_our_windows(root: &str) -> bool {
    if !crate::fm::release_drive(root) {
        return false;
    }
    for role in ROLES {
        unsafe {
            let ipc = FindWindowW(wz(crate::notify::IPC_CLASS).as_ptr(), wz(role).as_ptr());
            if ipc == 0 || window_pid(ipc) == GetCurrentProcessId() {
                continue;
            }
            let data = wz(root);
            let packet = crate::notify::COPYDATA_STRUCT_NEW(crate::notify::COPYDATA_EJECT_RELEASE, &data);
            let mut result = 0;
            if SendMessageTimeoutW(
                ipc,
                WM_COPYDATA,
                0,
                &packet as *const COPYDATASTRUCT as isize,
                SMTO_ABORTIFHUNG,
                3000,
                &mut result,
            ) == 0
                || result == 0
            {
                return false;
            }
        }
    }
    true
}
fn remote_busy() -> bool {
    for role in ROLES {
        unsafe {
            let ipc = FindWindowW(wz(crate::notify::IPC_CLASS).as_ptr(), wz(role).as_ptr());
            if ipc == 0 || window_pid(ipc) == GetCurrentProcessId() {
                continue;
            }
            let data = [0u16];
            let packet = crate::notify::COPYDATA_STRUCT_NEW(crate::notify::COPYDATA_EJECT_BUSY, &data);
            let mut result = 0;
            if SendMessageTimeoutW(
                ipc,
                WM_COPYDATA,
                0,
                &packet as *const COPYDATASTRUCT as isize,
                SMTO_ABORTIFHUNG,
                1000,
                &mut result,
            ) == 0
                || result != 0
            {
                return true;
            }
        }
    }
    false
}
pub fn eject(root: &str) {
    let root = root.to_string();
    std::thread::spawn(move || {
        if let Some(l) = image(&root) {
            release_our_windows(&root);
            crate::diskimage::unmount(l);
            return;
        }
        let all = list();
        let Some(d) = all.iter().find(|d| d.root.eq_ignore_ascii_case(&root)) else {
            return;
        };
        if crate::transfer::active() || remote_busy() {
            notify::send_warning(
                tr!("Couldn't eject the device"),
                tr!("Wait for file transfers to finish. Click here to try again."),
                "Safely Remove Hardware",
                Action::Eject(root),
            );
            return;
        }
        // every drive of the device goes with it
        let roots: Vec<String> = all.iter().filter(|o| o.root == d.root || (!d.optical && !o.optical && o.node == d.node)).map(|o| o.root.clone()).collect();
        if !roots.iter().all(|r| release_our_windows(r)) {
            notify::send_warning(
                tr!("Couldn't eject the device"),
                tr!("The device is in use. Close open files, then click here to try again."),
                "Safely Remove Hardware",
                Action::Eject(root),
            );
            return;
        }
        let path = format!(r"\\.\{}", &d.root[..2]);
        if d.optical {
            let ok = Handle::open(&path, GENERIC_READ).is_some_and(|h| {
                let mut got = 0;
                unsafe {
                    DeviceIoControl(
                        h.0,
                        EJECT_MEDIA,
                        std::ptr::null(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &mut got,
                        std::ptr::null_mut(),
                    ) != 0
                }
            });
            if !ok {
                notify::send_warning(
                    tr!("Couldn't eject the device"),
                    tr!("The disc drive did not open. Click here to try again."),
                    "Safely Remove Hardware",
                    Action::Eject(root),
                );
            }
            return;
        }
        // Close the lock handle before Config Manager checks who still uses the device.
        for h in roots.iter().filter_map(|r| Handle::open(&format!(r"\\.\{}", &r[..2]), GENERIC_READ | GENERIC_WRITE)) {
            let mut got = 0;
            let ok = unsafe {
                DeviceIoControl(
                    h.0,
                    LOCK,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut got,
                    std::ptr::null_mut(),
                ) != 0
            };
            if ok {
                unsafe {
                    DeviceIoControl(
                        h.0,
                        DISMOUNT,
                        std::ptr::null(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &mut got,
                        std::ptr::null_mut(),
                    );
                }
            }
        }
        let mut veto = 0;
        let mut name = [0u16; 256];
        let status = unsafe { CM_Request_Device_EjectW(d.node, &mut veto, name.as_mut_ptr(), 256, 0) };
        if status == 0 && veto == 0 {
            notify::send(tr!("Safe to remove hardware"), &d.name, "Safely Remove Hardware", Action::None);
        } else {
            // (only a program or a service has a name somebody knows; the rest are ids of devices)
            let culprit = if matches!(veto, 3 | 4) { file_name(&from_wz(&name)).to_string() } else { String::new() };
            let body = if culprit.is_empty() {
                tr!("The device is in use. Close open files, then click here to try again.").to_string()
            } else {
                tf!("{0} is using the device. Close it, then click here to try again.", culprit)
            };
            notify::send_warning(
                tr!("Couldn't eject the device"),
                &body,
                "Safely Remove Hardware",
                Action::Eject(root),
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{contains, external_bus};
    #[test]
    fn drive_boundary() {
        assert!(contains("E:\\", "e:\\Pictures\\one.jpg"));
        assert!(!contains("E:\\", "F:\\Pictures"));
        assert!(!contains("E:\\", "E:relative"));
    }
    /// Only looks: how many drives this PC would offer (numbers, no names).
    #[test]
    #[ignore]
    fn look_here() {
        let l = super::list();
        println!("disks on an external bus: {}, offered: {}, optical: {}", super::disks().len(), l.iter().filter(|d| !d.optical).count(), l.iter().filter(|d| d.optical).count());
    }
    #[test]
    fn internal_buses_are_not_offered() {
        assert!(external_bus(7));
        assert!(external_bus(12));
        assert!(!external_bus(11)); // SATA
        assert!(!external_bus(17)); // NVMe
    }
}
