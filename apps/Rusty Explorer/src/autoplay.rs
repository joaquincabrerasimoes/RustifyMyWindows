//! AutoPlay: what happens when a drive, card, disc, phone or camera arrives, as chosen in
//! Settings > AutoPlay (cpanel/native/devices.rs). explorer.exe does this in Windows.
//! The taskbar passes on the arrivals; a thread looks at what is on the media and opens the
//! folder, runs the chosen program or asks with a notification. Programs named in an
//! autorun.inf never run.
use crate::cpanel::{autoplay_choices as choices, AUTOPLAY, AUTOPLAY_CHOSEN as CHOSEN};
use crate::notify::{self, Action};
use crate::quick::winrt::iid;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// To the taskbar (lParam: a boxed `Ui`): what has to happen on its thread.
pub const WM_APP_AUTOPLAY: u32 = WM_APP + 911;
pub enum Ui {
    Open(String),
    Choose(Arc<Ask>),
}

/// The drive or device that arrived.
#[derive(Clone, Debug)]
pub enum Target {
    /// "E:\"
    Drive(String),
    /// Device interface path of a phone, camera or player.
    Device(String),
}
/// A question for the user: what to do with it.
#[derive(Debug)]
pub struct Ask {
    target: Target,
    /// (handler, text)
    choices: Vec<(String, String)>,
}

enum Ev {
    Arrived(u32),
    Gone(u32),
    Device(String),
}
static WORKER: Mutex<Option<Sender<Ev>>> = Mutex::new(None);

const OPEN_FOLDER: &str = "MSOpenFolder";
const OPEN_DEVICE: &str = "MSWPDShellNamespaceHandler";
const PROMPT: &str = "MSPromptEachTime";
const NOTHING: &str = "MSTakeNoAction";
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const POLICIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

// ------------------------------------------------------------------ arrivals
#[repr(C)]
struct DevInterface {
    size: u32,
    devtype: u32,
    reserved: u32,
    class: GUID,
    name: [u16; 1],
}
/// GUID_DEVINTERFACE_WPD
const WPD: GUID = iid("6ac27878-a6fa-4155-ba85-f98f491d4f33");

#[repr(C)]
#[derive(Clone, Copy)]
struct PropKey(GUID, u32);
const INSTANCE_ID: PropKey = PropKey(iid("78c34fc8-104a-4aca-9ea4-524d52996e57"), 256);
const CONTAINER_ID: PropKey = PropKey(iid("8c7ed206-3f8a-4827-b3ab-ae9e1faefc6c"), 2);
const FRIENDLY_NAME: PropKey = PropKey(iid("a45c254e-df1c-4efd-8020-67d146a850e0"), 14);
const NAME: PropKey = PropKey(iid("b725f130-47ef-101a-a5f1-02608c9eebac"), 10);

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterDeviceNotificationW(h: HANDLE, filter: *const c_void, flags: u32) -> *mut c_void;
}
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Get_Device_Interface_PropertyW(path: *const u16, key: *const PropKey, t: *mut u32, buf: *mut u8, n: *mut u32, flags: u32) -> u32;
    fn CM_Locate_DevNodeW(dev: *mut u32, id: *const u16, flags: u32) -> u32;
    fn CM_Get_DevNode_PropertyW(dev: u32, key: *const PropKey, t: *mut u32, buf: *mut u8, n: *mut u32, flags: u32) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> BOOL;
    fn WTSGetActiveConsoleSessionId() -> u32;
    fn SetThreadErrorMode(mode: u32, old: *mut u32) -> BOOL;
    fn GetVolumeNameForVolumeMountPointW(root: *const u16, out: *mut u16, n: u32) -> BOOL;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CLSIDFromString(s: *const u16, out: *mut GUID) -> HRESULT;
    fn CLSIDFromProgID(s: *const u16, out: *mut GUID) -> HRESULT;
}

