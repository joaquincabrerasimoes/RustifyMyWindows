//! Recovery: quick machine recovery (reagent.dll keeps its settings in the recovery
//! environment) and point-in-time restore (OOBE\PITR.dll). Both are optional parts of
//! Windows: their DLLs are loaded by full path, and a PC without them gets an explanation.
use super::system::{admin, btn, lk, sys32, Job};
use super::*;
use core::ffi::c_void;
use std::mem::transmute;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: HANDLE, flags: u32) -> HMODULE;
}
/// A function of a system DLL, which stays loaded.
pub(super) fn export(path: &str, name: &str) -> Option<*const c_void> {
    if !path_exists(path) {
        return None;
    }
    unsafe {
        let m = LoadLibraryExW(wz(path).as_ptr(), 0, 8 /*LOAD_WITH_ALTERED_SEARCH_PATH*/);
        if m == 0 {
            return None;
        }
        let f = GetProcAddress(m, format!("{name}\0").as_ptr());
        (!f.is_null()).then_some(f)
    }
}

fn span(min: u32) -> String {
    match min {
        0 => tr!("Once").into(),
        1 => "1 minute".into(),
        m if m % 60 != 0 => tf!("{0} minutes", m),
        60 => "1 hour".into(),
        m => tf!("{0} hours", m / 60),
    }
}
/// Pick one of these times; the one in use is shown even when it isn't in the list.
fn pick_span(hwnd: HWND, x: i32, y: i32, list: &[u32], cur: u32) -> Option<u32> {
    let names: Vec<String> = list.iter().map(|&m| span(m)).collect();
    let now = list.iter().position(|&m| m == cur);
    choose(hwnd, x, y, &names, now).filter(|i| Some(*i) != now).map(|i| list[i])
}

// ------------------------------------------------------------------ quick machine recovery
#[derive(Clone, Copy, PartialEq, Debug)]
struct Qmr {
    cloud: bool,
    auto: bool,
    /// Minutes until the restart, and between tries.
    total: u32,
    every: u32,
}
const EVERY: [u32; 8] = [0, 10, 30, 60, 120, 180, 360, 720];
const TOTAL: [u32; 7] = [720, 1440, 2160, 2400, 2880, 3600, 4320];
// setting numbers of WinReGetSetting
const RE_AUTO: i32 = 1;
const RE_TOTAL: i32 = 2;
const RE_EVERY: i32 = 3;
const RE_CLOUD: i32 = 6;
/// What the functions copy: a number first, room for a Wi-Fi network after it.
#[repr(C, align(8))]
struct ReValue([u32; 0x260 / 4]);

fn re_get(id: i32) -> Option<u32> {
    let f = export(&sys32("reagent.dll"), "WinReGetSetting")?;
    let mut v = ReValue([0; 0x260 / 4]);
    unsafe {
        let f: unsafe extern "system" fn(i32, *mut ReValue) -> BOOL = transmute(f);
        (f(id, &mut v) != 0).then_some(v.0[0])
    }
}
fn re_set(id: i32, n: u32) -> bool {
    let Some(f) = export(&sys32("reagent.dll"), "WinReSetSetting") else { return false };
    let mut v = ReValue([0; 0x260 / 4]);
    v.0[0] = n;
    unsafe {
        let f: unsafe extern "system" fn(i32, *const ReValue) -> BOOL = transmute(f);
        f(id, &v) != 0
    }
}
fn re_managed(id: i32) -> bool {
    let Some(f) = export(&sys32("reagent.dll"), "WinReIsSettingManaged") else { return false };
    let mut v = [0i32; 2];
    unsafe {
        let f: unsafe extern "system" fn(i32, *mut i32) -> BOOL = transmute(f);
        f(id, v.as_mut_ptr()) != 0 && v[0] != 0
    }
}
fn qmr_now() -> Option<Qmr> {
    Some(Qmr { cloud: re_get(RE_CLOUD)? != 0, auto: re_get(RE_AUTO)? != 0, total: re_get(RE_TOTAL).unwrap_or(2400), every: re_get(RE_EVERY).unwrap_or(30) })
}
fn qmr_text(q: Qmr) -> String {
    format!("{},{},{},{}", q.cloud as u8, q.auto as u8, q.total, q.every)
}
fn qmr_from(s: &str) -> Option<Qmr> {
    let v: Vec<u32> = s.trim().split(',').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    match v[..] {
        [cloud @ (0 | 1), auto @ (0 | 1), total, every] => Some(Qmr { cloud: cloud == 1, auto: auto == 1, total, every }),
        _ => None,
    }
}
/// The elevated side: read ("qmr"), or write what changed ("qmr <values>").
pub(super) fn qmr_admin(new: Option<&str>) -> Result<String, String> {
    const NO: &str = "Windows didn't give the settings of quick machine recovery. Its recovery environment may be off.";
    let old = qmr_now().ok_or(NO)?;
    if let Some(s) = new {
        let q = qmr_from(s).filter(|q| (*q).total <= 10080 && q.every <= 1440).ok_or(tr!("Bad settings."))?;
        // without the cloud there is nothing to look for by itself: that one goes first, as in Windows
        let done = (q.auto == old.auto || re_set(RE_AUTO, q.auto as u32)) && (q.cloud == old.cloud || re_set(RE_CLOUD, q.cloud as u32)) && (q.total == old.total || re_set(RE_TOTAL, q.total)) && (q.every == old.every || re_set(RE_EVERY, q.every));
        if !done {
            return Err(tr!("Windows didn't accept the change.").into());
        }
    }
    qmr_now().map(qmr_text).ok_or_else(|| NO.into())
}

