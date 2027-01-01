//! The Updates and Changelog pages of the Rustify My Windows section.
//!
//! The installed copy of the installer does the work, in a process of its own: `--status <file>` writes what is
//! installed and what is on GitHub (installer/src/update.rs), `--do ..` makes a change, asks for administrator
//! rights once and writes its progress to a file.
use super::pages::Ctl;
use super::{own, plugins, Cp, Hot, Page, Pen, WM_UPDATES};
use crate::app;
use crate::gfx;
use crate::json::{self, Json};
use crate::sys::*;
use crate::util::*;
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

pub const UPDATES: &str = "Updates";
pub const CHANGELOG: &str = "Changelog";
pub const REPORT: &str = "Report a bug";
const ISSUES: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/issues";
const RELEASES: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/releases";

/// What can be clicked, with the id of its package.
#[derive(Clone, Debug, PartialEq)]
pub enum Upd {
    Look,
    /// "all", or one.
    Update(String),
    /// An app or a plugin.
    Install(String),
    Installer,
    Restart,
    Releases,
    /// The form of GitHub for a bug of this app or plugin; "" = not known which.
    Report(String),
    Idea,
    Issues,
    /// A log file or folder, in the file manager.
    Log(String),
    /// Install by itself, for the whole PC.
    Auto,
    /// A switch of `settings.ini`.
    Setting(&'static str),
    /// Open or close a version of the changelog.
    Version(usize),
}

#[derive(Clone, Default)]
pub(super) struct Package {
    pub(super) id: String,
    pub(super) kind: String,
    /// The app of a plugin.
    pub(super) app: String,
    pub(super) name: String,
    pub(super) summary: String,
    pub(super) installed: Option<String>,
    pub(super) latest: String,
    pub(super) update: bool,
    pub(super) warning: String,
}
#[derive(Clone, Default)]
struct Status {
    checked: u64,
    error: String,
    /// Why the last automatic update failed.
    auto_error: String,
    packages: Vec<Package>,
    /// Programs still open in the version from before an update.
    old: Vec<Old>,
}

/// Of the process: a change goes on when the window that started it is closed.
#[derive(Default)]
struct State {
    status: Option<Status>,
    looking: bool,
    /// What is being done, and its last line.
    busy: Option<(String, String)>,
    /// The end of the last change, and whether it failed.
    done: Option<(String, bool)>,
}
static STATE: Mutex<State> = Mutex::new(State { status: None, looking: false, busy: None, done: None });
fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn packages() -> Vec<Package> {
    state().status.as_ref().map(|s| s.packages.clone()).unwrap_or_default()
}

pub(super) fn working() -> bool {
    state().busy.is_some() || plugins::busy().is_some()
}

// ------------------------------------------------------------------ the installed copy of the installer
fn manager() -> String {
    expand_env(r"%ProgramFiles%\Rustify My Windows\rustify-my-windows.exe")
}
/// It is there and knows `--status` (an older one would open its window).
pub(super) fn ready() -> bool {
    fake().is_some() || reg_get_dword(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RustifyMyWindows", "Updater") == Some(1) && path_exists(&manager())
}
/// `RE_FAKE_UPDATES=<file>`: an answer of `--status` to draw the page with (`--settings-shot`).
fn fake() -> Option<String> {
    std::env::var("RE_FAKE_UPDATES").ok()
}
fn data(name: &str) -> String {
    expand_env(&format!(r"%LOCALAPPDATA%\RustifyMyWindows\{name}"))
}
fn temp(name: &str) -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    std::env::temp_dir().join(format!("rusty-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))).display().to_string()
}
/// Blocking. `online`: ask GitHub first.
fn read_status(online: bool) -> Result<Status, String> {
    if let Some(f) = fake() {
        return parse_status(&std::fs::read_to_string(f).map_err(|e| e.to_string())?);
    }
    let file = temp("updates.json");
    let mut c = std::process::Command::new(manager());
    c.args(["--status", &file]).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/);
    if online {
        c.arg("--refresh");
    }
    c.status().map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(&file).map_err(|_| tr!("Rustify My Windows didn't answer").to_string());
    let _ = std::fs::remove_file(&file);
    parse_status(&text?)
}
fn parse_status(text: &str) -> Result<Status, String> {
    let j = json::parse(text)?;
    let s = |j: &Json, k: &str| j.str(k).unwrap_or("").to_string();
    let packages = j
        .at("packages")
        .arr()
        .iter()
        .map(|p| Package { id: s(p, "id"), kind: s(p, "kind"), app: s(p, "app"), name: s(p, "name"), summary: s(p, "summary"), installed: p.str("installed").map(str::to_string), latest: s(p, "latest"), update: p.bool("update"), warning: s(p, "warning") })
        .collect();
    Ok(Status { checked: j.num("checked").unwrap_or(0.0) as u64, error: s(&j, "error"), auto_error: s(&j, "auto_error"), packages, old: old_running() })
}
/// Every open Control Panel shows it again.
fn tell() {
    for h in super::WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        unsafe { PostMessageW(*h, WM_UPDATES, 0, 0) };
    }
}
fn look(online: bool) {
    {
        let mut s = state();
        if s.looking || s.busy.is_some() {
            return;
        }
        s.looking = true;
    }
    std::thread::spawn(move || {
        // what is here first, GitHub takes longer
        let mut r = read_status(false);
        let old = |s: &Status| setting("check") && now() > s.checked + 3600;
        if online || r.as_ref().is_ok_and(old) {
            if let Ok(s) = &r {
                state().status = Some(s.clone());
                tell();
            }
            r = read_status(true);
        }
        let mut s = state();
        s.looking = false;
        s.status = Some(r.unwrap_or_else(|error| Status { error, ..Default::default() }));
        drop(s);
        tell();
    });
}
fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `--do <args>`, on a thread. `what`: "Updating Rusty Paint".
fn change(what: String, args: Vec<String>) {
    change_with_repos(what, args, vec![], false);
}

/// Repository plugins run on the same worker after the single installer plan.
pub(super) fn store_change(what: String, args: Vec<String>, repos: Vec<(String, String, String)>) {
    change_with_repos(what, args, repos, true);
}

fn change_with_repos(what: String, args: Vec<String>, repos: Vec<(String, String, String)>, selection: bool) {
    work(what, selection, move || {
        let mut failures = Vec::new();
        if !args.is_empty() {
            if let Err(e) = run(&args) {
                failures.push(e);
            }
        }
        for (repo, id, name) in repos {
            say(tf!("Installing {0}", name));
            if let Err(e) = crate::plugins::repos::install(&repo, &id) {
                failures.push(format!("{name}: {e}"));
            }
        }
        (failures, String::new())
    });
}

/// The line under what is being done.
fn say(line: String) {
    if let Some(b) = &mut state().busy {
        b.1 = line;
    }
    tell();
}

/// `f` on a thread: what went wrong, and what the user should know when nothing did.
fn work(what: String, selection: bool, f: impl FnOnce() -> (Vec<String>, String) + Send + 'static) {
    {
        let mut s = state();
        if s.busy.is_some() || s.looking || plugins::busy().is_some() {
            return;
        }
        s.busy = Some((what.clone(), String::new()));
        s.done = None;
    }
    // keeps the process until it is done
    app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        let (failures, note) = f();
        // a plugin that was installed starts, and an old version makes place for the new one
        crate::plugins::sync();
        crate::config::tell_others();
        let status = if ready() { read_status(false).ok() } else { None };
        if selection {
            super::store::clear_selection();
        }
        let mut s = state();
        s.busy = None;
        s.done = Some(if failures.is_empty() {
            (format!("{} {note}", tf!("{0}: done.", what)).trim().to_string(), false)
        } else {
            (format!("{what}: {}", failures.join("\n")), true)
        });
        if status.is_some() {
            s.status = status;
        }
        drop(s);
        app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
        tell();
    });
}

