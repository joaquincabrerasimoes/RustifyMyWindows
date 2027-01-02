//! Settings > Apps: installed apps, advanced app settings, app execution aliases,
//! default apps, offline maps, video playback, startup apps and Resume.
use super::super::{engine, sysdata};
use super::*;
use crate::audio::core::{file_description, indirect_string};
use crate::gfx;
use crate::icons;
use crate::openwith;
use crate::quick::winrt::{self, iid, HStr};
use core::ffi::c_void;
use std::collections::HashMap;
use std::sync::Weak;

mod more;
use more::{Details, Impact};

/// For the shell: an app's update brings back the aliases the user turned off. Never returns.
pub fn keep_aliases_off() {
    loop {
        more::restore_aliases_off();
        std::thread::sleep(std::time::Duration::from_secs(15 * 60));
    }
}

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    Some(match key {
        "InstalledApps" => Box::new(Installed::new(hwnd)),
        "AdvancedAppsSettings" => Box::new(Advanced(Load::new(hwnd, advanced))),
        "AppExecutionAlias2" => Box::new(Aliases { list: Load::new(hwnd, aliases), note: Note::default() }),
        "AppsDefaults2" => Box::new(Defaults::new(hwnd, Kind::Apps)),
        "FileAssociation2" => Box::new(Defaults::new(hwnd, Kind::Ext)),
        "UriSchemeAssociation" => Box::new(Defaults::new(hwnd, Kind::Uri)),
        "AppActions" => Box::new(more::Actions::new(hwnd)),
        "AppsForWebsites2" => Box::new(more::Sites::new(hwnd)),
        "Maps2" => Box::new(more::Maps::new(hwnd)),
        "Video2" => Box::new(Video(Load::new(hwnd, video), more::Preview::default())),
        "AppsStartup2" => Box::new(Startup { list: Load::new(hwnd, startup), sort: 0, note: Note::default() }),
        "Resume" => Box::new(Resume(Load::new(hwnd, resume))),
        _ => return None,
    })
}

const EXPLORER: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer";
const STUBS: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\InstallService\\Stubification";
const MAPS: &str = "SYSTEM\\Maps";
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved";
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const SOURCES: [&str; 4] = ["Anywhere", "Recommendations", "PreferStore", "StoreOnly"];

/// The machine-wide changes, each checked: nothing else can be written through here.
pub fn elevated(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let bit = |v: &str| (v == "1") as u32;
    let ok = match a[..] {
        ["source", v] if SOURCES.contains(&v) => reg_set_string(HKEY_LOCAL_MACHINE, EXPLORER, "AicEnabled", v),
        ["archive", sid, v] if sid.starts_with("S-1-") && !sid.contains('\\') => set_dword(HKEY_LOCAL_MACHINE, &format!("{STUBS}\\{sid}"), "EnableAppOffloading", bit(v)),
        ["maps", name, v] if ["AutoUpdateEnabled", "UpdateOnlyOnWifi"].contains(&name) => set_dword(HKEY_LOCAL_MACHINE, MAPS, name, bit(v)),
        ["volume", drive] => more::add_app_volume(drive),
        ["startup", sub, name, v] if ["Run", "Run32", "StartupFolder"].contains(&sub) => set_approved(HKEY_LOCAL_MACHINE, sub, name, v == "1"),
        _ => return 2,
    };
    !ok as i32
}

// ------------------------------------------------------------------ helpers
fn set_value(root: HKEY, key: &str, value: &str, t: u32, data: &[u8]) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(value).as_ptr(), 0, t, data.as_ptr(), data.len() as u32);
        RegCloseKey(k);
        r == 0
    }
}
fn set_dword(root: HKEY, key: &str, value: &str, v: u32) -> bool {
    set_value(root, key, value, REG_DWORD, &v.to_le_bytes())
}
/// The enabled mark of a startup item, as Task Manager writes it: 2 or 3, then when it was turned off.
fn set_approved(root: HKEY, sub: &str, name: &str, on: bool) -> bool {
    let mut b = [0u8; 12];
    b[0] = if on { 2 } else { 3 };
    if !on {
        b[4..].copy_from_slice(&now_filetime().to_le_bytes());
    }
    set_value(root, &format!("{APPROVED}\\{sub}"), name, REG_BINARY, &b)
}

/// What the last action answered (text, is an error), shown at the top of the page.
#[derive(Clone, Default)]
struct Note(Arc<Mutex<(String, bool)>>);
impl Note {
    fn say(&self, hwnd: HWND, s: &str) {
        *self.0.lock().unwrap() = (s.into(), false);
        invalidate(hwnd);
    }
    fn fail(&self, hwnd: HWND, s: &str) {
        *self.0.lock().unwrap() = (s.into(), true);
        invalidate(hwnd);
    }
    fn draw(&self, p: &mut Pen) {
        let (s, bad) = self.0.lock().unwrap().clone();
        p.para(&s, if bad { p.t.danger } else { p.t.accent });
    }
}

/// The data of a `Load`, for a thread that must stop when the page is gone.
fn weak<T>(l: &Load<T>) -> Weak<Mutex<Option<T>>> {
    Arc::downgrade(&l.0)
}
fn put<T>(w: &Weak<Mutex<Option<T>>>, hwnd: HWND, v: T) {
    if let Some(l) = w.upgrade() {
        *l.lock().unwrap() = Some(v);
        invalidate(hwnd);
    }
}
fn nap(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}
/// Run in a multithreaded apartment, where waiting for WinRT operations is fine.
fn mta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0 /*COINIT_MULTITHREADED*/) };
        f()
    })
    .join()
    .ok()
}
fn joined(parts: &[&str]) -> String {
    parts.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  \u{2022}  ")
}

/// A row of a fixed height, so the ones out of view cost nothing. `press` is what a click on the row does.
fn list_row(p: &mut Pen, icon: Option<i32>, name: &str, desc: &str, ctl: Ctl, on: bool, id: u32, press: bool, level: i32) {
    let h = p.s(56);
    let ind = p.s(level * 28);
    let r = gfx::rcw(p.x, p.y, p.w, h);
    p.y += h;
    if r.bottom < p.clip.top || r.top > p.clip.bottom {
        return;
    }
    let hot = Hot::Native(id, false);
    p.card(&r, press && p.hover.as_ref() == Some(&hot));
    let mut x = r.left + ind + p.s(16);
    if let Some(i) = icon {
        let b = gfx::rcw(r.left + ind + p.s(8), r.top, p.s(44), h);
        if i >= 0 {
            icons::draw_centered(p.dc, i, &b, icons::Size::Large);
        } else {
            gfx::glyph(p.dc, p.f.icon, gfx::g::APPS, &b, p.t.dim);
        }
        x = r.left + ind + p.s(60);
    }
    let cw = match &ctl {
        Ctl::None => 0,
        Ctl::Switch(_) => p.switch_w(),
        Ctl::Button(t) => (gfx::measure(p.dc, p.f.ui, t) + p.s(32)).max(p.s(84)),
        Ctl::Text(t) => gfx::measure(p.dc, p.f.ui, t) + p.s(8),
        _ => p.s(180),
    };
    let right = r.right - p.s(if press { 46 } else { 16 });
    let tr = right - cw - p.s(12);
    if desc.is_empty() {
        gfx::label(p.dc, name, &gfx::rc(x, r.top, tr, r.bottom), p.t.text, p.f.ui);
    } else {
        gfx::label(p.dc, name, &gfx::rc(x, r.top + p.s(8), tr, r.top + p.s(29)), p.t.text, p.f.ui);
        gfx::label(p.dc, desc, &gfx::rc(x, r.top + p.s(29), tr, r.bottom - p.s(7)), p.t.dim, p.f.small);
    }
    if press {
        gfx::glyph(p.dc, p.f.icon_sm, '\u{E70D}', &gfx::rcw(r.right - p.s(42), r.top, p.s(32), h), p.t.dim);
        p.hots.push((r, hot));
    }
    p.control(&ctl, gfx::rc(right - cw, r.top, right, r.bottom), on, &|_| Hot::Native(id, false));
}
/// Buttons side by side, wrapping.
fn buttons(p: &mut Pen, items: &[(&str, u32)]) {
    let (left, h) = (p.x + p.s(28), p.s(44));
    let mut x = left;
    for (t, id) in items {
        let w = (gfx::measure(p.dc, p.f.ui, t) + p.s(32)).max(p.s(84));
        if x > left && x + w > p.x + p.w {
            x = left;
            p.y += h;
        }
        p.control(&Ctl::Button(t.to_string()), gfx::rcw(x, p.y, w, h), true, &|_| Hot::Native(*id, false));
        x += w + p.s(8);
    }
    p.y += h + p.s(4);
}
/// A row to another page, when the catalogue has it.
fn page_row(p: &mut Pen, name: &str, desc: &str, key: &str) {
    if engine::page(key).is_some() {
        p.nav_row(name, desc, 0, go(key));
    }
}