/// `hwnd`: the main taskbar, which passes WM_DEVICECHANGE on.
pub fn start(hwnd: HWND) {
    let filter = DevInterface { size: std::mem::size_of::<DevInterface>() as u32, devtype: 5 /*DBT_DEVTYP_DEVICEINTERFACE*/, reserved: 0, class: WPD, name: [0] };
    if unsafe { RegisterDeviceNotificationW(hwnd, &filter as *const _ as *const c_void, 0) }.is_null() {
        warn!("autoplay: phones and cameras won't be noticed: {}", last_error());
    }
    let mut w = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if w.is_none() {
        let (tx, rx) = channel();
        if std::thread::Builder::new().name("autoplay".into()).spawn(move || worker(rx)).is_ok() {
            *w = Some(tx);
        }
    }
}
/// WM_DEVICECHANGE on the main taskbar.
pub fn on_device_change(wp: usize, lp: isize) {
    if lp == 0 || !matches!(wp, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE) {
        return;
    }
    let arrived = wp == DBT_DEVICEARRIVAL;
    let ev = unsafe {
        let p = lp as *const u32;
        match *p.add(1) {
            // DEV_BROADCAST_VOLUME: the letters, then the flags (2 = network)
            2 if (*p.add(4) as u16) & 2 == 0 => {
                let mask = *p.add(3);
                if arrived { Ev::Arrived(mask) } else { Ev::Gone(mask) }
            }
            5 if arrived && (*(lp as *const DevInterface)).class == WPD => Ev::Device(from_ptr((lp as *const u16).add(14))),
            _ => return,
        }
    };
    if let Some(tx) = WORKER.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(ev);
    }
}

fn worker(rx: Receiver<Ev>) {
    com_init();
    // no "insert a disk" messages
    unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, std::ptr::null_mut()) };
    // what was there at sign-in; empty card readers and disc drives aren't
    let drives = unsafe { GetLogicalDrives() };
    let mut known = (0..26).filter(|i| drives & 1 << i != 0 && (!matches!(drive_type(*i), 2 | DRIVE_CDROM) || label(&root(*i)).is_some())).fold(0u32, |m, i| m | 1 << i);
    let mut devices: HashMap<String, Instant> = HashMap::new();
    while let Ok(ev) = rx.recv() {
        match ev {
            Ev::Gone(mask) => known &= !mask,
            Ev::Arrived(mask) => {
                for i in (0..26).filter(|i| mask & 1 << i != 0) {
                    if known & 1 << i == 0 {
                        known |= 1 << i;
                        let _ = std::panic::catch_unwind(|| drive(i));
                    }
                }
            }
            Ev::Device(path) => {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| device(&path, &mut devices)));
            }
        }
    }
}

/// AutoPlay is on, and this is the session at the screen.
fn wanted() -> bool {
    if reg_get_dword(HKEY_CURRENT_USER, AUTOPLAY, "DisableAutoplay").unwrap_or(0) != 0 {
        return false;
    }
    unsafe {
        // holding Shift skips it
        if GetAsyncKeyState(VK_SHIFT) < 0 {
            return false;
        }
        let mut session = 0;
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session);
        session == WTSGetActiveConsoleSessionId() || GetSystemMetrics(0x1000 /*SM_REMOTESESSION*/) != 0
    }
}
/// A policy, where the PC's comes before the user's.
fn policy(key: &str, value: &str) -> Option<u32> {
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].iter().find_map(|r| reg_get_dword(*r, key, value))
}
/// NoDriveTypeAutoRun (a bit for each GetDriveType value) and NoDriveAutoRun (a bit for each letter).
fn forbidden(types: Option<u32>, letters: Option<u32>, dtype: u32, letter: u32) -> bool {
    // 0x91: Windows' default, for unknown and network drives
    types.unwrap_or(0x91) & 1 << dtype != 0 || letters.unwrap_or(0) & 1 << letter != 0
}

