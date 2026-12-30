//! The displays of this PC, by a name that stays the same: Windows' path of the monitor (its model and where it is
//! connected), not "\\.\DISPLAY1", which changes with what is plugged in. Battery Monitor keeps these paths and
//! Rusty Explorer's taskbar compares them with its own, so both read them here.
#![allow(dead_code, clashing_extern_declarations)]
use std::ffi::c_void;

#[repr(C)]
struct DisplayDevice {
    cb: u32,
    name: [u16; 32],
    string: [u16; 128],
    state: u32,
    id: [u16; 128],
    key: [u16; 128],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Head {
    kind: i32,
    size: u32,
    adapter: [u32; 2],
    id: u32,
}
/// DISPLAYCONFIG_TARGET_DEVICE_NAME
#[repr(C)]
struct TargetName {
    head: Head,
    flags: u32,
    tech: u32,
    maker: u16,
    product: u16,
    connector: u32,
    name: [u16; 64],
    path: [u16; 128],
}
const _: () = assert!(std::mem::size_of::<DisplayDevice>() == 840 && std::mem::size_of::<TargetName>() == 420);

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn EnumDisplayDevicesW(name: *const u16, i: u32, dd: *mut DisplayDevice, flags: u32) -> i32;
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(flags: u32, np: *mut u32, paths: *mut u8, nm: *mut u32, modes: *mut u8, topology: *mut u32) -> i32;
    fn DisplayConfigGetDeviceInfo(p: *mut c_void) -> i32;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub id: String,
    /// As Windows numbers them: 1, 2...
    pub number: usize,
    /// "DELL U2720Q"; may be empty.
    pub name: String,
}

fn string(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())])
}
/// The active devices: the outputs of the graphics cards, or the monitors of the output `of`.
fn devices(of: Option<&str>) -> Vec<DisplayDevice> {
    let name: Option<Vec<u16>> = of.map(|s| s.encode_utf16().chain([0]).collect());
    (0..64)
        .map_while(|i| unsafe {
            let mut d: DisplayDevice = std::mem::zeroed();
            d.cb = std::mem::size_of::<DisplayDevice>() as u32;
            // 1: EDD_GET_DEVICE_INTERFACE_NAME, the path in `id`
            (EnumDisplayDevicesW(name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), i, &mut d, of.is_some() as u32) != 0).then_some(d)
        })
        .filter(|d| d.state & 1 != 0)
        .collect()
}
/// The monitors that show the output "\\.\DISPLAY1": more than one when they are duplicated.
pub fn ids(output: &str) -> Vec<String> {
    let v: Vec<String> = devices(Some(output)).iter().map(|d| string(&d.id)).filter(|s| !s.is_empty()).collect();
    // (a remote session has no monitor)
    if v.is_empty() { vec![output.to_string()] } else { v }
}
/// The path and the name of each monitor in use.
fn names() -> Vec<(String, String)> {
    // QDC_ONLY_ACTIVE_PATHS; a DISPLAYCONFIG_PATH_INFO has 72 bytes, a DISPLAYCONFIG_MODE_INFO 64
    let (mut np, mut nm) = (0u32, 0u32);
    let mut paths: Vec<[u32; 18]>;
    unsafe {
        if GetDisplayConfigBufferSizes(2, &mut np, &mut nm) != 0 {
            return vec![];
        }
        paths = vec![[0; 18]; np.max(1) as usize];
        let mut modes = vec![[0u64; 8]; nm.max(1) as usize];
        if QueryDisplayConfig(2, &mut np, paths.as_mut_ptr().cast(), &mut nm, modes.as_mut_ptr().cast(), std::ptr::null_mut()) != 0 {
            return vec![];
        }
    }
    paths.truncate(np as usize);
    paths
        .iter()
        .filter_map(|p| unsafe {
            let mut t: TargetName = std::mem::zeroed();
            // DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME; the target comes after the 20 bytes of the source
            t.head = Head { kind: 2, size: std::mem::size_of::<TargetName>() as u32, adapter: [p[5], p[6]], id: p[7] };
            (DisplayConfigGetDeviceInfo((&mut t as *mut TargetName).cast()) == 0).then(|| (string(&t.path), string(&t.name).trim().to_string()))
        })
        .collect()
}
/// The displays in use, in the order of their numbers.
pub fn list() -> Vec<Display> {
    let number = |s: &str| s.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().unwrap_or(u32::MAX);
    let mut outputs: Vec<String> = devices(None).iter().map(|d| string(&d.name)).collect();
    outputs.sort_by_key(|o| number(o));
    let names = names();
    outputs
        .iter()
        .flat_map(|o| ids(o))
        .enumerate()
        .map(|(i, id)| Display { name: names.iter().find(|n| n.0.eq_ignore_ascii_case(&id)).map(|n| n.1.clone()).unwrap_or_default(), number: i + 1, id })
        .collect()
}