// ------------------------------------------------------------------ packaged apps (Windows.Management.Deployment)
const IID_FACTORY: GUID = iid("00000035-0000-0000-c000-000000000046");
const IID_PM: GUID = iid("9a7d4b65-5e8f-4fc7-a2e5-7f6925cb8b53");
const IID_PM2: GUID = iid("f7aad08d-0840-46f2-b5d8-cad47693a095");
const IID_PACKAGE2: GUID = iid("a6612fb6-7688-4ace-95fb-359538e7aa01");
const IID_PACKAGE3: GUID = iid("5f738b61-f86a-4917-93d1-f1ee9d3b35d9");
const IID_PACKAGE4: GUID = iid("65aed1ae-b95b-450c-882b-6255187f397e");
const IID_PACKAGE8: GUID = iid("2c584f7b-ce2a-4be6-a093-77cfbb2a7ea1");
const IID_ENTRY2: GUID = iid("d0a618ad-bf35-42ac-ac06-86eeeb41d04b");
const IID_APPDATA_STATICS: GUID = iid("1e1862e3-698e-49a1-9752-dee94925b9b3");

#[derive(Clone, Default)]
struct Package {
    name: String,
    publisher: String,
    version: String,
    full: String,
    family: String,
    path: String,
    /// App user model ID of its first entry in Start; empty: it has none.
    aumid: String,
    installed: u64,
    /// Part of Windows: can't be removed.
    system: bool,
    /// An add-on of another package.
    optional: bool,
}

fn package_manager() -> Option<Com> {
    winrt::get_obj(&winrt::factory("Windows.Management.Deployment.PackageManager", &IID_FACTORY)?, 6)
}
/// The packages of this user, without frameworks and resources.
fn packages() -> Vec<Package> {
    mta(|| unsafe {
        let mut v = vec![];
        let Some(pm) = package_manager().and_then(|m| m.query(&IID_PM)) else { return v };
        // an empty security ID is the current user
        let Some(it) = winrt::get_obj_with(&pm, 12, std::ptr::null_mut()).and_then(|l| winrt::get_obj(&l, 6)) else { return v };
        while winrt::get_bool(&it, 7) == Some(true) {
            if let Some(p) = winrt::get_obj(&it, 6).and_then(|p| package(&p)) {
                v.push(p);
            }
            if winrt::get_bool(&it, 8) != Some(true) {
                break;
            }
        }
        v
    })
    .unwrap_or_default()
}
unsafe fn package(p: &Com) -> Option<Package> {
    if winrt::get_bool(p, 8) != Some(false) {
        return None; // a framework
    }
    let p2 = p.query(&IID_PACKAGE2)?;
    if winrt::get_bool(&p2, 10) == Some(true) {
        return None; // resources of another package
    }
    let id = winrt::get_obj(p, 6)?;
    let mut ver = [0u16; 4];
    let f: unsafe extern "system" fn(*mut c_void, *mut [u16; 4]) -> HRESULT = id.f(7);
    f(id.0, &mut ver);
    let mut o = Package {
        name: winrt::get_string(&p2, 6),
        publisher: winrt::get_string(&p2, 7),
        version: format!("{}.{}.{}.{}", ver[0], ver[1], ver[2], ver[3]),
        full: winrt::get_string(&id, 12),
        family: winrt::get_string(&id, 13),
        system: p.query(&IID_PACKAGE4).and_then(|q| winrt::get_i32(&q, 6)) == Some(4),
        optional: p.query(&IID_PACKAGE4).and_then(|q| winrt::get_bool(&q, 7)) == Some(true),
        ..Default::default()
    };
    if o.full.is_empty() || o.family.is_empty() {
        return None;
    }
    if o.name.is_empty() {
        o.name = winrt::get_string(&id, 6);
    }
    if let Some(p3) = p.query(&IID_PACKAGE3) {
        let f: unsafe extern "system" fn(*mut c_void, *mut i64) -> HRESULT = p3.f(7);
        let mut t = 0i64;
        if f(p3.0, &mut t) == 0 && t > 0 {
            o.installed = t as u64;
        }
    }
    if let Some(p8) = p.query(&IID_PACKAGE8) {
        o.path = winrt::get_string(&p8, 11);
        if let Some(e) = winrt::get_obj(&p8, 16).and_then(|l| winrt::vector_items(&l).into_iter().next()) {
            o.aumid = e.query(&IID_ENTRY2).map(|e| winrt::get_string(&e, 6)).unwrap_or_default();
        }
    }
    Some(o)
}
/// Wait for a deployment operation; the error text when it failed.
fn deployed(op: Option<Com>) -> Result<(), String> {
    const FAILED: &str = "Windows couldn't do it.";
    let op = op.ok_or(FAILED)?;
    if winrt::wait(&op, 15 * 60_000) {
        return Ok(());
    }
    // IAsyncOperationWithProgress::GetResults -> DeploymentResult.ErrorText
    let t = winrt::get_obj(&op, 10).map(|r| winrt::get_string(&r, 6)).unwrap_or_default();
    Err(if t.trim().is_empty() { FAILED.into() } else { t.trim().to_string() })
}
fn remove_package(full: &str) -> Result<(), String> {
    let full = HStr::new(full);
    let pm = package_manager().and_then(|m| unsafe { m.query(&IID_PM) }).ok_or(tr!("Windows' app installer isn't available."))?;
    deployed(winrt::get_obj_with(&pm, 8, full.0))
}
/// Close the app and register its package again.
fn repair_package(full: &str) -> Result<(), String> {
    let full = HStr::new(full);
    let pm = package_manager().and_then(|m| unsafe { m.query(&IID_PM2) }).ok_or(tr!("Windows' app installer isn't available."))?;
    let mut op: *mut c_void = std::ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { pm.f(8) };
    let hr = unsafe { f(pm.0, full.0, std::ptr::null_mut(), 0x40 /*ForceTargetApplicationShutdown*/, &mut op) };
    deployed((hr == 0 && !op.is_null()).then(|| Com(op)))
}
/// Delete the app's data and settings.
fn clear_data(family: &str) -> Result<(), String> {
    let family = HStr::new(family);
    let op = winrt::factory("Windows.Management.Core.ApplicationDataManager", &IID_APPDATA_STATICS).and_then(|s| winrt::get_obj_with(&s, 6, family.0)).and_then(|d| winrt::get_obj(&d, 8));
    match op {
        Some(op) if winrt::wait(&op, 5 * 60_000) => Ok(()),
        _ => Err(tr!("The app's data couldn't be deleted. Close the app and try again.").into()),
    }
}

// ------------------------------------------------------------------ installed apps
#[derive(Clone)]
enum Source {
    Program(sysdata::Program),
    Package(Package),
}
#[derive(Clone)]
struct App {
    key: String,
    name: String,
    publisher: String,
    version: String,
    /// yyyymmdd
    date: u32,
    /// Where it is installed, when that is known.
    drive: Option<char>,
    src: Source,
}
/// Icon and size of an app, found after the list is on screen.
type Extras = Arc<Mutex<HashMap<String, (i32, u64)>>>;

struct Installed {
    list: Load<Vec<App>>,
    extras: Extras,
    query: String,
    sort: usize,
    only: usize,
    drive: Option<char>,
    open: String,
    /// Of the packaged app that is open.
    details: Load<Details>,
    note: Note,
}
const SORTS: [&str; 5] = ["Name (A to Z)", "Name (Z to A)", "Size (Large to small)", "Date installed", "Publisher"];
const ONLY: [&str; 3] = ["All apps", "Desktop programs", "Store and packaged apps"];
const BG: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\BackgroundAccessApplications";
const BG_CHOICES: [&str; 3] = ["Always", "Power optimized (recommended)", "Never"];

const FIND: u32 = 1;
const SORT: u32 = 2;
const FILTER: u32 = 3;
const RELOAD: u32 = 4;
const UNINSTALL: u32 = 10;
const MODIFY: u32 = 11;
const REPAIR: u32 = 12;
const RESET: u32 = 13;
const LOCATION: u32 = 14;
const LAUNCH: u32 = 15;
const BACKGROUND: u32 = 16;
const TERMINATE: u32 = 17;
const MOVE: u32 = 18;
const DRIVE: u32 = 19;
/// First ids of the permissions and the add-ons of the app that is open.
const PERMISSIONS: u32 = 100;
const ADDONS: u32 = 200;
/// First id of the rows of a list.
const ROWS: u32 = 1000;