// ------------------------------------------------------------------ drives, cards, discs
fn root(i: u32) -> String {
    format!("{}:\\", (b'A' + i as u8) as char)
}
fn drive_type(i: u32) -> u32 {
    unsafe { GetDriveTypeW(wz(&root(i)).as_ptr()) }
}
/// The volume's name; None when there is nothing readable in the drive.
fn label(root: &str) -> Option<String> {
    let mut name = [0u16; 261];
    let ok = unsafe { GetVolumeInformationW(wz(root).as_ptr(), name.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
    (ok != 0).then(|| from_wz(&name))
}
/// Send a control code to the drive; the bytes of the answer.
fn ask_drive(i: u32, access: u32, code: u32, input: &[u32], out: &mut [u8]) -> Option<usize> {
    unsafe {
        let h = CreateFileW(wz(&format!("\\\\.\\{}:", (b'A' + i as u8) as char)).as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null_mut(), 3 /*OPEN_EXISTING*/, 0, 0);
        if h == -1 {
            return None;
        }
        let mut n = 0u32;
        let ok = DeviceIoControl(h, code, input.as_ptr() as *const c_void, input.len() as u32 * 4, out.as_mut_ptr() as *mut c_void, out.len() as u32, &mut n, std::ptr::null_mut());
        CloseHandle(h);
        (ok != 0).then_some(n as usize)
    }
}
/// A fixed disk that comes and goes: USB and the like. Cloud drives, containers and new
/// partitions aren't.
fn external(i: u32) -> bool {
    let mut d = [0u8; 1024];
    // IOCTL_STORAGE_QUERY_PROPERTY: STORAGE_DEVICE_DESCRIPTOR.BusType (1394, USB, SD, MMC)
    if ask_drive(i, 0, 0x2D_1400, &[0, 0, 0], &mut d).is_some_and(|n| n >= 32) && matches!(d[28], 4 | 7 | 12 | 13) {
        return true;
    }
    // IOCTL_STORAGE_GET_HOTPLUG_INFO: DeviceHotplug
    ask_drive(i, 0, 0x2D_0C14, &[], &mut d).is_some_and(|n| n >= 8) && d[6] != 0
}
/// The event of a blank disc.
fn blank_disc(i: u32) -> Option<&'static str> {
    let mut b = [0u8; 2048];
    // a disc with a table of contents isn't blank
    if ask_drive(i, GENERIC_READ, 0x2_4000 /*IOCTL_CDROM_READ_TOC*/, &[], &mut b).is_some() {
        return None;
    }
    // IOCTL_CDROM_GET_CONFIGURATION, only the current features: GET_CONFIGURATION_HEADER.CurrentProfile
    let n = ask_drive(i, GENERIC_READ, 0x2_4058, &[0, 1, 0, 0, 0, 0], &mut b)?;
    if n < 8 { None } else { blank_event(u16::from_be_bytes([b[6], b[7]])) }
}
fn blank_event(profile: u16) -> Option<&'static str> {
    match profile {
        0x09 | 0x0A => Some("HandleCDBurningOnArrival"),
        0x11..=0x16 | 0x1A | 0x1B | 0x2A | 0x2B => Some("HandleDVDBurningOnArrival"),
        0x41..=0x43 => Some("HandleBDBurningOnArrival"),
        _ => None,
    }
}
/// The event of a disc made for a player, from the names in its root.
fn disc_event(names: &[String]) -> Option<&'static str> {
    let has = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n));
    let tracks = names.iter().any(|n| ext_of(n).trim_start_matches('.').eq_ignore_ascii_case("cda"));
    if has("BDMV") {
        Some("PlayBluRayOnArrival")
    } else if has("VIDEO_TS") {
        Some("PlayDVDMovieOnArrival")
    } else if has("AUDIO_TS") {
        Some("PlayDVDAudioOnArrival")
    } else if has("SVCD") {
        Some("PlaySuperVideoCDMovieOnArrival")
    } else if has("VCD") {
        Some("PlayVideoCDMovieOnArrival")
    } else if tracks {
        Some(if has("CDPLUS") { "PlayEnhancedCDOnArrival" } else { "PlayCDAudioOnArrival" })
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Content {
    Other,
    Pictures,
    Video,
    Music,
    Mixed,
}
impl Content {
    fn event(self) -> Option<&'static str> {
        match self {
            Content::Other => None,
            Content::Pictures => Some("ShowPicturesOnArrival"),
            Content::Video => Some("PlayVideoFilesOnArrival"),
            Content::Music => Some("PlayMusicFilesOnArrival"),
            Content::Mixed => Some("MixedContentOnArrival"),
        }
    }
    fn of(name: &str) -> Content {
        match ext_of(name).trim_start_matches('.').to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "jpe" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "heif" | "avif" | "jxl" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "pef" | "srw" => Content::Pictures,
            "mp4" | "m4v" | "mov" | "avi" | "mkv" | "wmv" | "mpg" | "mpeg" | "mts" | "m2ts" | "3gp" | "3g2" | "webm" | "flv" | "vob" | "asf" => Content::Video,
            "mp3" | "wma" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "aif" | "aiff" | "mid" | "midi" => Content::Music,
            _ => Content::Other,
        }
    }
    /// From how many files of each kind there are.
    fn mostly(other: u32, pictures: u32, video: u32, music: u32) -> Content {
        let media = [(pictures, Content::Pictures), (video, Content::Video), (music, Content::Music)];
        let mut kinds = media.iter().filter(|x| x.0 > 0);
        match (kinds.next(), kinds.next()) {
            (None, _) => Content::Other,
            (Some(x), None) if x.0 >= other => x.1,
            _ => Content::Mixed,
        }
    }
}
/// What is on the drive, from a look at its first folders: at most 4 levels, 3000 files, 3 seconds.
fn content(root: &str) -> Content {
    use std::os::windows::fs::MetadataExt;
    let end = Instant::now() + Duration::from_secs(3);
    let mut todo = std::collections::VecDeque::from([(std::path::PathBuf::from(root), 0)]);
    let (mut n, mut seen) = ([0u32; 4], 0);
    'all: while let Some((dir, level)) = todo.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 3000 || Instant::now() > end {
                break 'all;
            }
            let Ok(m) = e.metadata() else { continue };
            // hidden, system, or a link to another place
            if m.file_attributes() & (2 | 4 | 0x400) != 0 {
                continue;
            }
            if m.is_dir() {
                if level < 3 {
                    todo.push_back((e.path(), level + 1));
                }
                continue;
            }
            match Content::of(&e.file_name().to_string_lossy()) {
                Content::Pictures => n[1] += 1,
                Content::Video => n[2] += 1,
                Content::Music => n[3] += 1,
                _ => n[0] += 1,
            }
        }
    }
    Content::mostly(n[0], n[1], n[2], n[3])
}

