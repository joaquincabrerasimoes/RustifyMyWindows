//! What the widgets ask Windows: the time in any time zone, texts of dates, and how busy the PC is.
#![allow(non_snake_case)]
use crate::reg::{self, from_wide, wz};
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct SYSTEMTIME {
    pub year: u16,
    pub month: u16,
    pub weekday: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub ms: u16,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct DynamicZone {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: SYSTEMTIME,
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: SYSTEMTIME,
    daylight_bias: i32,
    key: [u16; 128],
    no_daylight: u8,
}
#[repr(C)]
struct MemoryStatus {
    len: u32,
    load: u32,
    total: u64,
    free: u64,
    rest: [u64; 5],
}
/// In pages, but the last three.
#[repr(C)]
struct PerformanceInfo {
    size: u32,
    committed: usize,
    rest: [usize; 8],
    page: usize,
    counts: [u32; 3],
}
#[repr(C)]
struct OpenFileName {
    size: u32,
    owner: isize,
    instance: isize,
    filter: *const u16,
    custom: *mut u16,
    custom_len: u32,
    filter_index: u32,
    file: *mut u16,
    file_len: u32,
    title: *mut u16,
    title_len: u32,
    folder: *const u16,
    caption: *const u16,
    flags: u32,
    file_offset: u16,
    extension: u16,
    def_ext: *const u16,
    data: isize,
    hook: *const c_void,
    template: *const u16,
    reserved: *const c_void,
    reserved2: u32,
    flags_ex: u32,
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetSystemTime(t: *mut SYSTEMTIME);
    fn GetLocalTime(t: *mut SYSTEMTIME);
    fn SystemTimeToTzSpecificLocalTimeEx(zone: *const DynamicZone, utc: *const SYSTEMTIME, local: *mut SYSTEMTIME) -> i32;
    fn GetDateFormatEx(locale: *const u16, flags: u32, t: *const SYSTEMTIME, format: *const u16, out: *mut u16, n: i32, cal: *const u16) -> i32;
    fn GetTimeFormatEx(locale: *const u16, flags: u32, t: *const SYSTEMTIME, format: *const u16, out: *mut u16, n: i32) -> i32;
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    fn GlobalMemoryStatusEx(m: *mut MemoryStatus) -> i32;
    fn GetPhysicallyInstalledSystemMemory(kb: *mut u64) -> i32;
    fn K32GetPerformanceInfo(p: *mut PerformanceInfo, size: u32) -> i32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SystemParametersInfoW(what: u32, n: u32, data: *mut c_void, flags: u32) -> i32;
}
#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn SHLoadIndirectString(source: *const u16, out: *mut u16, n: u32, reserved: *const c_void) -> i32;
}
const SPI_GETDESKWALLPAPER: u32 = 0x73;
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn EnumDynamicTimeZoneInformation(i: u32, z: *mut DynamicZone) -> u32;
}
#[link(name = "comdlg32", kind = "raw-dylib")]
extern "system" {
    fn GetOpenFileNameW(o: *mut OpenFileName) -> i32;
}
const ZONES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones";
const TIME_NOSECONDS: u32 = 2;
const OFN_FILEMUSTEXIST: u32 = 0x1000;
const OFN_HIDEREADONLY: u32 = 4;
const OFN_NOCHANGEDIR: u32 = 8;
const OFN_EXPLORER: u32 = 0x80000;