/// Something to uninstall.
#[derive(Clone, PartialEq)]
pub(super) enum Gone {
    App(String, String),
    /// One of ours, which the installer put there; id and name.
    Plugin(String, String),
    /// In the user's folder: of a repository, or put there by hand.
    Theirs(String, String),
}
impl Gone {
    pub(super) fn id(&self) -> &str {
        match self {
            Gone::App(id, _) | Gone::Plugin(id, _) | Gone::Theirs(id, _) => id,
        }
    }
    pub(super) fn name(&self) -> &str {
        match self {
            Gone::App(_, n) | Gone::Plugin(_, n) | Gone::Theirs(_, n) => n,
        }
    }
    pub(super) fn is_app(&self) -> bool {
        matches!(self, Gone::App(..))
    }
}

/// The apps of `list` with an open window: they would write their settings again when they close.
pub(super) fn still_open(list: &[Gone]) -> Vec<String> {
    let exe = |id: &str| crate::appicons::APPS.iter().position(|a| a.id == id).and_then(crate::appicons::exe_of);
    list.iter().filter(|g| g.is_app() && g.id() != EXPLORER && exe(g.id()).is_some_and(|e| is_open(&e))).map(|g| g.name().to_string()).collect()
}

const EXPLORER: &str = "rusty-explorer";