/// Programs that are busy with the drive can refuse AutoPlay (QueryCancelAutoPlay).
fn refused(i: u32, event: &str) -> bool {
    // ARCONTENT_*
    let content = match event {
        "PlayCDAudioOnArrival" | "PlayEnhancedCDOnArrival" => 4,
        "PlayDVDMovieOnArrival" => 8,
        "HandleCDBurningOnArrival" => 0x10,
        "HandleDVDBurningOnArrival" => 0x20,
        "ShowPicturesOnArrival" => 0x80,
        "PlayMusicFilesOnArrival" => 0x100,
        "PlayVideoFilesOnArrival" => 0x200,
        "PlayVideoCDMovieOnArrival" => 0x400,
        "PlaySuperVideoCDMovieOnArrival" => 0x800,
        "PlayDVDAudioOnArrival" => 0x1000,
        "HandleBDBurningOnArrival" => 0x2000,
        "PlayBluRayOnArrival" => 0x4000,
        _ => 0x40,
    };
    let mut r = 0usize;
    unsafe {
        let fg = GetForegroundWindow();
        let m = RegisterWindowMessageW(wz("QueryCancelAutoPlay").as_ptr());
        fg != 0 && SendMessageTimeoutW(fg, m, i as usize, content, SMTO_ABORTIFHUNG, 1000, &mut r) != 0 && r == 1
    }
}

fn drive(i: u32) {
    let (root, t) = (root(i), drive_type(i));
    if t == DRIVE_REMOTE || !wanted() || forbidden(policy(POLICIES, "NoDriveTypeAutoRun"), policy(POLICIES, "NoDriveAutoRun"), t, i) || t == DRIVE_FIXED && !external(i) {
        return;
    }
    // the volume may need a moment
    let mut name = label(&root);
    let mut tries = 0;
    while name.is_none() && tries < 10 {
        std::thread::sleep(Duration::from_millis(300));
        name = label(&root);
        tries += 1;
    }
    let names = |r: &str| std::fs::read_dir(r).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    // from the most to the least specific: what the user chose first counts
    let mut events: Vec<&str> = vec![];
    match (&name, t) {
        (None, DRIVE_CDROM) => events.extend(blank_disc(i)),
        // locked, not formatted, or gone again
        (None, _) => {}
        (Some(_), DRIVE_CDROM) => {
            events.extend(disc_event(&names(&root)));
            if events.is_empty() {
                events.push(content(&root).event().unwrap_or("UnknownContentOnArrival"));
            }
        }
        (Some(_), _) => {
            events.extend(content(&root).event());
            events.push(if is_dir(&join_path(&root, "DCIM")) { "CameraAlternate\\ShowPicturesOnArrival" } else { "StorageOnArrival" });
        }
    }
    let Some(first) = events.first() else { return };
    if refused(i, first) {
        info!("autoplay: {root} refused by the program in front");
        return;
    }
    let title = match name.filter(|n| !n.is_empty()) {
        Some(n) => format!("{n} ({})", root.trim_end_matches('\\')),
        None => format!("{} ({})", if t == DRIVE_CDROM { tr!("Disc") } else { tr!("Drive") }, root.trim_end_matches('\\')),
    };
    // the programs of the memory card choice are those for pictures
    let sources: Vec<String> = events.iter().map(|e| e.trim_start_matches("CameraAlternate\\").to_string()).collect();
    let always: &[&str] = if first.starts_with("Handle") { &[] } else { &[OPEN_FOLDER] };
    decide(&title, &events, &sources, always, Target::Drive(root));
}