pub struct Zone {
    raw: DynamicZone,
    /// As Windows calls it, in every language.
    pub key: String,
    /// "(UTC-03:00) Montevideo"
    pub name: String,
    /// Minutes that UTC is ahead of it, without daylight saving time.
    pub bias: i32,
}
/// Every time zone, from west to east.
pub fn zones() -> Vec<Zone> {
    let mut v = vec![];
    for i in 0..1000 {
        let mut z: DynamicZone = unsafe { std::mem::zeroed() };
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut z) } != 0 {
            break;
        }
        let key = from_wide(&z.key);
        let name = reg::reg_str(reg::HKLM, &format!(r"{ZONES}\{key}"), "Display").unwrap_or_else(|| key.clone());
        v.push(Zone { bias: z.bias, raw: z, key, name });
    }
    v.sort_by(|a, b| (-a.bias, &a.name).cmp(&(-b.bias, &b.name)));
    v
}
/// The first place in the name of a zone.
pub fn city(name: &str) -> &str {
    name.split_once(") ").map_or(name, |n| n.1).split(',').next().unwrap_or(name).trim()
}
/// The time there, or here.
pub fn now(zone: Option<&Zone>) -> SYSTEMTIME {
    let mut t = SYSTEMTIME::default();
    unsafe {
        if let Some(z) = zone {
            let mut utc = SYSTEMTIME::default();
            GetSystemTime(&mut utc);
            if SystemTimeToTzSpecificLocalTimeEx(&z.raw, &utc, &mut t) != 0 {
                return t;
            }
        }
        GetLocalTime(&mut t);
    }
    t
}
/// In the way the user has chosen in Windows: "14:05", "2:05 PM".
pub fn time_text(t: &SYSTEMTIME, seconds: bool) -> String {
    let mut b = [0u16; 64];
    unsafe { GetTimeFormatEx(std::ptr::null(), if seconds { 0 } else { TIME_NOSECONDS }, t, std::ptr::null(), b.as_mut_ptr(), 64) };
    from_wide(&b)
}
/// "Tue 29 Dec"; a format of Windows such as "ddd".
pub fn date_text(t: &SYSTEMTIME, format: &str) -> String {
    let mut b = [0u16; 96];
    unsafe { GetDateFormatEx(std::ptr::null(), 0, t, wz(format).as_ptr(), b.as_mut_ptr(), 96, std::ptr::null()) };
    from_wide(&b)
}
/// The units Windows is set to.
pub fn metric() -> bool {
    reg::reg_str(reg::HKCU, r"Control Panel\International", "iMeasure").as_deref() != Some("1")
}

#[derive(Default)]
pub struct Cpu {
    /// Idle and all the time of the processors, the last time.
    last: (u64, u64),
}
impl Cpu {
    /// How busy it was since the last time, 0 to 1.
    pub fn read(&mut self) -> f32 {
        let (mut idle, mut kernel, mut user) = (0, 0, 0);
        // (the time of the kernel has the idle one in it)
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return 0.0;
        }
        let (was, now) = (self.last, (idle, kernel + user));
        self.last = now;
        let all = now.1.saturating_sub(was.1);
        if was.1 == 0 || all == 0 {
            return 0.0;
        }
        (1.0 - now.0.saturating_sub(was.0) as f32 / all as f32).clamp(0.0, 1.0)
    }
}
/// Is this Windows a virtual machine? (A PC with Hyper-V on has a hypervisor too, but its Windows is the one that may
/// create the others.)
fn guest() -> bool {
    #[cfg(target_arch = "x86_64")]
    #[allow(unused_unsafe)]
    unsafe {
        use std::arch::x86_64::__cpuid;
        if __cpuid(1).ecx & 1 << 31 == 0 {
            return false;
        }
        let v = __cpuid(0x4000_0000);
        let hyper_v = [v.ebx, v.ecx, v.edx] == [0x7263_694D, 0x666F_736F, 0x7648_2074];
        return !hyper_v || __cpuid(0x4000_0003).ebx & 1 == 0;
    }
    #[allow(unreachable_code)]
    false
}
/// All the memory a virtual machine was set up with. The host may give it only a part of that (Dynamic Memory), and
/// Windows counts what it was given. 0: this is no virtual machine.
fn set_up() -> u64 {
    static ALL: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *ALL.get_or_init(|| {
        let mut kb = 0;
        if guest() && unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) } != 0 { kb * 1024 } else { 0 }
    })
}
/// In bytes.
pub struct Memory {
    pub used: u64,
    pub all: u64,
    /// What programs were promised, in the memory or in the page file.
    pub committed: u64,
    /// In a virtual machine: how much of `all` the host has given it so far.
    pub from_host: Option<u64>,
}
pub fn memory() -> Memory {
    let mut m = MemoryStatus { len: std::mem::size_of::<MemoryStatus>() as u32, load: 0, total: 0, free: 0, rest: [0; 5] };
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        (m.total, m.free) = (0, 0);
    }
    let mut p: PerformanceInfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<PerformanceInfo>() as u32;
    p.size = size;
    let known = unsafe { K32GetPerformanceInfo(&mut p, size) } != 0;
    let set_up = set_up();
    Memory { used: m.total.saturating_sub(m.free), all: m.total.max(set_up).max(1), committed: if known { p.committed as u64 * p.page as u64 } else { 0 }, from_host: (set_up > 0).then_some(m.total) }
}

