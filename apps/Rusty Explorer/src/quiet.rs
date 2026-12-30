//! Do not disturb: Rusty Explorer's own switch (`config.dnd`), the rules that turn it on
//! by themselves (hours, duplicated display, games, full screen) and the apps that may
//! notify anyway. The rules are kept where Windows' Settings keeps them, through its
//! notification service, and also in config.ini for a Windows without that service.
//! What they look for is checked here: Windows gets it from explorer.exe.
use crate::config;
use crate::quick::winrt::iid;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;

// ------------------------------------------------------------------ Windows' notification service
// Quiet hours in WpnUserService (QuietHours.dll). Not documented: the slots, parameters and
// enum values below were read from Microsoft's public symbols of the DLL of build 26200.
const CLSID_QUIET: GUID = iid("f53321fa-34f8-4b7f-b9a3-361877cb94cf");
const IID_QUIET: GUID = iid("6bff4732-81ec-4ffb-ae67-b6c1bc29631f");
const PRIORITY: &str = "Microsoft.QuietHoursProfile.PriorityOnly";
const UNRESTRICTED: &str = "Microsoft.QuietHoursProfile.Unrestricted";
/// IQuietMoment modes (QuietMomentFactory::CreateMode<..>).
const SCHEDULED: i32 = 0;
const PRESENTATION: i32 = 1;
const GAME: i32 = 2;
const FULL_SCREEN: i32 = 5;

type Obj = *mut c_void;
type GetStr = unsafe extern "system" fn(Obj, *mut *mut u16) -> HRESULT;
type PutStr = unsafe extern "system" fn(Obj, *const u16) -> HRESULT;
type GetInt = unsafe extern "system" fn(Obj, *mut i32) -> HRESULT;
type PutInt = unsafe extern "system" fn(Obj, i32) -> HRESULT;
type GetTime = unsafe extern "system" fn(Obj, *mut SYSTEMTIME) -> HRESULT;
type PutTime = unsafe extern "system" fn(Obj, SYSTEMTIME) -> HRESULT;