/// Uninstall them; `wipe`: with what they keep for this user. Nothing of that is touched when the installer fails.
pub(super) fn uninstall(what: String, list: Vec<Gone>, wipe: bool) {
    work(what, true, move || {
        use crate::plugins::catalog;
        let ids = |f: fn(&Gone) -> bool| list.iter().filter(|g| f(g)).map(|g| g.id()).collect::<Vec<_>>();
        let apps = ids(Gone::is_app);
        let ours = ids(|g| matches!(g, Gone::Plugin(..)));
        let plugins: Vec<String> = list.iter().filter(|g| !g.is_app()).flat_map(|g| catalog::family(g.id())).collect();
        let on = if plugins.is_empty() { vec![] } else { catalog::stop(&plugins) };
        let args: Vec<String> = [("remove", &apps), ("plugins-", &ours)].into_iter().filter(|a| !a.1.is_empty()).map(|(k, v)| format!("{k}={}", v.join(","))).collect();
        if !args.is_empty() {
            if let Err(e) = run(&args) {
                catalog::start(&plugins, &on);
                return (vec![e], String::new());
            }
        }
        // (an update of one of ours may be in the user's folder too)
        list.iter().filter(|g| !g.is_app()).for_each(|g| catalog::remove(g.id()));
        catalog::start(&plugins, &on);
        let mut left = vec![];
        if wipe {
            say(tr!("Deleting settings and data").into());
            if !catalog::wipe(&plugins) {
                left.push(crate::util::expand_env(r"%LOCALAPPDATA%\RustyExplorer\plugin-data"));
            }
            for id in &apps {
                left.extend(super::apps::data_folders(id).into_iter().filter(|d| !wipe_folder(d)));
            }
        }
        let mut note = String::new();
        if apps.contains(&EXPLORER) {
            if wipe && !crate::settings::forget_later(true) {
                left.push(crate::config::config_dir());
            }
            note = tr!("The taskbar and desktop keep running until you sign out; then Windows Explorer comes back.").into();
        }
        let failed = (!left.is_empty()).then(|| tf!("It is uninstalled, but something in these folders is in use and couldn't be deleted: {0}", left.join(", ")));
        (failed.into_iter().collect(), note)
    });
}
/// Delete the folder of an app, except a picture in it that is the wallpaper now (Rusty Photos). False: something stayed.
fn wipe_folder(dir: &str) -> bool {
    let wallpaper = reg_get_string(HKEY_CURRENT_USER, r"Control Panel\Desktop", "WallPaper").unwrap_or_default().to_lowercase();
    if !wallpaper.starts_with(&format!(r"{}\", dir.to_lowercase())) {
        return (0..8).any(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            std::fs::remove_dir_all(dir).is_ok() || !path_exists(dir)
        });
    }
    let mut ok = true;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let text = path.display().to_string().to_lowercase();
        if wallpaper == text || wallpaper.starts_with(&format!(r"{text}\")) {
            continue;
        }
        ok &= if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) }.is_ok();
    }
    ok
}
fn run(args: &[String]) -> Result<(), String> {
    let file = temp("change.log");
    let mut child = std::process::Command::new(manager()).arg("--do").args(args).arg(format!("log={file}")).creation_flags(0x0800_0000).spawn().map_err(|e| e.to_string())?;
    let mut last = String::new();
    let end = loop {
        let end = child.try_wait().map_err(|e| e.to_string())?;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let line = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        if let Some(e) = end {
            break if e.success() { Ok(()) } else { Err(line.strip_prefix("ERROR: ").unwrap_or(tr!("it didn't finish")).replace(" | ", "\n")) };
        }
        if line != last {
            if let Some(b) = &mut state().busy {
                b.1 = line.clone();
            }
            last = line;
            tell();
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    };
    let _ = std::fs::remove_file(&file);
    end
}

// ------------------------------------------------------------------ its settings, on unless they say 0
fn setting(key: &str) -> bool {
    !std::fs::read_to_string(data("settings.ini")).unwrap_or_default().lines().any(|l| l.trim() == format!("{key}=0"))
}
fn set_setting(key: &str, on: bool) {
    let old = std::fs::read_to_string(data("settings.ini")).unwrap_or_default();
    let mut s: String = old.lines().filter(|l| !l.starts_with(&format!("{key}="))).map(|l| format!("{l}\n")).collect();
    s += &format!("{key}={}\n", on as u8);
    let _ = std::fs::create_dir_all(data(""));
    if let Err(e) = std::fs::write(data("settings.ini"), s) {
        warn!("updates: settings.ini: {e}");
    }
}

/// Updates install themselves: the installer's service is there (installer/src/service.rs).
fn auto() -> bool {
    let key = r"SYSTEM\CurrentControlSet\Services\RustifyMyWindowsUpdate";
    reg_get_dword(HKEY_LOCAL_MACHINE, key, "Start").is_some() && reg_get_dword(HKEY_LOCAL_MACHINE, key, "DeleteFlag").is_none()
}
/// The program that looks reads its settings again: it starts, or ends when it has nothing left to do.
fn tell_watcher() {
    if let Err(e) = std::process::Command::new(manager()).arg("--watch").creation_flags(0x0800_0000).spawn() {
        warn!("updates: --watch: {e}");
    }
}

// ------------------------------------------------------------------ what still runs in its old version
#[derive(Clone, Default)]
struct Old {
    name: String,
    exe: String,
    pid: u32,
    /// Its windows, to ask them to close.
    windows: Vec<HWND>,
    /// This desktop: it restarts itself.
    shell: bool,
}
#[repr(C)]
struct UnicodeString {
    len: u16,
    max: u16,
    text: *const u16,
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn NtQueryInformationProcess(p: HANDLE, class: u32, info: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetProcessTimes(p: HANDLE, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> BOOL;
}
/// PROCESS_QUERY_LIMITED_INFORMATION and more, closed at the end.
fn with_process<T>(pid: u32, more: u32, f: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
    let p = unsafe { OpenProcess(0x1000 | more, 0, pid) };
    if p as isize == 0 {
        return None;
    }
    let r = f(p);
    unsafe { CloseHandle(p) };
    r
}
/// It started before its file was written: the file is of an update.
fn older_than_file(pid: u32, exe: &str) -> bool {
    let Ok(m) = std::fs::metadata(exe) else { return false };
    let started = with_process(pid, 0, |p| {
        let mut t = [0u64; 4];
        let [a, b, c, d] = &mut t;
        (unsafe { GetProcessTimes(p, a, b, c, d) } != 0).then_some(t[0])
    });
    started.is_some_and(|t| t < m.last_write_time())
}
/// The windows that can be seen, with their process.
fn visible_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        if IsWindowVisible(h) != 0 {
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            (*(l as *mut Vec<(HWND, u32)>)).push((h, pid));
        }
        1
    }
    let mut windows: Vec<(HWND, u32)> = vec![];
    unsafe { EnumWindows(each, &mut windows as *mut _ as isize) };
    windows
}
/// The file a process runs, in lower case.
fn image_of(pid: u32) -> Option<String> {
    with_process(pid, 0, |p| {
        let (mut b, mut n) = ([0u16; 600], 600u32);
        (unsafe { QueryFullProcessImageNameW(p, 0, b.as_mut_ptr(), &mut n) } != 0).then(|| String::from_utf16_lossy(&b[..n as usize]).to_lowercase())
    })
}
/// It has an open window.
fn is_open(exe: &str) -> bool {
    visible_windows().into_iter().any(|(_, pid)| image_of(pid).is_some_and(|i| i == exe.to_lowercase()))
}
fn old_running() -> Vec<Old> {
    let windows = visible_windows();
    let me = std::process::id();
    let mut out: Vec<Old> = vec![];
    if app::is_shell() && older_than_file(me, &exe_path()) {
        out.push(Old { name: "Rusty Explorer".into(), exe: exe_path(), pid: me, windows: vec![], shell: true });
    }
    let apps: Vec<(&str, String)> = crate::appicons::APPS.iter().enumerate().filter_map(|(i, a)| Some((a.name, crate::appicons::exe_of(i)?))).filter(|(_, exe)| !exe.eq_ignore_ascii_case(&exe_path())).collect();
    for (h, pid) in windows {
        if let Some(o) = out.iter_mut().find(|o| o.pid == pid) {
            if !o.shell {
                o.windows.push(h);
            }
            continue;
        }
        let image = image_of(pid);
        // (a file in use was renamed to .old, which Windows may tell)
        let Some((name, exe)) = image.and_then(|i| apps.iter().find(|(_, e)| i.starts_with(&e.to_lowercase()))) else { continue };
        if older_than_file(pid, exe) {
            out.push(Old { name: name.to_string(), exe: exe.clone(), pid, windows: vec![h], shell: false });
        }
    }
    out
}
/// What it was started with, after its own name.
fn arguments(pid: u32) -> String {
    let line = with_process(pid, 0, |p| {
        let mut b = vec![0u64; 8192];
        let mut n = 0;
        if unsafe { NtQueryInformationProcess(p, 60 /*ProcessCommandLineInformation*/, b.as_mut_ptr() as *mut _, (b.len() * 8) as u32, &mut n) } != 0 {
            return None;
        }
        let u = unsafe { &*(b.as_ptr() as *const UnicodeString) };
        Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(u.text, u.len as usize / 2) }))
    });
    let line = line.unwrap_or_default();
    let rest = match line.strip_prefix('"') {
        Some(l) => l.split_once('"').map(|x| x.1),
        None => line.split_once(' ').map(|x| x.1),
    };
    rest.unwrap_or("").trim().to_string()
}
/// Close them as with their X, so that they ask about work that isn't saved, and open them again;
/// Rusty Explorer comes last. One that stays open is left alone.
fn restart(list: Vec<Old>) {
    {
        let mut s = state();
        if s.busy.is_some() {
            return;
        }
        s.busy = Some((tr!("Restarting").into(), String::new()));
        s.done = None;
    }
    app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        let mut stayed = vec![];
        for o in list.iter().filter(|o| !o.shell) {
            if let Some(b) = &mut state().busy {
                b.1 = o.name.clone();
            }
            tell();
            let args = arguments(o.pid);
            let closed = with_process(o.pid, 0x0010_0000 /*SYNCHRONIZE*/, |p| {
                // (refused by one that runs as administrator)
                let asked = o.windows.iter().filter(|h| unsafe { PostMessageW(**h, WM_CLOSE, 0, 0) } != 0).count();
                (asked > 0 && unsafe { WaitForSingleObject(p, 60_000) } == 0).then_some(())
            });
            if closed.is_none() {
                stayed.push(o.name.as_str());
            } else if let Err(e) = std::process::Command::new(&o.exe).raw_arg(&args).spawn() {
                warn!("updates: {}: {e}", o.exe);
            }
        }
        let status = read_status(false).ok();
        let mut s = state();
        s.busy = None;
        if !stayed.is_empty() {
            s.done = Some((tf!("Still open: {0}. Close it yourself; the new version starts the next time.", stayed.join(", ")), true));
        }
        if status.is_some() {
            s.status = status;
        }
        drop(s);
        app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
        tell();
        if list.iter().any(|o| o.shell) {
            app::ask_main(app::Ask::Restart);
        }
    });
}

