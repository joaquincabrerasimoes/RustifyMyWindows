//! Windows Update: check, download and install through the Windows Update Agent (wuapi.h, IDispatch
//! interfaces called by vtable slot), its history and options, uninstalling updates (DISM), Delivery
//! Optimization (its WMI classes), the Insider programme and the backup tools Windows still has.
//! Searching needs no rights. Installing runs in `elevated`, which reports through a small file.
use super::super::sysdata::Key;
use super::*;
use crate::dialogs::{confirm, prompt};
use crate::gfx;
use core::ffi::c_void;
use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{MutexGuard, OnceLock};
use std::time::Duration;

type P = *mut c_void;

#[link(name = "oleaut32")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
    fn VariantClear(v: *mut c_void) -> HRESULT;
}
#[link(name = "ole32")]
extern "system" {
    fn CoSetProxyBlanket(p: *mut c_void, authn: u32, authz: u32, name: *const u16, level: u32, imp: u32, auth: *mut c_void, caps: u32) -> HRESULT;
}
#[link(name = "advapi32")]
extern "system" {
    fn OpenSCManagerW(machine: *const u16, db: *const u16, access: u32) -> isize;
    fn OpenServiceW(scm: isize, name: *const u16, access: u32) -> isize;
    fn CloseServiceHandle(h: isize) -> BOOL;
    fn StartServiceW(h: isize, n: u32, args: *const *const u16) -> BOOL;
    fn ChangeServiceConfigW(h: isize, kind: u32, start: u32, error: u32, bin: *const u16, group: *const u16, tag: *mut u32, deps: *const u16, account: *const u16, pw: *const u16, display: *const u16) -> BOOL;
    fn InitiateShutdownW(machine: *const u16, msg: *const u16, grace: u32, flags: u32, reason: u32) -> u32;
}

const UX: &str = "SOFTWARE\\Microsoft\\WindowsUpdate\\UX\\Settings";
const POLICY: &str = "SOFTWARE\\Policies\\Microsoft\\Windows\\WindowsUpdate";
const SELFHOST: &str = "SOFTWARE\\Microsoft\\WindowsSelfHost";
const OURS: &str = "Software\\RustyExplorer";
/// The Microsoft Update service: updates for Office and other Microsoft products.
const MICROSOFT_UPDATE: &str = "7971f918-a847-4430-9279-4a52d1efe18d";
/// The values of UX\Settings that `elevated` may write.
const SETTINGS: &[&str] = &["AllowMUUpdateService", "IsExpedited", "AllowAutoWindowsUpdateDownloadOverMeteredNetwork", "RestartNotificationsAllowed2", "IsContinuousInnovationOptedIn", "ActiveHoursStart", "ActiveHoursEnd", "UserChoiceActiveHoursStart", "UserChoiceActiveHoursEnd", "SmartActiveHoursState"];
const PAUSE: [&str; 6] = ["PauseUpdatesStartTime", "PauseFeatureUpdatesStartTime", "PauseQualityUpdatesStartTime", "PauseUpdatesExpiryTime", "PauseFeatureUpdatesEndTime", "PauseQualityUpdatesEndTime"];
const DAY: u64 = 864_000_000_000;
const HOUR: u64 = DAY / 24;

// ids of the controls
const CHECK: u32 = 1;
const INSTALL: u32 = 2;
const CANCEL: u32 = 3;
const RESTART: u32 = 4;
const SCHEDULE: u32 = 5;
const UNSCHEDULE: u32 = 6;
const RESUME: u32 = 7;
const PAUSE_FOR: u32 = 8;
const SERVICE: u32 = 9;
const EARLY: u32 = 10;
const MU: u32 = 11;
const EXPEDITED: u32 = 12;
const METERED: u32 = 13;
const NOTIFY: u32 = 14;
const HOURS_MODE: u32 = 15;
const HOURS_START: u32 = 16;
const HOURS_END: u32 = 17;
const DO_ON: u32 = 20;
const DO_FROM: u32 = 21;
const DO_KIND: u32 = 22;
const DO_BACK: u32 = 23;
const DO_FORE: u32 = 24;
const DO_UP: u32 = 25;
const DO_UP_PCT: u32 = 26;
const DO_CAP: u32 = 27;
const PREVIEW: u32 = 30;
const MORE: u32 = 100; // + category
const ROW: u32 = 1000; // + index

// ------------------------------------------------------------------ COM
struct Bstr(*mut u16);
impl Bstr {
    fn new(s: &str) -> Bstr {
        Bstr(unsafe { SysAllocString(wz(s).as_ptr()) })
    }
}
impl Drop for Bstr {
    fn drop(&mut self) {
        unsafe { SysFreeString(self.0) };
    }
}
/// Only plain values and strings.
#[repr(C)]
struct VARIANT {
    vt: u16,
    reserved: [u16; 3],
    value: u64,
    more: u64,
}
impl VARIANT {
    fn new(vt: u16, value: u64) -> VARIANT {
        VARIANT { vt, reserved: [0; 3], value, more: 0 }
    }
    fn num(&self) -> Option<f64> {
        Some(match self.vt {
            2 => self.value as i16 as f64,
            3 => self.value as i32 as f64,
            4 => f32::from_bits(self.value as u32) as f64,
            5 | 7 => f64::from_bits(self.value),
            8 => unsafe { from_ptr(self.value as *const u16) }.trim().parse().ok()?,
            11 => (self.value as i16 != 0) as i32 as f64,
            16 | 17 => self.value as u8 as f64,
            18 => self.value as u16 as f64,
            19 => self.value as u32 as f64,
            _ => return None,
        })
    }
}
#[repr(C)]
#[derive(Default)]
struct DECIMAL {
    reserved: u16,
    scale: u8,
    sign: u8,
    hi: u32,
    lo: u64,
}

const IID_UNKNOWN: GUID = guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const CLSID_SESSION: GUID = guid(0x4CB43D7F, 0x7EEE, 0x4906, [0x86, 0x98, 0x60, 0xDA, 0x1C, 0x38, 0xF2, 0xFE]);
const IID_SESSION: GUID = guid(0x816858a4, 0x260d, 0x4260, [0x93, 0x3a, 0x25, 0x85, 0xf1, 0xab, 0xc7, 0x6b]);
const CLSID_COLLECTION: GUID = guid(0x13639463, 0x00DB, 0x4646, [0x80, 0x3D, 0x52, 0x80, 0x26, 0x14, 0x0D, 0x88]);
const IID_COLLECTION: GUID = guid(0x07f7438c, 0x7709, 0x4ca5, [0xb5, 0x18, 0x91, 0x27, 0x92, 0x88, 0x13, 0x4e]);
const CLSID_SYSINFO: GUID = guid(0xC01B9BA0, 0xBEA7, 0x41BA, [0xB6, 0x04, 0xD0, 0xA3, 0x6F, 0x46, 0x91, 0x33]);
const IID_SYSINFO: GUID = guid(0xade87bf7, 0x7b56, 0x4275, [0x8f, 0xab, 0xb9, 0xb0, 0xe5, 0x91, 0x84, 0x4b]);
const CLSID_AUTO: GUID = guid(0xBFE18E9C, 0x6D87, 0x4450, [0xB3, 0x7C, 0xE0, 0x2F, 0x0B, 0x37, 0x38, 0x03]);
const IID_AUTO2: GUID = guid(0x4A2f5C31, 0xCFD9, 0x410E, [0xB7, 0xFB, 0x29, 0xA6, 0x53, 0x97, 0x3A, 0x0F]);
const CLSID_SERVICES: GUID = guid(0xF8D253D9, 0x89A4, 0x4DAA, [0x87, 0xB6, 0x11, 0x68, 0x36, 0x9F, 0x0B, 0x21]);
const IID_SERVICES2: GUID = guid(0x0bb8531d, 0x7e8d, 0x424f, [0x98, 0x6c, 0xa0, 0xb8, 0xf6, 0x0a, 0x3e, 0x7b]);
const IID_UPDATE3: GUID = guid(0x112EDA6B, 0x95B3, 0x476F, [0x9D, 0x90, 0xAE, 0xE8, 0x2C, 0x6B, 0x81, 0x81]);
const IID_INSTALLER2: GUID = guid(0x3442d4fe, 0x224d, 0x4cee, [0x98, 0xcf, 0x30, 0xe0, 0xc4, 0xd2, 0x29, 0xe6]);
const IID_INSTALLER4: GUID = guid(0xEF8208EA, 0x2304, 0x492D, [0x91, 0x09, 0x23, 0x81, 0x3B, 0x09, 0x58, 0xE1]);
const IID_HISTORY2: GUID = guid(0xc2bfb780, 0x4539, 0x4132, [0xab, 0x8c, 0x0a, 0x87, 0x72, 0x01, 0x3a, 0xb6]);
const IID_CALLBACKS: [GUID; 4] = [
    guid(0x8c3f1cdd, 0x6173, 0x4591, [0xae, 0xbd, 0xa5, 0x6a, 0x53, 0xca, 0x77, 0xc1]), // download progress
    guid(0x77254866, 0x9f5b, 0x4c8e, [0xb9, 0xe2, 0xc7, 0x7a, 0x85, 0x30, 0xd6, 0x4b]), // download completed
    guid(0xe01402d5, 0xf8da, 0x43ba, [0xa0, 0x12, 0x38, 0x89, 0x4b, 0xd0, 0x48, 0xf1]), // installation progress
    guid(0x45f4f6f3, 0xd602, 0x4f98, [0x9a, 0x8a, 0x3e, 0xfa, 0x15, 0x2a, 0xd2, 0xd3]), // installation completed
];