fn installed() -> Vec<App> {
    let mut v: Vec<App> = sysdata::programs()
        .into_iter()
        .map(|p| App { key: format!("{}|{}|{}", p.name, p.version, p.uninstall), name: p.name.clone(), publisher: p.publisher.clone(), version: p.version.clone(), date: p.date, drive: [&p.location, &p.icon_path, &p.uninstall].iter().find_map(|f| more::drive_letter(&expand_env(f))), src: Source::Program(p) })
        .collect();
    for p in packages() {
        // what Start doesn't show is a part of something else
        if p.system || p.aumid.is_empty() {
            continue;
        }
        let st = filetime_to_local(p.installed);
        let date = if p.installed == 0 { 0 } else { st.wYear as u32 * 10000 + st.wMonth as u32 * 100 + st.wDay as u32 };
        v.push(App { key: p.full.clone(), name: p.name.clone(), publisher: p.publisher.clone(), version: p.version.clone(), date, drive: more::drive_letter(&p.path), src: Source::Package(p) });
    }
    v.sort_by_cached_key(|a| a.name.to_lowercase());
    v
}
/// Bytes in a folder, without following links. None when the page was left.
fn folder_size(dir: &str, alive: &dyn Fn() -> bool) -> Option<u64> {
    let mut total = 0;
    let mut todo = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = todo.pop() {
        if !alive() {
            return None;
        }
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                todo.push(e.path());
            } else {
                total += m.len();
            }
        }
    }
    Some(total)
}
fn app_icon(a: &App) -> i32 {
    match &a.src {
        Source::Program(p) => {
            let mut f = p.icon_path.clone();
            if f.is_empty() || !path_exists(&f) {
                f = sysdata::split_cmdline(&p.uninstall, path_exists).0;
                if p.msi.is_some() || !path_exists(&f) {
                    return -1;
                }
            }
            icons::path_icon_sync(&f)
        }
        Source::Package(p) => unsafe {
            let mut pidl: *mut c_void = std::ptr::null_mut();
            if SHParseDisplayName(wz(&format!("shell:AppsFolder\\{}", p.aumid)).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) != 0 || pidl.is_null() {
                return -1;
            }
            let i = icons::pidl_icon(pidl);
            ILFree(pidl);
            i
        },
    }
}