/// Is it a file with a picture that Rusty Explorer reads?
fn is_picture(path: &str) -> bool {
    use std::io::Read;
    let mut b = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut b)).is_ok() && (b == *b"\x89PNG" || b.starts_with(b"\xFF\xD8\xFF"))
}
/// The picture on the desktop now. None: only a color.
pub fn desktop_picture() -> Option<String> {
    let mut b = [0u16; 1024];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, b.as_mut_ptr() as *mut c_void, 0) };
    let path = from_wide(&b);
    if path.is_empty() {
        return None;
    }
    if is_picture(&path) {
        return Some(path);
    }
    // of another type: Windows keeps a copy it can draw
    let copy = format!(r"{}\Microsoft\Windows\Themes\TranscodedWallpaper", std::env::var("APPDATA").ok()?);
    is_picture(&copy).then_some(copy)
}
/// The pictures that come with Windows, on this PC: the name of each group and their files.
pub fn windows_pictures() -> &'static [(String, Vec<String>)] {
    static LIST: std::sync::OnceLock<Vec<(String, Vec<String>)>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let pictures = |folder: &str| {
            let mut v: Vec<String> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path().display().to_string()).filter(|p| [".jpg", ".jpeg", ".png"].iter().any(|e| p.to_lowercase().ends_with(e))).collect();
            v.sort();
            v.truncate(12);
            v
        };
        // a theme has the name of the pictures of its folder
        let themes: Vec<(String, String)> = std::fs::read_dir(format!(r"{windows}\Resources\Themes")).into_iter().flatten().flatten().filter(|f| f.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("theme"))).filter_map(|f| theme(&std::fs::read(f.path()).ok()?)).collect();
        let folder = format!(r"{windows}\Web\Wallpaper");
        let mut names: Vec<String> = std::fs::read_dir(&folder).into_iter().flatten().flatten().filter(|f| f.path().is_dir()).map(|f| f.file_name().to_string_lossy().into_owned()).collect();
        // Windows' own first
        names.sort_by_key(|n| (!n.eq_ignore_ascii_case("Windows"), n.to_lowercase()));
        names.truncate(12);
        let mut v = vec![];
        for n in names {
            let inside = format!(r"\wallpaper\{}\", n.to_lowercase());
            let name = themes.iter().find(|t| !n.eq_ignore_ascii_case("Windows") && t.1.contains(&inside)).map(|t| t.0.clone());
            v.push((name.unwrap_or_else(|| n.clone()), pictures(&format!(r"{folder}\{n}"))));
        }
        v.push((tr!("Lock screen").to_string(), pictures(&format!(r"{windows}\Web\Screen"))));
        v.retain(|g| !g.1.is_empty());
        v
    })
}
/// The name of a theme and its picture, in small letters.
fn theme(file: &[u8]) -> Option<(String, String)> {
    // (of one or two bytes a letter: what is looked for is plain)
    let text: String = file.iter().filter(|b| b.is_ascii() && **b != 0).map(|b| *b as char).collect();
    let value = |key: &str| text.lines().find_map(|l| l.split_once('=').filter(|k| k.0.trim().eq_ignore_ascii_case(key)).map(|k| k.1.trim().to_string()));
    let (name, picture) = (value("DisplayName")?, value("Wallpaper")?.to_lowercase());
    let mut b = [0u16; 128];
    let known = name.starts_with('@') && unsafe { SHLoadIndirectString(wz(&name).as_ptr(), b.as_mut_ptr(), 128, std::ptr::null()) } >= 0;
    let name = if known { from_wide(&b) } else { name };
    (!name.is_empty() && !name.starts_with('@')).then_some((name, picture))
}

/// Ask for a picture. Waits for the answer: on a thread of its own.
pub fn pick_picture() -> Option<String> {
    let mut file = [0u16; 2048];
    let filter: Vec<u16> = format!("{}\0*.jpg;*.jpeg;*.png\0\0", tr!("Pictures")).encode_utf16().collect();
    let caption = wz(tr!("Choose a picture for the puzzle"));
    let mut o: OpenFileName = unsafe { std::mem::zeroed() };
    o.size = std::mem::size_of::<OpenFileName>() as u32;
    o.filter = filter.as_ptr();
    o.file = file.as_mut_ptr();
    o.file_len = file.len() as u32;
    o.caption = caption.as_ptr();
    o.flags = OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_EXPLORER;
    (unsafe { GetOpenFileNameW(&mut o) } != 0).then(|| from_wide(&file))
}