/// The callbacks BeginDownload and BeginInstall insist on; the jobs are polled instead.
#[repr(C)]
struct SinkVt {
    query: unsafe extern "system" fn(P, *const GUID, *mut P) -> HRESULT,
    add: unsafe extern "system" fn(P) -> u32,
    release: unsafe extern "system" fn(P) -> u32,
    invoke: unsafe extern "system" fn(P, P, P) -> HRESULT,
}
#[repr(C)]
struct Sink(&'static SinkVt);
static SINK_VT: SinkVt = SinkVt { query: sink_query, add: sink_ref, release: sink_ref, invoke: sink_invoke };
static SINK: Sink = Sink(&SINK_VT);
fn same_guid(a: &GUID, b: &GUID) -> bool {
    let bytes = |g: &GUID| unsafe { *(g as *const GUID as *const [u8; 16]) };
    bytes(a) == bytes(b)
}
unsafe extern "system" fn sink_query(this: P, iid: *const GUID, out: *mut P) -> HRESULT {
    if same_guid(&*iid, &IID_UNKNOWN) || IID_CALLBACKS.iter().any(|g| same_guid(&*iid, g)) {
        *out = this;
        return 0;
    }
    *out = std::ptr::null_mut();
    0x8000_4002u32 as i32 // E_NOINTERFACE
}
unsafe extern "system" fn sink_ref(_: P) -> u32 {
    1
}
unsafe extern "system" fn sink_invoke(_: P, _: P, _: P) -> HRESULT {
    0
}
fn sink() -> P {
    &SINK as *const Sink as P
}

type Res<T> = Result<T, i32>;
fn ok(hr: HRESULT) -> Res<()> {
    if hr < 0 {
        Err(hr)
    } else {
        Ok(())
    }
}
fn made(hr: HRESULT, p: P) -> Res<Com> {
    ok(hr)?;
    if p.is_null() {
        Err(0x8000_4003u32 as i32) // E_POINTER
    } else {
        Ok(Com(p))
    }
}
fn create(clsid: &GUID, iid: &GUID) -> Res<Com> {
    let mut p: P = std::ptr::null_mut();
    let hr = unsafe { CoCreateInstance(clsid, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, iid, &mut p) };
    made(hr, p)
}
/// A property or a method that only returns a value.
fn get<T>(o: &Com, slot: usize, mut v: T) -> Res<T> {
    let f: unsafe extern "system" fn(P, *mut T) -> HRESULT = unsafe { o.f(slot) };
    ok(unsafe { f(o.0, &mut v) })?;
    Ok(v)
}
fn obj(o: &Com, slot: usize) -> Res<Com> {
    made(0, get(o, slot, std::ptr::null_mut())?)
}
fn text(o: &Com, slot: usize) -> String {
    match get(o, slot, std::ptr::null_mut::<u16>()) {
        Ok(p) if !p.is_null() => {
            let b = Bstr(p);
            unsafe { from_ptr(b.0) }.trim().to_string()
        }
        _ => String::new(),
    }
}
fn flag(o: &Com, slot: usize) -> bool {
    get(o, slot, 0i16).is_ok_and(|v| v != 0)
}
fn long(o: &Com, slot: usize) -> i32 {
    get(o, slot, 0i32).unwrap_or(0)
}
fn bytes(o: &Com, slot: usize) -> u64 {
    get(o, slot, DECIMAL::default()).map_or(0, |d| d.lo / 10u64.pow(d.scale.min(19) as u32))
}
fn put_flag(o: &Com, slot: usize, v: bool) -> Res<()> {
    let f: unsafe extern "system" fn(P, i16) -> HRESULT = unsafe { o.f(slot) };
    ok(unsafe { f(o.0, -(v as i16)) })
}
fn put_obj(o: &Com, slot: usize, v: &Com) -> Res<()> {
    let f: unsafe extern "system" fn(P, P) -> HRESULT = unsafe { o.f(slot) };
    ok(unsafe { f(o.0, v.0) })
}
/// A method with a number that returns an object (`Item`, `GetUpdateResult`).
fn item(o: &Com, slot: usize, i: i32) -> Res<Com> {
    let f: unsafe extern "system" fn(P, i32, *mut P) -> HRESULT = unsafe { o.f(slot) };
    let mut p: P = std::ptr::null_mut();
    let hr = unsafe { f(o.0, i, &mut p) };
    made(hr, p)
}
/// An OLE date (days since 30 December 1899, UTC) as a FILETIME.
fn ole_date(d: f64) -> u64 {
    if d > 0.0 {
        ((d + 109_205.0) * DAY as f64) as u64
    } else {
        0
    }
}

/// What a Windows Update error means, with its code.
fn explain(hr: i32) -> String {
    let code = hr as u32;
    let t = match code {
        0x8007_0422 => tr!("The Windows Update service is turned off."),
        0x8007_0424 | 0x8004_0154 => tr!("Windows Update isn't installed on this PC."),
        0x8007_0005 => tr!("Administrator rights are needed."),
        0x8024_001E | 0x8024_0001 => tr!("The Windows Update service was stopped."),
        0x8024_001F | 0x8024_402C | 0x8007_2EE7 | 0x8007_2EFD | 0x8007_2EE2 | 0x8024_4022 | 0x8024_401C => tr!("We couldn't connect to the update service. Check your internet connection and try again."),
        0x8024_0016 => tr!("Another installation is in progress, or the PC needs to restart first."),
        0x8024_0004 | 0x8024_000B => tr!("The operation was cancelled."),
        0x8007_0070 => tr!("There isn't enough free space on the disk."),
        0x800F_0825 => tr!("Windows needs this update, so it can't be uninstalled."),
        _ => "",
    };
    let t = if t.is_empty() && code >> 16 != 0x8024 { error_text(code) } else { t.to_string() };
    if t.is_empty() {
        tf!("Something went wrong (error {0}).", format!("{:#010x}", code))
    } else if t.contains("0x") {
        t
    } else {
        format!("{t} ({code:#010x})")
    }
}

// ------------------------------------------------------------------ searching
#[derive(Clone, Default)]
struct Update {
    id: String,
    title: String,
    size: u64,
    /// Only installed when asked for (Optional updates).
    optional: bool,
    driver: bool,
    downloaded: bool,
    /// Licence terms not accepted yet.
    terms: Option<String>,
    url: String,
}

fn session() -> Res<Com> {
    create(&CLSID_SESSION, &IID_SESSION)
}
/// Updates this PC needs. Offline: what the last check found, without the network.
fn search(session: &Com, online: bool) -> Res<Vec<(Update, Com)>> {
    let s = obj(session, 12)?;
    put_flag(&s, 21, online)?;
    let run = |criteria: &str| {
        let c = Bstr::new(criteria);
        let f: unsafe extern "system" fn(P, *mut u16, *mut P) -> HRESULT = unsafe { s.f(19) };
        let mut p: P = std::ptr::null_mut();
        let hr = unsafe { f(s.0, c.0, &mut p) };
        made(hr, p)
    };
    let one = "IsInstalled=0 and IsHidden=0 and DeploymentAction=";
    let r = match run(&tf!("({0}'Installation') or ({0}'OptionalInstallation')", one)) {
        Err(e) if e as u32 == 0x8024_0032 /*WU_E_INVALID_CRITERIA*/ => run("IsInstalled=0 and IsHidden=0")?,
        r => r?,
    };
    let list = obj(&r, 9)?;
    let mut out: Vec<(Update, Com)> = vec![];
    for i in 0..long(&list, 10) {
        let Ok(u) = item(&list, 7, i) else { continue };
        let id = obj(&u, 19).map(|x| text(&x, 8)).unwrap_or_default();
        if id.is_empty() || out.iter().any(|x| x.0.id == id) {
            continue;
        }
        let browse = unsafe { u.query(&IID_UPDATE3) }.is_some_and(|u3| flag(&u3, 56));
        let mut url = text(&u, 41);
        if let Ok(more) = obj(&u, 33) {
            let f: unsafe extern "system" fn(P, i32, *mut *mut u16) -> HRESULT = unsafe { more.f(7) };
            let mut b = std::ptr::null_mut();
            if long(&more, 10) > 0 && unsafe { f(more.0, 0, &mut b) } == 0 && !b.is_null() {
                url = unsafe { from_ptr(Bstr(b).0) };
            }
        }
        let terms = (!flag(&u, 16)).then(|| text(&u, 17).chars().take(1200).collect::<String>()).filter(|t| !t.is_empty());
        out.push((Update { id, title: text(&u, 7), size: bytes(&u, 31), optional: browse || long(&u, 48) == 4, driver: long(&u, 42) == 2, downloaded: flag(&u, 23), terms, url }, u));
    }
    Ok(out)
}

/// An installation in progress, as its file says.
#[derive(Clone, Default)]
struct Job {
    phase: String,
    percent: i32,
    index: usize,
    count: usize,
    title: String,
    reboot: bool,
    /// (update id, 0 or its error)
    results: Vec<(String, i32)>,
}
impl Job {
    fn write(&self) -> String {
        let mut s = format!("{}\t{}\t{}\t{}\t{}\t{}\n", self.phase, self.percent, self.index, self.count, self.reboot as u8, self.title.replace(['\t', '\r', '\n'], " "));
        for (id, hr) in &self.results {
            s.push_str(&format!("{id}\t{hr}\n"));
        }
        s
    }
    fn read(s: &str) -> Option<Job> {
        let mut lines = s.lines();
        let v: Vec<&str> = lines.next()?.split('\t').collect();
        if v.len() < 6 {
            return None;
        }
        let n = |i: usize| v[i].parse::<i32>().unwrap_or(0);
        let results = lines.filter_map(|l| l.split_once('\t')).map(|(a, b)| (a.to_string(), b.parse().unwrap_or(-1))).collect();
        Some(Job { phase: v[0].into(), percent: n(1).clamp(0, 100), index: n(2).max(0) as usize, count: n(3).max(0) as usize, reboot: v[4] == "1", title: v[5].into(), results })
    }
    fn over(&self) -> bool {
        matches!(self.phase.as_str(), "done" | "error" | "cancelled")
    }
}

/// What all the pages here share, kept while going from one to another.
#[derive(Clone, Default)]
struct Shared {
    checking: bool,
    /// When this window last checked.
    checked: u64,
    found: Option<Vec<Update>>,
    error: Option<String>,
    job: Option<Job>,
    cancelling: bool,
    failed: HashMap<String, String>,
    notice: Option<String>,
    reboot: bool,
    /// When a restart was scheduled for.
    scheduled: u64,
    /// The update being uninstalled.
    removing: Option<String>,
}
fn shared() -> MutexGuard<'static, Shared> {
    static S: OnceLock<Mutex<Shared>> = OnceLock::new();
    S.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}
static WINDOW: AtomicIsize = AtomicIsize::new(0);
fn repaint() {
    invalidate(WINDOW.load(Ordering::Relaxed));
}

fn check(online: bool) {
    {
        let mut s = shared();
        if s.checking || s.job.is_some() {
            return;
        }
        s.checking = true;
        if online {
            s.error = None;
            s.notice = None;
            s.failed.clear();
        }
    }
    std::thread::spawn(move || {
        com_init();
        let r = session().and_then(|x| search(&x, online)).map(|v| v.into_iter().map(|x| x.0).collect::<Vec<_>>());
        if online && r.is_ok() {
            reg_set_string(HKEY_CURRENT_USER, OURS, "LastUpdateCheck", &now_filetime().to_string());
        }
        let reboot = reboot_required();
        let mut s = shared();
        s.checking = false;
        s.reboot = reboot;
        match r {
            Ok(v) => {
                s.found = Some(v);
                if online {
                    s.checked = now_filetime();
                }
            }
            Err(e) if online => s.error = Some(explain(e)),
            Err(_) => {}
        }
        drop(s);
        repaint();
    });
}
fn reboot_required() -> bool {
    let key = |k: &str| Key::open(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\{k}"), 0).is_some();
    key("WindowsUpdate\\Auto Update\\RebootRequired") || key("Component Based Servicing\\RebootPending") || create(&CLSID_SYSINFO, &IID_SYSINFO).is_ok_and(|s| flag(&s, 8))
}

// ------------------------------------------------------------------ installing
fn job_file() -> String {
    join_path(&temp_dir(), "RustyExplorer-update.txt")
}
/// Seconds since the elevated side last wrote its file (it does every second).
fn job_age(path: &str) -> Option<u64> {
    std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok().map(|d| d.as_secs())
}
fn read_job(path: &str) -> Option<Job> {
    Job::read(&std::fs::read_to_string(path).ok()?)
}

fn install(hwnd: HWND, list: Vec<Update>) {
    if list.is_empty() || shared().job.is_some() {
        return;
    }
    for u in &list {
        if let Some(t) = &u.terms {
            if !confirm(hwnd, tr!("Windows Update"), &tf!("{0}\n\nThis update has licence terms:\n\n{1}\n\nDo you accept them?", u.title, t)) {
                return;
            }
        }
    }
    let path = job_file();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{path}.cancel"));
    if std::fs::write(format!("{path}.ids"), list.iter().map(|u| u.id.as_str()).collect::<Vec<_>>().join("\n")).is_err() {
        shared().notice = Some(tr!("The temporary folder can't be written to.").into());
        return;
    }
    {
        let mut s = shared();
        s.job = Some(Job { phase: "start".into(), count: list.len(), ..Default::default() });
        s.cancelling = false;
        s.notice = None;
        for u in &list {
            s.failed.remove(&u.id);
        }
    }
    let running = Arc::new(AtomicBool::new(true));
    let r2 = running.clone();
    std::thread::spawn(move || {
        com_init();
        run_elevated("update", &["install", &job_file()]);
        r2.store(false, Ordering::SeqCst);
    });
    std::thread::spawn(move || follow(Some(running)));
}
/// An installation started from another window (or before this one was closed) is still going.
fn adopt() {
    let path = job_file();
    if shared().job.is_some() || !job_age(&path).is_some_and(|a| a < 10) {
        return;
    }
    let Some(j) = read_job(&path).filter(|j| !j.over()) else { return };
    shared().job = Some(j);
    std::thread::spawn(|| follow(None));
}
/// Copy the progress file to the page until the installation ends.
fn follow(running: Option<Arc<AtomicBool>>) {
    com_init();
    let path = job_file();
    loop {
        let alive = running.as_ref().map_or_else(|| job_age(&path).is_some_and(|a| a < 15), |r| r.load(Ordering::SeqCst));
        let j = read_job(&path);
        let over = !alive || (running.is_none() && j.as_ref().is_some_and(|j| j.over()));
        if over {
            break finish(j);
        }
        if let Some(j) = j {
            shared().job = Some(j);
            repaint();
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = std::fs::remove_file(&path);
    repaint();
    check(false);
}
fn finish(j: Option<Job>) {
    let mut s = shared();
    s.job = None;
    s.cancelling = false;
    // no file: the user said no to the administrator prompt
    let Some(j) = j else { return };
    s.reboot |= j.reboot;
    let bad = j.results.iter().filter(|r| r.1 != 0).count();
    for (id, hr) in &j.results {
        if *hr != 0 {
            s.failed.insert(id.clone(), explain(*hr));
        }
    }
    s.notice = match j.phase.as_str() {
        "done" if bad > 0 => Some(tf!("{0} of {1} updates couldn't be installed. Try again later.", bad, j.results.len())),
        "done" => None,
        "cancelled" => Some(tr!("The installation was cancelled.").into()),
        "error" => Some(j.title),
        _ => Some(tr!("The installation stopped before it finished.").into()),
    };
}

/// The elevated side: download and install the updates listed in `<path>.ids`.
fn install_elevated(path: &str) -> i32 {
    let ids: Vec<String> = std::fs::read_to_string(format!("{path}.ids")).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    let _ = std::fs::remove_file(format!("{path}.ids"));
    let job = Arc::new(Mutex::new(Job { phase: "search".into(), count: ids.len(), ..Default::default() }));
    let stop = Arc::new(AtomicBool::new(false));
    // written every second even when nothing changes: that is how the page knows it is alive
    let writer = {
        let (job, stop, path) = (job.clone(), stop.clone(), path.to_string());
        std::thread::spawn(move || loop {
            let last = stop.load(Ordering::SeqCst);
            let t = job.lock().unwrap_or_else(|e| e.into_inner()).write();
            let _ = std::fs::write(&path, t);
            if last {
                break;
            }
            std::thread::sleep(Duration::from_millis(700));
        })
    };
    let work = {
        let (job, path) = (job.clone(), path.to_string());
        // multithreaded apartment: the agent's callbacks need no message loop there
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 0 /*COINIT_MULTITHREADED*/) };
            install_work(&ids, &job, &path)
        })
    };
    let r = work.join().unwrap_or_else(|_| Err(tr!("The installation failed unexpectedly.").into()));
    {
        let mut j = job.lock().unwrap_or_else(|e| e.into_inner());
        match &r {
            Ok(true) => j.phase = "done".into(),
            Ok(false) => j.phase = "cancelled".into(),
            Err(e) => {
                j.phase = "error".into();
                j.title = e.clone();
            }
        }
    }
    stop.store(true, Ordering::SeqCst);
    let _ = writer.join();
    let _ = std::fs::remove_file(format!("{path}.cancel"));
    (r != Ok(true)) as i32
}