impl Installed {
    fn new(hwnd: HWND) -> Installed {
        let extras = Extras::default();
        let list = Load(Arc::new(Mutex::new(None)));
        Self::load(&list, &extras, hwnd);
        Installed { list, extras, query: String::new(), sort: 0, only: 0, drive: None, open: String::new(), details: Load(Arc::new(Mutex::new(None))), note: Note::default() }
    }
    /// The list, then the icons, then the sizes of the packages.
    fn load(list: &Load<Vec<App>>, extras: &Extras, hwnd: HWND) {
        let (list, extras) = (weak(list), extras.clone());
        std::thread::spawn(move || {
            com_init();
            let v = installed();
            put(&list, hwnd, v.clone());
            let alive = || list.strong_count() > 0;
            for (i, a) in v.iter().enumerate() {
                if !alive() {
                    return;
                }
                let icon = app_icon(a);
                let size = if let Source::Program(p) = &a.src { p.size_kb * 1024 } else { 0 };
                let mut x = extras.lock().unwrap();
                let e = x.entry(a.key.clone()).or_insert((icon, size));
                e.0 = icon;
                drop(x);
                if i % 12 == 11 {
                    invalidate(hwnd);
                }
            }
            invalidate(hwnd);
            let data = expand_env("%LOCALAPPDATA%\\Packages");
            for a in &v {
                let Source::Package(p) = &a.src else { continue };
                if p.path.is_empty() || extras.lock().unwrap().get(&a.key).is_some_and(|e| e.1 > 0) {
                    continue;
                }
                let Some(n) = folder_size(&p.path, &alive) else { return };
                let Some(d) = folder_size(&join_path(&data, &p.family), &alive) else { return };
                if let Some(e) = extras.lock().unwrap().get_mut(&a.key) {
                    e.1 = n + d;
                }
                invalidate(hwnd);
            }
        });
    }
    fn reload(&self, hwnd: HWND) {
        Self::load(&self.list, &self.extras, hwnd);
    }
    /// What is listed: indexes into the loaded list.
    fn shown(&self, v: &[App]) -> Vec<usize> {
        let q = self.query.trim().to_lowercase();
        let mut r: Vec<usize> = (0..v.len())
            .filter(|&i| {
                let a = &v[i];
                let kind = match a.src {
                    Source::Program(_) => 1,
                    Source::Package(_) => 2,
                };
                (self.only == 0 || self.only == kind) && (self.drive.is_none() || self.drive == a.drive) && (q.is_empty() || a.name.to_lowercase().contains(&q) || a.publisher.to_lowercase().contains(&q))
            })
            .collect();
        match self.sort {
            1 => r.reverse(),
            2 => {
                let x = self.extras.lock().unwrap();
                r.sort_by_cached_key(|&i| std::cmp::Reverse(x.get(&v[i].key).map_or(0, |e| e.1)));
            }
            3 => r.sort_by_key(|&i| std::cmp::Reverse(v[i].date)),
            4 => r.sort_by_cached_key(|&i| (v[i].publisher.is_empty(), v[i].publisher.to_lowercase())),
            _ => {}
        }
        r
    }
    fn opened(&self) -> Option<App> {
        self.list.get().as_ref()?.iter().find(|a| a.key == self.open).cloned()
    }
    /// The drives with apps.
    fn drives(&self) -> Vec<char> {
        let mut v: Vec<char> = self.list.get().iter().flatten().filter_map(|a| a.drive).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    /// The permission, add-on or drive picked in the advanced options. False: not one of those.
    fn act_details(&self, id: u32, hwnd: HWND, x: i32, y: i32, a: &App, k: &Package) -> bool {
        if id != MOVE && !(PERMISSIONS..ROWS).contains(&id) {
            return false;
        }
        let Some(d) = self.details.get().clone() else { return true };
        if (PERMISSIONS..ADDONS).contains(&id) {
            if let Some(c) = d.permissions.get((id - PERMISSIONS) as usize) {
                if !more::set_permission(c.cap, &k.family, !c.on) {
                    self.note.fail(hwnd, tr!("The permission couldn't be changed."));
                }
                let k = k.clone();
                self.details.again(hwnd, move || more::details(&k));
            }
            return true;
        }
        if id == MOVE {
            let Some(to) = choose(hwnd, x, y, &d.drives.iter().map(|d| format!("{d}:")).collect::<Vec<_>>(), None).and_then(|i| d.drives.get(i).copied()) else { return true };
            if crate::dialogs::confirm(hwnd, tr!("Move"), &tf!("{0} will be closed and moved to drive {1}:. Move it?", a.name, to)) {
                let full = k.full.clone();
                self.start(hwnd, &a.name, tr!("Moving"), tr!("was moved."), move || more::move_package(&full, to));
            }
            return true;
        }
        if let Some((name, full)) = d.addons.get((id - ADDONS) as usize).cloned() {
            if crate::dialogs::confirm(hwnd, tr!("Uninstall"), &tf!("Uninstall {0}, an add-on of {1}?", name, a.name)) {
                self.start(hwnd, &name, tr!("Uninstalling"), tr!("was uninstalled."), move || remove_package(&full));
            }
        }
        true
    }
    /// Run a job on a thread, saying how it goes, then read the list again.
    fn start(&self, hwnd: HWND, name: &str, doing: &str, done: &'static str, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let (name, note, list) = (name.to_string(), self.note.clone(), weak(&self.list));
        // the page may show another app by then
        let (open, details) = (self.opened(), weak(&self.details));
        note.say(hwnd, &format!("{doing} {name}..."));
        std::thread::spawn(move || {
            com_init();
            match mta(job).unwrap_or_else(|| Err(tr!("Something went wrong.").into())) {
                Ok(()) => note.say(hwnd, &format!("{name} {done}")),
                Err(e) => note.fail(hwnd, &format!("{name}: {e}")),
            }
            let v = installed();
            if let Some(Source::Package(k)) = open.and_then(|o| v.iter().find(|a| a.key == o.key).map(|a| a.src.clone())) {
                put(&details, hwnd, more::details(&k));
            }
            put(&list, hwnd, v);
        });
    }

    fn act_program(&self, id: u32, hwnd: HWND, a: &App, p: &sysdata::Program) {
        let (verb, title, what) = match id {
            UNINSTALL => (sysdata::Verb::Uninstall, tr!("Uninstall"), tf!("Do you want to uninstall {0}?", a.name)),
            MODIFY => (sysdata::Verb::Change, tr!("Modify"), tf!("Do you want to change the installation of {0}?", a.name)),
            REPAIR => (sysdata::Verb::Repair, tr!("Repair"), tf!("Do you want to repair {0}?", a.name)),
            LOCATION => {
                if is_dir(&p.location) {
                    crate::fm::open_window(crate::vfs::Loc::Local(p.location.clone()), None);
                }
                return;
            }
            _ => return,
        };
        let Some((exe, args)) = sysdata::command_for(p, verb, path_exists) else { return };
        if !crate::dialogs::confirm(hwnd, title, &tf!("{0}\n\nThis starts the program's own setup:\n{1} {2}", what, exe, args)) {
            return;
        }
        let (a, p, note, list) = (a.clone(), p.clone(), self.note.clone(), weak(&self.list));
        note.say(hwnd, "");
        std::thread::spawn(move || {
            com_init();
            if !sysdata::run_verb(hwnd, &p, verb) {
                return note.fail(hwnd, &tf!("Couldn't start the setup of {0}. {1}", a.name, last_error()));
            }
            // the setup goes on by itself: look now and then whether the entry is gone
            for _ in 0..200 {
                nap(3000);
                if list.strong_count() == 0 {
                    return;
                }
                if !sysdata::programs().iter().any(|x| x.name == p.name && x.version == p.version) {
                    return put(&list, hwnd, installed());
                }
            }
        });
    }
    fn act_package(&self, id: u32, hwnd: HWND, x: i32, y: i32, a: &App, k: &Package) {
        if self.act_details(id, hwnd, x, y, a, k) {
            return;
        }
        type Job = fn(&Package) -> Result<(), String>;
        let (title, ask, doing, done, job): (&str, String, &str, &str, Job) = match id {
            UNINSTALL => (tr!("Uninstall"), tf!("{0} and its data will be removed from your account. Uninstall it?", a.name), tr!("Uninstalling"), tr!("was uninstalled."), |k| remove_package(&k.full)),
            TERMINATE => (tr!("Terminate"), tf!("{0} and everything it runs in the background will be closed at once. Unsaved work is lost. Terminate it?", a.name), tr!("Closing"), tr!("was closed."), |k| more::terminate(&k.full)),
            REPAIR => (tr!("Repair"), tf!("{0} will be closed and registered again. Its data stays. Repair it?", a.name), tr!("Repairing"), tr!("was repaired."), |k| repair_package(&k.full)),
            RESET => (
                tr!("Reset"),
                tf!("{0} will be closed, and its data on this device, including your preferences and sign-in, will be permanently deleted. Reset it?", a.name),
                tr!("Resetting"),
                tr!("was reset."),
                |k| {
                    // registering it again also closes it
                    let r = repair_package(&k.full);
                    clear_data(&k.family).and(r)
                },
            ),
            LOCATION => {
                if is_dir(&k.path) {
                    crate::fm::open_window(crate::vfs::Loc::Local(k.path.clone()), None);
                }
                return;
            }
            LAUNCH => {
                shell_exec(hwnd, &format!("shell:AppsFolder\\{}", k.aumid), "", None, None);
                return;
            }
            BACKGROUND => {
                if let Some(i) = choose(hwnd, x, y, &BG_CHOICES.map(String::from), Some(background(&k.family))) {
                    // what Windows' background access manager writes for each choice
                    let key = format!("{BG}\\{}", k.family);
                    let never = (i == 2) as u32;
                    let ok = [("DisabledByUser", never), ("Disabled", never), ("IgnoreBatterySaver", (i == 0) as u32), ("SleepDisabled", never), ("SleepIgnoreBatterySaver", 0)].iter().all(|v| set_dword(HKEY_CURRENT_USER, &key, v.0, v.1));
                    if !ok {
                        self.note.fail(hwnd, tr!("The background permission couldn't be changed."));
                    }
                }
                return;
            }
            _ => return,
        };
        if !crate::dialogs::confirm(hwnd, title, &ask) {
            return;
        }
        let k = k.clone();
        self.start(hwnd, &a.name, doing, done, move || job(&k));
    }
}
/// Index in BG_CHOICES.
fn background(family: &str) -> usize {
    let get = |v| reg_get_dword(HKEY_CURRENT_USER, &format!("{BG}\\{family}"), v) == Some(1);
    if get("DisabledByUser") {
        2
    } else if get("IgnoreBatterySaver") {
        0
    } else {
        1
    }
}

impl Native for Installed {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        self.note.draw(p);
        p.native_row(tr!("Search apps"), "", 0, Ctl::Edit(if self.query.is_empty() { tr!("Name or publisher").into() } else { self.query.clone() }), true, FIND);
        p.native_row(tr!("Sort by"), "", 0, Ctl::Combo(SORTS[self.sort].into()), true, SORT);
        p.native_row(tr!("Filter by"), "", 0, Ctl::Combo(ONLY[self.only].into()), true, FILTER);
        if self.drive.is_some() || self.drives().len() > 1 {
            p.native_row(tr!("Drive"), "", 0, Ctl::Combo(self.drive.map_or(tr!("All drives").into(), |d| format!("{d}:"))), true, DRIVE);
        }
        p.gap(8);
        let g = self.list.get();
        let Some(v) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        let shown = self.shown(v);
        p.links_flow(&[(tr!("Refresh").into(), Hot::Native(RELOAD, false))], p.f.ui);
        let r = gfx::rcw(p.x, p.y - p.s(40), p.s(90), p.s(30));
        gfx::label(p.dc, &tn!(shown.len(), "{0} app found", "{0} apps found", shown.len()), &gfx::rc(r.right + p.s(16), r.top, p.x + p.w, r.bottom), p.t.dim, p.f.ui);
        for i in shown {
            let a = &v[i];
            let (icon, size) = self.extras.lock().unwrap().get(&a.key).copied().unwrap_or((-1, 0));
            let desc = joined(&[&a.publisher, &a.version, &sysdata::fmt_ymd(a.date)]);
            list_row(p, Some(icon), &a.name, &desc, Ctl::Text(if size > 0 { fmt_size(size) } else { String::new() }), true, ROWS + i as u32, true, 0);
            if a.key != self.open {
                continue;
            }
            let mut b: Vec<(&str, u32)> = vec![];
            match &a.src {
                Source::Program(s) => {
                    // these only look at the texts: no slow calls here
                    if sysdata::command_for(s, sysdata::Verb::Change, |_| false).is_some() {
                        b.push((tr!("Modify"), MODIFY));
                    }
                    if sysdata::command_for(s, sysdata::Verb::Repair, |_| false).is_some() {
                        b.push((tr!("Repair"), REPAIR));
                    }
                    if !s.location.is_empty() {
                        b.push((tr!("Open location"), LOCATION));
                    }
                    if sysdata::command_for(s, sysdata::Verb::Uninstall, |_| false).is_some() {
                        b.push((tr!("Uninstall"), UNINSTALL));
                    }
                }
                Source::Package(k) => {
                    b.extend([(tr!("Open"), LAUNCH), (tr!("Terminate"), TERMINATE), (tr!("Repair"), REPAIR), (tr!("Reset"), RESET), (tr!("Open location"), LOCATION), (tr!("Uninstall"), UNINSTALL)]);
                    p.native_row(tr!("Let this app run in background"), "", 1, Ctl::Combo(BG_CHOICES[background(&k.family)].into()), true, BACKGROUND);
                    match self.details.get().as_ref() {
                        None => p.native_row(tr!("Permissions and add-ons"), "", 1, Ctl::Text(tr!("Loading...").into()), true, 0),
                        Some(d) => {
                            for (i, c) in d.permissions.iter().enumerate() {
                                p.native_row(&tf!("Permission: {0}", c.title), if c.blocked { tr!("Turned off for all apps in Privacy & security") } else { "" }, 1, Ctl::Switch(c.on && !c.blocked), !c.blocked, PERMISSIONS + i as u32);
                            }
                            for (i, a) in d.addons.iter().enumerate() {
                                p.native_row(&tf!("Add-on: {0}", a.0), "", 1, Ctl::Button(tr!("Uninstall").into()), true, ADDONS + i as u32);
                            }
                            if !d.drives.is_empty() {
                                p.native_row(tr!("Move to another drive"), &a.drive.map_or(String::new(), |d| tf!("It is on drive {0}:", d)), 1, Ctl::Button(tr!("Move").into()), true, MOVE);
                            }
                        }
                    }
                    if engine::page("AppsDefaults2").is_some() {
                        p.nav_row(tr!("Default apps"), tr!("The file and link types this app opens"), 1, go("AppsDefaults2"));
                    }
                }
            }
            buttons(p, &b);
        }
        p.section(tr!("Related settings"));
        page_row(p, tr!("System components"), tr!("Manage Windows' own components and apps"), "SystemComponents");
        page_row(p, tr!("AI components"), "", "AIComponents");
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            FIND => {
                if let Some(s) = crate::dialogs::prompt(hwnd, tr!("Installed apps"), tr!("Search apps"), &self.query) {
                    self.query = s;
                }
            }
            SORT => self.sort = choose(hwnd, x, y, &SORTS.map(String::from), Some(self.sort)).unwrap_or(self.sort),
            FILTER => self.only = choose(hwnd, x, y, &ONLY.map(String::from), Some(self.only)).unwrap_or(self.only),
            DRIVE => {
                let v = self.drives();
                let names: Vec<String> = std::iter::once(tr!("All drives").to_string()).chain(v.iter().map(|d| format!("{d}:"))).collect();
                let now = self.drive.and_then(|d| v.iter().position(|x| *x == d)).map_or(0, |i| i + 1);
                if let Some(i) = choose(hwnd, x, y, &names, Some(now)) {
                    self.drive = i.checked_sub(1).and_then(|i| v.get(i).copied());
                }
            }
            RELOAD => self.reload(hwnd),
            _ if id >= ROWS => {
                let key = self.list.get().as_ref().and_then(|v| v.get((id - ROWS) as usize)).map(|a| a.key.clone()).unwrap_or_default();
                self.open = if key == self.open { String::new() } else { key };
                if let Some(Source::Package(k)) = self.opened().map(|a| a.src) {
                    // a new one: a late answer for the app opened before goes nowhere
                    self.details = Load::new(hwnd, move || more::details(&k));
                }
            }
            _ => {
                if let Some(a) = self.opened() {
                    match &a.src {
                        Source::Program(p) => self.act_program(id, hwnd, &a, p),
                        Source::Package(k) => self.act_package(id, hwnd, x, y, &a, k),
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ advanced app settings
const CDP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CDP";
struct AdvancedState {
    source: usize,
    share: usize,
    archive: bool,
    /// Set by policy: can't be changed here.
    locked: bool,
}
struct Advanced(Load<AdvancedState>);
const SOURCE_TEXT: [&str; 4] = ["Anywhere", "Anywhere, but let me know if there's a comparable app in the Microsoft Store", "Anywhere, but warn me before installing an app that's not from the Microsoft Store", "The Microsoft Store only (recommended)"];
const SHARE_TEXT: [&str; 3] = ["Off", "My devices only", "Everyone nearby"];

fn advanced() -> AdvancedState {
    let s = reg_get_string(HKEY_LOCAL_MACHINE, EXPLORER, "AicEnabled").unwrap_or_default();
    AdvancedState {
        source: SOURCES.iter().position(|x| x.eq_ignore_ascii_case(&s)).unwrap_or(0),
        share: reg_get_dword(HKEY_CURRENT_USER, CDP, "RomeSdkChannelUserAuthzPolicy").unwrap_or(1).min(2) as usize,
        archive: reg_get_dword(HKEY_LOCAL_MACHINE, &format!("{STUBS}\\{}", crate::vfs::user_sid()), "EnableAppOffloading") != Some(0),
        locked: reg_get_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Policies\\Microsoft\\Windows Defender\\SmartScreen", "ConfigureAppInstallControlEnabled") == Some(1),
    }
}
impl Native for Advanced {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        match self.0.get().as_ref() {
            None => p.para(tr!("Loading..."), p.t.dim),
            Some(s) => {
                let desc = if s.locked { tr!("Set by your organization") } else { tr!("Installing apps only from the Microsoft Store helps protect your device") };
                p.native_row(tr!("Choose where to get apps"), desc, 0, Ctl::Combo(SOURCE_TEXT[s.source].into()), !s.locked, 1);
                p.native_row(tr!("Share across devices"), tr!("Continue app experiences on your other devices, and let apps on them open and message apps here"), 0, Ctl::Combo(SHARE_TEXT[s.share].into()), true, 2);
                p.native_row(tr!("Archive apps"), tr!("To save storage space, automatically archive the Store apps you don't use often. Your files and data stay, and the full app comes back when you use it"), 0, Ctl::Switch(s.archive), true, 3);
            }
        }
        page_row(p, tr!("App execution aliases"), tr!("Choose which apps can be started by name from a command prompt"), "AppExecutionAlias2");
        p.section(tr!("Related settings"));
        page_row(p, tr!("Uninstall updates"), "", "UninstallUpdates");
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some((source, share, archive)) = self.0.get().as_ref().map(|s| (s.source, s.share, s.archive)) else { return };
        match id {
            1 => {
                if let Some(i) = choose(hwnd, x, y, &SOURCE_TEXT.map(String::from), Some(source)).filter(|i| *i != source) {
                    self.0.again(hwnd, move || {
                        run_elevated("apps", &["source", SOURCES[i]]);
                        advanced()
                    });
                }
            }
            2 => {
                if let Some(i) = choose(hwnd, x, y, &SHARE_TEXT.map(String::from), Some(share)) {
                    for v in ["RomeSdkChannelUserAuthzPolicy", "CdpSessionUserAuthzPolicy"] {
                        set_dword(HKEY_CURRENT_USER, CDP, v, i as u32);
                    }
                    self.0.again(hwnd, advanced);
                }
            }
            _ => self.0.again(hwnd, move || {
                run_elevated("apps", &["archive", &crate::vfs::user_sid(), if archive { "0" } else { "1" }]);
                advanced()
            }),
        }
    }
}

// ------------------------------------------------------------------ app execution aliases
// An alias is an empty file in %LOCALAPPDATA%\Microsoft\WindowsApps whose reparse data names the app. Windows keeps
// a copy in the package's own folder there: off = only that copy is left.
const FSCTL_GET_REPARSE: u32 = 0x900A8;
const FSCTL_SET_REPARSE: u32 = 0x900A4;
const APP_PATHS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths";
const TAG_APPEXECLINK: u32 = 0x8000_001B;
#[derive(Clone)]
struct Alias {
    file: String,
    family: String,
    app: String,
    on: bool,
}
struct Aliases {
    list: Load<Vec<Alias>>,
    note: Note,
}
fn alias_dir() -> String {
    expand_env("%LOCALAPPDATA%\\Microsoft\\WindowsApps")
}
struct Link {
    /// The reparse data.
    data: Vec<u8>,
    family: String,
    /// The program, and whether it is a desktop one.
    exe: String,
    desktop: bool,
}
/// What is in an alias. None for any other file.
fn read_alias(path: &str) -> Option<Link> {
    unsafe {
        let h = CreateFileW(wz(path).as_ptr(), 0x80 /*FILE_READ_ATTRIBUTES*/, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null_mut(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | 0x0020_0000 /*OPEN_REPARSE_POINT*/, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut b = vec![0u8; 16 * 1024];
        let mut n = 0u32;
        let ok = DeviceIoControl(h, FSCTL_GET_REPARSE, std::ptr::null(), 0, b.as_mut_ptr() as *mut c_void, b.len() as u32, &mut n, std::ptr::null_mut());
        CloseHandle(h);
        // tag, length, reserved, version, then the texts: family, app ID, program, kind
        if ok == 0 || n < 14 || u32::from_le_bytes([b[0], b[1], b[2], b[3]]) != TAG_APPEXECLINK {
            return None;
        }
        b.truncate(n as usize);
        let s: Vec<u16> = b[12..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let t: Vec<String> = s.split(|c| *c == 0).map(String::from_utf16_lossy).collect();
        let at = |i: usize| t.get(i).cloned().unwrap_or_default();
        Some(Link { data: b, family: at(0), exe: at(2), desktop: at(3) == "0" })
    }
}
/// Make an alias. Never replaces a file that exists.
fn write_alias(path: &str, data: &[u8]) -> bool {
    unsafe {
        let h = CreateFileW(wz(path).as_ptr(), GENERIC_WRITE, 0, std::ptr::null_mut(), CREATE_NEW, 0x0020_0000, 0);
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut n = 0u32;
        let ok = DeviceIoControl(h, FSCTL_SET_REPARSE, data.as_ptr() as *const c_void, data.len() as u32, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut()) != 0;
        CloseHandle(h);
        if !ok {
            let _ = std::fs::remove_file(path);
        }
        ok
    }
}
fn aliases() -> Vec<Alias> {
    more::restore_aliases_off();
    let dir = alias_dir();
    let names: HashMap<String, String> = packages().into_iter().map(|p| (p.family.to_lowercase(), p.name)).collect();
    let mut v: Vec<Alias> = vec![];
    let mut add = |file: String, family: String, on: bool| {
        if !v.iter().any(|a: &Alias| a.file.eq_ignore_ascii_case(&file) && a.family.eq_ignore_ascii_case(&family)) {
            let app = names.get(&family.to_lowercase()).cloned().unwrap_or_else(|| family.split('_').next().unwrap_or("").to_string());
            v.push(Alias { file, family, app, on });
        }
    };
    let list = |d: &str| -> Vec<String> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect() };
    let all = list(&dir);
    for f in all.iter().filter(|f| ext_of(f) == "exe") {
        if let Some(l) = read_alias(&join_path(&dir, f)) {
            add(f.clone(), l.family, true);
        }
    }
    for d in all.iter().filter(|d| d.contains('_') && ext_of(d) != "exe") {
        let sub = join_path(&dir, d);
        for f in list(&sub) {
            if let Some(l) = read_alias(&join_path(&sub, &f)).filter(|a| names.contains_key(&a.family.to_lowercase())) {
                add(f, l.family, false);
            }
        }
    }
    v.sort_by_cached_key(|a| (a.app.to_lowercase(), a.file.to_lowercase()));
    v
}
fn set_alias(a: &Alias) -> Result<(), &'static str> {
    let dir = alias_dir();
    let (main, sub) = (join_path(&dir, &a.file), join_path(&dir, &a.family));
    let kept = join_path(&sub, &a.file);
    if a.on {
        let link = read_alias(&main).ok_or(tr!("The alias has changed. Try again."))?;
        if !link.family.eq_ignore_ascii_case(&a.family) {
            return Err(tr!("The alias has changed. Try again."));
        }
        // without the copy it couldn't be turned on again
        let copy = read_alias(&kept).map(|l| l.data);
        if copy.as_ref() != Some(&link.data) {
            let _ = std::fs::create_dir(&sub);
            // one from before an update starts a program that is gone
            if copy.is_some() {
                let _ = std::fs::remove_file(&kept);
            }
            if !write_alias(&kept, &link.data) {
                return Err(tr!("The alias couldn't be turned off."));
            }
        }
        std::fs::remove_file(&main).map_err(|_| tr!("The alias couldn't be turned off."))?;
        // the Run box finds the program there, without the alias
        let key = format!("{APP_PATHS}\\{}", a.file);
        if reg_get_string(HKEY_CURRENT_USER, &key, "").is_some_and(|p| !link.exe.is_empty() && p.eq_ignore_ascii_case(&link.exe)) {
            reg_delete_tree(HKEY_CURRENT_USER, &key);
        }
        return Ok(());
    }
    let link = read_alias(&kept).ok_or(tr!("The app no longer has this alias."))?;
    let old = read_alias(&main).map(|o| o.data);
    // another app's alias with this name gives way; a real file never does
    if old.is_some() {
        std::fs::remove_file(&main).map_err(|_| tr!("The alias of the other app couldn't be turned off."))?;
    }
    if write_alias(&main, &link.data) {
        if link.desktop && file_name(&link.exe).eq_ignore_ascii_case(&a.file) {
            let key = format!("{APP_PATHS}\\{}", a.file);
            reg_set_string(HKEY_CURRENT_USER, &key, "", &link.exe);
            reg_set_string(HKEY_CURRENT_USER, &key, "Path", &parent_path(&link.exe).unwrap_or_default());
        }
        return Ok(());
    }
    if let Some(o) = old {
        write_alias(&main, &o);
    }
    Err(tr!("The alias couldn't be turned on. Another program may have a file with that name."))
}
impl Native for Aliases {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Apps can declare a name used to run the app from a command prompt. If several apps use the same name, choose which one to use."), p.t.dim);
        self.note.draw(p);
        let g = self.list.get();
        let Some(v) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if v.is_empty() {
            p.para(tr!("No app has an alias."), p.t.dim);
        }
        for (i, a) in v.iter().enumerate() {
            list_row(p, None, &a.app, &a.file, Ctl::Switch(a.on), true, ROWS + i as u32, false, 0);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let Some(a) = self.list.get().as_ref().and_then(|v| v.get(id.wrapping_sub(ROWS) as usize).cloned()) else { return };
        let note = self.note.clone();
        self.list.again(hwnd, move || {
            let exe = read_alias(&join_path(&alias_dir(), &a.file)).map(|l| l.exe).unwrap_or_default();
            if !a.on {
                // before it is back, or it would be turned off again
                more::remember_alias(&a.family, &a.file, None);
            }
            match set_alias(&a) {
                Ok(()) => {
                    if a.on {
                        more::remember_alias(&a.family, &a.file, Some(exe));
                    }
                    note.say(hwnd, "")
                }
                Err(e) => note.fail(hwnd, e),
            }
            aliases()
        });
    }
}

// ------------------------------------------------------------------ default apps
const CLSID_ASSOC: GUID = iid("591209c7-767b-42b2-9fba-44ee4615f2c7");
const IID_ASSOC: GUID = iid("4e530b0a-e611-4c77-a3ac-9031d022281b");
#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn AssocQueryStringW(flags: u32, what: i32, assoc: *const u16, extra: *const u16, out: *mut u16, n: *mut u32) -> HRESULT;
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Apps,
    Ext,
    Uri,
}
#[derive(Clone)]
struct Assoc {
    /// ".pdf", or "mailto" for a link type.
    what: String,
    /// The app that opens it now: the one chosen in Rusty Explorer, or Windows' default.
    app: String,
    /// It was chosen here: what other programs get then.
    elsewhere: Option<Elsewhere>,
}
#[derive(Clone, PartialEq)]
enum Elsewhere {
    /// Windows gives the type to us, so the same.
    Same,
    /// Windows' own default (empty: none).
    Other(String),
}
impl Assoc {
    fn of(what: &str) -> Assoc {
        let windows = default_app(what);
        let ext = what.strip_prefix('.').unwrap_or("");
        match openwith::chosen(ext) {
            Some(app) => {
                let elsewhere = Some(if openwith::leads_to_us(ext) { Elsewhere::Same } else { Elsewhere::Other(windows) });
                Assoc { what: what.to_string(), app, elsewhere }
            }
            None => Assoc { what: what.to_string(), app: windows, elsewhere: None },
        }
    }
    fn about(&self) -> String {
        match &self.elsewhere {
            None => self.app.clone(),
            Some(Elsewhere::Same) => tf!("{0}, in every program", self.app),
            Some(Elsewhere::Other(w)) if w.is_empty() => tf!("{0}, when you open it from Rusty Explorer", self.app),
            Some(Elsewhere::Other(w)) => tf!("{0} when you open it from Rusty Explorer, {1} in other programs", self.app, w),
        }
    }
}
#[derive(Clone)]
struct Handler {
    name: String,
    /// What it can open; the current apps are looked up when it is opened.
    types: Vec<String>,
}
struct Defaults {
    kind: Kind,
    query: String,
    apps: Load<Vec<Handler>>,
    list: Load<Vec<Assoc>>,
    open: Option<String>,
    note: Note,
}
const ANY: u32 = 5;
const RESET_ALL: u32 = 6;
const EVERYWHERE: u32 = 7;
/// First id of the types under an app.
const TYPES: u32 = 100_000;

fn registration() -> Option<Com> {
    let mut o: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_ASSOC, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ASSOC, &mut o) };
    (hr == 0 && !o.is_null()).then(|| Com(o))
}
/// Name of the app that opens an extension (".pdf") or a link type ("mailto"); empty when there is none.
fn default_app(what: &str) -> String {
    let uri = !what.starts_with('.');
    unsafe {
        if let Some(r) = registration() {
            let f: unsafe extern "system" fn(*mut c_void, *const u16, i32, i32, *mut *mut u16) -> HRESULT = r.f(3);
            let mut s: *mut u16 = std::ptr::null_mut();
            if f(r.0, wz(what).as_ptr(), uri as i32, 1 /*AL_EFFECTIVE*/, &mut s) == 0 && !s.is_null() {
                let id = take_cotask_str(s);
                let n = reg_get_string(HKEY_CLASSES_ROOT, &format!("{id}\\Application"), "ApplicationName").map(|n| indirect_string(&n)).unwrap_or_default();
                if !n.is_empty() {
                    return n;
                }
            }
        }
        let mut b = [0u16; 512];
        let mut n = 512u32;
        // ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_IS_PROTOCOL; ASSOCSTR_FRIENDLYAPPNAME
        let flags = if uri { 0x1400 } else { 0x400 };
        if AssocQueryStringW(flags, 4, wz(what).as_ptr(), std::ptr::null(), b.as_mut_ptr(), &mut n) == 0 {
            return from_wz(&b);
        }
    }
    String::new()
}
/// The programs registered to be a default app, and what each can open.
fn handlers() -> Vec<Handler> {
    let mut v: Vec<Handler> = vec![];
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        for (id, path) in reg_values(root, "Software\\RegisteredApplications", false) {
            let name = reg_get_string(root, &path, "ApplicationName").map(|n| indirect_string(&n)).filter(|n| !n.trim().is_empty());
            // packages are registered under a made-up name
            let Some(name) = name.or_else(|| (!id.starts_with("AppX")).then(|| id.clone())) else { continue };
            let mut types: Vec<String> = vec![];
            for (sub, ext) in [("FileAssociations", true), ("UrlAssociations", false)] {
                types.extend(reg_values(root, &format!("{path}\\{sub}"), false).into_iter().map(|t| t.0.to_lowercase()).filter(|t| !t.is_empty() && t.starts_with('.') == ext));
            }
            if types.is_empty() {
                continue;
            }
            match v.iter_mut().find(|h| h.name == name) {
                Some(h) => h.types.extend(types),
                None => v.push(Handler { name, types }),
            }
        }
    }
    for h in &mut v {
        h.types.sort_by_key(|t| (!t.starts_with('.'), t.clone()));
        h.types.dedup();
    }
    v.sort_by_cached_key(|h| h.name.to_lowercase());
    v
}
fn has_value(root: HKEY, key: &str, value: &str) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return false;
        }
        let (mut t, mut n) = (0u32, 0u32);
        let r = RegQueryValueExW(k, wz(value).as_ptr(), std::ptr::null_mut(), &mut t, std::ptr::null_mut(), &mut n);
        RegCloseKey(k);
        r == 0
    }
}
/// Every file type, or link type, this PC knows.
fn all_types(kind: Kind) -> Vec<Assoc> {
    let mut v: Vec<String> = vec![];
    if let Some(k) = sysdata::Key::open(HKEY_CLASSES_ROOT, "", 0) {
        for (n, _) in k.subkeys() {
            let ok = match kind {
                Kind::Ext => n.len() > 1 && n.starts_with('.'),
                _ => !n.starts_with('.') && !n.contains(['.', ' ', '\\']) && has_value(HKEY_CLASSES_ROOT, &n, "URL Protocol"),
            };
            if ok {
                v.push(n.to_lowercase());
            }
        }
    }
    if kind == Kind::Uri {
        if let Some(k) = sysdata::Key::open(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations", 0) {
            v.extend(k.subkeys().into_iter().map(|s| s.0.to_lowercase()));
        }
    }
    v.sort();
    v.dedup();
    v.iter().map(|t| Assoc::of(t)).collect()
}