/// The form for a bug, with what we know filled in. The names are the ids in
/// .github/ISSUE_TEMPLATE/bug_report.yml. Nothing of the user goes in it: the address is seen by GitHub.
fn report_url(name: &str) -> String {
    let version = match name {
        "Rusty Explorer" => env!("CARGO_PKG_VERSION").to_string(),
        _ => state().status.iter().flat_map(|s| &s.packages).find(|x| x.name == name).and_then(|x| x.installed.clone()).unwrap_or_default(),
    };
    let windows = crate::logging::windows_version();
    let windows = windows.split(" (").next().unwrap_or("");
    let e = crate::http::form_encode;
    let mut url = format!("{ISSUES}/new?template=bug_report.yml&windows={}", e(windows));
    if !name.is_empty() {
        url += &format!("&program={}&version={}", e(name), e(&version));
    }
    url
}

/// "3 minutes ago"
fn ago(t: u64) -> String {
    let n = |v: u64, what: &str| tn!(v, "{0} {1} ago", "{0} {1}s ago", v, what);
    match now().saturating_sub(t) {
        _ if t == 0 => "never".into(),
        s if s < 60 => tr!("just now").into(),
        s if s < 3600 => n(s / 60, "minute"),
        s if s < 86_400 => n(s / 3600, "hour"),
        s => n(s / 86_400, "day"),
    }
}