type Begin = unsafe extern "system" fn(P, P, P, VARIANT, *mut P) -> HRESULT;
type End = unsafe extern "system" fn(P, P, *mut P) -> HRESULT;

/// Ok(false): cancelled.
fn install_work(ids: &[String], job: &Mutex<Job>, path: &str) -> Result<bool, String> {
    let set = |f: &dyn Fn(&mut Job)| f(&mut job.lock().unwrap_or_else(|e| e.into_inner()));
    let cancelled = || path_exists(&format!("{path}.cancel"));
    let s = session().map_err(explain)?;
    let pick = |online| search(&s, online).map(|v| v.into_iter().filter(|x| ids.contains(&x.0.id)).collect::<Vec<_>>());
    let mut list = pick(false).unwrap_or_default();
    if list.len() < ids.len() {
        list = pick(true).map_err(explain)?;
    }
    if list.is_empty() {
        return Err(tr!("These updates aren't offered any more. Check for updates again.").into());
    }
    let collect = |v: &[&(Update, Com)]| -> Res<Com> {
        let c = create(&CLSID_COLLECTION, &IID_COLLECTION)?;
        let add: unsafe extern "system" fn(P, P, *mut i32) -> HRESULT = unsafe { c.f(12) };
        for u in v {
            let mut at = 0;
            ok(unsafe { add(c.0, u.1 .0, &mut at) })?;
        }
        Ok(c)
    };
    for (_, u) in list.iter().filter(|x| !flag(&x.1, 16)) {
        let accept: unsafe extern "system" fn(P) -> HRESULT = unsafe { u.f(47) };
        unsafe { accept(u.0) };
    }
    // wait for a job (slots: 8 IsCompleted, 10 CleanUp, 11 GetProgress, 12 RequestAbort), then end it
    let wait = |owner: &Com, begin: usize, end: usize, phase: &str, now: &[&(Update, Com)], index: usize, percent: usize| -> Res<Com> {
        let f: Begin = unsafe { owner.f(begin) };
        let mut p: P = std::ptr::null_mut();
        let hr = unsafe { f(owner.0, sink(), sink(), VARIANT::new(0, 0), &mut p) };
        let j = made(hr, p)?;
        let call = |slot: usize| {
            let f: unsafe extern "system" fn(P) -> HRESULT = unsafe { j.f(slot) };
            unsafe { f(j.0) }
        };
        let mut aborted = false;
        while !flag(&j, 8) {
            if let Ok(g) = obj(&j, 11) {
                let i = long(&g, index).max(0) as usize;
                let pct = long(&g, percent);
                set(&|x| {
                    x.phase = phase.into();
                    x.percent = pct;
                    x.index = i;
                    x.count = now.len();
                    x.title = now.get(i).map(|u| u.0.title.clone()).unwrap_or_default();
                });
            }
            if !aborted && cancelled() {
                aborted = true;
                call(12);
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        let f: End = unsafe { owner.f(end) };
        let mut p: P = std::ptr::null_mut();
        let hr = unsafe { f(owner.0, j.0, &mut p) };
        call(10);
        made(hr, p)
    };

    let mut results: Vec<(String, i32)> = vec![];
    let need: Vec<&(Update, Com)> = list.iter().filter(|x| !flag(&x.1, 23)).collect();
    if !need.is_empty() {
        let d = obj(&s, 13).map_err(explain)?;
        put_obj(&d, 14, &collect(&need).map_err(explain)?).map_err(explain)?;
        let r = wait(&d, 15, 17, "download", &need, 9, 10);
        if cancelled() {
            return Ok(false);
        }
        let r = r.map_err(explain)?;
        for (i, u) in need.iter().enumerate().filter(|x| !flag(&x.1 .1, 23)) {
            let hr = item(&r, 9, i as i32).map_or(0, |x| long(&x, 7));
            results.push((u.0.id.clone(), if hr != 0 { hr } else { 0x8024_0022u32 as i32 }));
        }
    }
    let ready: Vec<&(Update, Com)> = list.iter().filter(|x| flag(&x.1, 23)).collect();
    let mut reboot = false;
    if !ready.is_empty() {
        let i = obj(&s, 14).map_err(explain)?;
        if flag(&i, 27) {
            return Err(tr!("Restart your PC first, to finish installing earlier updates.").into());
        }
        if flag(&i, 23) {
            return Err(tr!("Windows is installing something else. Try again when it has finished.").into());
        }
        if let Some(i2) = unsafe { i.query(&IID_INSTALLER2) } {
            let _ = put_flag(&i2, 29, true);
        }
        put_obj(&i, 16, &collect(&ready).map_err(explain)?).map_err(explain)?;
        let r = wait(&i, 17, 19, "install", &ready, 7, 9);
        let stopped = cancelled();
        match r {
            Ok(r) => {
                reboot = flag(&r, 8);
                for (n, u) in ready.iter().enumerate() {
                    let (hr, code) = item(&r, 10, n as i32).map_or((0, 4), |x| (long(&x, 7), long(&x, 9)));
                    // 2 succeeded, 3 succeeded with errors, 5 aborted
                    if !(stopped && code == 5) {
                        results.push((u.0.id.clone(), if matches!(code, 2 | 3) { 0 } else if hr != 0 { hr } else { 0x8024_0022u32 as i32 }));
                    }
                }
            }
            Err(_) if stopped => return Ok(false),
            Err(e) => return Err(explain(e)),
        }
        if reboot {
            // feature updates are only finished in the restart after this
            if let Some(i4) = unsafe { i.query(&IID_INSTALLER4) } {
                let commit: unsafe extern "system" fn(P, u32) -> HRESULT = unsafe { i4.f(32) };
                unsafe { commit(i4.0, 0) };
            }
        }
        if stopped {
            set(&|x| x.reboot = reboot);
            return Ok(false);
        }
    }
    set(&|x| {
        x.reboot = reboot;
        x.results = results.clone();
    });
    Ok(true)
}

// ------------------------------------------------------------------ settings
#[derive(Clone, Copy, PartialEq, Default)]
enum Service {
    #[default]
    Ready,
    Off,
    Missing,
}
/// The registry side of the pages.
#[derive(Default)]
struct Facts {
    service: Service,
    last: u64,
    paused: Option<(u64, u64)>,
    pause_days: u64,
    pause_locked: bool,
    early: bool,
    mu: bool,
    expedited: bool,
    metered: bool,
    notify: bool,
    hours_auto: bool,
    hours_locked: bool,
    hours: (u32, u32),
}
fn ux(name: &str) -> Option<u32> {
    reg_get_dword(HKEY_LOCAL_MACHINE, UX, name)
}
fn policy(name: &str) -> Option<u32> {
    reg_get_dword(HKEY_LOCAL_MACHINE, POLICY, name)
}
fn service_state() -> Service {
    match reg_get_dword(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\wuauserv", "Start") {
        None => Service::Missing,
        Some(4) => Service::Off,
        _ => Service::Ready,
    }
}
fn iso(ft: u64) -> String {
    let mut t = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&FILETIME::from_u64(ft), &mut t) };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}
fn from_iso(s: &str) -> Option<u64> {
    let v: Vec<u16> = s.trim().split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).map(|x| x.parse().unwrap_or(0)).collect();
    if v.len() < 3 {
        return None;
    }
    let n = |i: usize| v.get(i).copied().unwrap_or(0);
    let t = SYSTEMTIME { wYear: v[0], wMonth: v[1], wDay: v[2], wHour: n(3), wMinute: n(4), wSecond: n(5), ..Default::default() };
    let mut f = FILETIME::default();
    (unsafe { SystemTimeToFileTime(&t, &mut f) } != 0).then(|| f.to_u64())
}
fn facts() -> Facts {
    let service = service_state();
    let now = now_filetime();
    let when = |n: &str| reg_get_string(HKEY_LOCAL_MACHINE, UX, n).and_then(|s| from_iso(&s));
    let mut last = reg_get_string(HKEY_CURRENT_USER, OURS, "LastUpdateCheck").and_then(|s| s.parse().ok()).unwrap_or(0u64);
    let mut mu = ux("AllowMUUpdateService") == Some(1);
    if service == Service::Ready {
        if let Ok(r) = create(&CLSID_AUTO, &IID_AUTO2).and_then(|a| obj(&a, 14)) {
            if let Ok(v) = get(&r, 7, VARIANT::new(0, 0)) {
                if v.vt == 7 {
                    last = last.max(ole_date(f64::from_bits(v.value)));
                }
            }
        }
        if let Ok(l) = create(&CLSID_SERVICES, &IID_SERVICES2).and_then(|m| obj(&m, 7)) {
            mu |= (0..long(&l, 9)).filter_map(|i| item(&l, 7, i).ok()).any(|s| text(&s, 15).eq_ignore_ascii_case(MICROSOFT_UPDATE) && flag(&s, 11));
        }
    }
    shared().reboot = reboot_required();
    let range = (ux("ActiveHoursStart"), ux("ActiveHoursEnd"));
    let locked = policy("SetActiveHours") == Some(1);
    let hours = if locked { (policy("ActiveHoursStart"), policy("ActiveHoursEnd")) } else { range };
    Facts {
        service,
        last,
        paused: when("PauseUpdatesExpiryTime").filter(|&e| e > now).map(|e| (when("PauseUpdatesStartTime").unwrap_or(now).min(now), e)),
        pause_days: ux("FlightSettingsMaxPauseDays").map_or(35, |d| d.clamp(7, 35) as u64),
        pause_locked: policy("SetDisablePauseUXAccess") == Some(1),
        early: ux("IsContinuousInnovationOptedIn") == Some(1),
        mu,
        expedited: ux("IsExpedited") == Some(1),
        metered: ux("AllowAutoWindowsUpdateDownloadOverMeteredNetwork") == Some(1),
        notify: ux("RestartNotificationsAllowed2") == Some(1),
        hours_auto: !locked && ux("SmartActiveHoursState") != Some(0),
        hours_locked: locked,
        hours: (hours.0.unwrap_or(8) % 24, hours.1.unwrap_or(17) % 24),
    }
}
/// Change something with administrator rights, then read everything again.
fn change(f: &Load<Facts>, hwnd: HWND, args: Vec<String>) {
    f.again(hwnd, move || {
        run_elevated("update", &args.iter().map(|a| a.as_str()).collect::<Vec<_>>());
        facts()
    });
}
fn set_ux(f: &Load<Facts>, hwnd: HWND, values: &[(&str, u32)]) {
    let mut a = vec!["set".to_string()];
    a.extend(values.iter().map(|(n, v)| format!("{n}={v}")));
    change(f, hwnd, a);
}

/// Restart, letting Windows finish the updates it has prepared.
fn restart_now() {
    std::thread::spawn(|| {
        unsafe {
            let mut tok: HANDLE = 0;
            if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) != 0 {
                let mut tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Luid: LUID::default(), Attributes: SE_PRIVILEGE_ENABLED };
                LookupPrivilegeValueW(std::ptr::null(), wz("SeShutdownPrivilege").as_ptr(), &mut tp.Luid);
                AdjustTokenPrivileges(tok, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
                CloseHandle(tok);
            }
        }
        // SHUTDOWN_RESTART | SHUTDOWN_INSTALL_UPDATES; planned, operating system, security fix
        let e = unsafe { InitiateShutdownW(std::ptr::null(), std::ptr::null(), 0, 0x4 | 0x40, 0x8002_0012) };
        if e != 0 {
            shared().notice = Some(if e == 1191 { tr!("Someone else is signed in to this PC. Ask them to sign out, then restart.").into() } else { tf!("The PC couldn't restart: {0}", error_text(e)) });
            repaint();
        }
    });
}
fn run_hidden(exe: &str, args: &[&str]) -> Option<i32> {
    std::process::Command::new(expand_env(&format!("%SystemRoot%\\System32\\{exe}"))).args(args).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).status().ok()?.code()
}
/// Restart at a time (0: don't any more).
fn schedule_restart(at: u64) {
    std::thread::spawn(move || {
        let r = if at == 0 {
            run_hidden("shutdown.exe", &["/a"])
        } else {
            let secs = (at.saturating_sub(now_filetime()) / 10_000_000).max(60).to_string();
            run_hidden("shutdown.exe", &["/r", "/t", &secs, "/d", "p:2:18", "/c", tr!("Your PC will restart to finish installing updates.")])
        };
        {
            let mut s = shared();
            if at == 0 || r == Some(0) {
                s.scheduled = at;
            } else {
                s.notice = Some(tr!("The restart couldn't be scheduled. Another one may be already.").into());
            }
        }
        repaint();
    });
}