// ------------------------------------------------------------------ phones, cameras, players
/// A text or GUID property, through `get`.
fn property(get: impl Fn(*mut u32, *mut u8, *mut u32) -> u32) -> Option<String> {
    let mut b = [0u8; 1024];
    let (mut t, mut n) = (0u32, b.len() as u32);
    if get(&mut t, b.as_mut_ptr(), &mut n) != 0 {
        return None;
    }
    match t {
        0x12 /*DEVPROP_TYPE_STRING*/ => Some(from_wz(&b[..n as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())).filter(|s| !s.is_empty()),
        0x0D /*DEVPROP_TYPE_GUID*/ if n == 16 => {
            let (a, c, d) = (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]]));
            let tail: String = b[10..16].iter().map(|x| format!("{x:02X}")).collect();
            Some(format!("{{{a:08X}-{c:04X}-{d:04X}-{:02X}{:02X}-{tail}}}", b[8], b[9]))
        }
        _ => None,
    }
}
fn device(path: &str, seen: &mut HashMap<String, Instant>) {
    // drives show up here too, and were handled as such
    if path.to_ascii_lowercase().contains("wpdbusenum") || !wanted() || policy(r"Software\Policies\Microsoft\Windows\Explorer", "NoAutoplayfornonVolume") == Some(1) {
        return;
    }
    let wide = wz(path);
    let Some(id) = property(|t, b, n| unsafe { CM_Get_Device_Interface_PropertyW(wide.as_ptr(), &INSTANCE_ID, t, b, n, 0) }) else { return };
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, wz(&id).as_ptr(), 0) } != 0 {
        return;
    }
    let read = |key: PropKey| property(|t, b, n| unsafe { CM_Get_DevNode_PropertyW(node, &key, t, b, n, 0) });
    let Some(container) = read(CONTAINER_ID).filter(|c| !c.contains("-FFFF-FFFFFFFFFFFF")) else { return };
    let name = read(FRIENDLY_NAME).or_else(|| read(NAME)).unwrap_or_else(|| tr!("Device").into());
    // one device has several of these, and a phone comes back when it is unlocked
    if seen.insert(container.clone(), Instant::now()).is_some_and(|t| t.elapsed().as_secs() < 10) {
        return;
    }
    // as Windows does, so that the AutoPlay page lists it
    let event = format!("WpdDeviceHandler_{container}");
    let key = format!("{AUTOPLAY}\\KnownDevices\\{event}");
    if reg_get_string(HKEY_CURRENT_USER, &key, "Label").is_none() {
        reg_set_string(HKEY_CURRENT_USER, &key, "ContainerID", &container);
        reg_set_string(HKEY_CURRENT_USER, &key, "Label", &name);
    }
    let sources: Vec<String> = [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].iter().flat_map(|r| crate::cpanel::reg_keys(*r, &format!("{AUTOPLAY}\\EventHandlers\\WPD\\Source"))).map(|k| format!("WPD\\Source\\{k}")).collect();
    decide(&name, &[&event], &sources, &[OPEN_DEVICE], Target::Device(path.into()));
}