fn service() -> Option<Com> {
    let mut p = std::ptr::null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_QUIET, std::ptr::null_mut(), 4 /*CLSCTX_LOCAL_SERVER*/, &IID_QUIET, &mut p) };
    (hr == 0 && !p.is_null()).then(|| Com(p))
}
/// Whether Windows' do not disturb is on (its rules can turn it on too).
pub fn windows_on() -> Option<bool> {
    let q = service()?;
    let mut s: *mut u16 = std::ptr::null_mut();
    unsafe {
        let get: GetStr = q.f(12); // get_ActiveProfile
        if get(q.0, &mut s) != 0 || s.is_null() {
            return None;
        }
        Some(!take_cotask_str(s).eq_ignore_ascii_case(UNRESTRICTED))
    }
}
pub fn set_windows(on: bool) -> bool {
    let Some(q) = service() else { return false };
    let put: PutStr = unsafe { q.f(4) }; // put_UserSelectedProfile
    unsafe { put(q.0, wz(if on { PRIORITY } else { UNRESTRICTED }).as_ptr()) == 0 }
}
fn priority_profile() -> Option<Com> {
    let q = service()?;
    let mut p = std::ptr::null_mut();
    let get: unsafe extern "system" fn(Obj, *const u16, *mut Obj) -> HRESULT = unsafe { q.f(5) }; // GetProfile
    (unsafe { get(q.0, wz(PRIORITY).as_ptr(), &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
/// Apps that may notify during do not disturb.
pub fn allowed_apps() -> Option<Vec<String>> {
    let p = priority_profile()?;
    let (mut n, mut list) = (0u32, std::ptr::null_mut::<*mut u16>());
    unsafe {
        let get: unsafe extern "system" fn(Obj, *mut u32, *mut *mut *mut u16) -> HRESULT = p.f(11); // GetAllowedApps
        if get(p.0, &mut n, &mut list) != 0 {
            return None;
        }
        let mut v = vec![];
        if !list.is_null() {
            for i in 0..n as usize {
                let s = *list.add(i);
                if !s.is_null() {
                    v.push(take_cotask_str(s));
                }
            }
            CoTaskMemFree(list as *mut c_void);
        }
        Some(v)
    }
}
pub fn allow_app(id: &str, on: bool) -> bool {
    let Some(p) = priority_profile() else { return false };
    let f: PutStr = unsafe { p.f(if on { 12 } else { 13 }) }; // AddAllowedApp, RemoveAllowedApp
    unsafe { f(p.0, wz(id).as_ptr()) == 0 }
}
/// One of the service's rules (IQuietMoment).
fn moment(mode: i32) -> Option<Com> {
    let q = service()?;
    let mut m = std::ptr::null_mut();
    let manager: unsafe extern "system" fn(Obj, *mut Obj) -> HRESULT = unsafe { q.f(8) }; // get_QuietMomentsManager
    if unsafe { manager(q.0, &mut m) } != 0 || m.is_null() {
        return None;
    }
    let m = Com(m);
    let mut p = std::ptr::null_mut();
    let get: unsafe extern "system" fn(Obj, i32, *mut Obj) -> HRESULT = unsafe { m.f(4) }; // GetQuietMoment
    (unsafe { get(m.0, mode, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
fn moment_on(m: &Com) -> Option<bool> {
    let mut v = 0;
    let get: GetInt = unsafe { m.f(4) }; // get_IsEnabled
    (unsafe { get(m.0, &mut v) } == 0).then_some(v != 0)
}

// ------------------------------------------------------------------ the rules
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rules {
    pub hours: bool,
    /// Minutes of the day.
    pub from: u16,
    pub to: u16,
    /// 0 daily, 1 weekends, 2 weekdays (as Windows counts them).
    pub repeat: u8,
    pub duplicate: bool,
    pub game: bool,
    pub full_screen: bool,
}
impl Default for Rules {
    /// Windows' own.
    fn default() -> Rules {
        Rules { hours: false, from: 23 * 60, to: 7 * 60, repeat: 0, duplicate: true, game: true, full_screen: true }
    }
}
impl Rules {
    fn parse(s: &str) -> Option<Rules> {
        let v: Vec<u16> = s.split(',').map(|x| x.trim().parse()).collect::<Result<_, _>>().ok()?;
        let &[hours, from, to, repeat, duplicate, game, full] = v.as_slice() else { return None };
        (from < 1440 && to < 1440 && repeat < 3).then_some(Rules { hours: hours != 0, from, to, repeat: repeat as u8, duplicate: duplicate != 0, game: game != 0, full_screen: full != 0 })
    }
    fn text(&self) -> String {
        format!("{},{},{},{},{},{},{}", self.hours as u8, self.from, self.to, self.repeat, self.duplicate as u8, self.game as u8, self.full_screen as u8)
    }
    fn from_windows() -> Option<Rules> {
        let s = moment(SCHEDULED)?;
        let time = |slot: usize| {
            let mut t = SYSTEMTIME::default();
            let get: GetTime = unsafe { s.f(slot) };
            (unsafe { get(s.0, &mut t) } == 0 && t.wHour < 24 && t.wMinute < 60).then_some(t.wHour * 60 + t.wMinute)
        };
        let mut repeat = 0;
        let get: GetInt = unsafe { s.f(16) }; // get_RepeatType
        if unsafe { get(s.0, &mut repeat) } != 0 || !(0..3).contains(&repeat) {
            return None;
        }
        Some(Rules {
            hours: moment_on(&s)?,
            from: time(12)?, // get_StartTime
            to: time(14)?,   // get_EndTime
            repeat: repeat as u8,
            duplicate: moment_on(&moment(PRESENTATION)?)?,
            game: moment_on(&moment(GAME)?)?,
            full_screen: moment_on(&moment(FULL_SCREEN)?)?,
        })
    }
    /// Blocks: call it on a thread.
    pub fn load() -> Rules {
        Self::from_windows().or_else(|| Self::parse(&config::snapshot().dnd_rules)).unwrap_or_default()
    }
    /// Change them, in Windows (only what differs) and in config.ini, which tells the shell. Blocks.
    pub fn save(&self) {
        if let Some(old) = Self::from_windows() {
            let set = |mode: i32, was: bool, on: bool| {
                if was != on {
                    if let Some(m) = moment(mode) {
                        let put: PutInt = unsafe { m.f(5) }; // put_IsEnabled
                        unsafe { put(m.0, on as i32) };
                    }
                }
            };
            set(PRESENTATION, old.duplicate, self.duplicate);
            set(GAME, old.game, self.game);
            set(FULL_SCREEN, old.full_screen, self.full_screen);
            if let Some(s) = moment(SCHEDULED) {
                let time = |slot: usize, was: u16, m: u16| {
                    if was != m {
                        let t = SYSTEMTIME { wHour: m / 60, wMinute: m % 60, ..Default::default() };
                        let put: PutTime = unsafe { s.f(slot) };
                        unsafe { put(s.0, t) };
                    }
                };
                time(13, old.from, self.from); // put_StartTime
                time(15, old.to, self.to); // put_EndTime
                if old.repeat != self.repeat {
                    let put: PutInt = unsafe { s.f(17) }; // put_RepeatType
                    unsafe { put(s.0, self.repeat as i32) };
                }
            }
            set(SCHEDULED, old.hours, self.hours);
        }
        let text = self.text();
        config::update(|c| c.dnd_rules = text);
    }
    /// Whether the hours include this moment. `day`: 0 = Sunday. The early part of a night that
    /// began the day before belongs to that day.
    fn in_hours(&self, day: u16, minute: u16) -> bool {
        if !self.hours {
            return false;
        }
        let (inside, began) = if self.from < self.to {
            ((self.from..self.to).contains(&minute), day)
        } else if minute >= self.from {
            (true, day)
        } else {
            (minute < self.to, (day + 6) % 7)
        };
        let weekend = began == 0 || began == 6;
        inside
            && match self.repeat {
                1 => weekend,
                2 => !weekend,
                _ => true,
            }
    }
}

// ------------------------------------------------------------------ what is going on now
#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u8)]
enum Why {
    No,
    Hours,
    Duplicate,
    Game,
    FullScreen,
}
static WHY: AtomicU8 = AtomicU8::new(0);
/// The user turned do not disturb off while a rule had it on: until the rule ends.
static SKIP: AtomicBool = AtomicBool::new(false);
/// End of the focus session (FILETIME); 0 = none.
static FOCUS: AtomicU64 = AtomicU64::new(0);
/// Apps that may notify, and those that always may (both in lower case).
static ALLOWED: Mutex<(Vec<String>, Vec<String>)> = Mutex::new((vec![], vec![]));

const QUIET_HOURS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\QuietHours";

fn rule() -> u8 {
    if SKIP.load(Ordering::Relaxed) { 0 } else { WHY.load(Ordering::Relaxed) }
}
/// Do not disturb is on, by hand or by a rule. (Takes the config lock.)
pub fn on() -> bool {
    config::get().dnd || rule() != 0
}
/// When the focus session ends (FILETIME); 0: there is none.
pub fn focus_until() -> u64 {
    FOCUS.load(Ordering::Relaxed)
}
/// Whether a notification of this sender shows no banner now.
pub fn blocks(id: &str) -> bool {
    let (dnd, rule) = (config::get().dnd, rule());
    if !dnd && rule == 0 {
        return false;
    }
    let id = id.to_lowercase();
    let list = ALLOWED.lock().unwrap_or_else(|e| e.into_inner());
    // the chosen apps don't come through while presenting or in full screen, as in Windows
    let strict = rule == Why::Duplicate as u8 || rule == Why::FullScreen as u8;
    !(list.1.contains(&id) || !strict && list.0.contains(&id))
}
/// Why it is on, for the bell's tip.
pub fn text() -> String {
    let until = FOCUS.load(Ordering::Relaxed);
    if config::get().dnd {
        if until > now_filetime() {
            return tf!("Do not disturb is on (focus session until {0})", fmt_clock_st(&filetime_to_local(until), false));
        }
        return tr!("Do not disturb is on").into();
    }
    let why = match rule() {
        x if x == Why::Hours as u8 => tr!("its hours"),
        x if x == Why::Duplicate as u8 => tr!("the display is duplicated"),
        x if x == Why::Game as u8 => tr!("playing a game"),
        _ => tr!("full screen app"),
    };
    tf!("Do not disturb is on ({0})", why)
}
/// The bell or the taskbar's menu was used.
pub fn toggle() {
    let on = on();
    let own = config::get().dnd;
    SKIP.store(on && WHY.load(Ordering::Relaxed) != 0, Ordering::Relaxed);
    let want = !on && WHY.load(Ordering::Relaxed) == 0;
    if own != want {
        config::update(|c| c.dnd = want);
        // the notifications Windows shows itself
        std::thread::spawn(move || {
            com_init();
            set_windows(want);
        });
    }
}

/// Programs Windows knows as games (its Game Bar keeps the list).
fn games() -> Vec<String> {
    const KEY: &str = r"System\GameConfigStore\Children";
    let of = |k: String| reg_get_string(HKEY_CURRENT_USER, &format!("{KEY}\\{k}"), "MatchedExeFullPath").filter(|p| !p.is_empty()).map(|p| p.to_lowercase());
    crate::cpanel::reg_keys(HKEY_CURRENT_USER, KEY).into_iter().filter_map(of).collect()
}
/// The program in front, when its window covers a whole display.
fn covers_display(h: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
    // maximized under a hidden taskbar isn't full screen
    style & WS_CAPTION != WS_CAPTION && crate::taskbar::is_fullscreen(h, &monitor_info_of(h).rcMonitor)
}
#[link(name = "shell32")]
extern "system" {
    fn SHQueryUserNotificationState(state: *mut i32) -> HRESULT;
}
fn now(r: &Rules, games: &[String], excluded: &[String]) -> Why {
    let t = crate::taskbar::local_time();
    if r.in_hours(t.wDayOfWeek, t.wHour * 60 + t.wMinute) {
        return Why::Hours;
    }
    if r.duplicate && crate::quick::duplicating() {
        return Why::Duplicate;
    }
    if !r.game && !r.full_screen {
        return Why::No;
    }
    let fg = unsafe { GetForegroundWindow() };
    if fg == 0 || window_pid(fg) == unsafe { GetCurrentProcessId() } {
        return Why::No;
    }
    let exe = process_path(window_pid(fg)).unwrap_or_default().to_lowercase();
    if r.game {
        let mut state = 0;
        let d3d = unsafe { SHQueryUserNotificationState(&mut state) } == 0 && state == 3 /*QUNS_RUNNING_D3D_FULL_SCREEN*/;
        if d3d || games.contains(&exe) {
            return Why::Game;
        }
    }
    if r.full_screen && !excluded.iter().any(|x| x == file_name(&exe)) && covers_display(fg) {
        return Why::FullScreen;
    }
    Why::No
}

/// Keep watching, in the shell.
pub fn start() {
    let _ = std::thread::Builder::new().name("quiet".into()).spawn(|| {
        com_init();
        let list = |k: &str| reg_values(HKEY_LOCAL_MACHINE, &format!("{QUIET_HOURS}\\{k}"), false).into_iter().map(|x| x.1.to_lowercase()).collect::<Vec<_>>();
        let excluded = list("FullScreenExclusionList");
        let always = list("AlwaysAllowedApps");
        let (mut rules, mut known, mut text) = (Rules::default(), vec![], String::new());
        for tick in 0u64.. {
            let saved = config::snapshot().dnd_rules;
            // Windows' Settings may change them too
            if tick % 15 == 0 || saved != text {
                text = saved;
                rules = Rules::load();
                known = games();
                let apps = allowed_apps().unwrap_or_default().iter().map(|s| s.to_lowercase()).collect();
                *ALLOWED.lock().unwrap_or_else(|e| e.into_inner()) = (apps, always.clone());
            }
            FOCUS.store(crate::cpanel::focus_until(), Ordering::Relaxed);
            let why = now(&rules, &known, &excluded) as u8;
            if WHY.swap(why, Ordering::Relaxed) != why {
                if why == 0 {
                    SKIP.store(false, Ordering::Relaxed);
                }
                debug!("do not disturb rule: {why}");
                for h in crate::app::windows() {
                    invalidate(h);
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_rules_text() {
        let r = Rules { hours: true, from: 1290, to: 415, repeat: 2, duplicate: false, game: true, full_screen: false };
        assert_eq!(Rules::parse(&r.text()), Some(r));
        assert_eq!(Rules::parse(""), None);
        assert_eq!(Rules::parse("1,2000,0,0,1,1,1"), None);
    }
    #[test]
    fn quiet_hours() {
        let night = Rules { hours: true, ..Default::default() };
        assert!(night.in_hours(3, 23 * 60) && night.in_hours(3, 0) && night.in_hours(3, 6 * 60 + 59));
        assert!(!night.in_hours(3, 7 * 60) && !night.in_hours(3, 12 * 60));
        assert!(!Rules::default().in_hours(3, 0));
        // weekdays: the night of Friday lasts into Saturday, that of Sunday doesn't count
        let week = Rules { repeat: 2, ..night };
        assert!(week.in_hours(6, 60) && !week.in_hours(6, 23 * 60) && !week.in_hours(1, 60) && week.in_hours(1, 23 * 60));
        let day = Rules { from: 540, to: 1020, repeat: 1, ..night };
        assert!(day.in_hours(0, 600) && day.in_hours(6, 540) && !day.in_hours(6, 1020) && !day.in_hours(5, 600));
    }
}