// ------------------------------------------------------------------ elevated
fn set_dword(key: &str, name: &str, v: u32) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(HKEY_LOCAL_MACHINE, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(name).as_ptr(), 0, REG_DWORD, &v as *const u32 as *const u8, 4);
        RegCloseKey(k);
        r == 0
    }
}
fn enable_services() -> bool {
    let mut done = false;
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), 1 /*SC_MANAGER_CONNECT*/);
        if scm == 0 {
            return false;
        }
        // what an update needs, with Windows' own start types: 3 when asked for, 2 automatic
        for (name, start) in [("wuauserv", 3), ("bits", 3), ("DoSvc", 3), ("UsoSvc", 2)] {
            if reg_get_dword(HKEY_LOCAL_MACHINE, &format!("SYSTEM\\CurrentControlSet\\Services\\{name}"), "Start") != Some(4) {
                continue;
            }
            let h = OpenServiceW(scm, wz(name).as_ptr(), 0x2 | 0x10 /*SERVICE_CHANGE_CONFIG | SERVICE_START*/);
            if h == 0 {
                continue;
            }
            let n = std::ptr::null::<u16>();
            let changed = ChangeServiceConfigW(h, u32::MAX, start, u32::MAX, n, n, std::ptr::null_mut(), n, n, n, n) != 0;
            if changed {
                StartServiceW(h, 0, std::ptr::null());
            }
            done |= changed && name == "wuauserv";
            CloseServiceHandle(h);
        }
        CloseServiceHandle(scm);
    }
    done
}
/// Register or remove the Microsoft Update service.
fn set_microsoft_update(on: bool) -> bool {
    let r = create(&CLSID_SERVICES, &IID_SERVICES2).and_then(|m| {
        let (id, none) = (Bstr::new(MICROSOFT_UPDATE), Bstr::new(""));
        if on {
            let add: unsafe extern "system" fn(P, *mut u16, i32, *mut u16, *mut P) -> HRESULT = unsafe { m.f(17) };
            let mut p: P = std::ptr::null_mut();
            // allow pending and online registration, register with automatic updates
            let hr = unsafe { add(m.0, id.0, 7, none.0, &mut p) };
            made(hr, p).map(|_| ())
        } else {
            let remove: unsafe extern "system" fn(P, *mut u16) -> HRESULT = unsafe { m.f(10) };
            ok(unsafe { remove(m.0, id.0) })
        }
    });
    // when turning it off, it may not have been registered at all
    (r.is_ok() || !on) && set_dword(UX, "AllowMUUpdateService", on as u32)
}
fn package_ok(name: &str) -> bool {
    name.starts_with("Package_for_") && name.chars().all(|c| c.is_ascii_alphanumeric() || "_~.-".contains(c))
}

pub fn elevated(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let done = match a[..] {
        ["install", path] => return install_elevated(path),
        ["service"] => enable_services(),
        ["mu", v] => set_microsoft_update(v == "1"),
        ["set", ref values @ ..] => values.iter().all(|x| x.split_once('=').is_some_and(|(n, v)| SETTINGS.contains(&n) && v.parse().is_ok_and(|v| set_dword(UX, n, v)))),
        ["pause", from, to] => match (from.parse::<u64>(), to.parse::<u64>()) {
            (Ok(from), Ok(to)) if from < to => PAUSE.iter().enumerate().all(|(i, n)| reg_set_string(HKEY_LOCAL_MACHINE, UX, n, &iso(if i < 3 { from } else { to }))),
            _ => false,
        },
        ["resume"] => {
            for n in PAUSE {
                reg_delete_value(HKEY_LOCAL_MACHINE, UX, n);
            }
            reg_get_string(HKEY_LOCAL_MACHINE, UX, PAUSE[3]).is_none()
        }
        ["preview", "stop"] => set_dword(POLICY, "ManagePreviewBuildsPolicyValue", 1),
        ["preview", "keep"] => policy("ManagePreviewBuildsPolicyValue") != Some(1) || reg_delete_value(HKEY_LOCAL_MACHINE, POLICY, "ManagePreviewBuildsPolicyValue"),
        ["remove", package, out] if package_ok(package) => {
            let code = run_hidden("dism.exe", &["/online", "/remove-package", &format!("/packagename:{package}"), "/quiet", "/norestart"]).unwrap_or(-1);
            let _ = std::fs::write(out, code.to_string());
            matches!(code, 0 | 3010)
        }
        ["delivery", ref ops @ ..] => apply_delivery(ops).is_ok(),
        _ => return 2,
    };
    !done as i32
}