impl Defaults {
    fn new(hwnd: HWND, kind: Kind) -> Defaults {
        let apps = Load::new(hwnd, move || if kind == Kind::Apps { handlers() } else { vec![] });
        let list = Load::new(hwnd, move || if kind == Kind::Apps { vec![] } else { all_types(kind) });
        Defaults { kind, query: String::new(), apps, list, open: None, note: Note::default() }
    }
    /// The program of a file type is ours to keep (defaults.rs). A link type is Windows', which signs that
    /// choice and undoes changes made by any program but its Settings app. The row follows when it changes.
    fn pick(&self, hwnd: HWND, what: &str) {
        match what.strip_prefix('.').filter(|e| openwith::can_choose(e)) {
            Some(ext) => openwith::open_type(ext),
            None => {
                crate::cpanel::catalog::run(hwnd, &Action::WindowsSettings("ms-settings:defaultapps".into()));
                self.note.say(hwnd, &tf!("Windows only lets its own Settings app change this one. Type {0} in the first box there.", what));
            }
        }
        let (what, list, note) = (what.to_string(), weak(&self.list), self.note.clone());
        std::thread::spawn(move || {
            com_init();
            let before = Assoc::of(&what);
            for _ in 0..180 {
                nap(1000);
                let Some(l) = list.upgrade() else { return };
                let now = Assoc::of(&what);
                if now.app != before.app || now.elsewhere != before.elsewhere {
                    if let Some(a) = l.lock().unwrap().iter_mut().flatten().find(|a| a.what == what) {
                        *a = now.clone();
                    }
                    note.say(hwnd, &tf!("{0} opens with {1} now.", what, now.app));
                    return;
                }
            }
        });
    }
    fn draw_types(&self, p: &mut Pen, v: &[Assoc], q: &str, base: u32, level: i32) -> usize {
        let mut n = 0;
        for (i, a) in v.iter().enumerate() {
            if !q.is_empty() && !a.what.contains(q) && !a.app.to_lowercase().contains(q) {
                continue;
            }
            n += 1;
            let (app, b) = if a.app.is_empty() { (tr!("No default app").to_string(), tr!("Choose")) } else { (a.about(), tr!("Change")) };
            list_row(p, None, &a.what, &app, Ctl::Button(b.into()), true, base + i as u32, false, level);
        }
        n
    }
}
impl Native for Defaults {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        self.note.draw(p);
        let q = self.query.trim().to_lowercase();
        let search = if self.query.is_empty() { tr!("Search").to_string() } else { self.query.clone() };
        if self.kind != Kind::Apps {
            p.native_row(if self.kind == Kind::Ext { tr!("Search file types") } else { tr!("Search link types") }, "", 0, Ctl::Edit(search), true, FIND);
            p.gap(8);
            match self.list.get().as_ref() {
                None => p.para(tr!("Loading..."), p.t.dim),
                Some(v) => {
                    if self.draw_types(p, v, &q, ROWS, 0) == 0 {
                        p.para(tr!("Nothing found."), p.t.dim);
                    }
                }
            }
            return;
        }
        p.native_row(tr!("Set a default for a file type or link type"), tr!("For example .pdf or mailto"), 0, Ctl::Button(tr!("Choose").into()), true, ANY);
        if crate::defaults::any() {
            p.native_row(tr!("Use your choices in other programs too"), tr!("In Windows Settings, choose Rusty Explorer once for each file type. From then on it opens with the app you choose here"), 0, Ctl::Button(tr!("Open").into()), true, EVERYWHERE);
        }
        p.section(tr!("Set defaults for applications"));
        p.native_row(tr!("Search apps"), "", 0, Ctl::Edit(search), true, FIND);
        p.gap(8);
        match self.apps.get().as_ref() {
            None => p.para(tr!("Loading..."), p.t.dim),
            Some(v) => {
                for (i, h) in v.iter().enumerate() {
                    if !q.is_empty() && !h.name.to_lowercase().contains(&q) {
                        continue;
                    }
                    let n = h.types.len();
                    list_row(p, None, &h.name, &tn!(n, "{0} file or link type", "{0} file or link types", n), Ctl::None, true, ROWS + i as u32, true, 0);
                    if self.open.as_ref() == Some(&h.name) {
                        match self.list.get().as_ref() {
                            Some(t) if !t.is_empty() => {
                                self.draw_types(p, t, "", TYPES, 1);
                            }
                            _ => p.para(tr!("Loading..."), p.t.dim),
                        }
                    }
                }
            }
        }
        p.section(tr!("Related settings"));
        page_row(p, tr!("Choose defaults by file type"), "", "FileAssociation2");
        page_row(p, tr!("Choose defaults by link type"), "", "UriSchemeAssociation");
        p.native_row(tr!("Reset all default apps"), tr!("Back to the defaults of this PC, in Windows Settings"), 0, Ctl::Button(tr!("Reset").into()), true, RESET_ALL);
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        match id {
            FIND => {
                if let Some(s) = crate::dialogs::prompt(hwnd, tr!("Default apps"), tr!("Search"), &self.query) {
                    self.query = s;
                }
            }
            ANY => {
                let Some(s) = crate::dialogs::prompt(hwnd, tr!("Default apps"), tr!("File type or link type (.pdf, mailto)"), "") else { return };
                let s = s.trim().trim_end_matches("://").trim_end_matches(':').trim_start_matches('*').to_lowercase();
                if s.is_empty() || s == "." || !s.chars().all(|c| c.is_alphanumeric() || "._-+".contains(c)) {
                    return self.note.fail(hwnd, tr!("Enter a file type, like .pdf, or a link type, like mailto."));
                }
                // "pdf" means the file type, unless there is a link type with that name
                let s = if s.starts_with('.') || has_value(HKEY_CLASSES_ROOT, &s, "URL Protocol") { s } else { format!(".{s}") };
                self.pick(hwnd, &s);
            }
            EVERYWHERE => _ = crate::cpanel::catalog::run(hwnd, &Action::WindowsSettings("ms-settings:defaultapps?registeredAppMachine=Rusty%20Explorer".into())),
            RESET_ALL => {
                crate::cpanel::catalog::run(hwnd, &Action::WindowsSettings("ms-settings:defaultapps".into()));
                self.note.say(hwnd, tr!("Windows only lets its own Settings app reset default apps: the button is at the end of its page."));
            }
            _ if self.kind == Kind::Apps && (ROWS..TYPES).contains(&id) => {
                let Some(h) = self.apps.get().as_ref().and_then(|v| v.get((id - ROWS) as usize).cloned()) else { return };
                if self.open.as_ref() == Some(&h.name) {
                    self.open = None;
                    return;
                }
                self.open = Some(h.name);
                // a new list: a late answer for the app opened before goes nowhere
                self.list = Load::new(hwnd, move || h.types.iter().map(|t| Assoc::of(t)).collect());
            }
            _ => {
                let base = if self.kind == Kind::Apps { TYPES } else { ROWS };
                let a = self.list.get().as_ref().and_then(|v| v.get(id.checked_sub(base)? as usize).cloned());
                if let Some(a) = a {
                    self.pick(hwnd, &a.what);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ video playback
const VIDEO: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\VideoSettings";
/// (value, name, description, only with a battery)
const VIDEO_ROWS: [(&str, &str, &str, bool); 4] = [
    ("EnableAutoEnhanceDuringPlayback", "Process video automatically to enhance it", "Depends on your device's hardware and power settings", false),
    ("AllowLowResolution", "Save network bandwidth by playing video at a lower resolution", "", false),
    ("DisableOtherEnhancementsOnBattery", "Don't process video to enhance it on battery", "", true),
    ("DecreaseResolutionOnBattery", "Play video at a lower resolution on battery", "", true),
];
struct VideoState {
    on: [bool; 4],
    quality: bool,
    battery: bool,
    /// Running on it now.
    unplugged: bool,
}
struct Video(Load<VideoState>, more::Preview);
fn video() -> VideoState {
    let mut ps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // 128: no battery, 255: unknown
    let battery = unsafe { GetSystemPowerStatus(&mut ps) } != 0 && ps.BatteryFlag & 128 == 0;
    let get = |v| reg_get_dword(HKEY_CURRENT_USER, VIDEO, v) == Some(1);
    VideoState { on: VIDEO_ROWS.map(|r| get(r.0)), quality: get("VideoQualityOnBattery"), battery, unplugged: battery && ps.ACLineStatus == 0 }
}
const QUALITY: [&str; 2] = ["Optimize for battery life", "Optimize for video quality"];
impl Native for Video {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("For apps that use Windows' built-in video playback."), p.t.dim);
        let g = self.0.get();
        let Some(s) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        self.1.draw(p, s.on[0] && !(s.unplugged && s.on[2]), s.on[1] || s.unplugged && s.on[3]);
        for battery in [false, true] {
            if battery && !s.battery {
                break;
            }
            if battery {
                p.section(tr!("Battery options"));
                p.native_row(tr!("When playing video on battery"), "", 0, Ctl::Combo(QUALITY[s.quality as usize].into()), true, 10);
            }
            for (i, r) in VIDEO_ROWS.iter().enumerate().filter(|r| r.1 .3 == battery) {
                p.native_row(r.1, r.2, 0, Ctl::Switch(s.on[i]), true, i as u32);
            }
        }
        p.section(tr!("Related settings"));
        page_row(p, tr!("Display"), tr!("HDR, color and resolution"), "PCSystemDisplay2");
        if s.battery {
            page_row(p, "Power & battery", "", "PowerAndBattery");
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some((on, quality)) = self.0.get().as_ref().map(|s| (s.on, s.quality)) else { return };
        if id == 10 {
            if let Some(i) = choose(hwnd, x, y, &QUALITY.map(String::from), Some(quality as usize)) {
                set_dword(HKEY_CURRENT_USER, VIDEO, "VideoQualityOnBattery", i as u32);
            }
        } else if let Some(r) = VIDEO_ROWS.get(id as usize) {
            set_dword(HKEY_CURRENT_USER, VIDEO, r.0, !on[id as usize] as u32);
        }
        self.0.again(hwnd, video);
    }
}

// ------------------------------------------------------------------ startup apps
const APPDATA: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\SystemAppData";
#[derive(Clone)]
enum Mark {
    /// StartupApproved: root, subkey, value.
    Approved(HKEY, &'static str, String),
    /// A packaged app's startup task: its key under HKCU.
    Task(String),
}
#[derive(Clone)]
struct Item {
    name: String,
    desc: String,
    icon: i32,
    on: bool,
    locked: bool,
    impact: Impact,
    mark: Mark,
}
struct Startup {
    list: Load<Vec<Item>>,
    /// Index in STARTUP_SORTS.
    sort: usize,
    note: Note,
}
const STARTUP_SORTS: [&str; 3] = ["Name", "Status", "Startup impact"];
fn startup() -> Vec<Item> {
    let approved = |root: HKEY, sub: &str, name: &str| !reg_get_binary(root, &format!("{APPROVED}\\{sub}"), name).is_some_and(|b| b.first().is_some_and(|b| b & 1 == 1));
    let measured = more::Measured::load();
    let mut v: Vec<Item> = vec![];
    for (root, wow, sub, who) in [(HKEY_CURRENT_USER, false, "Run", tr!("Only for you")), (HKEY_LOCAL_MACHINE, false, "Run", tr!("For all users")), (HKEY_LOCAL_MACHINE, true, "Run32", tr!("For all users"))] {
        for (name, cmd) in reg_values(root, RUN, wow) {
            if name.is_empty() || cmd.trim().is_empty() {
                continue;
            }
            let exe = expand_env(&sysdata::split_cmdline(&cmd, path_exists).0);
            let title = file_description(&exe).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| name.clone());
            let icon = if path_exists(&exe) { icons::path_icon_sync(&exe) } else { -1 };
            v.push(Item { name: title, desc: joined(&[who, &cmd]), icon, on: approved(root, sub, &name), locked: false, impact: measured.of(&exe), mark: Mark::Approved(root, sub, name) });
        }
    }
    for (id, root, who) in [(&folders::STARTUP, HKEY_CURRENT_USER, tr!("Your Startup folder")), (&folders::COMMON_STARTUP, HKEY_LOCAL_MACHINE, tr!("Startup folder of all users"))] {
        let Some(dir) = known_folder(id) else { continue };
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let f = e.file_name().to_string_lossy().to_string();
            if f.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let path = join_path(&dir, &f);
            let target = if ext_of(&f) == "lnk" { crate::fileops::resolve_lnk(&path).unwrap_or_default() } else { path };
            v.push(Item { name: split_ext(&f).0.to_string(), desc: who.into(), icon: icons::path_icon_sync(&join_path(&dir, &f)), on: approved(root, "StartupFolder", &f), locked: false, impact: measured.of(&target), mark: Mark::Approved(root, "StartupFolder", f) });
        }
    }
    for p in packages() {
        let path = format!("{APPDATA}\\{}", p.family);
        let Some(k) = sysdata::Key::open(HKEY_CURRENT_USER, &path, 0) else { continue };
        let tasks: Vec<(String, u32)> = k.subkeys().into_iter().filter_map(|(n, _)| Some((n.clone(), k.sub(&n)?.dword("State")?))).collect();
        if tasks.is_empty() {
            continue;
        }
        let icon = more::package_icon(&p);
        for (n, st) in &tasks {
            // 0 disabled, 1 by the user, 2 enabled, 3 disabled by policy, 4 enabled by policy
            let desc = joined(&[&p.publisher, if tasks.len() > 1 { n.as_str() } else { "" }, if *st > 2 { tr!("Set by your organization") } else { "" }]);
            v.push(Item { name: p.name.clone(), desc, icon, on: matches!(*st, 2 | 4), locked: *st > 2, impact: if p.path.is_empty() { Impact::Unknown } else { measured.of(&format!("{}\\", p.path)) }, mark: Mark::Task(format!("{path}\\{n}")) });
        }
    }
    v.sort_by_cached_key(|i| i.name.to_lowercase());
    v
}
impl Native for Startup {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Apps can be configured to start when you sign in. In most cases, they start minimized or only as a background task."), p.t.dim);
        self.note.draw(p);
        p.native_row(tr!("Sort by"), "", 0, Ctl::Combo(STARTUP_SORTS[self.sort].into()), true, SORT);
        p.gap(8);
        let g = self.list.get();
        let Some(v) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if v.is_empty() {
            p.para(tr!("No app starts with Windows."), p.t.dim);
        }
        let mut order: Vec<usize> = (0..v.len()).collect();
        match self.sort {
            1 => order.sort_by_key(|&i| !v[i].on),
            2 => order.sort_by_key(|&i| v[i].impact),
            _ => {}
        }
        for i in order {
            let a = &v[i];
            list_row(p, Some(a.icon), &a.name, &joined(&[a.impact.text(), &a.desc]), Ctl::Switch(a.on), !a.locked, ROWS + i as u32, false, 0);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id == SORT {
            if let Some(i) = choose(hwnd, x, y, &STARTUP_SORTS.map(String::from), Some(self.sort)) {
                self.sort = i;
            }
            return;
        }
        let Some(a) = self.list.get().as_ref().and_then(|v| v.get(id.wrapping_sub(ROWS) as usize).cloned()) else { return };
        let note = self.note.clone();
        self.list.again(hwnd, move || {
            let on = !a.on;
            let ok = match &a.mark {
                Mark::Approved(root, sub, name) => set_approved(*root, sub, name, on) || *root == HKEY_LOCAL_MACHINE && run_elevated("apps", &["startup", sub, name, if on { "1" } else { "0" }]),
                Mark::Task(key) => set_dword(HKEY_CURRENT_USER, key, "State", if on { 2 } else { 1 }) && (!on || set_dword(HKEY_CURRENT_USER, key, "UserEnabledStartupOnce", 1)),
            };
            if ok {
                note.say(hwnd, "");
            } else {
                note.fail(hwnd, &tf!("{0} couldn't be changed.", a.name));
            }
            startup()
        });
    }
}

// ------------------------------------------------------------------ Resume
const RESUME: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CrossDeviceResume\\Configuration";
struct ResumeApp {
    name: String,
    on: bool,
    /// The values that hold it: (key, value).
    marks: Vec<(String, String)>,
}
struct Resume(Load<(bool, Vec<ResumeApp>)>);
fn resume() -> (bool, Vec<ResumeApp>) {
    let on = |k: &str, v: &str| reg_get_dword(HKEY_CURRENT_USER, k, v) != Some(0);
    let mut v = vec![];
    let list = format!("{RESUME}\\DynamicAppListing");
    if let Some(k) = sysdata::Key::open(HKEY_CURRENT_USER, &list, 0) {
        for (id, _) in k.subkeys() {
            let Some(s) = k.sub(&id) else { continue };
            if s.dword("IsSupported") == Some(0) {
                continue;
            }
            // "ResumeOneDrive": also the older value, IsOneDriveResumeAllowed, when it is there
            let app = s.string("AppName");
            let app = app.strip_prefix("Resume").unwrap_or(&app).to_string();
            let (key, old) = (format!("{list}\\{id}"), format!("Is{app}ResumeAllowed"));
            let mut a = ResumeApp { name: if app.is_empty() { id } else { app }, on: on(&key, "IsEnabled"), marks: vec![(key, "IsEnabled".into())] };
            if has_value(HKEY_CURRENT_USER, RESUME, &old) {
                a.marks.push((RESUME.into(), old));
            }
            v.push(a);
        }
    }
    if v.is_empty() {
        v.push(ResumeApp { name: "OneDrive".into(), on: on(RESUME, "IsOneDriveResumeAllowed"), marks: vec![(RESUME.into(), "IsOneDriveResumeAllowed".into())] });
    }
    v.sort_by_cached_key(|a| a.name.to_lowercase());
    (on(RESUME, "IsResumeAllowed"), v)
}
impl Native for Resume {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let g = self.0.get();
        let Some((all, apps)) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        p.native_row(tr!("Resume"), tr!("Continue on this PC what you were doing in apps on your phone"), 0, Ctl::Switch(*all), true, 1);
        p.section(tr!("Control which apps can use Resume"));
        for (i, a) in apps.iter().enumerate() {
            p.native_row(&a.name, "", 0, Ctl::Switch(a.on && *all), *all, ROWS + i as u32);
        }
        p.section(tr!("Related settings"));
        page_row(p, tr!("Mobile devices"), "", "DevicesMobileDevices");
        page_row(p, tr!("Taskbar"), "", "Taskbar2");
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if let Some((all, apps)) = self.0.get().as_ref() {
            if id == 1 {
                set_dword(HKEY_CURRENT_USER, RESUME, "IsResumeAllowed", !*all as u32);
            } else if let Some(a) = apps.get(id.wrapping_sub(ROWS) as usize) {
                for (k, v) in &a.marks {
                    set_dword(HKEY_CURRENT_USER, k, v, !a.on as u32);
                }
            }
        }
        self.0.again(hwnd, resume);
    }
}