// ------------------------------------------------------------------ the changelog
/// A version: its title and lines (`### ` an app, `- ` a change).
struct Version {
    title: &'static str,
    lines: Vec<&'static str>,
}
/// CHANGELOG.md: the one of this build, or the newer one the installer brought from GitHub. Read once for each
/// process, so its text may stay for good.
fn versions() -> &'static [Version] {
    static V: std::sync::OnceLock<Vec<Version>> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        let ours: &'static str = include_str!("../../../../CHANGELOG.md");
        let first = |t: &str| t.lines().find_map(|l| l.strip_prefix("## ")).unwrap_or("").split_whitespace().next().unwrap_or("").to_string();
        let newer = std::fs::read_to_string(data("CHANGELOG.md")).ok().filter(|t| {
            let (a, b) = (first(t), first(ours));
            // ("Next" is a build that wasn't released)
            b.starts_with(|c: char| c.is_ascii_digit()) && crate::plugins::manifest::version_cmp(&a, &b).is_gt()
        });
        parse(newer.map_or(ours, |t| &*Box::leak(t.into_boxed_str())))
    })
}
fn parse(text: &'static str) -> Vec<Version> {
    let mut v: Vec<Version> = vec![];
    for l in text.lines().map(str::trim_end) {
        if let Some(t) = l.strip_prefix("## ") {
            v.push(Version { title: t, lines: vec![] });
        } else if let Some(x) = v.last_mut().filter(|_| !l.is_empty()) {
            x.lines.push(l);
        }
    }
    v
}

// ------------------------------------------------------------------ the pages
/// One of these pages was opened.
pub(super) fn opened(page: &Page) {
    // (the page to report a bug shows the versions)
    if [UPDATES, REPORT, own::PLUGINS, super::store::STORE].iter().any(|n| *page == own::page(n)) && ready() {
        look(false);
    }
}

pub(super) fn looks() -> bool {
    setting("check")
}
pub(super) fn looking() -> bool {
    state().looking
}
pub(super) fn look_now() {
    if ready() {
        look(true);
    }
}
/// The newer version of an official plugin.
pub(super) fn newer(id: &str) -> Option<String> {
    let s = state();
    let x = s.status.iter().flat_map(|s| &s.packages).find(|x| x.id == id && x.update);
    x.filter(|_| s.busy.is_none()).map(|x| x.latest.clone())
}
/// What the installer is doing, or how it ended.
pub(super) fn draw_progress(p: &mut Pen) {
    let s = state();
    if let Some((what, line)) = &s.busy {
        p.para(&format!("{what}\u{2026} {line}"), p.t.accent);
    }
    if let Some((text, failed)) = &s.done {
        p.para(text, if *failed { p.t.warn } else { p.t.accent });
    }
}