// ------------------------------------------------------------------ drawing
fn hot(id: u32) -> Hot {
    Hot::Native(id, false)
}
/// The big card at the top: a sign, what is going on, a button.
fn hero(p: &mut Pen, glyph: char, title: &str, sub: &str, progress: Option<f64>, button: Option<(&str, u32)>) {
    let bw = button.map_or(0, |b| gfx::measure(p.dc, p.f.ui, b.0) + p.s(40)).max(p.s(100));
    let (x, tw) = (p.x + p.s(72), p.w - p.s(72) - bw - p.s(32));
    let sh = if sub.is_empty() { 0 } else { p.text_height(sub, p.f.ui, tw) };
    let th = p.text_height(title, p.f.title, tw);
    let h = th + sh + p.s(if progress.is_some() { 48 } else { 32 });
    let r = gfx::rcw(p.x, p.y, p.w, h);
    p.card(&r, false);
    gfx::glyph(p.dc, p.f.icon, glyph, &gfx::rcw(r.left + p.s(12), r.top, p.s(48), h), p.t.accent);
    let top = r.top + p.s(16);
    gfx::text(p.dc, title, &gfx::rcw(x, top, tw, th), p.t.text, p.f.title, DT_WORDBREAK | DT_EDITCONTROL);
    gfx::text(p.dc, sub, &gfx::rcw(x, top + th, tw, sh), p.t.dim, p.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
    if let Some(f) = progress {
        gfx::progress_bar(p.dc, &gfx::rcw(x, top + th + sh + p.s(10), tw, p.s(4)), f, &p.t, p.t.accent);
    }
    if let Some((b, id)) = button {
        p.control(&Ctl::Button(b.into()), gfx::rc(r.right - p.s(16) - bw, r.top, r.right - p.s(16), r.bottom), true, &|_| hot(id));
    }
    p.y += h + p.s(10);
}
fn note(p: &mut Pen, s: &str) {
    p.gap(4);
    p.para(s, p.t.dim);
}
/// The size is left out when it is the whole of Windows that the agent counts.
fn size_text(b: u64) -> Option<String> {
    (b > 0 && b < 10 << 30).then(|| fmt_size(b))
}
fn update_desc(u: &Update, s: &Shared) -> String {
    let state = match &s.job {
        Some(j) if j.title == u.title && j.phase == "download" => tf!("Downloading ({0} of {1})", j.index + 1, j.count),
        Some(j) if j.title == u.title && j.phase == "install" => tf!("Installing ({0} of {1})", j.index + 1, j.count),
        _ => match s.failed.get(&u.id) {
            Some(e) => tf!("Couldn't install: {0}", e),
            None if u.downloaded => tr!("Ready to install").into(),
            None => tr!("Ready to download").into(),
        },
    };
    size_text(u.size).map_or(state.clone(), |z| format!("{state}  \u{2022}  {z}"))
}
/// The part both pages with updates show while something is going on; false when nothing is.
fn busy(p: &mut Pen, s: &Shared) -> bool {
    let Some(j) = &s.job else { return false };
    let (title, sub) = match j.phase.as_str() {
        "download" => (tr!("Downloading updates"), tf!("{0}% complete", j.percent)),
        "install" => (tr!("Installing updates"), tf!("{0}% complete. You can keep using your PC.", j.percent)),
        "search" => (tr!("Getting ready"), tr!("Looking up the updates to install...").into()),
        _ => (tr!("Getting ready"), tr!("Say yes when Windows asks for permission.").into()),
    };
    let active = matches!(j.phase.as_str(), "download" | "install");
    let sub = if s.cancelling { tr!("Cancelling...").to_string() } else { sub };
    hero(p, '\u{E896}', title, &sub, active.then_some(j.percent as f64 / 100.0), (active && !s.cancelling).then_some((tr!("Cancel"), CANCEL)));
    true
}
fn cancel_job() {
    let _ = std::fs::write(format!("{}.cancel", job_file()), "1");
    shared().cancelling = true;
}
fn open_url(hwnd: HWND, url: &str) {
    if url.starts_with("http") {
        shell_exec(hwnd, url, "", None, None);
    }
}
fn day_text(ft: u64) -> String {
    fmt_date_st(&filetime_to_local(ft))
}

// ------------------------------------------------------------------ Windows Update
struct Main {
    facts: Load<Facts>,
}
impl Main {
    fn hero(&self, p: &mut Pen, s: &Shared, f: Option<&Facts>) {
        let last = match f.map_or(0, |f| f.last).max(s.checked) {
            0 => tr!("Last checked: never").to_string(),
            t => tf!("Last checked: {0}", fmt_time(t)),
        };
        match f.map(|f| f.service) {
            Some(Service::Missing) => return hero(p, '\u{E7BA}', tr!("Windows Update isn't on this PC"), tr!("Its service was removed from this version of Windows, so updates can't be checked for or installed here."), None, None),
            Some(Service::Off) => return hero(p, '\u{E7BA}', tr!("Windows Update is turned off"), tr!("Its service is disabled. Turning it on also lets Windows look for updates by itself again; you can pause them below."), None, Some((tr!("Turn on"), SERVICE))),
            _ => {}
        }
        if busy(p, s) {
            return;
        }
        if s.checking {
            return hero(p, '\u{E895}', tr!("Checking for updates..."), &last, None, None);
        }
        let pending = s.found.iter().flatten().filter(|u| !u.optional).count();
        if s.reboot {
            hero(p, '\u{E777}', tr!("Restart required"), tr!("Your PC needs to restart to finish installing updates."), None, Some((tr!("Restart now"), RESTART)));
        } else if let Some((_, end)) = f.and_then(|f| f.paused) {
            hero(p, '\u{E769}', &tf!("Updates paused until {0}", day_text(end)), &last, None, Some((tr!("Resume updates"), RESUME)));
        } else if let Some(e) = &s.error {
            hero(p, '\u{E7BA}', tr!("We couldn't check for updates"), e, None, Some((tr!("Retry"), CHECK)));
        } else if pending > 0 {
            hero(p, '\u{E896}', tr!("Updates are available"), &last, None, Some((tr!("Download & install all"), INSTALL)));
        } else {
            hero(p, '\u{E73E}', tr!("You're up to date"), &last, None, Some((tr!("Check for updates"), CHECK)));
        }
    }
}
fn pause_choices(f: &Facts) -> Vec<(String, u64, u64)> {
    let now = now_filetime();
    let start = f.paused.map_or(now, |x| x.0);
    (1..=5).filter(|w| now + w * 7 * DAY <= start + f.pause_days * DAY + HOUR).map(|w| (if w == 1 { tr!("Pause for 1 week").into() } else { tf!("Pause for {0} weeks", w) }, start, now + w * 7 * DAY)).filter(|c| f.paused.map_or(true, |x| c.2 > x.1)).collect()
}
impl Native for Main {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let s = shared().clone();
        let g = self.facts.get();
        let f = g.as_ref();
        self.hero(p, &s, f);
        if let Some(n) = &s.notice {
            p.para(n, p.t.danger);
        }
        let ready = f.is_none_or(|f| f.service == Service::Ready);
        if s.reboot {
            if s.scheduled > now_filetime() {
                p.native_row(tr!("Restart scheduled"), &tf!("Your PC will restart on {0}", fmt_time(s.scheduled)), 0, Ctl::Button(tr!("Cancel restart").into()), true, UNSCHEDULE);
            } else {
                p.native_row(tr!("Schedule the restart"), tr!("Choose a time that suits you"), 0, Ctl::Combo(tr!("Choose a time").into()), true, SCHEDULE);
            }
        }
        let list: Vec<(usize, &Update)> = s.found.iter().flatten().enumerate().filter(|x| !x.1.optional).collect();
        if ready && !list.is_empty() {
            p.section(tr!("Available updates"));
            for (i, u) in list {
                let ctl = if u.url.starts_with("http") { Ctl::Button(tr!("Learn more").into()) } else { Ctl::None };
                p.native_row(&u.title, &update_desc(u, &s), 0, ctl, true, ROW + i as u32);
            }
        }
        p.section(tr!("More options"));
        if let Some(f) = f.filter(|f| f.service != Service::Missing) {
            if ready && s.job.is_none() && !s.checking && (s.reboot || f.paused.is_some() || s.found.iter().flatten().any(|u| !u.optional)) {
                p.native_row(tr!("Check again"), tr!("Look for newer updates"), 0, Ctl::Button(tr!("Check for updates").into()), true, CHECK);
            }
            p.native_row(tr!("Get the latest updates as soon as they're available"), tr!("Be among the first to get the latest non-security updates, fixes, and improvements as they roll out"), 0, Ctl::Switch(f.early), true, EARLY);
            if f.pause_locked {
                p.native_row(tr!("Pause updates"), tr!("Set by your organization"), 0, Ctl::Text(tr!("Not available").into()), false, PAUSE_FOR);
            } else if pause_choices(f).is_empty() {
                p.native_row(tr!("Pause updates"), tr!("You've reached the longest pause. Resume updates to be able to pause them again."), 0, Ctl::None, false, PAUSE_FOR);
            } else {
                let d = f.paused.map_or(tr!("Windows won't look for updates until then").to_string(), |x| tf!("Paused until {0}", day_text(x.1)));
                p.native_row(tr!("Pause updates"), &d, 0, Ctl::Combo(if f.paused.is_some() { tr!("Extend") } else { tr!("Pause for 1 week") }.into()), true, PAUSE_FOR);
            }
        }
        p.nav_row(tr!("Update history"), tr!("See the updates that were installed, and uninstall one"), 0, go("MusUpdateHistory2"));
        p.nav_row(tr!("Advanced options"), tr!("Delivery optimization, optional updates, active hours, other update settings"), 0, go("MusUpdateAdvanced2"));
        let extra = s.found.iter().flatten().filter(|u| u.optional).count();
        if extra > 0 {
            p.nav_row(tr!("Optional updates"), &tf!("{0} available", extra), 0, go("MusOptionalUpdates2"));
        }
        p.nav_row(tr!("Windows Insider Program"), tr!("Preview builds of Windows and how to stop getting them"), 0, go("Flights"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            CHECK => check(true),
            INSTALL => {
                let v = shared().found.iter().flatten().filter(|u| !u.optional).cloned().collect();
                install(hwnd, v);
            }
            CANCEL => cancel_job(),
            RESTART => {
                if confirm(hwnd, tr!("Windows Update"), tr!("Restart your PC now to finish installing updates?\n\nSave your work first.")) {
                    restart_now();
                }
            }
            SCHEDULE => {
                let now = now_filetime();
                let l = filetime_to_local(now);
                // the next 3 AM
                let since = (l.wHour as u64 * 60 + l.wMinute as u64) * (HOUR / 60);
                let night = now - since + 3 * HOUR + if l.wHour >= 3 { DAY } else { 0 };
                let times = [("In 1 hour", now + HOUR), ("In 4 hours", now + 4 * HOUR), (tr!("Tonight at 3:00"), night)];
                let names: Vec<String> = times.iter().map(|t| t.0.to_string()).collect();
                if let Some(i) = choose(hwnd, x, y, &names, None) {
                    if confirm(hwnd, tr!("Windows Update"), &tf!("Your PC will restart on {0}.\n\nPrograms that are open then will be closed, and what isn't saved in them is lost. Schedule the restart?", fmt_time(times[i].1))) {
                        schedule_restart(times[i].1);
                    }
                }
            }
            UNSCHEDULE => schedule_restart(0),
            RESUME => change(&self.facts, hwnd, vec!["resume".into()]),
            PAUSE_FOR => {
                let c = self.facts.get().as_ref().map(pause_choices).unwrap_or_default();
                let names: Vec<String> = c.iter().map(|x| tf!("{0} (until {1})", x.0, day_text(x.2))).collect();
                if let Some(i) = choose(hwnd, x, y, &names, None) {
                    change(&self.facts, hwnd, vec!["pause".into(), c[i].1.to_string(), c[i].2.to_string()]);
                }
            }
            SERVICE => self.facts.again(hwnd, || {
                run_elevated("update", &["service"]);
                let f = facts();
                if f.service == Service::Ready {
                    check(false);
                }
                f
            }),
            EARLY => {
                let on = self.facts.get().as_ref().is_some_and(|f| f.early);
                set_ux(&self.facts, hwnd, &[("IsContinuousInnovationOptedIn", !on as u32)]);
            }
            i if i >= ROW => {
                let url = shared().found.iter().flatten().nth((i - ROW) as usize).map(|u| u.url.clone());
                open_url(hwnd, &url.unwrap_or_default());
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ Advanced options
struct Advanced {
    facts: Load<Facts>,
}
fn hour_text(h: u32) -> String {
    fmt_clock_st(&SYSTEMTIME { wYear: 2024, wMonth: 1, wDay: 1, wHour: (h % 24) as u16, ..Default::default() }, false)
}
impl Native for Advanced {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let g = self.facts.get();
        let Some(f) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        p.native_row(tr!("Receive updates for other Microsoft products"), tr!("Get Microsoft Office and other updates together with Windows updates"), 0, Ctl::Switch(f.mu), f.service == Service::Ready, MU);
        p.native_row(tr!("Get me up to date"), tr!("Restart as soon as possible (even during active hours) to finish updating. You'll be notified 15 minutes before, so you can make sure this PC is on and plugged in."), 0, Ctl::Switch(f.expedited), true, EXPEDITED);
        p.native_row(tr!("Download updates over metered connections"), tr!("Data charges may apply"), 0, Ctl::Switch(f.metered), true, METERED);
        p.native_row(tr!("Notify me when a restart is required to finish updating"), tr!("Show a notification when your PC requires a restart to finish updating"), 0, Ctl::Switch(f.notify), true, NOTIFY);
        let d = if f.hours_locked { tr!("Set by your organization") } else { tr!("We won't restart your PC during these hours") };
        p.native_row(tr!("Active hours"), d, 0, Ctl::Combo(if f.hours_auto { tr!("Automatically") } else { tr!("Manually") }.into()), !f.hours_locked, HOURS_MODE);
        if f.hours_auto {
            p.native_row(tr!("Windows chooses the hours from when you use this PC"), "", 1, Ctl::None, true, 0);
        } else {
            p.native_row(tr!("Start time"), "", 1, Ctl::Combo(hour_text(f.hours.0)), !f.hours_locked, HOURS_START);
            p.native_row(tr!("End time"), tr!("At most 18 hours after the start"), 1, Ctl::Combo(hour_text(f.hours.1)), !f.hours_locked, HOURS_END);
        }
        p.section(tr!("Additional options"));
        let n = shared().found.iter().flatten().filter(|u| u.optional).count();
        p.nav_row(tr!("Optional updates"), &if n > 0 { tf!("Feature, quality, and driver updates: {0} available", n) } else { tr!("Feature, quality, and driver updates").into() }, 0, go("MusOptionalUpdates2"));
        p.nav_row(tr!("Delivery Optimization"), tr!("Where updates are downloaded from, and how much bandwidth they use"), 0, go("DeliveryOptimizationSettings2"));
        p.nav_row(tr!("Recovery"), tr!("Reset, advanced startup, go back"), 0, go("RestoreRestore"));
        p.nav_row(tr!("Configured update policies"), tr!("Rules set by an administrator or an organization"), 0, go("MusUpdatePolicy"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let (mu, expedited, metered, notify, auto, (start, end)) = match self.facts.get().as_ref() {
            Some(f) => (f.mu, f.expedited, f.metered, f.notify, f.hours_auto, f.hours),
            None => return,
        };
        let span = match (end + 24 - start) % 24 {
            0 => 9,
            n => n.min(18),
        };
        // SmartActiveHoursState: 1 or missing, Windows chooses; 0, the user does. UserChoice* is what Windows goes back to
        let hours = |s: u32, e: u32| set_ux(&self.facts, hwnd, &[("ActiveHoursStart", s % 24), ("ActiveHoursEnd", e % 24), ("UserChoiceActiveHoursStart", s % 24), ("UserChoiceActiveHoursEnd", e % 24), ("SmartActiveHoursState", 0)]);
        match id {
            MU => change(&self.facts, hwnd, vec!["mu".into(), (!mu as u8).to_string()]),
            EXPEDITED => set_ux(&self.facts, hwnd, &[("IsExpedited", !expedited as u32)]),
            METERED => set_ux(&self.facts, hwnd, &[("AllowAutoWindowsUpdateDownloadOverMeteredNetwork", !metered as u32)]),
            NOTIFY => set_ux(&self.facts, hwnd, &[("RestartNotificationsAllowed2", !notify as u32)]),
            HOURS_MODE => match choose(hwnd, x, y, &[tr!("Automatically").into(), tr!("Manually").into()], Some(!auto as usize)) {
                Some(0) if !auto => set_ux(&self.facts, hwnd, &[("SmartActiveHoursState", 1)]),
                Some(1) if auto => hours(start, start + span),
                _ => {}
            },
            HOURS_START => {
                let names: Vec<String> = (0..24).map(hour_text).collect();
                if let Some(h) = choose(hwnd, x, y, &names, Some(start as usize)) {
                    hours(h as u32, h as u32 + span);
                }
            }
            HOURS_END => {
                let names: Vec<String> = (1..=18).map(|n| hour_text(start + n)).collect();
                if let Some(n) = choose(hwnd, x, y, &names, Some(span as usize - 1)) {
                    hours(start, start + n as u32 + 1);
                }
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ Update history
struct Past {
    title: String,
    when: u64,
    removed: bool,
    error: i32,
    url: String,
    group: usize,
}
const GROUPS: [&str; 5] = ["Feature updates", "Quality updates", "Driver updates", "Definition updates", "Other updates"];
fn group_of(e: &Com, title: &str) -> usize {
    let mut ids = vec![];
    if let Some(c) = unsafe { e.query(&IID_HISTORY2) }.and_then(|e2| obj(&e2, 21).ok()) {
        ids = (0..long(&c, 9)).filter_map(|i| item(&c, 7, i).ok()).map(|c| text(&c, 8).to_ascii_lowercase()).collect();
    }
    let has = |x: &[&str]| ids.iter().any(|i| x.iter().any(|y| i.starts_with(y)));
    // the update classifications of Microsoft's catalogue
    if has(&["3689bdc8"]) {
        0
    } else if has(&["ebfc1fc5"]) {
        2
    } else if has(&["e0789628"]) {
        3
    } else if has(&["0fa1201d", "cd5ffd1e", "e6cf1350", "28bc880e"]) || title.contains("Cumulative Update") {
        1
    } else {
        4
    }
}
fn history() -> Result<Vec<Past>, String> {
    let read = || -> Res<Vec<Past>> {
        let s = obj(&session()?, 12)?;
        let n = get(&s, 22, 0i32)?.min(1000);
        if n == 0 {
            return Ok(vec![]);
        }
        let f: unsafe extern "system" fn(P, i32, i32, *mut P) -> HRESULT = unsafe { s.f(18) };
        let mut p: P = std::ptr::null_mut();
        let hr = unsafe { f(s.0, 0, n, &mut p) };
        let l = made(hr, p)?;
        let mut v = vec![];
        for e in (0..long(&l, 9)).filter_map(|i| item(&l, 7, i).ok()) {
            let title = text(&e, 12);
            if title.is_empty() {
                continue;
            }
            let done = matches!(long(&e, 8), 2 | 3);
            let hr = long(&e, 9);
            v.push(Past { when: ole_date(get(&e, 10, 0f64).unwrap_or(0.0)), removed: long(&e, 7) == 2, error: if done { 0 } else if hr != 0 { hr } else { -1 }, url: text(&e, 20), group: group_of(&e, &title), title });
        }
        v.sort_by_key(|x| std::cmp::Reverse(x.when));
        Ok(v)
    };
    read().map_err(explain)
}
struct History {
    list: Load<Result<Vec<Past>, String>>,
    all: HashSet<usize>,
}
impl Native for History {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.nav_row(tr!("Uninstall updates"), tr!("Remove an update that causes problems"), 0, go("UninstallUpdates"));
        p.nav_row(tr!("Recovery"), tr!("Reset, advanced startup, go back"), 0, go("RestoreRestore"));
        let g = self.list.get();
        let list = match g.as_ref() {
            None => return note(p, tr!("Loading...")),
            Some(Err(e)) => return note(p, e),
            Some(Ok(v)) if v.is_empty() => return note(p, tr!("No updates have been installed yet.")),
            Some(Ok(v)) => v,
        };
        for (n, name) in GROUPS.iter().enumerate() {
            let rows: Vec<(usize, &Past)> = list.iter().enumerate().filter(|x| x.1.group == n).collect();
            if rows.is_empty() {
                continue;
            }
            p.section(&format!("{name} ({})", rows.len()));
            let limit = if self.all.contains(&n) { usize::MAX } else { 8 };
            for (i, u) in rows.iter().take(limit) {
                let what = match (u.error, u.removed) {
                    (0, false) => tr!("Successfully installed on"),
                    (0, true) => tr!("Uninstalled on"),
                    (_, false) => tr!("Failed to install on"),
                    _ => tr!("Failed to uninstall on"),
                };
                let mut d = format!("{what} {}", day_text(u.when));
                if !matches!(u.error, 0 | -1) {
                    d.push_str(&format!("  \u{2022}  {:#010x}", u.error as u32));
                }
                let ctl = if u.url.starts_with("http") { Ctl::Button(tr!("Learn more").into()) } else { Ctl::None };
                p.native_row(&u.title, &d, 0, ctl, true, ROW + *i as u32);
            }
            if rows.len() > limit {
                p.native_row(&tf!("{0} more", rows.len() - limit), "", 1, Ctl::Button(tr!("Show all").into()), true, MORE + n as u32);
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if id >= ROW {
            let url = self.list.get().as_ref().and_then(|l| l.as_ref().ok()?.get((id - ROW) as usize)).map(|u| u.url.clone());
            open_url(hwnd, &url.unwrap_or_default());
        } else if id >= MORE {
            self.all.insert((id - MORE) as usize);
        }
    }
}

// ------------------------------------------------------------------ Uninstall updates
struct Package {
    /// Its name for DISM.
    name: String,
    title: String,
    kb: String,
    when: u64,
}
/// "KB5054156" in a package's name or the path it was installed from.
fn find_kb(s: &str) -> Option<String> {
    s.match_indices("KB").find_map(|(i, _)| {
        let d: String = s[i + 2..].chars().take_while(|c| c.is_ascii_digit()).collect();
        (d.len() >= 6).then(|| format!("KB{d}"))
    })
}
/// The updates component servicing has installed, as Windows' own list shows them.
fn packages() -> Vec<Package> {
    let Some(root) = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\Packages", 0) else { return vec![] };
    let past = if service_state() == Service::Ready { history().unwrap_or_default() } else { vec![] };
    let mut out = vec![];
    for (name, _) in root.subkeys() {
        if !package_ok(&name) || name.contains("ServicingStack") {
            continue;
        }
        let Some(k) = root.sub(&name) else { continue };
        // 0x70: installed (0x50 is superseded, 0x40 staged); visibility 1: shown to the user
        if k.dword("CurrentState") != Some(0x70) || k.dword("Visibility") != Some(1) {
            continue;
        }
        let kb = find_kb(&name).or_else(|| find_kb(&k.string("InstallLocation"))).unwrap_or_default();
        let version = name.rsplit('~').next().unwrap_or("").to_string();
        let known = past.iter().find(|h| !kb.is_empty() && h.error == 0 && h.title.contains(&kb)).map(|h| h.title.clone());
        let title = known.unwrap_or_else(|| {
            let what = if name.contains("RollupFix") { tr!("Cumulative update for Windows") } else if name.contains("DotNet") { tr!("Cumulative update for .NET Framework") } else { tr!("Update for Windows") };
            if kb.is_empty() {
                format!("{what} ({version})")
            } else {
                format!("{what} ({kb})")
            }
        });
        let when = ((k.dword("InstallTimeHigh").unwrap_or(0) as u64) << 32) | k.dword("InstallTimeLow").unwrap_or(0) as u64;
        out.push(Package { name, title, kb, when });
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.when));
    out
}
struct Uninstall {
    list: Load<Vec<Package>>,
}
impl Native for Uninstall {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let s = shared().clone();
        p.para(tr!("Uninstalling an update can leave your PC open to problems it had fixed. Windows may install it again unless you pause updates."), p.t.dim);
        if let Some(n) = &s.notice {
            p.para(n, p.t.danger);
        }
        if s.reboot {
            hero(p, '\u{E777}', tr!("Restart required"), tr!("Your PC needs to restart to finish the changes."), None, Some((tr!("Restart now"), RESTART)));
        }
        let g = self.list.get();
        let Some(v) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if v.is_empty() {
            return p.para(tr!("There are no updates to uninstall."), p.t.dim);
        }
        for (i, u) in v.iter().enumerate() {
            let mut d = if u.when > 0 { tf!("Installed on {0}", day_text(u.when)) } else { String::new() };
            if !u.kb.is_empty() && !u.title.contains(&u.kb) {
                d = format!("{}  \u{2022}  {d}", u.kb);
            }
            if s.removing.as_ref() == Some(&u.name) {
                p.native_row(&u.title, tr!("Uninstalling... This can take several minutes."), 0, Ctl::Text(tr!("Please wait").into()), true, 0);
            } else {
                p.native_row(&u.title, &d, 0, Ctl::Button(tr!("Uninstall").into()), s.removing.is_none() && s.job.is_none(), ROW + i as u32);
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if id == RESTART {
            if confirm(hwnd, tr!("Windows Update"), tr!("Restart your PC now?\n\nSave your work first.")) {
                restart_now();
            }
            return;
        }
        let Some((name, title)) = id.checked_sub(ROW).and_then(|i| self.list.get().as_ref()?.get(i as usize).map(|u| (u.name.clone(), u.title.clone()))) else { return };
        if !confirm(hwnd, tr!("Uninstall update"), &tf!("Uninstall this update?\n\n{0}\n\nYour PC may need to restart afterwards.", title)) {
            return;
        }
        {
            let mut s = shared();
            if s.removing.is_some() {
                return;
            }
            s.removing = Some(name.clone());
            s.notice = None;
        }
        self.list.again(hwnd, move || {
            let out = join_path(&temp_dir(), "RustyExplorer-uninstall.txt");
            let _ = std::fs::remove_file(&out);
            run_elevated("update", &["remove", &name, &out]);
            let code = std::fs::read_to_string(&out).ok().and_then(|s| s.trim().parse::<i32>().ok());
            let _ = std::fs::remove_file(&out);
            {
                let mut s = shared();
                s.removing = None;
                match code {
                    // None: the user said no to the administrator prompt
                    None | Some(0) => {}
                    Some(3010) => s.reboot = true,
                    Some(-1) => s.notice = Some(tr!("The update couldn't be uninstalled: DISM isn't on this PC.").into()),
                    Some(c) => s.notice = Some(tf!("The update couldn't be uninstalled. {0}", explain(c))),
                }
            }
            packages()
        });
    }
}

// ------------------------------------------------------------------ Optional updates
struct Optional {
    ticked: HashSet<String>,
}
impl Native for Optional {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let s = shared().clone();
        if service_off(p) {
            return;
        }
        if !busy(p, &s) {
            p.para(tr!("If you have a specific problem, one of these updates might help. Otherwise, automatic updates will keep your drivers and Windows up to date."), p.t.dim);
        }
        if let Some(n) = &s.notice {
            p.para(n, p.t.danger);
        }
        let list: Vec<(usize, &Update)> = s.found.iter().flatten().enumerate().filter(|x| x.1.optional).collect();
        for (title, driver) in [(tr!("Quality and feature updates"), false), (tr!("Driver updates"), true)] {
            let rows: Vec<_> = list.iter().filter(|x| x.1.driver == driver).collect();
            if rows.is_empty() {
                continue;
            }
            p.section(title);
            for (i, u) in rows {
                let y = p.y;
                let on = s.job.is_none();
                // the tick box takes the start of the row
                let w = p.s(44);
                p.x += w;
                p.w -= w;
                p.native_row(&u.title, &update_desc(u, &s), 0, Ctl::None, true, 0);
                p.x -= w;
                p.w += w;
                let h = hot(ROW + *i as u32);
                let r = gfx::rc(p.x, y, p.x + p.w, p.y);
                let c = self.ticked.contains(&u.id);
                gfx::glyph(p.dc, p.f.icon, if c { '\u{E73A}' } else { '\u{E739}' }, &gfx::rcw(p.x, y, w, gfx::height(&r)), if c { p.t.accent } else { p.t.dim });
                if on {
                    p.hots.push((r, h));
                }
            }
        }
        if list.is_empty() {
            p.para(if s.checking { tr!("Checking for updates...") } else { tr!("There are no optional updates.") }, p.t.dim);
        }
        if let Some(e) = &s.error {
            p.para(e, p.t.danger);
        }
        if s.job.is_none() {
            p.gap(8);
            let n = list.iter().filter(|x| self.ticked.contains(&x.1.id)).count();
            if n > 0 {
                p.native_row(&tf!("{0} selected", n), "", 0, Ctl::Button("Download & install".into()), true, INSTALL);
            }
            if !s.checking {
                p.native_row(tr!("Look for more"), "", 0, Ctl::Button(tr!("Check for updates").into()), true, CHECK);
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        match id {
            CHECK => check(true),
            CANCEL => cancel_job(),
            INSTALL => {
                let v = shared().found.iter().flatten().filter(|u| u.optional && self.ticked.contains(&u.id)).cloned().collect();
                install(hwnd, v);
            }
            i if i >= ROW => {
                let id = shared().found.iter().flatten().nth((i - ROW) as usize).map(|u| u.id.clone());
                if let Some(id) = id {
                    if !self.ticked.remove(&id) {
                        self.ticked.insert(id);
                    }
                }
            }
            _ => {}
        }
    }
}
fn service_off(p: &mut Pen) -> bool {
    let off = service_state() != Service::Ready;
    if off {
        p.para(tr!("Windows Update is turned off or isn't on this PC. See the Windows Update page."), p.t.dim);
    }
    off
}

// ------------------------------------------------------------------ Configured update policies
/// The policies with a name of their own; others show their value name.
const POLICIES: &[(&str, &str)] = &[
    ("WUServer", "Update server"),
    ("WUStatusServer", "Statistics server"),
    ("UseWUServer", "Use the organization's update server"),
    ("NoAutoUpdate", "Automatic updates turned off"),
    ("AUOptions", "How automatic updates are installed"),
    ("ScheduledInstallDay", "Scheduled install day"),
    ("ScheduledInstallTime", "Scheduled install hour"),
    ("NoAutoRebootWithLoggedOnUsers", "No automatic restart while someone is signed in"),
    ("DeferFeatureUpdates", "Defer feature updates"),
    ("DeferFeatureUpdatesPeriodInDays", "Days feature updates are deferred"),
    ("DeferQualityUpdates", "Defer quality updates"),
    ("DeferQualityUpdatesPeriodInDays", "Days quality updates are deferred"),
    ("PauseFeatureUpdatesStartTime", "Feature updates paused since"),
    ("PauseQualityUpdatesStartTime", "Quality updates paused since"),
    ("ExcludeWUDriversInQualityUpdate", "Don't include drivers with updates"),
    ("TargetReleaseVersion", "Stay on a chosen version"),
    ("TargetReleaseVersionInfo", "Chosen Windows version"),
    ("ProductVersion", "Chosen Windows product"),
    ("SetDisablePauseUXAccess", "Pausing updates turned off"),
    ("SetDisableUXWUAccess", "Access to Windows Update turned off"),
    ("SetActiveHours", "Active hours set"),
    ("ActiveHoursStart", "Active hours start"),
    ("ActiveHoursEnd", "Active hours end"),
    ("DoNotConnectToWindowsUpdateInternetLocations", "Don't connect to Microsoft's update servers"),
    ("DisableWindowsUpdateAccess", "Windows Update features turned off"),
    ("AllowOptionalContent", "Optional updates"),
    ("ManagePreviewBuildsPolicyValue", "Preview builds"),
    ("BranchReadinessLevel", "Channel for preview builds"),
    ("AllowAutoWindowsUpdateDownloadOverMeteredNetwork", "Download over metered connections"),
    ("DODownloadMode", "Delivery Optimization download mode"),
];
fn policies() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let au = format!("{POLICY}\\AU");
    for key in [POLICY, au.as_str(), "SOFTWARE\\Policies\\Microsoft\\Windows\\DeliveryOptimization"] {
        let mut k: HKEY = 0;
        if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, wz(key).as_ptr(), 0, KEY_READ, &mut k) } != 0 {
            continue;
        }
        for i in 0..200 {
            let mut name = [0u16; 256];
            let (mut n, mut t) = (256u32, 0u32);
            let r = unsafe { RegEnumValueW(k, i, name.as_mut_ptr(), &mut n, std::ptr::null_mut(), &mut t, std::ptr::null_mut(), std::ptr::null_mut()) };
            if r != 0 {
                break;
            }
            let name = from_wz(&name);
            let value = match t {
                REG_DWORD => reg_get_dword(HKEY_LOCAL_MACHINE, key, &name).map(|v| v.to_string()),
                _ => reg_get_string(HKEY_LOCAL_MACHINE, key, &name),
            };
            let label = POLICIES.iter().find(|x| x.0.eq_ignore_ascii_case(&name)).map_or(name.clone(), |x| x.1.to_string());
            let value = match (name.as_str(), value.as_deref()) {
                (_, None) => continue,
                ("AUOptions", Some("2")) => tr!("Notify before download").into(),
                ("AUOptions", Some("3")) => tr!("Download, notify before install").into(),
                ("AUOptions", Some("4")) => tr!("Download and install on a schedule").into(),
                ("UseWUServer" | "NoAutoUpdate" | "NoAutoRebootWithLoggedOnUsers" | "DeferFeatureUpdates" | "DeferQualityUpdates" | "ExcludeWUDriversInQualityUpdate" | "TargetReleaseVersion" | "SetDisablePauseUXAccess" | "SetDisableUXWUAccess" | "SetActiveHours", Some(v)) => if v == "0" { tr!("No") } else { tr!("Yes") }.into(),
                (_, Some(v)) => v.to_string(),
            };
            out.push((label, value));
        }
        unsafe { RegCloseKey(k) };
    }
    out
}
struct Policy {
    list: Load<Vec<(String, String)>>,
}
impl Native for Policy {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let g = self.list.get();
        match g.as_ref() {
            None => p.para(tr!("Loading..."), p.t.dim),
            Some(v) if v.is_empty() => p.para(tr!("No update policies are set on this PC."), p.t.dim),
            Some(v) => {
                p.para(tr!("An administrator, an organization or a tweaking tool set these rules for updates on this PC."), p.t.dim);
                for (n, x) in v {
                    p.native_row(n, "", 0, Ctl::Text(x.clone()), true, 0);
                }
            }
        }
    }
    fn act(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
}

// ------------------------------------------------------------------ Delivery Optimization (WMI)
const DO_SPACE: &str = "root\\Microsoft\\Windows\\DeliveryOptimization";
const DO_CONFIG: &str = "MSFT_DeliveryOptimizationConfig";
const CLSID_WBEM: GUID = guid(0x4590F811, 0x1D3A, 0x11D0, [0x89, 0x1F, 0x00, 0xAA, 0x00, 0x4B, 0x2E, 0x24]);
const IID_WBEM: GUID = guid(0xDC12A687, 0x737F, 0x11CF, [0x88, 0x4D, 0x00, 0xAA, 0x00, 0x4B, 0x2E, 0x24]);
/// Megabits are counted as Windows' Settings does: 1 Mbps = 131072 bytes per second.
const MBPS: f64 = 131_072.0;

struct Wmi(Com);
impl Wmi {
    fn open(space: &str) -> Res<Wmi> {
        let l = create(&CLSID_WBEM, &IID_WBEM)?;
        let ns = Bstr::new(space);
        type Connect = unsafe extern "system" fn(P, *mut u16, *const u16, *const u16, *const u16, i32, *const u16, P, *mut P) -> HRESULT;
        let none = std::ptr::null::<u16>();
        let mut p: P = std::ptr::null_mut();
        let hr = unsafe { l.f::<Connect>(3)(l.0, ns.0, none, none, none, 0, none, std::ptr::null_mut(), &mut p) };
        let s = made(hr, p)?;
        blanket(&s)?;
        Ok(Wmi(s))
    }
    /// The only instance of a class.
    fn instance(&self, class: &str) -> Res<Com> {
        let (lang, q) = (Bstr::new("WQL"), Bstr::new(&format!("SELECT * FROM {class}")));
        type Query = unsafe extern "system" fn(P, *mut u16, *mut u16, i32, P, *mut P) -> HRESULT;
        let mut p: P = std::ptr::null_mut();
        // forward only, return immediately
        let hr = unsafe { self.0.f::<Query>(20)(self.0 .0, lang.0, q.0, 0x30, std::ptr::null_mut(), &mut p) };
        let e = made(hr, p)?;
        blanket(&e)?;
        type Next = unsafe extern "system" fn(P, i32, u32, *mut P, *mut u32) -> HRESULT;
        let (mut p, mut n): (P, u32) = (std::ptr::null_mut(), 0);
        let hr = unsafe { e.f::<Next>(4)(e.0, 15_000, 1, &mut p, &mut n) };
        made(hr, p)
    }
    /// Call a static method; the arguments left out go back to their default.
    fn call(&self, class: &str, method: &str, args: &[(&str, VARIANT)]) -> Res<()> {
        let (c, m) = (Bstr::new(class), Bstr::new(method));
        let null: P = std::ptr::null_mut();
        type GetObject = unsafe extern "system" fn(P, *mut u16, i32, P, *mut P, *mut P) -> HRESULT;
        type GetMethod = unsafe extern "system" fn(P, *const u16, i32, *mut P, *mut P) -> HRESULT;
        type Spawn = unsafe extern "system" fn(P, i32, *mut P) -> HRESULT;
        type Put = unsafe extern "system" fn(P, *const u16, i32, *const VARIANT, i32) -> HRESULT;
        type Exec = unsafe extern "system" fn(P, *mut u16, *mut u16, i32, P, P, *mut P, *mut P) -> HRESULT;
        unsafe {
            let mut p = null;
            let hr = self.0.f::<GetObject>(6)(self.0 .0, c.0, 0, null, &mut p, std::ptr::null_mut());
            let def = made(hr, p)?;
            let mut p = null;
            let hr = def.f::<GetMethod>(19)(def.0, m.0, 0, &mut p, std::ptr::null_mut());
            let sig = made(hr, p)?;
            let mut p = null;
            let hr = sig.f::<Spawn>(15)(sig.0, 0, &mut p);
            let input = made(hr, p)?;
            for (n, v) in args {
                ok(input.f::<Put>(5)(input.0, wz(n).as_ptr(), 0, v, 0))?;
            }
            let mut p = null;
            let hr = self.0.f::<Exec>(24)(self.0 .0, c.0, m.0, 0, null, input.0, &mut p, std::ptr::null_mut());
            let out = made(hr, p)?;
            match prop(&out, "ReturnValue") {
                Some(r) if r != 0.0 => Err(r as i64 as i32),
                _ => Ok(()),
            }
        }
    }
}
fn blanket(o: &Com) -> Res<()> {
    // NTLM, call level, impersonate
    ok(unsafe { CoSetProxyBlanket(o.0, 10, 0, std::ptr::null(), 3, 3, std::ptr::null_mut(), 0) })
}
fn prop(o: &Com, name: &str) -> Option<f64> {
    type Get = unsafe extern "system" fn(P, *const u16, i32, *mut VARIANT, *mut i32, *mut i32) -> HRESULT;
    let mut v = VARIANT::new(0, 0);
    unsafe {
        if o.f::<Get>(4)(o.0, wz(name).as_ptr(), 0, &mut v, std::ptr::null_mut(), std::ptr::null_mut()) < 0 {
            return None;
        }
        let n = v.num();
        VariantClear(&mut v as *mut VARIANT as P);
        n
    }
}

#[derive(Default)]
struct Delivery {
    mode: u32,
    locked: bool,
    /// Bytes per second and percent, in the background and in the foreground; 0: no limit.
    bps: [f64; 2],
    pct: [u32; 2],
    up_pct: u32,
    up_gb: f64,
    down: [f64; 4],
    up: [f64; 2],
    rate: [f64; 2],
}
fn delivery() -> Result<Delivery, String> {
    let read = || -> Res<Delivery> {
        let w = Wmi::open(DO_SPACE)?;
        let c = w.instance(DO_CONFIG)?;
        let n = |o: &Com, name: &str| prop(o, name).unwrap_or(0.0);
        let pct = |name: &str| Some(n(&c, name) as u32).filter(|v| *v < 100).unwrap_or(0);
        let mut d = Delivery {
            mode: n(&c, "DownloadMode") as u32,
            locked: reg_get_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Policies\\Microsoft\\Windows\\DeliveryOptimization", "DODownloadMode").is_some(),
            bps: [n(&c, "DownBackLimitBps"), n(&c, "DownForeLimitBps")],
            pct: [pct("DownBackLimitPct"), pct("DownForeLimitPct")],
            up_pct: pct("MaxUploadRatePct"),
            up_gb: n(&c, "UpLimitMonthlyGB"),
            ..Default::default()
        };
        if let Ok(u) = w.instance("MSFT_DODownloadUsage") {
            d.down = ["MonthlyCdnBytes", "MonthlyCacheHostBytes", "MonthlyLanBytes", "MonthlyInternetBytes"].map(|x| n(&u, x));
            d.down[2] += n(&u, "MonthlyLinkLocalBytes") + n(&u, "MonthlyGroupBytes");
            d.rate = [n(&u, "MonthlyFrRateBps"), n(&u, "MonthlyBkRateBps")];
        }
        if let Ok(u) = w.instance("MSFT_DOUploadUsage") {
            d.up = [n(&u, "MonthlyLanBytes") + n(&u, "MonthlyLinkLocalBytes") + n(&u, "MonthlyGroupBytes"), n(&u, "MonthlyInternetBytes")];
        }
        Ok(d)
    };
    read().map_err(|e| match e as u32 {
        0x8004_100E | 0x8004_1010 | 0x8004_1002 | 0x8007_0422 | 0x8004_0154 => tr!("Delivery Optimization isn't on this PC, or its service is turned off.").into(),
        0x8004_1003 | 0x8007_0005 => tr!("Windows only shows these settings to an administrator.").into(),
        c => tf!("Delivery Optimization didn't answer ({0}).", format!("{:#010x}", c)),
    })
}
/// "mode=1", "back=<bytes/s>", "fore=", "backpct=", "forepct=", "up=<percent>", "cap=<GB>"; 0 takes a limit away.
fn apply_delivery(ops: &[&str]) -> Res<()> {
    const BAD: i32 = 0x8007_0057u32 as i32;
    let w = Wmi::open(DO_SPACE)?;
    for op in ops {
        let (name, v) = op.split_once('=').ok_or(BAD)?;
        let v: u32 = v.parse().map_err(|_| BAD)?;
        let limit = |method: &str, arg: &'static str, vt: u16, back: Option<bool>| {
            let mut a = vec![];
            if let Some(b) = back {
                a.push(("background", VARIANT::new(11, if b { 0xffff } else { 0 })));
            }
            if v > 0 {
                a.push((arg, VARIANT::new(vt, v as u64)));
            }
            w.call(DO_CONFIG, method, &a)
        };
        // VARIANT types: 3 for uint32, 17 for uint8
        match name {
            "mode" => w.call(DO_CONFIG, "SetDownloadMode", &[("downloadMode", VARIANT::new(17, v as u64))])?,
            "back" | "fore" => limit("SetDownloadRateLimitBps", "limitBps", 3, Some(name == "back"))?,
            "backpct" | "forepct" => limit("SetDownloadRateLimitPct", "limitPct", 17, Some(name == "backpct"))?,
            "up" => limit("SetUploadRateLimitPct", "limitPct", 17, None)?,
            "cap" => limit("SetMonthlyUploadLimit", "limitGB", 3, None)?,
            _ => return Err(BAD),
        }
    }
    Ok(())
}
struct DeliveryPage {
    cfg: Load<Result<Delivery, String>>,
    /// Limits as percentages (else in Mbps); None until chosen: whatever is set.
    percent: Option<bool>,
}
impl DeliveryPage {
    fn apply(&self, hwnd: HWND, ops: Vec<String>) {
        self.cfg.again(hwnd, move || {
            let v: Vec<&str> = ops.iter().map(|o| o.as_str()).collect();
            if apply_delivery(&v).is_err() {
                let mut a = vec!["delivery"];
                a.extend(&v);
                run_elevated("update", &a);
            }
            delivery()
        });
    }
    fn by_percent(&self, d: &Delivery) -> bool {
        self.percent.unwrap_or(d.pct.iter().any(|v| *v > 0))
    }
}
impl Native for DeliveryPage {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Delivery Optimization gets Windows updates, Store apps and other Microsoft products from more than one place: Microsoft, and other PCs that already have them."), p.t.dim);
        let g = self.cfg.get();
        let d = match g.as_ref() {
            None => return p.para(tr!("Loading..."), p.t.dim),
            Some(Err(e)) => return p.para(e, p.t.dim),
            Some(Ok(d)) => d,
        };
        // 0 and 99: from Microsoft only; 1 local network, 2 group, 3 internet
        let sharing = matches!(d.mode, 1..=3);
        let who = if d.locked { tr!("Set by your organization") } else { tr!("Your PC may also send parts of what it downloaded to them") };
        p.native_row(tr!("Allow downloads from other devices"), who, 0, Ctl::Switch(sharing), !d.locked, DO_ON);
        if sharing {
            let from = match d.mode {
                1 => tr!("Devices on my local network"),
                2 => tr!("Devices in my organization's group"),
                _ => tr!("Devices on the internet and my local network"),
            };
            p.native_row(tr!("Allow downloads from"), "", 1, Ctl::Combo(from.into()), !d.locked, DO_FROM);
        }
        p.section(tr!("Download options"));
        let pct = self.by_percent(d);
        p.native_row(tr!("Limit the bandwidth used for downloads"), tr!("Windows adjusts it by itself when there is no limit"), 0, Ctl::Combo(if pct { tr!("Percentage of measured bandwidth") } else { tr!("Absolute bandwidth") }.into()), true, DO_KIND);
        let limit = |i: usize| match pct {
            true if d.pct[i] > 0 => format!("{}%", d.pct[i]),
            false if d.bps[i] > 0.0 => tf!("{0} Mbps", format!("{:.1}", d.bps[i] / MBPS)),
            _ => tr!("No limit").into(),
        };
        p.native_row(tr!("Downloading updates in the background"), "", 1, Ctl::Edit(limit(0)), true, DO_BACK);
        p.native_row(tr!("Downloading updates in the foreground"), "", 1, Ctl::Edit(limit(1)), true, DO_FORE);
        p.section(tr!("Upload options"));
        p.native_row(tr!("Limit the bandwidth used for uploading to other PCs on the internet"), "", 0, Ctl::Switch(d.up_pct > 0), true, DO_UP);
        if d.up_pct > 0 {
            p.native_row(tr!("Percentage of measured bandwidth"), "", 1, Ctl::Slider(d.up_pct as f64, 0.0, 100.0), true, DO_UP_PCT);
        }
        p.native_row(tr!("Monthly upload limit"), tr!("Uploading to PCs on the internet stops when it is reached"), 0, Ctl::Edit(if d.up_gb > 0.0 { format!("{:.0} GB", d.up_gb) } else { tr!("No limit").into() }), true, DO_CAP);
        let mut st = filetime_to_local(now_filetime());
        st.wDay = 1;
        p.section(&tf!("Activity since {0}", fmt_date_st(&st)));
        bars(p, tr!("Downloaded"), &[(tr!("From Microsoft"), d.down[0]), (tr!("From Microsoft cache server"), d.down[1]), (tr!("From PCs on your local network"), d.down[2]), (tr!("From PCs on the internet"), d.down[3])]);
        bars(p, tr!("Uploaded"), &[(tr!("To PCs on your local network"), d.up[0]), (tr!("To PCs on the internet"), d.up[1])]);
        let speed = |v: f64| if v > 0.0 { tf!("{0} Mbps", format!("{:.1}", v / MBPS)) } else { tr!("No data yet").into() };
        p.native_row(tr!("Average download speed (you started it)"), "", 0, Ctl::Text(speed(d.rate[0])), true, 0);
        p.native_row(tr!("Average download speed (in the background)"), "", 0, Ctl::Text(speed(d.rate[1])), true, 0);
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let (mode, pct, up, cap) = match self.cfg.get().as_ref() {
            Some(Ok(d)) => (d.mode, self.by_percent(d), d.up_pct, d.up_gb),
            _ => return,
        };
        match id {
            DO_ON => self.apply(hwnd, vec![format!("mode={}", !matches!(mode, 1..=3) as u8)]),
            DO_FROM => {
                let names = [tr!("Devices on my local network").to_string(), tr!("Devices on the internet and my local network").to_string()];
                if let Some(i) = choose(hwnd, x, y, &names, match mode { 1 => Some(0), 3 => Some(1), _ => None }) {
                    self.apply(hwnd, vec![format!("mode={}", if i == 0 { 1 } else { 3 })]);
                }
            }
            DO_KIND => {
                if let Some(i) = choose(hwnd, x, y, &[tr!("Absolute bandwidth").into(), tr!("Percentage of measured bandwidth").into()], Some(pct as usize)) {
                    self.percent = Some(i == 1);
                }
            }
            DO_BACK | DO_FORE => {
                let label = if pct { tr!("Percentage of measured bandwidth (0 for no limit):") } else { tr!("Limit in Mbps (0 for no limit):") };
                let Some(v) = prompt(hwnd, tr!("Delivery Optimization"), label, "").and_then(|s| number(&s)) else { return };
                let side = if id == DO_BACK { "back" } else { "fore" };
                // one kind of limit at a time, as in Windows' Settings
                let ops = if pct {
                    vec!["back=0".into(), "fore=0".into(), format!("{side}pct={}", v.min(100.0) as u32)]
                } else {
                    vec!["backpct=0".into(), "forepct=0".into(), format!("{side}={}", (v * MBPS).min(i32::MAX as f64) as u32)]
                };
                self.apply(hwnd, ops);
            }
            DO_UP => self.apply(hwnd, vec![format!("up={}", if up > 0 { 0 } else { 50 })]),
            DO_CAP => {
                let now = if cap > 0.0 { format!("{cap:.0}") } else { "0".into() };
                if let Some(v) = prompt(hwnd, tr!("Delivery Optimization"), tr!("Monthly upload limit in GB (0 for no limit):"), &now).and_then(|s| number(&s)) {
                    self.apply(hwnd, vec![format!("cap={}", v.min(100_000.0) as u32)]);
                }
            }
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, v: f64, hwnd: HWND) {
        if id == DO_UP_PCT {
            // 100% is no limit, which is the switch above
            self.apply(hwnd, vec![format!("up={}", ((v * 100.0).round() as u32).clamp(5, 99))]);
        }
    }
}
fn number(s: &str) -> Option<f64> {
    s.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}
/// A card with one bar per source.
fn bars(p: &mut Pen, title: &str, rows: &[(&str, f64)]) {
    let total: f64 = rows.iter().map(|r| r.1).sum();
    let line = p.s(38);
    let r = gfx::rcw(p.x, p.y, p.w, p.s(44) + line * rows.len() as i32);
    p.card(&r, false);
    let (x, w) = (r.left + p.s(16), p.w - p.s(32));
    gfx::text(p.dc, title, &gfx::rcw(x, r.top + p.s(8), w, p.s(24)), p.t.text, p.f.bold, DT_SINGLELINE | DT_VCENTER);
    gfx::text(p.dc, &fmt_size(total as u64), &gfx::rcw(x, r.top + p.s(8), w, p.s(24)), p.t.text, p.f.bold, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
    let mut y = r.top + p.s(36);
    for (name, v) in rows {
        let share = if total > 0.0 { v / total } else { 0.0 };
        gfx::text(p.dc, name, &gfx::rcw(x, y, w, p.s(22)), p.t.text, p.f.ui, DT_SINGLELINE | DT_VCENTER);
        gfx::text(p.dc, &format!("{}  ({:.0}%)", fmt_size(*v as u64), share * 100.0), &gfx::rcw(x, y, w, p.s(22)), p.t.dim, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
        gfx::progress_bar(p.dc, &gfx::rcw(x, y + p.s(25), w, p.s(4)), share, &p.t, p.t.accent);
        y += line;
    }
    p.y = r.bottom + p.s(6);
}

// ------------------------------------------------------------------ Windows Insider Program
struct Insider {
    enrolled: bool,
    channel: String,
    ring: String,
    content: String,
    /// ManagePreviewBuildsPolicyValue: 1 stops preview builds, 2 allows them.
    rule: Option<u32>,
}
fn insider() -> Insider {
    let get = |sub: &str, name: &str| reg_get_string(HKEY_LOCAL_MACHINE, &format!("{SELFHOST}\\{sub}"), name).unwrap_or_default();
    let any = |a: String, b: String| if a.is_empty() { b } else { a };
    let channel = any(get("UI\\Selection", "UIBranch"), get("Applicability", "BranchName"));
    let on = reg_get_dword(HKEY_LOCAL_MACHINE, &format!("{SELFHOST}\\Applicability"), "EnablePreviewBuilds").unwrap_or(0) > 0;
    Insider { enrolled: on && !channel.is_empty(), channel, ring: any(get("UI\\Selection", "UIRing"), get("Applicability", "Ring")), content: any(get("UI\\Selection", "UIContentType"), get("Applicability", "ContentType")), rule: policy("ManagePreviewBuildsPolicyValue") }
}
fn channel_name(s: &str) -> String {
    match s.to_ascii_lowercase().as_str() {
        "canarychannel" | "canary" => tr!("Canary Channel").into(),
        "dev" => tr!("Dev Channel").into(),
        "beta" => tr!("Beta Channel").into(),
        "releasepreview" => tr!("Release Preview Channel").into(),
        _ => s.to_string(),
    }
}
/// The three pages of the programme: 0 the main one, 1 its configuration, 2 leaving.
struct Flights {
    info: Load<Insider>,
    part: u8,
}
impl Native for Flights {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let g = self.info.get();
        let Some(i) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if self.part == 0 {
            if i.enrolled {
                hero(p, '\u{E73E}', tr!("This PC gets preview builds"), &channel_name(&i.channel), None, None);
                p.nav_row(tr!("Your Insider settings"), tr!("The channel this PC is in"), 0, go("FlightSettingsConfigurationAdvanced"));
            } else {
                hero(p, '\u{E946}', tr!("This PC isn't in the Windows Insider Program"), tr!("Insiders get preview builds of Windows before everyone else. Joining needs a Microsoft account, and Windows' own Settings to link it to this PC."), None, None);
            }
            p.nav_row(tr!("Stop getting preview builds"), tr!("Leave the programme, or keep this PC out of it"), 0, go("FlightSettingsOptOutAdvanced"));
            p.nav_row(tr!("About the Windows Insider Program"), "microsoft.com", 0, open("https://www.microsoft.com/windowsinsider/"));
            return;
        }
        if self.part == 1 {
            p.native_row(tr!("Preview builds"), "", 0, Ctl::Text(if i.enrolled { tr!("On") } else { tr!("Off") }.into()), true, 0);
            for (n, v) in [(tr!("Channel"), channel_name(&i.channel)), (tr!("Ring"), i.ring.clone()), (tr!("Content"), i.content.clone())] {
                if !v.is_empty() {
                    p.native_row(n, "", 0, Ctl::Text(v), true, 0);
                }
            }
            return note(p, tr!("Changing the channel needs the Microsoft account this PC was joined with, in Windows' own Settings."));
        }
        let (d, on) = match i.rule {
            Some(2) => (tr!("An administrator allows preview builds on this PC"), false),
            _ => (tr!("Sets the Windows Update policy that turns preview builds off. A PC that already has one stays on it until the next version of Windows is released"), true),
        };
        p.native_row(tr!("Stop getting preview builds"), d, 0, Ctl::Switch(i.rule == Some(1)), on, PREVIEW);
        p.nav_row(tr!("Leave now"), tr!("Going back to a released Windows right away means reinstalling it: see Recovery"), 0, go("RestoreRestore"));
        p.nav_row(tr!("Manage your Insider account"), tr!("On Microsoft's website"), 0, open("https://www.microsoft.com/windowsinsider/account"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if id == PREVIEW {
            let stop = self.info.get().as_ref().is_some_and(|i| i.rule != Some(1));
            self.info.again(hwnd, move || {
                run_elevated("update", &["preview", if stop { "stop" } else { "keep" }]);
                insider()
            });
        }
    }
}

// ------------------------------------------------------------------ Windows Backup
struct Tools {
    file_history: Option<bool>,
    restore_files: bool,
    backup7: bool,
    restore: bool,
    protection: bool,
    onedrive: String,
}
fn tools() -> Tools {
    let has = |f: &str| path_exists(&expand_env(&format!("%SystemRoot%\\System32\\{f}")));
    let on = path_exists(&expand_env("%LOCALAPPDATA%\\Microsoft\\Windows\\FileHistory\\Configuration\\Config1.xml"));
    Tools {
        file_history: has("fhcpl.dll").then_some(on),
        restore_files: has("FileHistory.exe"),
        backup7: has("sdclt.exe"),
        restore: has("rstrui.exe"),
        protection: has("SystemPropertiesProtection.exe"),
        onedrive: reg_get_string(HKEY_CURRENT_USER, "Software\\Microsoft\\OneDrive", "UserFolder").filter(|d| is_dir(d)).unwrap_or_default(),
    }
}
struct Backup {
    tools: Load<Tools>,
}
impl Native for Backup {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Backing up apps, settings and passwords to a Microsoft account is done by Microsoft's Windows Backup app only. These keep copies of your files and of Windows without it."), p.t.dim);
        let g = self.tools.get();
        let Some(t) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        let run = |c: &str| Hot::Act(Action::Run(c.into()));
        let page = |n: &str| Hot::Act(Action::Page(Page::Item(n.into())));
        p.section(tr!("Your files"));
        if let Some(on) = t.file_history {
            p.nav_row(tr!("File History"), if on { tr!("Set up: copies of your files are kept on another drive") } else { tr!("Keep copies of your files on another drive") }, 0, page("Microsoft.FileHistory"));
            if on && t.restore_files {
                p.nav_row(tr!("Restore files"), tr!("Bring back earlier versions from File History"), 0, run("FileHistory.exe"));
            }
        }
        if !t.onedrive.is_empty() {
            p.nav_row(tr!("OneDrive folder"), &t.onedrive, 0, Hot::Act(Action::Folder(t.onedrive.clone())));
        }
        if t.backup7 {
            p.nav_row(tr!("Backup and Restore (Windows 7)"), tr!("Back up folders on a schedule, or restore such a backup"), 0, page("Microsoft.BackupAndRestore"));
        }
        if t.file_history.is_none() && t.onedrive.is_empty() && !t.backup7 {
            p.para(tr!("The backup tools were removed from this version of Windows."), p.t.dim);
        }
        if t.restore || t.protection || t.backup7 {
            p.section(tr!("Windows"));
        }
        if t.protection {
            p.nav_row(tr!("System protection"), tr!("Create restore points and choose the drives that have them"), 0, run("SystemPropertiesProtection.exe"));
        }
        if t.restore {
            p.nav_row(tr!("System Restore"), tr!("Go back to a restore point"), 0, run("rstrui.exe"));
        }
        if t.backup7 {
            p.nav_row(tr!("Create a system image"), tr!("A copy of the whole Windows drive"), 0, run("sdclt.exe /BLBBACKUPWIZARD"));
        }
    }
    fn act(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
}

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    WINDOW.store(hwnd, Ordering::Relaxed);
    let updates = |scan: bool| {
        adopt();
        let s = shared();
        let fresh = s.found.is_none() && !s.checking;
        drop(s);
        if scan && fresh && service_state() == Service::Ready {
            check(false);
        }
    };
    Some(match key {
        "RestoreMusUpdate2" => {
            updates(true);
            Box::new(Main { facts: Load::new(hwnd, facts) })
        }
        "MusUpdateAdvanced2" => Box::new(Advanced { facts: Load::new(hwnd, facts) }),
        "MusUpdateHistory2" => Box::new(History { list: Load::new(hwnd, history), all: HashSet::new() }),
        "UninstallUpdates" => Box::new(Uninstall { list: Load::new(hwnd, packages) }),
        "MusOptionalUpdates2" => {
            updates(true);
            Box::new(Optional { ticked: HashSet::new() })
        }
        "MusUpdatePolicy" => Box::new(Policy { list: Load::new(hwnd, policies) }),
        "DeliveryOptimizationSettings2" => Box::new(DeliveryPage { cfg: Load::new(hwnd, delivery), percent: None }),
        "Flights" => Box::new(Flights { info: Load::new(hwnd, insider), part: 0 }),
        "FlightSettingsConfigurationAdvanced" => Box::new(Flights { info: Load::new(hwnd, insider), part: 1 }),
        "FlightSettingsOptOutAdvanced" => Box::new(Flights { info: Load::new(hwnd, insider), part: 2 }),
        "OneBackup" => Box::new(Backup { tools: Load::new(hwnd, tools) }),
        _ => return None,
    })
}