const Q_LOAD: u32 = 1;
const Q_CLOUD: u32 = 2;
const Q_AUTO: u32 = 3;
const Q_EVERY: u32 = 4;
const Q_TOTAL: u32 = 5;
struct QmrFacts {
    /// Windows has it.
    have: bool,
    now: Option<Qmr>,
    managed: bool,
}
fn qmr_facts() -> QmrFacts {
    let have = export(&sys32("reagent.dll"), "WinReGetSetting").is_some();
    QmrFacts { have, now: if have { qmr_now() } else { None }, managed: have && (re_managed(RE_CLOUD) || re_managed(RE_AUTO)) }
}
pub(super) struct QuickRecovery {
    data: Arc<Load<QmrFacts>>,
    job: Job,
}
impl QuickRecovery {
    pub(super) fn new(hwnd: HWND) -> QuickRecovery {
        QuickRecovery { data: Arc::new(Load::new(hwnd, qmr_facts)), job: Job::default() }
    }
    fn go(&self, hwnd: HWND, new: Option<Qmr>) {
        let data = self.data.clone();
        self.job.run(hwnd, if new.is_some() { tr!("Saving...") } else { tr!("Reading the recovery settings...") }, move || {
            let t = match new {
                Some(q) => admin(&["qmr", &qmr_text(q)])?,
                None => admin(&["qmr"])?,
            };
            if let Some(f) = data.get().as_mut() {
                f.now = qmr_from(&t);
            }
            Ok(String::new())
        });
    }
}
impl Native for QuickRecovery {
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("When Windows can't start, quick machine recovery connects to the internet from the recovery environment and looks for a solution."), p.t.dim);
        self.job.draw(p);
        let idle = self.job.idle();
        let g = self.data.get();
        let Some(f) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if !f.have {
            return p.para(tr!("This version of Windows has no quick machine recovery."), p.t.dim);
        }
        let Some(q) = f.now else {
            return p.native_row(tr!("Quick machine recovery"), tr!("Windows only gives these settings to administrators on this PC"), 0, btn(tr!("Show settings")), idle, Q_LOAD);
        };
        if f.managed {
            p.para(tr!("Some of these settings are managed by your organization."), p.t.danger);
        }
        let on = idle && !f.managed;
        p.native_row(tr!("Quick machine recovery"), tr!("Look for solutions online if this PC can't start"), 0, Ctl::Switch(q.cloud), on, Q_CLOUD);
        p.native_row(tr!("Continue searching if a solution isn't found"), tr!("Connect and look again by itself, without asking"), 0, Ctl::Switch(q.auto && q.cloud), on && q.cloud, Q_AUTO);
        if q.auto && q.cloud {
            p.native_row(tr!("Look for solutions every"), "", 1, Ctl::Combo(span(q.every)), on, Q_EVERY);
            p.native_row(tr!("Restart after"), tr!("Windows then tries to start again"), 1, Ctl::Combo(span(q.total)), on, Q_TOTAL);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id == Q_LOAD {
            return self.go(hwnd, None);
        }
        let Some(old) = self.data.get().as_ref().and_then(|f| f.now) else { return };
        let mut q = old;
        match id {
            Q_CLOUD => {
                q.cloud = !q.cloud;
                q.auto &= q.cloud;
            }
            Q_AUTO => q.auto = !q.auto,
            Q_EVERY => q.every = pick_span(hwnd, x, y, &EVERY, q.every).unwrap_or(q.every),
            Q_TOTAL => q.total = pick_span(hwnd, x, y, &TOTAL, q.total).unwrap_or(q.total),
            _ => {}
        }
        if q != old {
            self.go(hwnd, Some(q));
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ point-in-time restore
/// PITR.dll: plain C++ interfaces (a vtable, no IUnknown).
mod api {
    use super::*;
    type P = *mut c_void;
    unsafe fn slot(p: P, i: usize) -> *const c_void {
        *(*(p as *const *const *const c_void)).add(i)
    }
    /// A setting's place in the interface; four functions each (three in the older one).
    #[derive(Clone, Copy, PartialEq)]
    pub enum Set {
        Active = 0,
        Interval = 2,
        Keep = 4,
        Limit = 5,
    }
    const UX: u32 = 2; // the level the Settings app writes at
    pub struct Pitr {
        base: P,
        settings: P,
        /// Functions of each setting.
        group: usize,
    }
    pub struct Point {
        pub made: u64,
        pub size: u64,
    }
    impl Pitr {
        pub fn open() -> Option<Pitr> {
            let dll = sys32("OOBE\\PITR.dll");
            unsafe {
                let base: unsafe extern "system" fn(*const u16, u32, *mut P) -> HRESULT = transmute(export(&dll, "GetPITRInterface_Internal")?);
                let settings: unsafe extern "system" fn(P, u32, *mut P) -> HRESULT = transmute(export(&dll, "GetSettingsInterface_Internal")?);
                let mut b: P = std::ptr::null_mut();
                if base(std::ptr::null(), 1, &mut b) < 0 || b.is_null() {
                    return None;
                }
                let mut me = Pitr { base: b, settings: std::ptr::null_mut(), group: 4 };
                for (version, group) in [(2, 4), (1, 3)] {
                    let mut s: P = std::ptr::null_mut();
                    if settings(b, version, &mut s) >= 0 && !s.is_null() {
                        (me.settings, me.group) = (s, group);
                        return Some(me);
                    }
                }
                None
            }
        }
        pub fn get(&self, s: Set) -> u32 {
            let mut level = 0u32;
            unsafe {
                let f: unsafe extern "system" fn(P, u32, *mut u32) -> u32 = transmute(slot(self.settings, s as usize * self.group));
                f(self.settings, 5, &mut level)
            }
        }
        pub fn set(&self, s: Set, v: u32) -> HRESULT {
            unsafe {
                let f: unsafe extern "system" fn(P, u32, u32) -> HRESULT = transmute(slot(self.settings, s as usize * self.group + 1));
                f(self.settings, UX, v)
            }
        }
        /// False when an organization set it.
        pub fn free(&self, s: Set) -> bool {
            self.group < 4
                || unsafe {
                    let f: unsafe extern "system" fn(P, u32) -> BOOL = transmute(slot(self.settings, s as usize * 4 + 3));
                    f(self.settings, UX) != 0
                }
        }
        /// The restore points, newest first; None when Windows doesn't say.
        pub fn points(&self) -> Option<Vec<Point>> {
            unsafe {
                let list: unsafe extern "system" fn(P, *mut P) -> HRESULT = transmute(slot(self.base, 4));
                let mut e: P = std::ptr::null_mut();
                if list(self.base, &mut e) < 0 || e.is_null() {
                    return None;
                }
                let next: unsafe extern "system" fn(P, *mut P) -> HRESULT = transmute(slot(e, 1));
                let mut v = vec![];
                // a limit, in case the end never comes
                for _ in 0..500 {
                    let mut s: P = std::ptr::null_mut();
                    if next(e, &mut s) < 0 || s.is_null() {
                        break;
                    }
                    let present: unsafe extern "system" fn(P) -> BOOL = transmute(slot(s, 1));
                    let made: unsafe extern "system" fn(P, *mut FILETIME) -> *mut FILETIME = transmute(slot(s, 2));
                    let size: unsafe extern "system" fn(P) -> i64 = transmute(slot(s, 4));
                    if present(s) & 0xff != 0 {
                        let mut t = FILETIME { lo: 0, hi: 0 };
                        made(s, &mut t);
                        v.push(Point { made: (t.hi as u64) << 32 | t.lo as u64, size: size(s).max(0) as u64 });
                    }
                    release(s, 8);
                }
                release(e, 2);
                v.sort_by_key(|p| std::cmp::Reverse(p.made));
                Some(v)
            }
        }
    }
    unsafe fn release(p: P, i: usize) {
        let f: unsafe extern "system" fn(P) = transmute(slot(p, i));
        f(p);
    }
    impl Drop for Pitr {
        fn drop(&mut self) {
            unsafe {
                if !self.settings.is_null() {
                    release(self.settings, if self.group == 4 { 24 } else { 18 });
                }
                release(self.base, 9);
            }
        }
    }
}
use api::{Pitr, Point, Set};

const CADENCE: [u32; 5] = [240, 360, 720, 960, 1440];
const KEEP: [u32; 5] = [360, 720, 960, 1440, 4320];
/// Megabytes.
const LIMIT: (u32, u32) = (2 << 10, 50 << 10);

struct Times {
    on: bool,
    every: u32,
    keep: u32,
    limit: u32,
    free: [bool; 4],
    points: Option<Vec<Point>>,
}
fn times() -> Option<Times> {
    let p = Pitr::open()?;
    let all = [Set::Active, Set::Interval, Set::Keep, Set::Limit];
    Some(Times { on: p.get(Set::Active) != 0, every: p.get(Set::Interval), keep: p.get(Set::Keep), limit: p.get(Set::Limit), free: all.map(|s| p.free(s)), points: p.points() })
}
/// A change asked for on the command line, when it is one Windows' own page can make.
fn pitr_change(name: &str, v: &str) -> Option<(Set, u32)> {
    let v: u32 = v.parse().ok()?;
    match name {
        "on" if v < 2 => Some((Set::Active, v)),
        "every" if CADENCE.contains(&v) => Some((Set::Interval, v)),
        "keep" if KEEP.contains(&v) => Some((Set::Keep, v)),
        "limit" if (LIMIT.0..=LIMIT.1).contains(&v) => Some((Set::Limit, v)),
        _ => None,
    }
}
pub(super) fn pitr_admin(name: &str, v: &str) -> Result<String, String> {
    let (s, v) = pitr_change(name, v).ok_or(tr!("Bad settings."))?;
    let p = Pitr::open().ok_or(tr!("This version of Windows has no point-in-time restore."))?;
    match p.set(s, v) {
        r if r >= 0 => Ok(String::new()),
        r if r as u32 == 0x8007_0032 => Err(tr!("Point-in-time restore isn't available in this version of Windows yet.").into()),
        r if r as u32 == 0x8007_10E0 => Err(tr!("Your organization manages this setting.").into()),
        r => Err(tf!("Windows didn't accept the change (error {0}).", format!("{:08X}", r))),
    }
}

const T_ON: u32 = 1;
const T_EVERY: u32 = 2;
const T_KEEP: u32 = 3;
const T_LIMIT: u32 = 4;
const T_BOOT: u32 = 5;
pub(super) struct PointInTime {
    data: Arc<Load<Option<Times>>>,
    job: Job,
    /// Where the slider was let go, until Windows has the value.
    limit: Arc<Mutex<Option<u32>>>,
}
impl PointInTime {
    pub(super) fn new(hwnd: HWND) -> PointInTime {
        PointInTime { data: Arc::new(Load::new(hwnd, times)), job: Job::default(), limit: Default::default() }
    }
    fn set(&self, hwnd: HWND, name: &'static str, v: u32) {
        let (data, limit) = (self.data.clone(), self.limit.clone());
        self.job.run(hwnd, tr!("Saving..."), move || {
            let r = admin(&["pitr", name, &v.to_string()]);
            let new = times();
            *data.get() = Some(new);
            *lk(&limit) = None;
            r
        });
    }
}
impl Native for PointInTime {
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Windows can save the state of this PC several times a day: apps, settings and files. If something goes wrong, you go back to one of those moments from the recovery tools."), p.t.dim);
        self.job.draw(p);
        let g = self.data.get();
        let Some(t) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        let Some(t) = t else {
            p.para(tr!("This version of Windows has no point-in-time restore. System Restore can undo changes to the system, without your files."), p.t.dim);
            p.nav_row(tr!("Open System Restore"), "", 0, Hot::Act(Action::Run("rstrui.exe".into())));
            return;
        };
        let idle = self.job.idle();
        if t.free.contains(&false) {
            p.para(tr!("Some of these settings are managed by your organization."), p.t.danger);
        }
        p.native_row(tr!("Point-in-time restore"), tr!("Save restore points automatically"), 0, Ctl::Switch(t.on), idle && t.free[0], T_ON);
        if t.on {
            p.native_row(tr!("Save a restore point every"), "", 1, Ctl::Combo(span(t.every)), idle && t.free[1], T_EVERY);
            p.native_row(tr!("Keep restore points for"), tr!("Older ones are deleted"), 1, Ctl::Combo(span(t.keep)), idle && t.free[2], T_KEEP);
            let limit = lk(&self.limit).unwrap_or(t.limit).clamp(LIMIT.0, LIMIT.1);
            p.native_row(tr!("Maximum disk space"), &tf!("{0} GB. When it is full, the oldest restore points are deleted", limit >> 10), 1, Ctl::Slider((limit >> 10) as f64, (LIMIT.0 >> 10) as f64, (LIMIT.1 >> 10) as f64), idle && t.free[3], T_LIMIT);
        }
        p.section(tr!("Restore points"));
        match &t.points {
            None => p.para(tr!("Windows didn't give the list of restore points."), p.t.dim),
            Some(v) if v.is_empty() => p.para(tr!("There are no restore points yet."), p.t.dim),
            Some(v) => {
                p.para(&tf!("{0} in all.", fmt_size(v.iter().map(|x| x.size).sum())), p.t.dim);
                for x in v.iter().take(40) {
                    p.set_row(&fmt_time(x.made), "", 0, Ctl::Text(if x.size > 0 { fmt_size(x.size) } else { String::new() }), true, &|_| Hot::Refresh, None);
                }
                p.native_row(tr!("Go back to a restore point"), tr!("Restart to the recovery tools, then choose Troubleshoot > Point-in-time restore"), 0, btn(tr!("Restart now")), idle, T_BOOT);
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some((on, every, keep, some)) = self.data.get().as_ref().and_then(|t| t.as_ref()).map(|t| (t.on, t.every, t.keep, t.points.as_ref().is_some_and(|p| !p.is_empty()))) else { return };
        match id {
            T_ON => {
                if on && some && !crate::dialogs::confirm(hwnd, tr!("Point-in-time restore"), tr!("Turn off point-in-time restore?\n\nWindows stops saving restore points and may delete the ones it has.")) {
                    return;
                }
                self.set(hwnd, "on", !on as u32);
            }
            T_EVERY => {
                if let Some(v) = pick_span(hwnd, x, y, &CADENCE, every) {
                    self.set(hwnd, "every", v);
                }
            }
            T_KEEP => {
                let Some(v) = pick_span(hwnd, x, y, &KEEP, keep) else { return };
                if v < keep && some && !crate::dialogs::confirm(hwnd, tr!("Point-in-time restore"), &tf!("Keep restore points for {0} only?\n\nWindows deletes the older ones.", span(v))) {
                    return;
                }
                self.set(hwnd, "keep", v);
            }
            T_BOOT => {
                if crate::dialogs::confirm(hwnd, tr!("Point-in-time restore"), tr!("Restart to the recovery tools?\n\nThere, choose Troubleshoot > Point-in-time restore. Nothing is restored until you confirm it there.\n\nYour PC restarts now. Save your work first.")) {
                    self.job.run(hwnd, tr!("Restarting..."), || super::system::shutdown(&["/r", "/o", "/t", "0"]));
                }
            }
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, v: f64, hwnd: HWND) {
        if id == T_LIMIT && self.job.idle() {
            let mb = gb_at(v) << 10;
            *lk(&self.limit) = Some(mb);
            self.set(hwnd, "limit", mb);
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
/// The gigabytes at a place of the slider (0 to 1).
fn gb_at(v: f64) -> u32 {
    let (lo, hi) = ((LIMIT.0 >> 10) as f64, (LIMIT.1 >> 10) as f64);
    (lo + v.clamp(0.0, 1.0) * (hi - lo)).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recovery_settings_text() {
        let q = Qmr { cloud: true, auto: false, total: 2400, every: 30 };
        assert_eq!(qmr_from(&qmr_text(q)), Some(q));
        assert_eq!(qmr_from("1,0,2400"), None);
        assert_eq!(qmr_from("1,x,2400,30"), None);
        assert_eq!(qmr_from("2,0,2400,30"), None);
    }
    #[test]
    fn restore_point_changes_are_checked() {
        assert!(pitr_change("every", "240").is_some());
        assert!(pitr_change("every", "5").is_none());
        assert!(pitr_change("limit", "2047").is_none());
        assert!(pitr_change("limit", "51200").is_some());
        assert!(pitr_change("other", "1").is_none());
        assert_eq!((gb_at(0.0), gb_at(1.0), gb_at(7.0)), (2, 50, 50));
    }
}