impl Cp {
    pub(super) fn draw_updates(&self, p: &mut Pen) {
        let act = |u: Upd| Hot::Upd(u);
        let stores = crate::plugins::repos::updates();
        if !ready() {
            p.para(tr!("The apps of Rustify My Windows are updated from here by its installer, which isn't on this PC yet, or is an older one. Download the newest and run it once."), p.t.dim);
            p.links_flow(&[(tr!("Go to the download").to_string(), act(Upd::Releases))], p.f.ui);
            self.draw_store_updates(p, &stores);
            return;
        }
        let s = state();
        let none = Status::default();
        let st = s.status.as_ref().unwrap_or(&none);
        let updates = st.packages.iter().filter(|x| x.update).count() + stores.len();
        let working = s.busy.is_some();
        let head = match updates {
            _ if s.status.is_none() => tr!("Looking for updates…").to_string(),
            0 if st.checked == 0 => tr!("GitHub couldn't be asked for updates yet.").into(),
            0 => tr!("Everything is up to date.").into(),
            1 => tr!("There is an update.").into(),
            n => tf!("There are {0} updates.", n),
        };
        p.para(&tf!("{0} Last look: {1}.", head, ago(st.checked)), p.t.text);
        if !st.error.is_empty() {
            p.para(&tf!("The last look failed: {0}", st.error), p.t.warn);
        }
        if let Some((what, line)) = &s.busy {
            p.para(&format!("{what}\u{2026} {line}"), p.t.accent);
        }
        if let Some((text, failed)) = &s.done {
            p.para(text, if *failed { p.t.warn } else { p.t.accent });
        }
        if !st.auto_error.is_empty() {
            p.para(&tf!("The last automatic update failed: {0}", st.auto_error), p.t.warn);
        }
        if !st.old.is_empty() && !working {
            let mut names: Vec<&str> = st.old.iter().map(|o| o.name.as_str()).collect();
            names.dedup();
            p.para(&tf!("New versions were installed. Restart these to start using them: {0}.", names.join(", ")), p.t.accent);
            p.links_flow(&[(tr!("Restart them now").to_string(), act(Upd::Restart))], p.f.ui);
        }
        let mut links = vec![];
        if updates > 0 && !working {
            links.push((tr!("Update all").to_string(), act(Upd::Update("all".into()))));
        }
        links.push((if s.looking { "Looking\u{2026}" } else { tr!("Look for updates") }.to_string(), act(Upd::Look)));
        links.push(("What's new".to_string(), Hot::Nav(own::page(CHANGELOG))));
        p.links_flow(&links, p.f.ui);

        let have = |id: &str| st.packages.iter().any(|x| x.id == id && x.installed.is_some());
        let groups: [(&str, &dyn Fn(&Package) -> bool); 4] = [
            (tr!("Updates"), &|x| x.update),
            (tr!("Installed"), &|x| !x.update && x.installed.is_some()),
            (tr!("Apps you can install"), &|x| x.installed.is_none() && x.kind == "app"),
            (tr!("Plugins you can install"), &|x| x.installed.is_none() && x.kind == "plugin"),
        ];
        for (title, is) in groups {
            let mut list: Vec<&Package> = st.packages.iter().filter(|x| is(x)).collect();
            if list.is_empty() {
                continue;
            }
            // the apps, their plugins, the installer
            list.sort_by_key(|x| ["app", "plugin"].iter().position(|k| *k == x.kind).unwrap_or(2));
            p.section(title);
            for x in list {
                let ctl = match () {
                    _ if working => Ctl::None,
                    _ if x.update => Ctl::Button(tr!("Update").into()),
                    _ if x.installed.is_none() && (x.kind == "app" || have(&x.app)) => Ctl::Button(tr!("Install").into()),
                    _ if x.installed.is_none() => Ctl::Text(tr!("Needs Rusty Explorer").into()),
                    _ => Ctl::Text(tr!("Up to date").into()),
                };
                let hot = if x.update { Upd::Update(x.id.clone()) } else { Upd::Install(x.id.clone()) };
                p.package(x, ctl, hot);
            }
        }
        drop(s);
        self.draw_store_updates(p, &stores);

        p.section(tr!("Options"));
        let check = setting("check");
        p.set_row(tr!("Look for updates automatically"), tr!("When you sign in and every 6 hours, with a small program in the background. Turned off, it doesn't run: look from this page"), 0, Ctl::Switch(check), true, &|_| act(Upd::Setting("check")), None);
        p.set_row(tr!("Install updates automatically"), tr!("Without asking. What is open keeps running, and starts in the new version the next time. For everybody on this PC; Windows asks for administrator rights to change it"), 0, Ctl::Switch(auto()), check && !working, &|_| act(Upd::Auto), None);
        p.set_row(tr!("Notifications"), tr!("When there are updates, or after they were installed, and an icon near the clock. Without them and automatic installation, the program in the background doesn't run either"), 0, Ctl::Switch(setting("notify")), check, &|_| act(Upd::Setting("notify")), None);
        p.set_row(tr!("Make a restore point first"), tr!("Windows can go back to how it was before each change. It takes a minute"), 0, Ctl::Switch(setting("restore_point")), true, &|_| act(Upd::Setting("restore_point")), None);
        p.set_row(tr!("Uninstall or reinstall"), tr!("Rustify My Windows, the installer, does both"), 0, Ctl::Button(tr!("Open").into()), !working, &|_| act(Upd::Installer), None);
        p.set_row(tr!("All versions"), tr!("On GitHub"), 0, Ctl::Button(tr!("Open").into()), true, &|_| act(Upd::Releases), None);
    }

