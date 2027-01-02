//! Purpose-built parts of the Settings pages (pages.rs): what a list of switches
//! and choices can't show. Each file has the pages of one area and a
//! `page(key, hwnd)` that makes the part for a page key of settings.txt.
// Each file declares what it calls, with its own pointer types for the same function.
#![allow(clashing_extern_declarations)]

pub mod display;
mod sound_power;
pub use sound_power::{can_hibernate, set_energy_saver};
mod system;
pub use system::name_drive;
pub mod behavior;
pub mod devices;
mod developer;
mod cameras;
mod network;
pub mod personalization;
mod apps;
pub use apps::keep_aliases_off;
mod accounts_time;
pub use accounts_time::{has_speech, language_page};
pub use accounts_time::user_card;
mod ime;
mod accessibility;
mod privacy;
pub use privacy::pick_folder;
mod recovery;
mod update;

use super::catalog::{Action, Page};
use super::pages::{Ctl, Op};
use super::{Hot, Pen};
use crate::sys::*;
use crate::util::*;
use std::sync::{Arc, Mutex};

pub trait Native {
    /// Draw at `p.y`, moving it down. Runs on every paint: no slow calls.
    fn draw(&self, p: &mut Pen);
    /// A control made with `Pen::native_row` (or a `Hot::Native(id, _)`) was used.
    /// `x`, `y`: screen position for a menu. Runs on the UI thread: slow work goes to a thread.
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32);
    /// A slider was let go at `v`.
    fn slide(&mut self, _id: u32, _v: f64, _hwnd: HWND) {}
    /// Leave a generic row (setting id) out: this part has it.
    fn hides(&self, _id: &str) -> bool {
        false
    }
    /// True when nothing of the generic rows is needed under it.
    fn replaces(&self) -> bool {
        false
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetExitCodeProcess(p: HANDLE, code: *mut u32) -> BOOL;
}

/// The purpose-built part of a page, if it has one.
pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    let makers: &[fn(&str, HWND) -> Option<Box<dyn Native>>] = &[display::page, sound_power::page, system::page, behavior::page, devices::page, network::page, personalization::page, apps::page, accounts_time::page, ime::page, accessibility::page, privacy::page, update::page];
    makers.iter().find_map(|f| f(key, hwnd))
}

/// Name of a sub-page that settings.txt doesn't have (or doesn't name).
pub fn title(key: &str) -> Option<String> {
    ime::title(key).or_else(|| accounts_time::lang_title(key))
}
/// The page such a sub-page belongs to.
pub fn parent(key: &str) -> Option<&'static str> {
    if key.starts_with("Ime/Pinyin/") {
        Some("Ime/Pinyin")
    } else if key.starts_with(accounts_time::LANG_PAGE) {
        Some("TimeRegionLanguage")
    } else {
        key.starts_with("Ime/").then_some("TimeLanguageKeyboard")
    }
}
/// The page we have for an `ms-settings:` name that Windows sends to a page above it.
pub fn page_of_uri(name: &str) -> Option<&'static str> {
    ime::page_of_uri(name)
}