// ------------------------------------------------------------------ what to do
fn chosen(event: &str) -> Option<String> {
    CHOSEN.iter().find_map(|k| reg_get_string(HKEY_CURRENT_USER, &format!("{AUTOPLAY}\\{k}\\{event}"), "").filter(|s| !s.is_empty()))
}
/// `events`: whose choice counts, the first that has one. `sources`: events whose programs are offered.
fn decide(title: &str, events: &[&str], sources: &[String], always: &[&str], target: Target) {
    let mut list = choices(sources, always);
    list.retain(|c| !matches!(c.0.as_str(), PROMPT | NOTHING | "MSAutoRun"));
    let pick = events.iter().find_map(|e| chosen(e)).unwrap_or_default();
    info!("autoplay: {events:?}: {}", if pick.is_empty() { "not chosen yet" } else { &pick });
    match pick.as_str() {
        NOTHING => {}
        h if list.iter().any(|c| c.0 == h) => run(h, &target),
        // no choice, "ask me every time", or a program that is gone
        _ => {
            let what = if matches!(target, Target::Drive(_)) { tr!("Select to choose what happens with this drive.") } else { tr!("Select to choose what happens with this device.") };
            notify::send(title, what, "AutoPlay", Action::Choose(Arc::new(Ask { target, choices: list })));
        }
    }
}
fn to_shell(ui: Ui) {
    let h = crate::app::shell_hwnd();
    if h != 0 {
        post_box(h, WM_APP_AUTOPLAY, 0, ui);
    }
}
/// The notification was clicked. The menu waits for its turn: the notification's window goes first.
pub fn ask(a: &Arc<Ask>) {
    to_shell(Ui::Choose(a.clone()));
}
/// WM_APP_AUTOPLAY, on the taskbar's thread.
pub fn on_ui(ui: Ui) {
    let a = match ui {
        Ui::Open(root) => return crate::fm::open_window(crate::vfs::Loc::Local(root), None),
        Ui::Choose(a) => a,
    };
    use crate::popmenu::{track, Icon, PItem};
    let item = |i: usize, t: &str| PItem::new(i as u32 + 1, &t.replace('&', "&&"), Icon::None);
    let n = a.choices.len();
    let mut items: Vec<PItem> = a.choices.iter().enumerate().map(|(i, c)| item(i, &c.1)).collect();
    items.push(item(n, tr!("Take no action")));
    items.push(PItem::sep());
    items.push(item(n + 1, tr!("AutoPlay settings")));
    let p = cursor_pos();
    let Some(i) = track(crate::taskbar::primary(), p.x, p.y, items, &mut |_| vec![], false).map(|i| i as usize - 1) else { return };
    if i == n + 1 {
        crate::cpanel::open_uri("ms-settings:autoplay");
    } else if let Some(h) = a.choices.get(i).map(|c| c.0.clone()) {
        std::thread::spawn(move || {
            com_init();
            unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, std::ptr::null_mut()) };
            run(&h, &a.target);
        });
    }
}