    pub(super) fn draw_report(&self, p: &mut Pen) {
        let act = |u: Upd| Hot::Upd(u);
        p.para(tr!("Bugs are reported on GitHub, where everybody can read them. Your browser opens with a form that already has the name of the program, its version and the version of Windows; nothing is sent until you press the button there. It needs a GitHub account, which is free."), p.t.text);
        p.links_flow(&[(tr!("See what is already reported").to_string(), act(Upd::Issues)), (tr!("Suggest something").to_string(), act(Upd::Idea))], p.f.ui);
        p.section(tr!("What doesn't work?"));
        let mut list: Vec<(String, String)> = vec![("Rusty Explorer".into(), env!("CARGO_PKG_VERSION").into())];
        for x in state().status.iter().flat_map(|s| &s.packages).filter(|x| x.id != "rusty-explorer") {
            if let Some(v) = &x.installed {
                list.push((x.name.clone(), v.clone()));
            }
        }
        for (name, version) in &list {
            p.set_row(name, version, 0, Ctl::Button(tr!("Report").into()), true, &|_| act(Upd::Report(name.clone())), None);
        }
        p.set_row(tr!("Something else"), tr!("Or you don't know which one it is"), 0, Ctl::Button(tr!("Report").into()), true, &|_| act(Upd::Report(String::new())), None);
        p.section(tr!("Logs"));
        p.para(tr!("They help to find a crash or something that hangs, and are never sent by themselves. Look through one before you add it to a report: it can have names of your files and folders."), p.t.dim);
        let mut logs = vec![("Rusty Explorer".to_string(), crate::logging::dir())];
        logs.extend(super::apps::all().filter_map(|a| Some((a.name.to_string(), a.crash_log()?))));
        for (name, file) in &logs {
            p.set_row(name, file, 0, Ctl::Button(tr!("Show").into()), true, &|_| act(Upd::Log(file.clone())), None);
        }
    }

    pub(super) fn draw_changelog(&self, p: &mut Pen) {
        p.para(tr!("What changed in each version of Rustify My Windows."), p.t.dim);
        for (i, v) in versions().iter().enumerate() {
            let open = self.versions.contains(&i);
            let n = v.lines.iter().filter(|l| l.starts_with("- ")).count();
            p.open_row(v.title, &tn!(n, "{0} change", "{0} changes", n), Hot::Upd(Upd::Version(i)), open);
            if !open {
                continue;
            }
            p.gap(6);
            for l in &v.lines {
                if let Some(app) = l.strip_prefix("### ") {
                    p.section(app);
                } else {
                    p.change(l);
                }
            }
            p.gap(14);
        }
    }

    pub(super) fn upd_act(&mut self, a: Upd) {
        let hwnd = self.hwnd;
        match a {
            Upd::Look => {
                look(true);
                crate::plugins::repos::look(true);
            }
            Upd::Update(id) => {
                let (what, explorer, some) = {
                    let s = state();
                    let list = s.status.iter().flat_map(|s| &s.packages).filter(|x| x.update && (id == "all" || x.id == id));
                    let names: Vec<&Package> = list.collect();
                    let what = match names.as_slice() {
                        [one] => tf!("Updating {0}", one.name),
                        v => tf!("Installing {0} updates", v.len()),
                    };
                    (what, names.iter().any(|x| x.id == "rusty-explorer"), !names.is_empty())
                };
                let text = tr!("Rusty Explorer is one of the updates. The taskbar and desktop keep running; restart Rusty Explorer afterwards (this page has a button) or sign in again to use the new version.\n\nUpdate now?");
                if !explorer || crate::dialogs::confirm(hwnd, tr!("Update Rusty Explorer"), text) {
                    if some {
                        change(what, vec![format!("update={id}")]);
                    }
                    if id == "all" {
                        self.plug_act(plugins::Plug::GetAll);
                    }
                }
            }
            Upd::Install(id) => {
                let Some(x) = state().status.iter().flat_map(|s| &s.packages).find(|x| x.id == id).cloned() else { return };
                if x.warning.is_empty() || crate::dialogs::confirm(hwnd, &tf!("Install {0}", x.name), &tf!("{0}\n\nInstall it?", x.warning)) {
                    let key = if x.kind == "plugin" { "plugins+" } else { "install" };
                    change(tf!("Installing {0}", x.name), vec![format!("{key}={id}")]);
                }
            }
            Upd::Installer => {
                shell_exec(hwnd, &manager(), "", None, None);
            }
            Upd::Report(name) => {
                shell_exec(hwnd, &report_url(&name), "", None, None);
            }
            Upd::Idea => {
                shell_exec(hwnd, &format!("{ISSUES}/new?template=idea.yml"), "", None, None);
            }
            Upd::Issues => {
                shell_exec(hwnd, ISSUES, "", None, None);
            }
            Upd::Log(file) => {
                let (dir, select) = match parent_path(&file) {
                    Some(d) if !is_dir(&file) => (d, Some(file_name(&file).to_string())),
                    _ => (file, None),
                };
                crate::fm::open_window(crate::vfs::Loc::Local(dir), select);
            }
            Upd::Restart => {
                let list = state().status.as_ref().map(|s| s.old.clone()).unwrap_or_default();
                if !list.is_empty() && crate::dialogs::confirm(hwnd, tr!("Restart to use the new versions"), tr!("Each app closes and opens again, and asks first about work that isn't saved. With Rusty Explorer, the taskbar and desktop go away for a moment and its windows close and open again; your other programs stay open.\n\nRestart now?")) {
                    restart(list);
                }
            }
            Upd::Auto => {
                let on = !auto();
                change(if on { tr!("Turning on automatic updates") } else { tr!("Turning off automatic updates") }.into(), vec![format!("auto={}", on as u8)]);
            }
            Upd::Releases => {
                shell_exec(hwnd, RELEASES, "", None, None);
            }
            Upd::Setting(key) => {
                set_setting(key, !setting(key));
                tell_watcher();
            }
            Upd::Version(i) => match self.versions.iter().position(|v| *v == i) {
                Some(at) => {
                    self.versions.remove(at);
                }
                None => self.versions.push(i),
            },
        }
        invalidate(hwnd);
    }
}