/// `--settings-do <area> <args..>`: the part of a change that needs administrator
/// rights, in an elevated run of this exe. Returns the exit code (0 = done).
pub fn elevated(area: &str, args: &[String]) -> i32 {
    match area {
        "display" => display::elevated(args),
        "sound_power" => sound_power::elevated(args),
        "system" => system::elevated(args),
        "behavior" => behavior::elevated(args),
        "devices" => devices::elevated(args),
        "network" => network::elevated(args),
        "personalization" => personalization::elevated(args),
        "apps" => apps::elevated(args),
        "accounts_time" => accounts_time::elevated(args),
        "accessibility" => accessibility::elevated(args),
        "privacy" => privacy::elevated(args),
        "update" => update::elevated(args),
        "recycle" => crate::recycle::elevated(args),
        "defaults" => crate::defaults::elevated(args),
        "diskimage" => crate::diskimage::elevated(args),
        _ => 2,
    }
}
/// Run `elevated(area, args)` with administrator rights (asks the user when this
/// process has none) and wait. True when it returned 0. Blocks: call it on a thread.
#[allow(dead_code)]
pub fn run_elevated(area: &str, args: &[&str]) -> bool {
    if crate::logging::elevated() {
        return elevated(area, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()) == 0;
    }
    let quote = |s: &str| format!("\"{}\"", s.replace('"', "\\\""));
    let mut line = format!("--settings-do {area}");
    for a in args {
        line.push(' ');
        line.push_str(&quote(a));
    }
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let (f, p, v) = (wz(&exe), wz(&line), wz("runas"));
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOASYNC | 0x40 /*SEE_MASK_NOCLOSEPROCESS*/;
        sei.lpFile = f.as_ptr();
        sei.lpParameters = p.as_ptr();
        sei.lpVerb = v.as_ptr();
        // 0 would hide the first window the other process shows
        sei.nShow = SW_SHOWNORMAL;
        AllowSetForegroundWindow(u32::MAX /*ASFW_ANY*/);
        if ShellExecuteExW(&mut sei) == 0 || sei.hProcess == 0 {
            return false;
        }
        WaitForSingleObject(sei.hProcess, u32::MAX);
        let mut code = 1u32;
        GetExitCodeProcess(sei.hProcess, &mut code);
        CloseHandle(sei.hProcess);
        code == 0
    }
}

/// A menu of choices at (x, y); the index picked.
#[allow(dead_code)]
pub fn choose(hwnd: HWND, x: i32, y: i32, choices: &[String], current: Option<usize>) -> Option<usize> {
    use crate::popmenu::{track, Icon, PItem};
    let items = choices.iter().enumerate().map(|(i, c)| PItem::new(i as u32 + 1, &crate::i18n::of(c).replace('&', "&&"), Icon::None).checked(current == Some(i))).collect();
    track(hwnd, x, y, items, &mut |_| vec![], false).map(|i| i as usize - 1)
}
/// The page with this key of settings.txt.
#[allow(dead_code)]
pub fn go(key: &str) -> Hot {
    Hot::Act(Action::Page(Page::Set(key.into())))
}
/// An address, program or `ms-settings:` page.
#[allow(dead_code)]
pub fn open(uri: &str) -> Hot {
    Hot::Act(Action::Uri(uri.into()))
}
/// Tell the running programs that a setting changed (WM_SETTINGCHANGE).
#[allow(dead_code)]
pub fn announce(area: &str) {
    let a = wz(area);
    unsafe { SendMessageTimeoutW(0xffff, 0x001A, 0, a.as_ptr() as isize, 2 /*SMTO_ABORTIFHUNG*/, 1000, std::ptr::null_mut()) };
}

/// Data a page loads on a thread; the page is drawn again when it arrives.
pub struct Load<T>(Arc<Mutex<Option<T>>>);
impl<T: Send + 'static> Load<T> {
    pub fn new(hwnd: HWND, f: impl FnOnce() -> T + Send + 'static) -> Load<T> {
        let l = Load(Arc::new(Mutex::new(None)));
        l.again(hwnd, f);
        l
    }
    /// Load again (after a change); the old data stays until the new is there.
    pub fn again(&self, hwnd: HWND, f: impl FnOnce() -> T + Send + 'static) {
        let out = self.0.clone();
        std::thread::spawn(move || {
            com_init();
            let v = f();
            *out.lock().unwrap() = Some(v);
            invalidate(hwnd);
        });
    }
    /// None while loading.
    pub fn get(&self) -> std::sync::MutexGuard<'_, Option<T>> {
        self.0.lock().unwrap()
    }
}

impl Pen<'_> {
    /// A row whose control calls `Native::act(id, ..)`.
    pub(super) fn native_row(&mut self, name: &str, desc: &str, level: i32, ctl: Ctl, on: bool, id: u32) {
        self.set_row(name, desc, level, ctl, on, &|op| Hot::Native(id, op == Op::Slide), None);
    }
}