fn failed(target: &Target, why: &str) {
    let what = match target {
        Target::Drive(r) => r.as_str(),
        Target::Device(_) => tr!("The device"),
    };
    notify::send_warning(tr!("AutoPlay couldn't open it"), &format!("{what}: {why}"), "AutoPlay", Action::None);
}
/// Run a handler. Blocks until the program has started.
fn run(handler: &str, target: &Target) {
    match (handler, target) {
        (OPEN_FOLDER | OPEN_DEVICE, Target::Drive(r)) => {
            if is_dir(r) { to_shell(Ui::Open(r.clone())) } else { failed(target, tr!("it isn't there any more.")) }
            return;
        }
        // portable devices have no paths, and only Windows' own file manager shows them
        (OPEN_FOLDER | OPEN_DEVICE, Target::Device(p)) => {
            let place = format!("\"::{{20D04FE0-3AEA-1069-A2D8-08002B30309D}}\\{p}\"");
            if !shell_exec(0, &expand_env("%WINDIR%\\explorer.exe"), &place, None, None) {
                failed(target, &last_error());
            }
            return;
        }
        ("MSStorageSense", _) => {
            shell_exec(0, "ms-settings:storagesense", "", None, None);
            return;
        }
        _ => {}
    }
    let key = format!("{AUTOPLAY}\\Handlers\\{handler}");
    let get = |v: &str| [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].iter().find_map(|r| reg_get_string(*r, &key, v)).filter(|s| !s.is_empty());
    let ok = match (get("InvokeProgID"), get("InvokeVerb"), target) {
        (Some(id), Some(verb), Target::Drive(r)) => invoke(&id, &verb, r),
        (Some(id), Some(verb), Target::Device(p)) => invoke(&id, &verb, &format!("::{{20D04FE0-3AEA-1069-A2D8-08002B30309D}}\\{p}")),
        _ => {
            let mut clsid = iid("00000000-0000-0000-0000-000000000000");
            let found = match (get("CLSID"), get("ProgID")) {
                (Some(c), _) => unsafe { CLSIDFromString(wz(&c).as_ptr(), &mut clsid) == 0 },
                (None, Some(p)) => unsafe { CLSIDFromProgID(wz(&p).as_ptr(), &mut clsid) == 0 },
                _ => false,
            };
            found && handle_event(&clsid, &get("InitCmdLine").unwrap_or_default(), target)
        }
    };
    if !ok {
        warn!("autoplay: {handler} failed: {}", last_error());
        failed(target, tr!("the program for it didn't start."));
    }
}
/// The verb of a registered program on the drive.
fn invoke(progid: &str, verb: &str, file: &str) -> bool {
    let (c, v, f) = (wz(progid), wz(verb), wz(file));
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC | 1 /*SEE_MASK_CLASSNAME*/;
        sei.lpClass = c.as_ptr();
        sei.lpVerb = v.as_ptr();
        sei.lpFile = f.as_ptr();
        sei.nShow = SW_SHOWNORMAL;
        AllowSetForegroundWindow(u32::MAX);
        ShellExecuteExW(&mut sei) != 0
    }
}
/// The older kind of handler, an object with IHWEventHandler. Only those that run in a
/// process of their own: one inside the shell could take it down.
fn handle_event(clsid: &GUID, params: &str, target: &Target) -> bool {
    const IID_HANDLER: GUID = iid("c1fb73d0-ec3a-4ba2-b512-8cdb9187b6d1");
    let (id, alt) = match target {
        Target::Drive(r) => {
            let mut b = [0u16; 64];
            unsafe { GetVolumeNameForVolumeMountPointW(wz(r).as_ptr(), b.as_mut_ptr(), 64) };
            (from_wz(&b), r.clone())
        }
        Target::Device(p) => (p.clone(), String::new()),
    };
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(clsid, std::ptr::null_mut(), 4 /*CLSCTX_LOCAL_SERVER*/, &IID_HANDLER, &mut p) != 0 || p.is_null() {
            return false;
        }
        let o = Com(p);
        let init: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT = o.f(3);
        let event: unsafe extern "system" fn(*mut c_void, *const u16, *const u16, *const u16) -> HRESULT = o.f(4);
        AllowSetForegroundWindow(u32::MAX);
        init(o.0, wz(params).as_ptr()) >= 0 && event(o.0, wz(&id).as_ptr(), wz(&alt).as_ptr(), wz("DeviceArrival").as_ptr()) >= 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autoplay_content() {
        assert_eq!(Content::of("a.JPG"), Content::Pictures);
        assert_eq!(Content::of("b.mkv"), Content::Video);
        assert_eq!(Content::of("README"), Content::Other);
        assert_eq!(Content::mostly(9, 0, 0, 0), Content::Other);
        assert_eq!(Content::mostly(2, 5, 0, 0), Content::Pictures);
        assert_eq!(Content::mostly(0, 5, 1, 0), Content::Mixed);
        assert_eq!(Content::mostly(50, 0, 0, 1), Content::Mixed);
    }
    #[test]
    fn autoplay_discs() {
        let e = |n: &[&str]| disc_event(&n.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(e(&["AUDIO_TS", "video_ts"]), Some("PlayDVDMovieOnArrival"));
        assert_eq!(e(&["Track01.cda"]), Some("PlayCDAudioOnArrival"));
        assert_eq!(e(&["autorun.inf", "setup.exe"]), None);
        assert_eq!(blank_event(0x1B), Some("HandleDVDBurningOnArrival"));
        assert_eq!(blank_event(0x10), None);
    }
    #[test]
    fn autoplay_policies() {
        assert!(!forbidden(None, None, 2, 4));
        assert!(forbidden(None, None, DRIVE_REMOTE, 4));
        assert!(forbidden(Some(0xFF), None, DRIVE_CDROM, 4));
        assert!(forbidden(Some(0), Some(1 << 4), 2, 4) && !forbidden(Some(0), Some(1 << 4), 2, 5));
    }
}