impl Pen<'_> {
    /// An app or plugin: its icon when it is installed, name, versions, what it is, and what can be done.
    pub(super) fn package(&mut self, x: &Package, ctl: Ctl, hot: Upd) {
        let (pad, d) = (self.s(16), self.s(36));
        let right = self.x + self.w - pad;
        let cw = match &ctl {
            Ctl::Button(t) | Ctl::Text(t) => (gfx::measure(self.dc, self.f.ui, t) + self.s(32)).max(self.s(84)),
            _ => 0,
        };
        let tx = self.x + pad + self.s(128) + self.s(16);
        let w = (right - cw - pad - tx).max(self.s(80));
        let version = match &x.installed {
            Some(v) if x.update => format!("{v}  \u{2192}  {}", x.latest),
            Some(v) => v.clone(),
            None => x.latest.clone(),
        };
        let about = if x.kind == "plugin" { tf!("{0}  ·  Plugin of Rusty Explorer", version) } else { version };
        let sh = self.text_height(&x.summary, self.f.small, w);
        let guide = super::guide::official(&x.id);
        let h = (self.s(22) + self.s(18) + sh).max(self.s(72)) + self.s(24) + if guide.is_some() { self.s(34) } else { 0 };
        let r = gfx::rcw(self.x, self.y, self.w, h);
        self.y = r.bottom;
        if r.bottom < self.clip.top || r.top > self.clip.bottom {
            return;
        }
        self.card(&r, false);
        let top = r.top + self.s(12);
        let at = gfx::rcw(r.left + pad, top, self.s(128), self.s(72));
        if !super::guide::draw_thumb(self.dc, &x.id, at) {
            let small = gfx::rcw(at.left, at.top, d, d);
            match icon_of(x).and_then(|f| plugins::exe_icon(&f, x.installed.as_deref().unwrap_or(""), d)) {
                Some(i) => crate::thumbs::draw_hicon(self.dc, i, small.left, small.top, d),
                None => self.plate(if x.kind == "plugin" { '\u{EA86}' } else { '\u{E896}' }, &small),
            }
        }
        if let Some(url) = super::guide::official(&x.id) { self.hots.push((at, Hot::Plug(super::plugins::Plug::Learn(url)))); }
        gfx::label(self.dc, &x.name, &gfx::rcw(tx, top, w, self.s(22)), self.t.text, self.f.bold);
        gfx::label(self.dc, &about, &gfx::rcw(tx, top + self.s(22), w, self.s(18)), if x.update { self.t.accent } else { self.t.dim }, self.f.small);
        gfx::text(self.dc, &x.summary, &gfx::rcw(tx, top + self.s(40), w, sh), self.t.dim, self.f.small, DT_WORDBREAK | DT_EDITCONTROL);
        if let Some(url) = guide {
            let label = tf!("Learn more about {0}", x.name);
            let at = gfx::rcw(tx, top + self.s(44) + sh, (gfx::measure(self.dc, self.f.small, &label) + self.s(24)).min(w), self.s(30));
            self.button(&at, &label, &Hot::Plug(super::plugins::Plug::Learn(url)), self.f.small);
        }
        self.control(&ctl, gfx::rc(right - cw, r.top, right, r.bottom), true, &|_| Hot::Upd(hot.clone()));
    }
    /// A line of the changelog.
    fn change(&mut self, line: &str) {
        let (text, ind) = match line.strip_prefix("- ") {
            Some(t) => (t, self.s(18)),
            None => (line, 0),
        };
        let h = self.text_height(text, self.f.ui, self.w - ind);
        if self.y + h >= self.clip.top && self.y <= self.clip.bottom {
            if ind > 0 {
                let c = self.y + self.s(9);
                gfx::pill(self.dc, &gfx::rcw(self.x + self.s(4), c - self.s(2), self.s(5), self.s(5)), 0.0, self.t.accent);
            }
            gfx::text(self.dc, text, &gfx::rcw(self.x + ind, self.y, self.w - ind, h), self.t.text, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
        }
        self.y += h + self.s(6);
    }
}
/// The installed file with the icon of a package.
pub(super) fn icon_of(x: &Package) -> Option<String> {
    x.installed.as_ref()?;
    match x.kind.as_str() {
        "app" => crate::appicons::APPS.iter().position(|a| a.id == x.id).and_then(crate::appicons::exe_of),
        "plugin" => crate::plugins::plugins().into_iter().find(|p| p.m.id == x.id).map(|p| join_path(&p.dir, &p.m.entry)),
        _ => Some(manager()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changelog_is_whole() {
        let v = parse(include_str!("../../../../CHANGELOG.md"));
        assert!(v.len() > 5);
        for x in &v {
            assert!(x.lines.iter().any(|l| l.starts_with("- ")), "{}", x.title);
            assert!(x.lines.iter().all(|l| l.starts_with("- ") || l.starts_with("### ")), "{}: a line that is neither an app nor a change", x.title);
        }
    }
}
