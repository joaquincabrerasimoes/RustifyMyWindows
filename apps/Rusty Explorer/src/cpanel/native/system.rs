//! Storage and system pages: storage use, Storage Sense, clean-up, disks, Storage Spaces, optional
//! features, system and AI components, recovery, troubleshooting, activation, Remote Desktop, About.
use super::*;
use crate::cpanel::sysdata::{self, Key};
use crate::dialogs::{confirm, form, info, prompt, Field};
use crate::gfx;
use crate::quick::winrt::{get_bool, get_obj, get_string, iid, wait, HStr, HSTRING};
use core::ffi::c_void;
use std::collections::HashSet;
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    Some(match key {
        "StorageSenseStorageOverview" => Box::new(Overview::new(hwnd)),
        "StorageSenseStorageVolumeList" => Box::new(Volumes(Load::new(hwnd, drives))),
        "StorageSenseSmartPoliciesAdvanced" => Box::new(Sense::new(hwnd)),
        "StorageSenseSaveLocationsAdvanced" => Box::new(SaveTo::new(hwnd)),
        "StorageSenseStorageRecommendationsAdvanced2" => Box::new(Cleanup::new(hwnd)),
        "DisksAndVolumes2" => Box::new(Disks { data: Arc::new(Load::new(hwnd, disks)), job: Job::default() }),
        "StorageSpaces2" => Box::new(Spaces(Load::new(hwnd, spaces))),
        "OptionalFeatures2" => Box::new(Features::new(hwnd)),
        "SystemComponents" => Box::new(Components { list: Arc::new(Load::new(hwnd, components)), job: Job::default() }),
        "AIComponents" => Box::new(AiParts(Load::new(hwnd, ai_parts))),
        "RestoreRestore" => Box::new(Recovery::default()),
        "RestoreRestoreRemediationSettings" => Box::new(QuickRecovery::new(hwnd)),
        "Troubleshoot" => Box::new(Trouble::default()),
        "TroubleshootRecommendedHistory" => Box::new(TroubleHistory),
        "TroubleshootOtherProblems" => Box::new(Fixes::default()),
        "Activate2" => Box::new(Activation { data: Arc::new(Load::new(hwnd, licence)), job: Job::default() }),
        "SystemRemoteDesktop2" => Box::new(Remote { data: Arc::new(Load::new(hwnd, remote)), job: Job::default() }),
        "PCSystemAboutPageControlPanelSystem2" => Box::new(About { data: Arc::new(Load::new(hwnd, about)), job: Job::default() }),
        _ => return None,
    })
}

// ------------------------------------------------------------------ FFI
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHSetKnownFolderPath(id: *const GUID, flags: u32, token: HANDLE, path: *const u16) -> HRESULT;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn SetComputerNameExW(kind: u32, name: *const u16) -> BOOL;
    fn SetVolumeLabelW(root: *const u16, label: *const u16) -> BOOL;
    fn GetSystemWindowsDirectoryW(buf: *mut u16, n: u32) -> u32;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoSetProxyBlanket(proxy: *mut c_void, authn: u32, authz: u32, principal: *const u16, level: u32, imp: u32, auth: *mut c_void, caps: u32) -> HRESULT;
}
#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
    fn VariantClear(v: *mut std::ffi::c_void) -> HRESULT;
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoActivateInstance(class: HSTRING, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn ConvertStringSidToSidW(s: *const u16, sid: *mut *mut c_void) -> BOOL;
    fn LookupAccountSidW(sys: *const u16, sid: *const c_void, name: *mut u16, n: *mut u32, domain: *mut u16, dn: *mut u32, kind: *mut u32) -> BOOL;
}
#[link(name = "netapi32", kind = "raw-dylib")]
extern "system" {
    fn NetLocalGroupGetMembers(server: *const u16, group: *const u16, level: u32, buf: *mut *mut u8, pref: u32, read: *mut u32, total: *mut u32, resume: *mut usize) -> u32;
    fn NetLocalGroupAddMembers(server: *const u16, group: *const u16, level: u32, buf: *const u8, total: u32) -> u32;
    fn NetLocalGroupDelMembers(server: *const u16, group: *const u16, level: u32, buf: *const u8, total: u32) -> u32;
}

// ------------------------------------------------------------------ helpers
fn lk<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// The Windows folder. Not from the environment: a user can change that one, and an elevated run uses this.
fn windir() -> String {
    let mut b = [0u16; 300];
    unsafe { GetSystemWindowsDirectoryW(b.as_mut_ptr(), 300) };
    let s = from_wz(&b);
    if s.is_empty() { "C:\\Windows".into() } else { s.trim_end_matches('\\').to_string() }
}
fn sys32(name: &str) -> String {
    format!("{}\\System32\\{name}", windir())
}
/// "C:"
fn sysdrive() -> String {
    windir().chars().take(2).collect()
}
fn set_dword(root: HKEY, key: &str, value: &str, v: u32) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(value).as_ptr(), 0, REG_DWORD, &v as *const u32 as *const u8, 4);
        RegCloseKey(k);
        r == 0
    }
}
/// Run a tool of System32 without a window: exit code and what it wrote.
fn tool(exe: &str, args: &[&str]) -> (i32, String) {
    match std::process::Command::new(sys32(exe)).args(args).stdin(std::process::Stdio::null()).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).output() {
        Ok(o) => {
            // some of them write UTF-16; what is read from them is ASCII
            let bytes: Vec<u8> = o.stdout.iter().chain(&o.stderr).copied().filter(|&b| b != 0).collect();
            (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&bytes).trim_start_matches('\u{FFFD}').to_string())
        }
        Err(e) => (-1, e.to_string()),
    }
}
/// The lines of a tool's output that say what went wrong.
fn last_lines(s: &str) -> String {
    let v: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains("====") && !l.starts_with('[')).collect();
    v[v.len().saturating_sub(3)..].join(" ")
}
/// Run a part of this file with administrator rights. Its text comes back through a file.
fn admin(args: &[&str]) -> Result<String, String> {
    static N: AtomicU32 = AtomicU32::new(0);
    let out = join_path(&temp_dir(), &format!("rusty-settings-{}-{}-{}.txt", std::process::id(), N.fetch_add(1, Relaxed), now_filetime()));
    let mut a = args.to_vec();
    a.push(&out);
    let ok = run_elevated("system", &a);
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    if ok {
        Ok(text)
    } else {
        Err(if text.is_empty() { "Nothing was changed: this needs administrator rights.".into() } else { text })
    }
}
fn shutdown(args: &[&str]) -> Result<String, String> {
    if tool("shutdown.exe", args).0 == 0 {
        return Ok("Windows is restarting...".into());
    }
    let mut a = vec!["shutdown"];
    a.extend(args);
    admin(&a)
}

/// Something running on a thread, and how the last one ended.
#[derive(Default)]
struct Status {
    busy: String,
    msg: String,
    bad: bool,
}
#[derive(Clone, Default)]
struct Job(Arc<Mutex<Status>>);
impl Job {
    fn run(&self, hwnd: HWND, what: &str, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        {
            let mut s = lk(&self.0);
            if !s.busy.is_empty() {
                return;
            }
            *s = Status { busy: what.into(), ..Default::default() };
        }
        let me = self.clone();
        std::thread::spawn(move || {
            com_init();
            // a panic must not leave the page busy for good
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("Something went wrong.".into()));
            let bad = r.is_err();
            *lk(&me.0) = Status { busy: String::new(), msg: r.unwrap_or_else(|e| e), bad };
            invalidate(hwnd);
        });
        invalidate(hwnd);
    }
    fn idle(&self) -> bool {
        lk(&self.0).busy.is_empty()
    }
    fn draw(&self, p: &mut Pen) {
        let s = lk(&self.0);
        if !s.busy.is_empty() {
            p.para(&s.busy, p.t.accent);
        } else if !s.msg.is_empty() {
            p.para(&s.msg, if s.bad { p.t.danger } else { p.t.dim });
        }
    }
}

/// Name and amount over a bar.
fn usage_row(p: &mut Pen, name: &str, right: &str, desc: &str, part: f64, hot: Option<Hot>) {
    let h = p.s(if desc.is_empty() { 58 } else { 74 });
    let r = gfx::rcw(p.x, p.y, p.w, h);
    p.card(&r, hot.is_some() && p.hover == hot);
    let (x, end) = (r.left + p.s(16), r.right - p.s(if hot.is_some() { 44 } else { 16 }));
    let rw = gfx::measure(p.dc, p.f.ui, right) + p.s(8);
    gfx::label(p.dc, name, &gfx::rc(x, r.top + p.s(8), end - rw, r.top + p.s(30)), p.t.text, p.f.ui);
    gfx::text(p.dc, right, &gfx::rc(end - rw, r.top + p.s(8), end, r.top + p.s(30)), p.t.dim, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
    let y = r.top + p.s(38);
    gfx::round_fill(p.dc, &gfx::rc(x, y, end, y + p.s(6)), p.s(3), p.t.border);
    let w = ((end - x) as f64 * part.clamp(0.0, 1.0)) as i32;
    if w > 0 {
        gfx::round_fill(p.dc, &gfx::rcw(x, y, w.max(p.s(4)), p.s(6)), p.s(3), if part > 0.9 { p.t.danger } else { p.t.accent });
    }
    if !desc.is_empty() {
        gfx::label(p.dc, desc, &gfx::rc(x, y + p.s(10), end, r.bottom - p.s(4)), p.t.dim, p.f.small);
    }
    if let Some(hot) = hot {
        gfx::glyph(p.dc, p.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(r.right - p.s(40), r.top, p.s(32), h), p.t.dim);
        p.hots.push((r, hot));
    }
    p.y += h + p.s(3);
}
fn btn(s: &str) -> Ctl {
    Ctl::Button(s.into())
}

// ------------------------------------------------------------------ WMI
#[repr(C)]
struct Variant {
    vt: u16,
    reserved: [u16; 3],
    value: u64,
    more: u64,
}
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
type Obj = *mut c_void;

fn wmi(ns: &str) -> Option<Com> {
    const LOCATOR: GUID = guid(0x4590F811, 0x1D3A, 0x11D0, [0x89, 0x1F, 0x00, 0xAA, 0x00, 0x4B, 0x2E, 0x24]);
    const ILOCATOR: GUID = guid(0xDC12A687, 0x737F, 0x11CF, [0x88, 0x4D, 0x00, 0xAA, 0x00, 0x4B, 0x2E, 0x24]);
    unsafe {
        let mut o: Obj = std::ptr::null_mut();
        if CoCreateInstance(&LOCATOR, std::ptr::null_mut(), 1, &ILOCATOR, &mut o) < 0 || o.is_null() {
            return None;
        }
        let loc = Com(o);
        let connect: unsafe extern "system" fn(Obj, *const u16, *const u16, *const u16, *const u16, i32, *const u16, Obj, *mut Obj) -> HRESULT = loc.f(3);
        let (name, none) = (Bstr::new(ns), std::ptr::null::<u16>());
        let mut o: Obj = std::ptr::null_mut();
        if connect(loc.0, name.0, none, none, none, 0, none, std::ptr::null_mut(), &mut o) < 0 || o.is_null() {
            return None;
        }
        let s = Com(o);
        // NTLM, call level, impersonate
        CoSetProxyBlanket(s.0, 10, 0, std::ptr::null(), 3, 3, std::ptr::null_mut(), 0);
        Some(s)
    }
}
/// The properties of every object a query finds, as text; None when WMI doesn't answer.
fn wmi_query(svc: &Com, wql: &str, props: &[&str]) -> Option<Vec<Vec<String>>> {
    unsafe {
        let exec: unsafe extern "system" fn(Obj, *const u16, *const u16, i32, Obj, *mut Obj) -> HRESULT = svc.f(20);
        let (lang, q) = (Bstr::new("WQL"), Bstr::new(wql));
        let mut o: Obj = std::ptr::null_mut();
        // forward only, return immediately
        if exec(svc.0, lang.0, q.0, 0x30, std::ptr::null_mut(), &mut o) < 0 || o.is_null() {
            return None;
        }
        let en = Com(o);
        let next: unsafe extern "system" fn(Obj, i32, u32, *mut Obj, *mut u32) -> HRESULT = en.f(4);
        let mut rows = vec![];
        loop {
            let (mut o, mut n): (Obj, u32) = (std::ptr::null_mut(), 0);
            let hr = next(en.0, 30_000, 1, &mut o, &mut n);
            if hr < 0 {
                return None;
            }
            if hr != 0 || n == 0 || o.is_null() {
                break;
            }
            let item = Com(o);
            let get: unsafe extern "system" fn(Obj, *const u16, i32, *mut Variant, *mut i32, *mut i32) -> HRESULT = item.f(4);
            rows.push(
                props
                    .iter()
                    .map(|name| {
                        let mut v = Variant { vt: 0, reserved: [0; 3], value: 0, more: 0 };
                        if get(item.0, wz(name).as_ptr(), 0, &mut v, std::ptr::null_mut(), std::ptr::null_mut()) < 0 {
                            return String::new();
                        }
                        let s = match v.vt {
                            8 if v.value != 0 => from_ptr(v.value as *const u16),
                            2 | 18 => (v.value as u16).to_string(),
                            3 | 19 => (v.value as u32).to_string(),
                            11 => (v.value as u16 != 0).to_string(),
                            16 | 17 => (v.value as u8).to_string(),
                            _ => String::new(),
                        };
                        VariantClear(&mut v as *mut _ as *mut std::ffi::c_void);
                        s
                    })
                    .collect(),
            );
        }
        Some(rows)
    }
}
/// Call a method without arguments of the object at `path`.
fn wmi_call(svc: &Com, path: &str, method: &str) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(Obj, *const u16, *const u16, i32, Obj, Obj, *mut Obj, *mut Obj) -> HRESULT = svc.f(24);
        let (path, method) = (Bstr::new(path), Bstr::new(method));
        f(svc.0, path.0, method.0, 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
    }
}
fn num(s: &str) -> u64 {
    s.parse().unwrap_or(0)
}
fn health(s: &str) -> &'static str {
    match s {
        "0" => "Healthy",
        "1" => "Warning",
        "2" => "Unhealthy",
        _ => "Health unknown",
    }
}

// ------------------------------------------------------------------ drives and folders
struct Drive {
    letter: char,
    label: String,
    fs: String,
    total: u64,
    free: u64,
    removable: bool,
}
impl Drive {
    fn name(&self) -> String {
        let n = if !self.label.is_empty() { &self.label } else if self.removable { "Removable disk" } else { "Local Disk" };
        format!("{n} ({}:)", self.letter)
    }
}
fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let mut v = vec![];
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i) as char;
        let root = wz(&format!("{letter}:\\"));
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
            continue;
        }
        let (mut name, mut fs) = ([0u16; 261], [0u16; 64]);
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        unsafe {
            if GetVolumeInformationW(root.as_ptr(), name.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 64) == 0 {
                continue; // no card in the reader, or locked by BitLocker
            }
            GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free);
        }
        v.push(Drive { letter, label: from_wz(&name), fs: from_wz(&fs), total, free, removable: kind == DRIVE_REMOVABLE });
    }
    v
}
fn drive_row(p: &mut Pen, d: &Drive) {
    let used = d.total.saturating_sub(d.free);
    let part = if d.total > 0 { used as f64 / d.total as f64 } else { 0.0 };
    usage_row(p, &d.name(), &format!("{} free of {}", fmt_size(d.free), fmt_size(d.total)), &format!("{} used  \u{2022}  {}", fmt_size(used), d.fs), part, Some(Hot::Act(Action::Folder(format!("{}:\\", d.letter)))));
}
/// Files under a folder: `f` gets each one's path and data. Links aren't followed, `skip` (lower case) is left out.
fn walk(root: &Path, skip: &HashSet<String>, stop: &AtomicBool, f: &mut dyn FnMut(PathBuf, &std::fs::Metadata)) {
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if stop.load(Relaxed) {
                return;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.file_type().is_symlink() {
                continue;
            }
            let path = e.path();
            if m.is_dir() {
                if skip.is_empty() || !skip.contains(&path.to_string_lossy().to_lowercase()) {
                    todo.push(path);
                }
            } else {
                f(path, &m);
            }
        }
    }
}
/// What a file takes here: online-only files take nothing.
fn on_disk(m: &std::fs::Metadata) -> u64 {
    if crate::cloudfiles::online_only(m.file_attributes()) { 0 } else { m.len() }
}
fn folder_size(root: &str, skip: &HashSet<String>, stop: &AtomicBool) -> u64 {
    let mut n = 0;
    walk(Path::new(root), skip, stop, &mut |_, m| n += on_disk(m));
    n
}

// ------------------------------------------------------------------ Storage
const SENSE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\StorageSense\\Parameters\\StoragePolicy";
const SENSE_POLICY: &str = "SOFTWARE\\Policies\\Microsoft\\Windows\\StorageSense";

struct Cat {
    name: &'static str,
    desc: &'static str,
    size: Option<u64>,
    hot: Option<Hot>,
}
struct Overview {
    drive: Load<Option<Drive>>,
    cats: Arc<Mutex<Vec<Cat>>>,
    stop: Arc<AtomicBool>,
    on: bool,
    policy: Option<u32>,
}
impl Drop for Overview {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
impl Overview {
    fn new(hwnd: HWND) -> Overview {
        let (cats, stop) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicBool::new(false)));
        let (c, s) = (cats.clone(), stop.clone());
        std::thread::spawn(move || {
            com_init();
            measure_drive(&c, &s, hwnd);
        });
        Overview {
            drive: Load::new(hwnd, || {
                let c = sysdrive().chars().next();
                drives().into_iter().find(|d| Some(d.letter) == c)
            }),
            cats,
            stop,
            on: reg_get_dword(HKEY_CURRENT_USER, SENSE, "01") == Some(1),
            policy: reg_get_dword(HKEY_LOCAL_MACHINE, SENSE_POLICY, "AllowStorageSenseGlobal"),
        }
    }
}
/// Fill the categories one by one; the page shows each as it arrives.
fn measure_drive(out: &Mutex<Vec<Cat>>, stop: &AtomicBool, hwnd: HWND) {
    let env = |v: &str| std::env::var(v).unwrap_or_default();
    let (win, sd, local) = (windir(), sysdrive(), env("LOCALAPPDATA"));
    let user = known_folder(&folders::PROFILE).unwrap_or_default();
    let temp = temp_dir();
    let folder = |p: &str| Some(Hot::Act(Action::Folder(p.to_string())));
    let mut plan: Vec<(Cat, Vec<String>)> = vec![];
    let mut add = |name, desc, hot, roots: Vec<String>| plan.push((Cat { name, desc, size: None, hot }, roots));
    add("Installed apps", "Program files and the data of Store apps", Some(go("InstalledApps")), vec![format!("{sd}\\Program Files"), format!("{sd}\\Program Files (x86)"), format!("{local}\\Programs"), format!("{local}\\Packages")]);
    add("Temporary files", "", Some(go("StorageSenseStorageRecommendationsAdvanced2")), vec![temp.clone(), format!("{win}\\Temp")]);
    for (name, id) in [("Documents", &folders::DOCUMENTS), ("Desktop", &folders::DESKTOP), ("Downloads", &folders::DOWNLOADS), ("Pictures", &folders::PICTURES), ("Videos", &folders::VIDEOS), ("Music", &folders::MUSIC)] {
        if let Some(f) = known_folder(id) {
            add(name, "", folder(&f), vec![f]);
        }
    }
    let one = env("OneDrive");
    if !one.is_empty() && is_dir(&one) {
        add("OneDrive", "Files kept on this device", folder(&one), vec![one]);
    }
    add("Your other files", "App data and other folders of your profile", folder(&user), vec![user.clone()]);
    add("System", "Windows, virtual memory and hibernation", None, vec![win.clone()]);
    // only this drive, and each folder once
    let on_drive = |r: &str| r.len() > 3 && r.to_lowercase().starts_with(&sd.to_lowercase());
    plan.retain_mut(|(_, roots)| {
        roots.retain(|r| on_drive(r));
        !roots.is_empty()
    });
    let mut skip: HashSet<String> = plan.iter().flat_map(|x| x.1.iter().map(|r| r.to_lowercase())).collect();
    // most of it is hard links to the files of System32
    skip.insert(format!("{win}\\winsxs").to_lowercase());
    let roots: Vec<Vec<String>> = plan.iter().map(|x| x.1.clone()).collect();
    *lk(out) = plan.into_iter().map(|x| x.0).collect();
    invalidate(hwnd);
    let mut sum = 0;
    for (i, roots) in roots.iter().enumerate() {
        let mut n: u64 = roots.iter().map(|r| folder_size(r, &skip, stop)).sum();
        if stop.load(Relaxed) {
            return;
        }
        let mut g = lk(out);
        match g[i].name {
            "Temporary files" => n += crate::vfs::recycle_count().1.max(0) as u64,
            "System" => n += ["pagefile.sys", "hiberfil.sys", "swapfile.sys"].iter().filter_map(|f| std::fs::metadata(format!("{sd}\\{f}")).ok()).map(|m| m.len()).sum::<u64>(),
            _ => {}
        }
        sum += n;
        g[i].size = Some(n);
        drop(g);
        invalidate(hwnd);
    }
    let used = drives().iter().find(|d| sd.starts_with(d.letter)).map_or(0, |d| d.total.saturating_sub(d.free));
    let mut g = lk(out);
    g.push(Cat { name: "Other", desc: "Other users' files, restore points, Windows' component store and folders only administrators can read", size: Some(used.saturating_sub(sum)), hot: None });
    g.sort_by_key(|c| (c.name == "Other", std::cmp::Reverse(c.size)));
    drop(g);
    invalidate(hwnd);
}
const O_SENSE: u32 = 1;
impl Native for Overview {
    fn draw(&self, p: &mut Pen) {
        let g = self.drive.get();
        let Some(d) = &*g else { return p.para("Loading...", p.t.dim) };
        if let Some(d) = d {
            drive_row(p, d);
            let total = d.total.max(1) as f64;
            p.section("What is using the space");
            for c in lk(&self.cats).iter() {
                let (right, part) = c.size.map_or(("Measuring...".into(), 0.0), |n| (fmt_size(n), n as f64 / total));
                usage_row(p, c.name, &right, c.desc, part.min(0.9), c.hot.clone());
            }
        }
        p.section("Storage management");
        match self.policy {
            Some(v) => p.set_row("Storage Sense", "Set by your organization", 0, Ctl::Text(if v != 0 { "On" } else { "Off" }.into()), false, &|_| Hot::Refresh, None),
            None => p.native_row("Storage Sense", "Automatically free up space, delete temporary files, and manage locally available cloud content", 0, Ctl::Switch(self.on), true, O_SENSE),
        }
        p.nav_row("Storage Sense settings", "What it cleans up, and when", 0, go("StorageSenseSmartPoliciesAdvanced"));
        p.nav_row("Cleanup recommendations", "Free up space by removing files you may not need", 0, go("StorageSenseStorageRecommendationsAdvanced2"));
        p.section("Advanced storage settings");
        p.nav_row("Storage used on other drives", "", 0, go("StorageSenseStorageVolumeList"));
        p.nav_row("Where new content is saved", "", 0, go("StorageSenseSaveLocationsAdvanced"));
        p.nav_row("Storage Spaces", "Keep your files on several drives, to protect them from a drive failure", 0, go("StorageSpaces2"));
        p.nav_row("Disks & volumes", "Health and volumes of your disks", 0, go("DisksAndVolumes2"));
        p.nav_row("Backup options", "", 0, go("OneBackup"));
        p.nav_row("Drive optimization", "Defragment hard disks and trim solid state drives", 0, Hot::Act(Action::Run("dfrgui.exe".into())));
    }
    fn act(&mut self, id: u32, _hwnd: HWND, _x: i32, _y: i32) {
        if id == O_SENSE {
            self.on = !self.on;
            sense_switch(self.on);
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
fn sense_switch(on: bool) {
    // what Windows starts with, for a policy that was never set
    if on {
        for (name, v) in [("04", 1), ("2048", 0), ("08", 1), ("256", 30), ("32", 0), ("512", 0)] {
            if reg_get_dword(HKEY_CURRENT_USER, SENSE, name).is_none() {
                set_dword(HKEY_CURRENT_USER, SENSE, name, v);
            }
        }
    }
    set_dword(HKEY_CURRENT_USER, SENSE, "01", on as u32);
}

struct Volumes(Load<Vec<Drive>>);
impl Native for Volumes {
    fn draw(&self, p: &mut Pen) {
        match &*self.0.get() {
            None => p.para("Loading...", p.t.dim),
            Some(v) => v.iter().for_each(|d| drive_row(p, d)),
        }
        p.gap(8);
        p.nav_row("Disks & volumes", "", 0, go("DisksAndVolumes2"));
    }
    fn act(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ Storage Sense
const FREQ: [(u32, &str); 4] = [(0, "During low free disk space"), (1, "Every day"), (7, "Every week"), (30, "Every month")];
const DAYS: [(u32, &str); 5] = [(0, "Never"), (1, "1 day"), (14, "14 days"), (30, "30 days"), (60, "60 days")];
const S_ON: u32 = 1;
const S_TEMP: u32 = 2;
const S_FREQ: u32 = 3;
const S_BIN: u32 = 4;
const S_DOWN: u32 = 5;
const S_NOW: u32 = 6;
const S_CLOUD: u32 = 100;

struct Sense {
    /// Cloud folders: registry key, name.
    clouds: Vec<(String, String)>,
    managed: bool,
    job: Job,
}
impl Sense {
    fn new(_hwnd: HWND) -> Sense {
        let me = format!("!{}!", crate::vfs::user_sid());
        let k = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\SyncRootManager", 0);
        let clouds = k.iter().flat_map(|k| k.subkeys().into_iter().filter(|(n, _)| n.contains(&me)).map(|(n, _)| {
            let title = k.sub(&n).map(|s| s.string("DisplayNameResource")).filter(|t| !t.is_empty() && !t.starts_with('@')).unwrap_or_else(|| n.split('!').next().unwrap_or("").to_string());
            (format!("{SENSE}\\{n}"), title)
        }).collect::<Vec<_>>()).collect();
        Sense { clouds, managed: reg_get_dword(HKEY_LOCAL_MACHINE, SENSE_POLICY, "AllowStorageSenseGlobal").is_some(), job: Job::default() }
    }
}
fn days_text(key: &str, on: &str, days: &str) -> String {
    let d = if reg_get_dword(HKEY_CURRENT_USER, key, on) == Some(1) { reg_get_dword(HKEY_CURRENT_USER, key, days).unwrap_or(0) } else { 0 };
    DAYS.iter().find(|x| x.0 == d).map_or(format!("{d} days"), |x| x.1.into())
}
/// Pick a number of days and store it; `warn` is asked before anything but Never.
fn pick_days(hwnd: HWND, x: i32, y: i32, key: &str, on: &str, days: &str, warn: &str) -> bool {
    let cur = days_text(key, on, days);
    let names: Vec<String> = DAYS.iter().map(|d| d.1.to_string()).collect();
    let Some(i) = choose(hwnd, x, y, &names, names.iter().position(|n| *n == cur)) else { return false };
    if i > 0 && !warn.is_empty() && !confirm(hwnd, "Storage Sense", warn) {
        return false;
    }
    set_dword(HKEY_CURRENT_USER, key, days, DAYS[i].0) && set_dword(HKEY_CURRENT_USER, key, on, (i > 0) as u32)
}
impl Native for Sense {
    fn draw(&self, p: &mut Pen) {
        let get = |v: &str| reg_get_dword(HKEY_CURRENT_USER, SENSE, v);
        if self.managed {
            p.para("Some of these settings are managed by your organization.", p.t.danger);
        }
        p.section("Cleanup of temporary files");
        p.native_row("Keep Windows running smoothly by automatically cleaning up temporary system and app files", "", 0, Ctl::Switch(get("04") != Some(0)), true, S_TEMP);
        p.section("Automatic user content cleanup");
        p.native_row("Storage Sense", "Runs when disk space is low or at the interval you choose. It cleans up only the system drive.", 0, Ctl::Switch(get("01") == Some(1)), !self.managed, S_ON);
        let f = get("2048").unwrap_or(0);
        p.native_row("Run Storage Sense", "", 0, Ctl::Combo(FREQ.iter().find(|x| x.0 == f).map_or(format!("Every {f} days"), |x| x.1.into())), true, S_FREQ);
        p.native_row("Delete files in my recycle bin if they have been there for over", "", 0, Ctl::Combo(days_text(SENSE, "08", "256")), true, S_BIN);
        p.native_row("Delete files in my Downloads folder if they haven't been opened for more than", "", 0, Ctl::Combo(days_text(SENSE, "32", "512")), true, S_DOWN);
        if !self.clouds.is_empty() {
            p.section("Locally available cloud content");
            p.para("Cloud-backed content you haven't used becomes online-only: it leaves this device and is downloaded again when you open it. Files marked \"Always keep on this device\" stay.", p.t.dim);
            for (i, (key, name)) in self.clouds.iter().enumerate() {
                p.native_row(name, "Content becomes online-only if not opened for more than", 0, Ctl::Combo(days_text(key, "02", "128")), true, S_CLOUD + i as u32);
            }
        }
        p.section("Free up space now");
        p.native_row("Clean up temporary files now", "Removes your temporary files that are older than a day", 0, btn("Clean now"), self.job.idle(), S_NOW);
        self.job.draw(p);
        p.nav_row("Cleanup recommendations", "", 0, go("StorageSenseStorageRecommendationsAdvanced2"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let get = |v: &str| reg_get_dword(HKEY_CURRENT_USER, SENSE, v);
        match id {
            S_ON => sense_switch(get("01") != Some(1)),
            S_TEMP => {
                set_dword(HKEY_CURRENT_USER, SENSE, "04", (get("04") == Some(0)) as u32);
            }
            S_FREQ => {
                let names: Vec<String> = FREQ.iter().map(|f| f.1.to_string()).collect();
                let cur = get("2048").unwrap_or(0);
                if let Some(i) = choose(hwnd, x, y, &names, FREQ.iter().position(|f| f.0 == cur)) {
                    set_dword(HKEY_CURRENT_USER, SENSE, "2048", FREQ[i].0);
                }
            }
            S_BIN => {
                pick_days(hwnd, x, y, SENSE, "08", "256", "");
            }
            S_DOWN => {
                pick_days(hwnd, x, y, SENSE, "32", "512", "Storage Sense will delete files from your Downloads folder by itself when you haven't opened them for this long. They can't be restored.\n\nTurn this on?");
            }
            S_NOW => {
                if confirm(hwnd, "Storage Sense", "Delete your temporary files that are older than a day?") {
                    self.job.run(hwnd, "Cleaning up...", || Ok(format!("{} of temporary files removed.", fmt_size(clean_user_temp()))));
                }
            }
            _ => {
                if let Some((key, _)) = self.clouds.get(id.wrapping_sub(S_CLOUD) as usize) {
                    if pick_days(hwnd, x, y, key, "02", "128", "") {
                        set_dword(HKEY_CURRENT_USER, SENSE, "CloudfilePolicyConsent", 1);
                    }
                }
            }
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ where new content is saved
const SAVE: [(&str, &str, &GUID); 4] = [("New documents will save to", "Documents", &folders::DOCUMENTS), ("New music will save to", "Music", &folders::MUSIC), ("New photos and videos will save to", "Pictures", &folders::PICTURES), ("New movies and TV shows will save to", "Videos", &folders::VIDEOS)];
const V_APPS: u32 = 10;

struct SaveData {
    drives: Vec<Drive>,
    folders: Vec<String>,
    /// Drive of new apps ("C:"), when Windows says it.
    apps: Option<String>,
}
struct SaveTo {
    data: Arc<Load<SaveData>>,
    job: Job,
}
fn save_data() -> SaveData {
    SaveData { drives: drives(), folders: SAVE.iter().map(|s| known_folder(s.2).unwrap_or_default()).collect(), apps: mta(default_app_drive).flatten() }
}
impl SaveTo {
    fn new(hwnd: HWND) -> SaveTo {
        SaveTo { data: Arc::new(Load::new(hwnd, save_data)), job: Job::default() }
    }
}
/// The folder of a kind of content on a drive, as Windows makes it.
fn save_path(drive: char, name: &str) -> Option<String> {
    let user = known_folder(&folders::PROFILE)?;
    if sysdrive().starts_with(drive) {
        return Some(join_path(&user, name));
    }
    Some(format!("{drive}:\\{}\\{name}", file_name(&user)))
}
fn save_to(id: &GUID, path: &str) -> Result<String, String> {
    // a new folder in the root of a drive would be open to every user of the PC
    if let Some(top) = parent_path(path).filter(|t| !path_exists(t)) {
        std::fs::create_dir_all(&top).map_err(|e| e.to_string())?;
        let me = format!("*{}:(OI)(CI)F", crate::vfs::user_sid());
        let (code, text) = tool("icacls.exe", &[&top, "/inheritance:r", "/grant:r", &me, "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"]);
        if code != 0 {
            crate::util::log(&format!("icacls {top}: {text}"));
        }
    }
    std::fs::create_dir_all(path).map_err(|e| format!("Couldn't make the folder {path}: {e}"))?;
    let hr = unsafe { SHSetKnownFolderPath(id, 0, 0, wz(path).as_ptr()) };
    if hr < 0 {
        return Err(format!("Windows didn't accept the folder ({hr:#010x})."));
    }
    announce("Environment");
    Ok(format!("New files will be saved to {path}. Your existing files stayed where they were."))
}
impl Native for SaveTo {
    fn draw(&self, p: &mut Pen) {
        p.para("Change where your apps, documents, music, pictures, and videos are saved by default. Existing files aren't moved.", p.t.dim);
        self.job.draw(p);
        let g = self.data.get();
        let Some(d) = &*g else { return p.para("Loading...", p.t.dim) };
        let idle = self.job.idle();
        let name = |path: &str| d.drives.iter().find(|x| path.to_uppercase().starts_with(&format!("{}:", x.letter))).map_or("Choose".to_string(), |x| x.name());
        p.native_row("New apps will save to", "For apps from the Microsoft Store", 0, Ctl::Combo(d.apps.as_deref().map_or("Choose".into(), name)), idle, V_APPS);
        for (i, s) in SAVE.iter().enumerate() {
            p.native_row(s.0, &d.folders[i], 0, Ctl::Combo(name(&d.folders[i])), idle, i as u32);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let (letters, names, cur) = {
            let g = self.data.get();
            let Some(d) = &*g else { return };
            let ok: Vec<&Drive> = d.drives.iter().filter(|d| d.fs.eq_ignore_ascii_case("NTFS") || id != V_APPS && d.fs.eq_ignore_ascii_case("ReFS")).collect();
            let now = if id == V_APPS { d.apps.clone().unwrap_or_default() } else { d.folders.get(id as usize).cloned().unwrap_or_default() };
            (ok.iter().map(|d| d.letter).collect::<Vec<_>>(), ok.iter().map(|d| d.name()).collect::<Vec<_>>(), now)
        };
        let Some(i) = choose(hwnd, x, y, &names, letters.iter().position(|l| cur.to_uppercase().starts_with(*l))) else { return };
        let (letter, data) = (letters[i], self.data.clone());
        if id == V_APPS {
            return self.job.run(hwnd, "Changing where new apps are saved...", move || {
                let r = admin(&["appdrive", &format!("{letter}:")]);
                data.again(hwnd, save_data);
                r
            });
        }
        let Some(s) = SAVE.get(id as usize) else { return };
        let Some(path) = save_path(letter, s.1) else { return };
        if same_path(&path, &cur) {
            return;
        }
        let mut text = format!("Use this folder as your {} folder?\n\n{path}\n\nThe files in {cur} stay there; move them yourself if you want them in the new folder.", s.1);
        if std::env::var("OneDrive").is_ok_and(|o| !o.is_empty() && cur.to_lowercase().starts_with(&o.to_lowercase())) {
            text.push_str("\n\nThis folder is backed up by OneDrive now. Files saved to the new one won't be.");
        }
        if confirm(hwnd, "Where new content is saved", &text) {
            self.job.run(hwnd, "Changing the folder...", move || {
                let r = save_to(s.2, &path);
                data.again(hwnd, save_data);
                r
            });
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

/// Run WinRT calls on a thread of the multithreaded apartment, where waiting is fine.
fn mta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        f()
    })
    .join()
    .ok()
}
fn package_manager(iface: &GUID) -> Option<Com> {
    let name = HStr::new("Windows.Management.Deployment.PackageManager");
    let mut p: Obj = std::ptr::null_mut();
    if unsafe { RoActivateInstance(name.0, &mut p) } < 0 || p.is_null() {
        return None;
    }
    unsafe { Com(p).query(iface) }
}
const PACKAGES: GUID = iid("9a7d4b65-5e8f-4fc7-a2e5-7f6925cb8b53");
const PACKAGES3: GUID = iid("daad9948-36f1-41a7-9188-bc263e0dcb72");
/// IPackageVolume: 8 MountPoint, 10 PackageStorePath
fn volume_drive(v: &Com) -> String {
    [8, 10].iter().map(|&s| get_string(v, s)).find(|s| s.as_bytes().get(1) == Some(&b':')).map_or(String::new(), |s| s[..2].to_uppercase())
}
fn default_app_drive() -> Option<String> {
    let v = get_obj(&package_manager(&PACKAGES3)?, 12)?;
    Some(volume_drive(&v)).filter(|s| !s.is_empty())
}
fn set_app_drive(drive: &str) -> Result<String, String> {
    let fail = || "Windows didn't allow apps on this drive.".to_string();
    let pm = package_manager(&PACKAGES3).ok_or_else(fail)?;
    let mut found = None;
    if let Some(it) = get_obj(&pm, 11).and_then(|v| get_obj(&v, 6)) {
        // IIterator: 6 Current, 7 HasCurrent, 8 MoveNext
        let mut more = get_bool(&it, 7).unwrap_or(false);
        while more && found.is_none() {
            found = get_obj(&it, 6).filter(|v| volume_drive(v) == drive);
            more = get_bool(&it, 8).unwrap_or(false);
        }
    }
    if found.is_none() {
        let path = HStr::new(&format!("{drive}\\WindowsApps"));
        let mut op: Obj = std::ptr::null_mut();
        let add: unsafe extern "system" fn(Obj, HSTRING, *mut Obj) -> HRESULT = unsafe { pm.f(6) };
        if unsafe { add(pm.0, path.0, &mut op) } >= 0 && !op.is_null() {
            found = crate::quick::winrt::await_obj(Some(Com(op)), 60_000);
        }
    }
    let v = found.ok_or_else(fail)?;
    let set: unsafe extern "system" fn(Obj, Obj) -> HRESULT = unsafe { pm.f(15) };
    if unsafe { set(pm.0, v.0) } < 0 {
        return Err(fail());
    }
    Ok(format!("New apps will be installed on drive {drive}"))
}

// ------------------------------------------------------------------ clean-up
const DAY: Duration = Duration::from_secs(86_400);

struct Junk {
    key: &'static str,
    name: &'static str,
    desc: &'static str,
    admin: bool,
    size: Option<u64>,
    on: bool,
}
fn program_data() -> String {
    const ID: GUID = guid(0x62AB5D82, 0xFDC1, 0x4DC3, [0xA9, 0xDD, 0x07, 0x0D, 0x1D, 0x49, 0x5D, 0x97]);
    known_folder(&ID).unwrap_or_else(|| format!("{}\\ProgramData", sysdrive()))
}
fn local_data() -> String {
    known_folder(&guid(0xF1B32785, 0x6FBA, 0x4FCF, [0x9D, 0x55, 0x7B, 0x8E, 0x7F, 0x15, 0x70, 0x91])).unwrap_or_default()
}
/// The user's temporary files. TEMP can be set to anything: only a folder with that name is cleaned.
fn user_temp() -> Option<String> {
    let own = format!("{}\\Temp", local_data());
    let t = temp_dir();
    let named = matches!(file_name(&t).to_lowercase().as_str(), "temp" | "tmp") && parent_path(&t).is_some_and(|p| p.len() > 3);
    [t].into_iter().filter(|_| named).chain([own]).find(|d| d.len() > 8 && is_dir(d))
}
/// The folders a kind of junk is in, and how old a file in them must be.
fn junk_dirs(key: &str) -> (Vec<String>, Duration) {
    let (win, local) = (windir(), local_data());
    let has = |v: Vec<String>| v.into_iter().filter(|d| d.len() > 8 && is_dir(d)).collect::<Vec<_>>();
    let wer = |root: &str| vec![format!("{root}\\Microsoft\\Windows\\WER\\ReportArchive"), format!("{root}\\Microsoft\\Windows\\WER\\ReportQueue")];
    match key {
        "temp" => (user_temp().into_iter().collect(), DAY),
        "shader" if !local.is_empty() => (has(vec![format!("{local}\\D3DSCache")]), Duration::ZERO),
        "inet" if !local.is_empty() => (has(vec![format!("{local}\\Microsoft\\Windows\\INetCache")]), Duration::ZERO),
        "wer" if !local.is_empty() => (has(wer(&local)), Duration::ZERO),
        "wintemp" => (has(vec![format!("{win}\\Temp")]), DAY),
        "winwer" => (has(wer(&program_data())), Duration::ZERO),
        "update" => (has(vec![format!("{win}\\SoftwareDistribution\\Download")]), Duration::ZERO),
        "dumps" => (has(vec![format!("{win}\\Minidump")]), Duration::ZERO),
        _ => (vec![], Duration::ZERO),
    }
}
fn is_old(m: &std::fs::Metadata, age: Duration) -> bool {
    age.is_zero() || m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|d| d > age)
}
/// What is inside a folder that nothing touched for `age`: path, size. A subfolder counts as one.
fn old_entries(dir: &str, age: Duration) -> Vec<(PathBuf, u64, bool)> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return v };
    let never = AtomicBool::new(false);
    for e in rd.flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_dir() {
            let (mut n, mut old) = (0, is_old(&m, age));
            walk(&e.path(), &HashSet::new(), &never, &mut |_, m| {
                n += m.len();
                old &= is_old(m, age);
            });
            if old {
                v.push((e.path(), n, true));
            }
        } else if is_old(&m, age) {
            v.push((e.path(), m.len(), false));
        }
    }
    v
}
/// Delete them (std's functions never follow a link out of the folder); files in use stay.
fn clean_dir(dir: &str, age: Duration) -> u64 {
    let mut n = 0;
    for (path, size, folder) in old_entries(dir, age) {
        let ok = if folder { std::fs::remove_dir_all(&path).is_ok() } else { std::fs::remove_file(&path).is_ok() };
        if ok {
            n += size;
        }
    }
    n
}
fn clean_user_temp() -> u64 {
    user_temp().map_or(0, |d| clean_dir(&d, DAY))
}
fn thumb_files() -> Vec<(PathBuf, u64)> {
    let Ok(rd) = std::fs::read_dir(format!("{}\\Microsoft\\Windows\\Explorer", local_data())) else { return vec![] };
    rd.flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("thumbcache_") && n.ends_with(".db")
        })
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.len())))
        .collect()
}
fn dump_file() -> Option<(String, u64)> {
    let f = format!("{}\\MEMORY.DMP", windir());
    std::fs::metadata(&f).ok().map(|m| (f, m.len()))
}
fn clean(key: &str) -> u64 {
    match key {
        "bin" => {
            let n = crate::vfs::recycle_count().1.max(0) as u64;
            crate::vfs::recycle_empty(0);
            n
        }
        "thumbs" => thumb_files().into_iter().filter(|f| std::fs::remove_file(&f.0).is_ok()).map(|f| f.1).sum(),
        "inet" => {
            // the cache has an index: let Windows empty it (8 = temporary internet files)
            let before: u64 = junk_size("inet").unwrap_or(0);
            tool("rundll32.exe", &["InetCpl.cpl,ClearMyTracksByProcess", "8"]);
            before.saturating_sub(junk_size("inet").unwrap_or(0))
        }
        "update" => {
            tool("net.exe", &["stop", "wuauserv", "/y"]);
            tool("net.exe", &["stop", "bits", "/y"]);
            let (dirs, age) = junk_dirs(key);
            let n = dirs.iter().map(|d| clean_dir(d, age)).sum();
            tool("net.exe", &["start", "bits"]);
            tool("net.exe", &["start", "wuauserv"]);
            n
        }
        _ => {
            let (dirs, age) = junk_dirs(key);
            let mut n: u64 = dirs.iter().map(|d| clean_dir(d, age)).sum();
            if key == "dumps" {
                n += dump_file().filter(|f| std::fs::remove_file(&f.0).is_ok()).map_or(0, |f| f.1);
            }
            n
        }
    }
}
/// None when only an administrator can tell.
fn junk_size(key: &str) -> Option<u64> {
    match key {
        "bin" => Some(crate::vfs::recycle_count().1.max(0) as u64),
        "thumbs" => Some(thumb_files().iter().map(|f| f.1).sum()),
        _ => {
            let (dirs, age) = junk_dirs(key);
            if dirs.iter().any(|d| std::fs::read_dir(d).is_err()) {
                return None;
            }
            let n: u64 = dirs.iter().map(|d| old_entries(d, age).iter().map(|e| e.1).sum::<u64>()).sum();
            Some(n + if key == "dumps" { dump_file().map_or(0, |f| f.1) } else { 0 })
        }
    }
}
const ADMIN_JUNK: [&str; 4] = ["wintemp", "winwer", "update", "dumps"];
fn junk() -> Vec<Junk> {
    let mut v: Vec<Junk> = [
        ("temp", "Temporary files", "Files apps left in your temporary folder, older than a day", true),
        ("inet", "Temporary Internet files", "Copies of web content kept by Windows and older apps", true),
        ("shader", "DirectX shader cache", "Made again when games and apps need it", true),
        ("thumbs", "Thumbnails", "Made again when you open a folder", true),
        ("wer", "Windows error reports", "Reports of your apps' crashes", true),
        ("bin", "Recycle Bin", "Deletes everything in the Recycle Bin for good", false),
        ("wintemp", "Windows temporary files", "Files in Windows' own temporary folder, older than a day", false),
        ("winwer", "System error reports", "Crash reports of Windows and services", false),
        ("update", "Downloaded update files", "Windows Update downloads again what it still needs", false),
        ("dumps", "Memory dumps", "Files that help find the cause of a blue screen", false),
    ]
    .into_iter()
    .map(|(key, name, desc, on)| Junk { key, name, desc, admin: ADMIN_JUNK.contains(&key), size: junk_size(key), on })
    .collect();
    v.retain(|j| j.size != Some(0));
    v
}
const BIG: u64 = 256 << 20;
/// The largest files in the user's folders.
fn big_files(stop: &AtomicBool) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = vec![];
    for id in [&folders::DOWNLOADS, &folders::DOCUMENTS, &folders::DESKTOP, &folders::VIDEOS, &folders::PICTURES, &folders::MUSIC] {
        if let Some(d) = known_folder(id).filter(|d| d.len() > 3) {
            walk(Path::new(&d), &HashSet::new(), stop, &mut |p, m| {
                if on_disk(m) >= BIG {
                    v.push((p.to_string_lossy().into_owned(), m.len()));
                }
            });
        }
    }
    v.sort_by_key(|x| (std::cmp::Reverse(x.1), x.0.clone()));
    v.dedup();
    v.truncate(20);
    v
}
const C_CLEAN: u32 = 1;
const C_STORE: u32 = 2;
const C_DISK: u32 = 3;
const C_ITEM: u32 = 100;
const C_FILE: u32 = 200;

struct Cleanup {
    items: Arc<Load<Vec<Junk>>>,
    big: Load<Vec<(String, u64)>>,
    stop: Arc<AtomicBool>,
    job: Job,
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
impl Cleanup {
    fn new(hwnd: HWND) -> Cleanup {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        Cleanup { items: Arc::new(Load::new(hwnd, junk)), big: Load::new(hwnd, move || big_files(&s)), stop, job: Job::default() }
    }
}
impl Native for Cleanup {
    fn draw(&self, p: &mut Pen) {
        let idle = self.job.idle();
        self.job.draw(p);
        p.section("Temporary files");
        match &*self.items.get() {
            None => p.para("Looking for files you may not need...", p.t.dim),
            Some(v) if v.is_empty() => p.para("Nothing to clean up.", p.t.dim),
            Some(v) => {
                for (i, j) in v.iter().enumerate() {
                    let size = j.size.map_or("The size is known after cleaning (administrator rights)".to_string(), fmt_size);
                    p.native_row(j.name, &format!("{size}  \u{2022}  {}", j.desc), 0, Ctl::Switch(j.on), idle, C_ITEM + i as u32);
                }
                let n: u64 = v.iter().filter(|j| j.on).filter_map(|j| j.size).sum();
                p.native_row(&format!("Selected: {}", fmt_size(n)), "", 0, btn("Remove files"), idle && v.iter().any(|j| j.on), C_CLEAN);
            }
        }
        p.section("Windows files");
        p.native_row("Windows Update clean-up", "Removes replaced versions of Windows' components. It can take several minutes.", 0, btn("Clean up"), idle, C_STORE);
        p.native_row("Disk Cleanup", "Also removes previous Windows installations and Delivery Optimization files", 0, btn("Open"), idle, C_DISK);
        p.section("Large files");
        match &*self.big.get() {
            None => p.para("Looking for large files...", p.t.dim),
            Some(v) if v.is_empty() => p.para("No files over 256 MB in your folders.", p.t.dim),
            Some(v) => {
                for (i, (path, size)) in v.iter().enumerate() {
                    p.native_row(file_name(path), &format!("{}  \u{2022}  {}", fmt_size(*size), parent_path(path).unwrap_or_default()), 0, btn("Options"), idle, C_FILE + i as u32);
                }
            }
        }
        p.section("Unused apps");
        p.nav_row("Installed apps", "Uninstall apps you don't use", 0, go("InstalledApps"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            C_CLEAN => {
                let (user, sys, names) = {
                    let g = self.items.get();
                    let on: Vec<&Junk> = g.iter().flatten().filter(|j| j.on).collect();
                    let keys = |a: bool| on.iter().filter(|j| j.admin == a).map(|j| j.key).collect::<Vec<_>>();
                    (keys(false), keys(true), on.iter().map(|j| format!("\u{2022} {}", j.name)).collect::<Vec<_>>())
                };
                if names.is_empty() || !confirm(hwnd, "Remove files", &format!("Delete these files permanently?\n\n{}", names.join("\n"))) {
                    return;
                }
                let items = self.items.clone();
                self.job.run(hwnd, "Removing files...", move || {
                    let mut n: u64 = user.iter().map(|k| clean(k)).sum();
                    let r = if sys.is_empty() {
                        Ok(String::new())
                    } else {
                        let mut a = vec!["clean"];
                        a.extend(&sys);
                        admin(&a)
                    };
                    if let Ok(t) = &r {
                        n += num(t);
                    }
                    items.again(hwnd, junk);
                    r.map(|_| format!("{} removed.", fmt_size(n)))
                });
            }
            C_STORE => {
                if confirm(hwnd, "Windows Update clean-up", "Remove the replaced versions of Windows' components?\n\nThis runs Windows' own clean-up (DISM) and can take several minutes. Don't turn off the PC.") {
                    self.job.run(hwnd, "Cleaning up Windows' components. This can take several minutes...", || admin(&["components"]));
                }
            }
            C_DISK => {
                shell_exec(hwnd, &sys32("cleanmgr.exe"), &format!("/d {}", sysdrive()), Some("runas"), None);
            }
            C_FILE..=299 => {
                let Some(path) = self.big.get().as_ref().and_then(|v| v.get((id - C_FILE) as usize)).map(|f| f.0.clone()) else { return };
                match choose(hwnd, x, y, &["Open the folder".into(), "Move to the Recycle Bin".into()], None) {
                    Some(0) => {
                        crate::cpanel::catalog::run(hwnd, &Action::Folder(parent_path(&path).unwrap_or_default()));
                    }
                    Some(1) if confirm(hwnd, "Delete file", &format!("Move this file to the Recycle Bin?\n\n{path}")) => {
                        crate::transfer::recycle(vec![path.clone()], hwnd);
                        if let Some(v) = self.big.get().as_mut() {
                            v.retain(|f| f.0 != path);
                        }
                    }
                    _ => {}
                }
            }
            _ => {
                if let Some(j) = self.items.get().as_mut().and_then(|v| v.get_mut(id.wrapping_sub(C_ITEM) as usize)) {
                    j.on = !j.on;
                }
            }
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ disks and volumes
const WMI_STORAGE: &str = "root\\Microsoft\\Windows\\Storage";

struct Part {
    name: String,
    desc: String,
    letter: Option<char>,
    label: String,
}
struct Disk {
    name: String,
    desc: String,
    parts: Vec<Part>,
}
fn bus(s: &str) -> &'static str {
    match s {
        "1" => "SCSI",
        "3" => "ATA",
        "7" => "USB",
        "8" => "RAID",
        "9" => "iSCSI",
        "10" => "SAS",
        "11" => "SATA",
        "12" => "SD",
        "13" => "MMC",
        "14" | "15" => "Virtual",
        "16" => "Storage Spaces",
        "17" => "NVMe",
        _ => "",
    }
}
fn media(s: &str) -> &'static str {
    match s {
        "3" => "Hard disk",
        "4" => "Solid state drive",
        "5" => "Storage class memory",
        _ => "",
    }
}
fn dots(v: &[&str]) -> String {
    v.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  \u{2022}  ")
}
fn disks() -> Option<Vec<Disk>> {
    let s = wmi(WMI_STORAGE)?;
    let all = wmi_query(&s, "SELECT * FROM MSFT_Disk", &["Number", "FriendlyName", "Size", "PartitionStyle", "BusType", "HealthStatus", "IsOffline"])?;
    let phys = wmi_query(&s, "SELECT * FROM MSFT_PhysicalDisk", &["DeviceId", "MediaType"]).unwrap_or_default();
    let parts = wmi_query(&s, "SELECT * FROM MSFT_Partition", &["DiskNumber", "PartitionNumber", "DriveLetter", "Size", "GptType", "IsBoot"]).unwrap_or_default();
    let vols = drives();
    let mut out: Vec<(u64, Disk)> = all
        .iter()
        .map(|d| {
            let mut mine: Vec<&Vec<String>> = parts.iter().filter(|p| p[0] == d[0]).collect();
            mine.sort_by_key(|p| num(&p[1]));
            let parts = mine
                .iter()
                .map(|p| {
                    let letter = char::from_u32(num(&p[2]) as u32).filter(|c| c.is_ascii_alphabetic());
                    let size = fmt_size(num(&p[3]));
                    if let Some(v) = vols.iter().find(|v| Some(v.letter) == letter) {
                        return Part { name: v.name(), desc: dots(&[&format!("{} free of {size}", fmt_size(v.free)), &v.fs, if p[5] == "true" { "Windows" } else { "" }]), letter, label: v.label.clone() };
                    }
                    let kind = match p[4].to_lowercase().trim_matches(|c| c == '{' || c == '}') {
                        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" => "EFI system partition",
                        "e3c9e316-0b5c-4db8-817d-f92df00215ae" => "Microsoft reserved partition",
                        "de94bba4-06d1-4d40-a16a-bfd50179d6ac" => "Recovery partition",
                        _ => "Partition without a drive letter",
                    };
                    Part { name: letter.map_or(kind.to_string(), |l| format!("Volume ({l}:)")), desc: size, letter, label: String::new() }
                })
                .collect();
            let style = match d[3].as_str() {
                "1" => "MBR",
                "2" => "GPT",
                _ => "Not initialized",
            };
            let kind = phys.iter().find(|p| p[0] == d[0]).map_or("", |p| media(&p[1]));
            let state = if d[6] == "true" { "Offline" } else { health(&d[5]) };
            (num(&d[0]), Disk { name: format!("Disk {}: {}", d[0], d[1].trim()), desc: dots(&[&fmt_size(num(&d[2])), kind, bus(&d[4]), style, state]), parts })
        })
        .collect();
    out.sort_by_key(|d| d.0);
    Some(out.into_iter().map(|d| d.1).collect())
}
const D_PART: u32 = 100;
struct Disks {
    data: Arc<Load<Option<Vec<Disk>>>>,
    job: Job,
}
impl Native for Disks {
    fn draw(&self, p: &mut Pen) {
        p.para("Creating, formatting and resizing volumes, and virtual disks (VHD), are in Disk Management.", p.t.dim);
        p.nav_row("Disk Management", "Create, format, resize and delete volumes, and create or attach a VHD", 0, Hot::Act(Action::Run("mmc.exe diskmgmt.msc".into())));
        self.job.draw(p);
        let idle = self.job.idle();
        match &*self.data.get() {
            None => p.para("Loading...", p.t.dim),
            Some(None) => p.para("Windows' storage service doesn't answer. Use Disk Management instead.", p.t.danger),
            Some(Some(v)) => {
                let mut id = D_PART;
                for d in v {
                    p.section(&d.name);
                    p.para(&d.desc, p.t.dim);
                    for x in &d.parts {
                        if x.letter.is_some() {
                            p.native_row(&x.name, &x.desc, 0, btn("Options"), idle, id);
                        } else {
                            p.set_row(&x.name, &x.desc, 0, Ctl::None, true, &|_| Hot::Refresh, None);
                        }
                        id += 1;
                    }
                }
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some((letter, label)) = self.data.get().iter().flatten().flatten().flat_map(|d| &d.parts).nth(id.wrapping_sub(D_PART) as usize).and_then(|x| Some((x.letter?, x.label.clone()))) else { return };
        let menu: Vec<String> = ["Open", "Change the name...", "Check for errors", "Optimize drives"].iter().map(|s| s.to_string()).collect();
        match choose(hwnd, x, y, &menu, None) {
            Some(0) => {
                crate::cpanel::catalog::run(hwnd, &Action::Folder(format!("{letter}:\\")));
            }
            Some(1) => {
                let Some(new) = prompt(hwnd, "Volume name", &format!("Name of drive {letter}:"), &label).filter(|n| *n != label) else { return };
                let data = self.data.clone();
                self.job.run(hwnd, "Changing the name...", move || {
                    // removable drives don't need an administrator
                    let ok = unsafe { SetVolumeLabelW(wz(&format!("{letter}:\\")).as_ptr(), wz(&new).as_ptr()) } != 0;
                    let r = if ok { Ok(String::new()) } else { admin(&["label", &letter.to_string(), &new]) };
                    data.again(hwnd, disks);
                    r
                });
            }
            Some(2) => {
                // an online scan: the drive stays usable
                shell_exec(hwnd, &sys32("cmd.exe"), &format!("/k chkdsk {letter}: /scan"), Some("runas"), None);
            }
            Some(3) => {
                shell_exec(hwnd, &sys32("dfrgui.exe"), "", None, None);
            }
            _ => {}
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ Storage Spaces
struct SpaceData {
    pools: Vec<(String, String, f64)>,
    spaces: Vec<(String, String)>,
    disks: Vec<(String, String)>,
}
fn spaces() -> Option<SpaceData> {
    let s = wmi(WMI_STORAGE)?;
    let pools = wmi_query(&s, "SELECT * FROM MSFT_StoragePool WHERE IsPrimordial=FALSE", &["FriendlyName", "Size", "AllocatedSize", "HealthStatus"])?;
    let virt = wmi_query(&s, "SELECT * FROM MSFT_VirtualDisk", &["FriendlyName", "Size", "ResiliencySettingName", "HealthStatus"]).unwrap_or_default();
    let phys = wmi_query(&s, "SELECT * FROM MSFT_PhysicalDisk", &["FriendlyName", "Size", "MediaType", "HealthStatus", "CanPool"]).unwrap_or_default();
    Some(SpaceData {
        pools: pools.iter().map(|p| (p[0].clone(), format!("{} used of {}  \u{2022}  {}", fmt_size(num(&p[2])), fmt_size(num(&p[1])), health(&p[3])), num(&p[2]) as f64 / num(&p[1]).max(1) as f64)).collect(),
        spaces: virt.iter().map(|v| (v[0].clone(), dots(&[&fmt_size(num(&v[1])), &v[2], health(&v[3])]))).collect(),
        disks: phys.iter().map(|d| (d[0].trim().to_string(), dots(&[&fmt_size(num(&d[1])), media(&d[2]), health(&d[3]), if d[4] == "true" { "Can be added to a storage pool" } else { "" }]))).collect(),
    })
}
struct Spaces(Load<Option<SpaceData>>);
impl Native for Spaces {
    fn draw(&self, p: &mut Pen) {
        p.para("Storage Spaces groups two or more drives in a storage pool and makes virtual drives from it. They can keep extra copies of your files, so a drive failure doesn't lose them.", p.t.dim);
        let text = |p: &mut Pen, a: &str, b: &str| p.set_row(a, b, 0, Ctl::None, true, &|_| Hot::Refresh, None);
        match &*self.0.get() {
            None => p.para("Loading...", p.t.dim),
            Some(None) => p.para("Windows' storage service doesn't answer.", p.t.danger),
            Some(Some(d)) => {
                p.section("Storage pools");
                if d.pools.is_empty() {
                    p.para("There are no storage pools on this PC.", p.t.dim);
                }
                d.pools.iter().for_each(|x| usage_row(p, &x.0, "", &x.1, x.2, None));
                if !d.spaces.is_empty() {
                    p.section("Storage spaces");
                    d.spaces.iter().for_each(|x| text(p, &x.0, &x.1));
                }
                p.section("Physical disks");
                d.disks.iter().for_each(|x| text(p, &x.0, &x.1));
            }
        }
        p.section("Manage");
        p.nav_row("Create and change storage pools", "Windows' own Storage Spaces page. It erases the drives you add to a pool.", 0, Hot::Act(Action::Explorer("::{F942C606-0914-47AB-BE56-1321B8035096}".into())));
    }
    fn act(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ optional features
const F_LOAD: u32 = 1;
const F_ITEM: u32 = 100;

struct Feature {
    id: String,
    name: String,
    state: String,
}
impl Feature {
    fn installed(&self) -> bool {
        self.state.starts_with("Install")
    }
}
fn feature_name(id: &str) -> String {
    let (base, lang) = (id.split('~').next().unwrap_or(id), id.split('~').nth(2).unwrap_or(""));
    let known = [
        ("App.StepsRecorder", "Steps Recorder"),
        ("App.WirelessDisplay.Connect", "Wireless Display"),
        ("Accessibility.Braille", "Braille support"),
        ("Analog.Holographic.Desktop", "Windows Mixed Reality"),
        ("Browser.InternetExplorer", "Internet Explorer mode"),
        ("DirectX.Configuration.Database", "DirectX Configuration Database"),
        ("Hello.Face", "Facial recognition (Windows Hello)"),
        ("MathRecognizer", "Math Recognizer"),
        ("Media.WindowsMediaPlayer", "Windows Media Player Legacy (app)"),
        ("Microsoft.Wallpapers.Extended", "Extended theme content"),
        ("Microsoft.Windows.MSPaint", "Microsoft Paint (classic)"),
        ("Microsoft.Windows.Notepad.System", "Notepad (system)"),
        ("Microsoft.Windows.PowerShell.ISE", "Windows PowerShell ISE"),
        ("Microsoft.Windows.WordPad", "WordPad"),
        ("Msix.PackagingTool.Driver", "MSIX Packaging Tool Driver"),
        ("Network.Irda", "IrDA infrared"),
        ("NetFX3", ".NET Framework 3.5"),
        ("OpenSSH.Client", "OpenSSH Client"),
        ("OpenSSH.Server", "OpenSSH Server"),
        ("Print.EnterpriseCloudPrint", "Enterprise Cloud Print"),
        ("Print.Fax.Scan", "Windows Fax and Scan"),
        ("Print.Management.Console", "Print Management"),
        ("RasCMAK.Client", "RAS Connection Manager Administration Kit"),
        ("RIP.Listener", "RIP Listener"),
        ("SNMP.Client", "Simple Network Management Protocol (SNMP)"),
        ("Tools.DeveloperMode.Core", "Windows Developer Mode"),
        ("Tools.Graphics.DirectX", "Graphics Tools"),
        ("VBSCRIPT", "VBScript"),
        ("WMI-SNMP-Provider.Client", "WMI SNMP Provider"),
        ("XPS.Viewer", "XPS Viewer"),
    ];
    let mut n = known.iter().find(|k| base.eq_ignore_ascii_case(k.0) || k.0 == "Hello.Face" && base.starts_with(k.0)).map_or_else(|| base.replace('.', " "), |k| k.1.to_string());
    if !lang.is_empty() {
        n = format!("{n} ({lang})");
    }
    n
}
/// "App.StepsRecorder~~~~0.0.1.0 | Installed" lines. Languages have their own page.
fn parse_features(s: &str) -> Vec<Feature> {
    let mut v: Vec<Feature> = s
        .lines()
        .filter_map(|l| l.split_once('|'))
        .map(|(a, b)| (a.trim(), b.trim()))
        .filter(|(a, _)| a.contains('~') && !a.starts_with("Language.") && !a.starts_with("Microsoft.Windows.Wifi.Client.") && !a.starts_with("Microsoft.Windows.Ethernet.Client."))
        .map(|(a, b)| Feature { id: a.into(), name: feature_name(a), state: b.into() })
        .collect();
    v.sort_by_key(|f| f.name.to_lowercase());
    v
}
struct Features {
    list: Arc<Mutex<Option<Vec<Feature>>>>,
    job: Job,
}
impl Features {
    fn new(hwnd: HWND) -> Features {
        let f = Features { list: Default::default(), job: Job::default() };
        if crate::logging::elevated() {
            f.load(hwnd);
        }
        f
    }
    fn load(&self, hwnd: HWND) {
        let list = self.list.clone();
        self.job.run(hwnd, "Asking Windows for its features...", move || {
            *lk(&list) = Some(parse_features(&admin(&["features"])?));
            Ok(String::new())
        });
    }
}
impl Native for Features {
    fn draw(&self, p: &mut Pen) {
        self.job.draw(p);
        let idle = self.job.idle();
        let g = lk(&self.list);
        match &*g {
            None => p.native_row("View and add features", "Windows shows its optional features to administrators only", 0, btn("Show features"), idle, F_LOAD),
            Some(v) => {
                for (title, inst) in [("Installed features", true), ("Available features", false)] {
                    p.section(title);
                    for (i, f) in v.iter().enumerate().filter(|(_, f)| f.installed() == inst) {
                        let pending = f.state.contains("Pending");
                        let ctl = if pending { Ctl::Text(f.state.clone()) } else { btn(if inst { "Remove" } else { "Add" }) };
                        p.native_row(&f.name, &f.id, 0, ctl, idle && !pending, F_ITEM + i as u32);
                    }
                }
            }
        }
        p.section("Related");
        p.nav_row("More Windows features", "Hyper-V, Windows Sandbox, .NET Framework and other parts of Windows", 0, Hot::Act(Action::Run("optionalfeatures.exe".into())));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if id == F_LOAD {
            return self.load(hwnd);
        }
        let Some((cap, name, inst)) = lk(&self.list).as_ref().and_then(|v| v.get(id.wrapping_sub(F_ITEM) as usize)).map(|f| (f.id.clone(), f.name.clone(), f.installed())) else { return };
        let q = if inst { format!("Remove {name} from Windows?\n\nYou can add it again here; Windows downloads it then.") } else { format!("Add {name}?\n\nWindows Update downloads it. This can take a few minutes.") };
        if !confirm(hwnd, "Optional features", &q) {
            return;
        }
        let list = self.list.clone();
        self.job.run(hwnd, &format!("{} {name}. This can take several minutes...", if inst { "Removing" } else { "Adding" }), move || {
            // the new list comes with it, for a single question
            let t = admin(&[if inst { "feature-" } else { "feature+" }, &cap])?;
            let (msg, rest) = t.split_once('\n').unwrap_or((&t, ""));
            let new = parse_features(rest);
            if !new.is_empty() {
                *lk(&list) = Some(new);
            }
            Ok(format!("{name}: {msg}"))
        });
    }
    fn replaces(&self) -> bool {
        true
    }
}
fn dism_features() -> Result<String, String> {
    let (code, t) = tool("dism.exe", &["/online", "/english", "/get-capabilities", "/format:table"]);
    if code == 0 { Ok(t) } else { Err(format!("Windows couldn't list its features. {}", last_lines(&t))) }
}

// ------------------------------------------------------------------ system components
struct Pack {
    full: String,
    name: String,
    version: String,
    root: String,
    shown: String,
}
/// The user's packaged apps, from the registry; the newest version of each.
fn packs() -> Vec<Pack> {
    let Some(k) = Key::open(HKEY_CURRENT_USER, "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages", 0) else { return vec![] };
    let ver = |s: &str| s.split('.').map(|n| n.parse().unwrap_or(0u64)).collect::<Vec<_>>();
    let mut v: Vec<Pack> = vec![];
    for (full, _) in k.subkeys() {
        let f: Vec<&str> = full.split('_').collect();
        if f.len() != 5 || f[3].starts_with("split") || f[3] == "~" {
            continue;
        }
        let Some(s) = k.sub(&full) else { continue };
        let root = s.string("PackageRootFolder");
        if root.is_empty() {
            continue;
        }
        let mut shown = s.string("DisplayName");
        if shown.starts_with("@{") {
            shown = crate::cpanel::catalog::indirect_string(&shown);
        }
        if shown.contains("ms-resource") {
            shown.clear();
        }
        let new = Pack { name: f[0].into(), version: f[1].into(), root, shown, full: full.clone() };
        match v.iter_mut().find(|p| p.name == new.name && p.full.rsplit('_').next() == new.full.rsplit('_').next()) {
            Some(p) if ver(&p.version) < ver(&new.version) => *p = new,
            Some(_) => {}
            None => v.push(new),
        }
    }
    v
}
/// Package name, what Windows calls it, whether it can be uninstalled without breaking Windows.
const COMPONENTS: [(&str, &str, bool); 17] = [
    ("Microsoft.WindowsStore", "Microsoft Store", false),
    ("Microsoft.StorePurchaseApp", "Store Experience Host", false),
    ("Microsoft.DesktopAppInstaller", "App Installer", false),
    ("Microsoft.SecHealthUI", "Windows Security", false),
    ("Microsoft.GetHelp", "Get Help", true),
    ("Microsoft.YourPhone", "Phone Link", true),
    ("MicrosoftWindows.CrossDevice", "Cross Device Experience Host", true),
    ("Microsoft.XboxGamingOverlay", "Game Bar", true),
    ("Microsoft.XboxSpeechToTextOverlay", "Game Speech Window", true),
    ("Microsoft.XboxIdentityProvider", "Xbox Identity Provider", true),
    ("Microsoft.Xbox.TCUI", "Xbox Live in-game experience", true),
    ("Microsoft.BingSearch", "Microsoft Bing", true),
    ("MicrosoftWindows.Client.WebExperience", "Windows Web Experience Pack", true),
    ("Microsoft.WidgetsPlatformRuntime", "Widgets Platform Runtime", true),
    ("Microsoft.StartExperiencesApp", "Start Experiences App", true),
    ("Microsoft.Windows.DevHome", "Dev Home", true),
    ("Microsoft.ApplicationCompatibilityEnhancements", "Application Compatibility Enhancements", false),
];
struct Component {
    full: String,
    name: &'static str,
    version: String,
    size: u64,
    removable: bool,
}
fn components() -> Vec<Component> {
    let all = packs();
    let (none, never) = (HashSet::new(), AtomicBool::new(false));
    COMPONENTS
        .iter()
        .filter_map(|c| {
            let p = all.iter().find(|p| p.name.eq_ignore_ascii_case(c.0))?;
            Some(Component { full: p.full.clone(), name: c.1, version: p.version.clone(), size: folder_size(&p.root, &none, &never), removable: c.2 })
        })
        .collect()
}
fn remove_package(full: &str) -> Result<String, String> {
    let full = full.to_string();
    let ok = mta(move || {
        let Some(pm) = package_manager(&PACKAGES) else { return false };
        let name = HStr::new(&full);
        let mut op: Obj = std::ptr::null_mut();
        let f: unsafe extern "system" fn(Obj, HSTRING, *mut Obj) -> HRESULT = unsafe { pm.f(8) };
        unsafe { f(pm.0, name.0, &mut op) >= 0 && !op.is_null() && wait(&Com(op), 300_000) }
    });
    if ok == Some(true) { Ok("Uninstalled.".into()) } else { Err("Windows couldn't uninstall it.".into()) }
}
const P_STORE: u32 = 1;
const P_ITEM: u32 = 100;
struct Components {
    list: Arc<Load<Vec<Component>>>,
    job: Job,
}
impl Native for Components {
    fn draw(&self, p: &mut Pen) {
        p.para("Parts of Windows that are updated through the Microsoft Store.", p.t.dim);
        self.job.draw(p);
        let idle = self.job.idle();
        match &*self.list.get() {
            None => p.para("Loading...", p.t.dim),
            Some(v) => {
                for (i, c) in v.iter().enumerate() {
                    let d = dots(&[&c.version, &if c.size > 0 { fmt_size(c.size) } else { String::new() }]);
                    p.native_row(c.name, &d, 0, if c.removable { btn("Uninstall") } else { Ctl::None }, idle, P_ITEM + i as u32);
                }
                if v.is_empty() {
                    p.para("None are installed.", p.t.dim);
                }
                if !v.iter().any(|c| c.name == "Microsoft Store") {
                    p.native_row("Microsoft Store", "Not installed. Windows can download it again.", 0, btn("Install"), idle, P_STORE);
                }
            }
        }
        p.section("Related");
        p.nav_row("Installed apps", "", 0, go("InstalledApps"));
        p.nav_row("AI components", "", 0, go("AIComponents"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let list = self.list.clone();
        if id == P_STORE {
            return self.job.run(hwnd, "Asking Windows to install the Microsoft Store...", move || {
                let (code, _) = tool("wsreset.exe", &["-i"]);
                list.again(hwnd, components);
                if code == 0 { Ok("Windows is installing the Microsoft Store. It can take a few minutes to appear.".into()) } else { Err("Windows couldn't start installing the Microsoft Store.".into()) }
            });
        }
        let Some((full, name)) = self.list.get().as_ref().and_then(|v| v.get(id.wrapping_sub(P_ITEM) as usize)).map(|c| (c.full.clone(), c.name)) else { return };
        if confirm(hwnd, "Uninstall", &format!("Uninstall {name} and its data for your account?\n\nWindows features that use it stop working. You can get it again from the Microsoft Store.")) {
            self.job.run(hwnd, &format!("Uninstalling {name}..."), move || {
                let r = remove_package(&full);
                list.again(hwnd, components);
                r
            });
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

/// AI models and their runtime: name, details.
fn ai_parts() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = packs()
        .into_iter()
        .filter(|p| {
            let n = p.name.to_lowercase();
            n.starts_with("windowsworkload.") || n == "aimgr" || n.starts_with("microsoft.aifabric") || n == "microsoftwindows.client.coreai" || n.starts_with("microsoftcorporationii.winml")
        })
        .map(|p| (if p.shown.is_empty() { p.name.clone() } else { p.shown }, dots(&[&p.version, &p.name])))
        .collect();
    v.sort();
    v
}
struct AiParts(Load<Vec<(String, String)>>);
impl Native for AiParts {
    fn draw(&self, p: &mut Pen) {
        p.para("AI models and components that Windows installed. Windows Update keeps them up to date.", p.t.dim);
        match &*self.0.get() {
            None => p.para("Loading...", p.t.dim),
            Some(v) if v.is_empty() => p.para("There are no AI components on this PC.", p.t.dim),
            Some(v) => v.iter().for_each(|x| p.set_row(&x.0, &x.1, 0, Ctl::None, true, &|_| Hot::Refresh, None)),
        }
        p.section("Related");
        p.nav_row("System components", "", 0, go("SystemComponents"));
        p.nav_row("Installed apps", "", 0, go("InstalledApps"));
    }
    fn act(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ recovery
const R_RESET: u32 = 1;
const R_BACK: u32 = 2;
const R_BOOT: u32 = 3;
struct Recovery {
    job: Job,
    /// The previous Windows is still there.
    old: bool,
    reset: bool,
}
impl Default for Recovery {
    fn default() -> Recovery {
        Recovery { job: Job::default(), old: is_dir(&format!("{}\\Windows.old\\Windows\\System32", sysdrive())), reset: path_exists(&sys32("systemreset.exe")) }
    }
}
impl Native for Recovery {
    fn draw(&self, p: &mut Pen) {
        p.para("If you're having problems with your PC or want to reset it, these recovery options might help.", p.t.dim);
        self.job.draw(p);
        let idle = self.job.idle();
        p.nav_row("Fix problems without resetting your PC", "Resetting can take a while, so first try resolving issues by running a troubleshooter", 0, go("Troubleshoot"));
        p.nav_row("Fix problems using Windows Update", "Install the latest updates and repairs", 0, go("RestoreMusUpdate2"));
        p.section("Recovery options");
        let how = if self.reset { "Choose to keep or remove your personal files, then reinstall Windows" } else { "Restart to the recovery tools, then choose Troubleshoot > Reset this PC" };
        p.native_row("Reset this PC", how, 0, btn(if self.reset { "Reset PC" } else { "Restart now" }), idle, R_RESET);
        if self.old {
            p.native_row("Go back", "If this version isn't working, uninstall the latest feature update of Windows", 0, btn("Go back"), idle, R_BACK);
        }
        p.native_row("Advanced startup", "Restart your device to change startup settings, including starting from a disc or USB drive", 0, btn("Restart now"), idle, R_BOOT);
        p.nav_row("Quick machine recovery", "Let Windows look for a solution online when it can't start", 0, go("RestoreRestoreRemediationSettings"));
        p.nav_row("Point-in-time restore", "Restore apps, settings and files to an earlier moment", 0, go("RestoreRestorePointInTimeSettings"));
        p.section("System Restore");
        p.nav_row("Open System Restore", "Undo system changes by going back to a restore point. Your documents aren't changed.", 0, Hot::Act(Action::Run("rstrui.exe".into())));
        p.nav_row("System protection", "Turn restore points on or off, and create one now", 0, Hot::Act(Action::Run("SystemPropertiesProtection.exe".into())));
        p.nav_row("Recovery drive", "Make a USB drive that can repair or reinstall Windows", 0, Hot::Act(Action::Run("RecoveryDrive.exe".into())));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        const SAVE_WORK: &str = "Your PC restarts now. Save your work first.";
        let boot = |job: &Job| job.run(hwnd, "Restarting...", || shutdown(&["/r", "/o", "/t", "0"]));
        match id {
            // Windows' own assistant: it asks what to keep, and again before starting
            R_RESET if self.reset => {
                if confirm(hwnd, "Reset this PC", "Open Windows' reset assistant?\n\nIt asks whether to keep your files before anything is changed.") {
                    shell_exec(hwnd, &sys32("systemreset.exe"), "-factoryreset", None, None);
                }
            }
            R_RESET => {
                if confirm(hwnd, "Reset this PC", &format!("Restart to the recovery tools?\n\nThere, choose Troubleshoot > Reset this PC. Nothing is reset until you confirm it there.\n\n{SAVE_WORK}")) {
                    boot(&self.job);
                }
            }
            R_BOOT => {
                if confirm(hwnd, "Advanced startup", &format!("Restart to the recovery tools?\n\n{SAVE_WORK}")) {
                    boot(&self.job);
                }
            }
            R_BACK => {
                if confirm(hwnd, "Go back", "Go back to the previous version of Windows?\n\nApps and settings changed since the update are lost. Your files stay, but back them up first.")
                    && confirm(hwnd, "Go back", "Your PC restarts and can't be used for a while. Keep it plugged in, and make sure you know the password you used in the previous version.\n\nGo back now?")
                {
                    self.job.run(hwnd, "Going back to the previous version...", || admin(&["goback"]));
                }
            }
            _ => {}
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

/// Quick machine recovery, kept by Windows RE (reagentc /getrecoverysettings).
#[derive(Clone, Copy, PartialEq)]
struct Qmr {
    cloud: bool,
    auto: bool,
    /// Minutes until the restart, and between tries.
    total: u32,
    every: u32,
}
const EVERY: [u32; 8] = [0, 10, 30, 60, 120, 180, 360, 720];
const TOTAL: [u32; 7] = [720, 1440, 2160, 2400, 2880, 3600, 4320];
fn attr(tag: &str, name: &str) -> Option<String> {
    let i = tag.find(&format!("{name}="))? + name.len() + 1;
    let q = tag[i..].chars().next().filter(|c| *c == '"' || *c == '\'')?;
    tag[i + 1..].split(q).next().map(str::to_string)
}
/// Where `<name .../>` is in the text.
fn tag_at(xml: &str, name: &str) -> Option<(usize, usize)> {
    let a = xml.find(&format!("<{name}"))?;
    Some((a, a + xml[a..].find('>')? + 1))
}
fn parse_qmr(xml: &str) -> Qmr {
    let get = |tag: &str, a: &str| tag_at(xml, tag).and_then(|(s, e)| attr(&xml[s..e], a));
    let n = |a: &str| get("AutoRemediation", a).and_then(|v| v.trim().parse().ok());
    Qmr { cloud: get("CloudRemediation", "state").as_deref() == Some("1"), auto: get("AutoRemediation", "state").as_deref() == Some("1"), total: n("totalwaittime").unwrap_or(2400), every: n("waitinterval").unwrap_or(0) }
}
/// Change only these two elements: the rest (Wi-Fi of the recovery) stays as it was.
fn put_qmr(xml: &str, q: Qmr) -> String {
    let mut s = match (xml.find("<WindowsRE"), xml.find("</WindowsRE>")) {
        (Some(a), Some(b)) if a < b => format!("<?xml version='1.0' encoding='utf-8'?>\r\n{}</WindowsRE>\r\n", &xml[a..b]),
        _ => "<?xml version='1.0' encoding='utf-8'?>\r\n<WindowsRE>\r\n</WindowsRE>\r\n".into(),
    };
    for (name, new) in [("CloudRemediation", format!("<CloudRemediation state=\"{}\" />", q.cloud as u8)), ("AutoRemediation", format!("<AutoRemediation state=\"{}\" totalwaittime=\"{}\" waitinterval=\"{}\" />", q.auto as u8, q.total, q.every))] {
        if let Some((a, b)) = tag_at(&s, name) {
            let end = if s[a..b].ends_with("/>") { b } else { s[b..].find(&format!("</{name}>")).map_or(b, |i| b + i + name.len() + 3) };
            s.replace_range(a..end, &new);
        } else if let Some(i) = s.find("</WindowsRE>") {
            s.insert_str(i, &format!("{new}\r\n"));
        }
    }
    s
}
fn qmr_read() -> Result<String, String> {
    let (code, t) = tool("reagentc.exe", &["/getrecoverysettings"]);
    if code == 0 { Ok(t) } else { Err(format!("This version of Windows has no quick machine recovery, or its recovery environment is off. {}", last_lines(&t))) }
}
fn qmr_text(q: Qmr) -> String {
    format!("{},{},{},{}", q.cloud as u8, q.auto as u8, q.total, q.every)
}
fn qmr_from(s: &str) -> Option<Qmr> {
    let v: Vec<u32> = s.trim().split(',').filter_map(|n| n.parse().ok()).collect();
    (v.len() == 4).then(|| Qmr { cloud: v[0] == 1, auto: v[1] == 1, total: v[2], every: v[3] })
}
fn qmr_write(q: Qmr) -> Result<String, String> {
    let old = qmr_read()?;
    // writing back a network whose password Windows doesn't show would lose the password
    let attr = |k: &str| old.to_lowercase().split_once(&format!("{k}=\"")).and_then(|(_, r)| r.split('"').next().map(|v| v.trim().to_string())).unwrap_or_default();
    let pass = attr("password");
    if !attr("ssid").is_empty() && (pass.is_empty() || pass.chars().all(|c| c == '*')) {
        return Err("A Wi-Fi network is saved for recovery and Windows doesn't show its password, so changing this here would lose it.".into());
    }
    let xml = put_qmr(&old, q);
    // it can have a Wi-Fi password: only administrators can read this folder's files
    let file = format!("{}\\Temp\\rusty-recovery-{}-{}.xml", windir(), std::process::id(), now_filetime());
    use std::io::Write;
    let made = std::fs::OpenOptions::new().write(true).create_new(true).open(&file).and_then(|mut f| f.write_all(xml.as_bytes()));
    let r = match made {
        Ok(()) => tool("reagentc.exe", &["/setrecoverysettings", "/path", &file]),
        Err(e) => (1, e.to_string()),
    };
    let _ = std::fs::remove_file(&file);
    if r.0 == 0 { Ok(qmr_text(parse_qmr(&qmr_read()?))) } else { Err(format!("Windows didn't accept the change. {}", last_lines(&r.1))) }
}
fn span(min: u32) -> String {
    match min {
        0 => "Once".into(),
        m if m % 60 != 0 => format!("{m} minutes"),
        60 => "1 hour".into(),
        m => format!("{} hours", m / 60),
    }
}
const Q_LOAD: u32 = 1;
const Q_CLOUD: u32 = 2;
const Q_AUTO: u32 = 3;
const Q_EVERY: u32 = 4;
const Q_TOTAL: u32 = 5;
struct QuickRecovery {
    now: Arc<Mutex<Option<Qmr>>>,
    job: Job,
}
impl QuickRecovery {
    fn new(hwnd: HWND) -> QuickRecovery {
        let q = QuickRecovery { now: Default::default(), job: Job::default() };
        if crate::logging::elevated() {
            q.go(hwnd, None);
        }
        q
    }
    fn go(&self, hwnd: HWND, new: Option<Qmr>) {
        let now = self.now.clone();
        self.job.run(hwnd, if new.is_some() { "Saving..." } else { "Reading the recovery settings..." }, move || {
            let t = match new {
                Some(q) => admin(&["qmr", &qmr_text(q)])?,
                None => admin(&["qmr"])?,
            };
            *lk(&now) = qmr_from(&t);
            Ok(String::new())
        });
    }
}
impl Native for QuickRecovery {
    fn draw(&self, p: &mut Pen) {
        p.para("When Windows can't start, quick machine recovery connects to the internet from the recovery environment and looks for a solution.", p.t.dim);
        self.job.draw(p);
        let idle = self.job.idle();
        let Some(q) = *lk(&self.now) else {
            return p.native_row("Quick machine recovery", "Windows shows these settings to administrators only", 0, btn("Show settings"), idle, Q_LOAD);
        };
        p.native_row("Quick machine recovery", "Look for solutions online if this PC can't start", 0, Ctl::Switch(q.cloud), idle, Q_CLOUD);
        p.native_row("Continue searching if a solution isn't found", "Connect and look again by itself, without asking", 0, Ctl::Switch(q.auto), idle && q.cloud, Q_AUTO);
        if q.auto {
            p.native_row("Look for solutions every", "", 1, Ctl::Combo(span(q.every)), idle && q.cloud, Q_EVERY);
            p.native_row("Restart after", "", 1, Ctl::Combo(span(q.total)), idle && q.cloud, Q_TOTAL);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id == Q_LOAD {
            return self.go(hwnd, None);
        }
        let Some(old) = *lk(&self.now) else { return };
        let mut q = old;
        let pick = |v: &mut u32, list: &[u32]| {
            let names: Vec<String> = list.iter().map(|&m| span(m)).collect();
            if let Some(i) = choose(hwnd, x, y, &names, list.iter().position(|m| m == v)) {
                *v = list[i];
            }
        };
        match id {
            Q_CLOUD => q.cloud = !q.cloud,
            Q_AUTO => q.auto = !q.auto,
            Q_EVERY => pick(&mut q.every, &EVERY),
            Q_TOTAL => pick(&mut q.total, &TOTAL),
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

// ------------------------------------------------------------------ troubleshoot
const MITIGATION: &str = "SOFTWARE\\Microsoft\\WindowsMitigation";
const T_PREF: u32 = 1;
const PREFS: [&str; 4] = ["Don't run any", "Ask me before running", "Run automatically, then notify me", "Run automatically, don't notify me"];
#[derive(Default)]
struct Trouble {
    job: Job,
}
impl Native for Trouble {
    fn draw(&self, p: &mut Pen) {
        p.para("If something isn't working, running a troubleshooter might help. They can find and fix many common problems for you.", p.t.dim);
        self.job.draw(p);
        let cur = reg_get_dword(HKEY_LOCAL_MACHINE, MITIGATION, "UserPreference").and_then(|v| PREFS.get(v.wrapping_sub(1) as usize)).map_or("Choose", |s| s);
        p.native_row("Recommended troubleshooter preferences", "Microsoft can recommend troubleshooters for problems found on this PC. Fixes for critical problems always run.", 0, Ctl::Combo(cur.into()), self.job.idle(), T_PREF);
        p.nav_row("Recommended troubleshooter history", "", 0, go("TroubleshootRecommendedHistory"));
        p.nav_row("Other troubleshooters", "Fixes for sound, network, printer, Windows Update and more", 0, go("TroubleshootOtherProblems"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id != T_PREF {
            return;
        }
        let names: Vec<String> = PREFS.iter().map(|s| s.to_string()).collect();
        let cur = reg_get_dword(HKEY_LOCAL_MACHINE, MITIGATION, "UserPreference").map(|v| v.wrapping_sub(1) as usize);
        if let Some(i) = choose(hwnd, x, y, &names, cur) {
            self.job.run(hwnd, "Saving...", move || admin(&["mitigation", &(i + 1).to_string()]));
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
struct TroubleHistory;
impl Native for TroubleHistory {
    fn draw(&self, p: &mut Pen) {
        p.nav_row("Reliability history", "Crashes, failed updates and other problems of this PC, day by day", 0, Hot::Act(Action::Run("perfmon.exe /rel".into())));
        p.gap(8);
    }
    fn act(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
}

struct Fix {
    key: &'static str,
    name: &'static str,
    desc: &'static str,
    /// Asked before running.
    ask: &'static str,
}
const FIXES: [Fix; 9] = [
    Fix { key: "audio", name: "Audio", desc: "Restarts Windows' sound services", ask: "Restart Windows' sound services? Sound stops for a moment." },
    Fix { key: "network", name: "Network and internet", desc: "Clears the DNS cache and asks the network for a new address", ask: "Renew the network connection? You are offline for a few seconds." },
    Fix { key: "printer", name: "Printer", desc: "Restarts printing and clears the print queue", ask: "Restart printing? The documents waiting to be printed are removed from the queue." },
    Fix { key: "update", name: "Windows Update", desc: "Restarts Windows Update and removes its unfinished downloads", ask: "Restart Windows Update and remove what it had downloaded? It downloads again what it still needs." },
    Fix { key: "bluetooth", name: "Bluetooth", desc: "Restarts the Bluetooth service", ask: "Restart Bluetooth? Your Bluetooth devices disconnect for a moment, including a mouse or keyboard." },
    Fix { key: "camera", name: "Camera", desc: "Restarts the service apps use the camera through", ask: "Restart the camera service? Apps using the camera lose it." },
    Fix { key: "search", name: "Search and indexing", desc: "Restarts Windows Search", ask: "Restart Windows Search?" },
    Fix { key: "time", name: "Date and time", desc: "Synchronizes the clock with the time server", ask: "" },
    Fix { key: "store", name: "Microsoft Store apps", desc: "Clears the Microsoft Store's cache, then opens the Store", ask: "Clear the Microsoft Store's cache? Your apps and their data aren't changed." },
];
/// Stop and start services; the ones this Windows doesn't have don't count.
fn restart_services(names: &[&str], between: impl FnOnce()) -> Result<String, String> {
    let have: Vec<&str> = names.iter().filter(|n| Key::open(HKEY_LOCAL_MACHINE, &format!("SYSTEM\\CurrentControlSet\\Services\\{n}"), 0).is_some()).copied().collect();
    if have.is_empty() {
        return Err("This Windows doesn't have the service.".into());
    }
    for n in &have {
        tool("net.exe", &["stop", n, "/y"]);
    }
    between();
    let mut bad = vec![];
    for n in have.iter().rev() {
        // 2: it runs already
        let (code, t) = tool("net.exe", &["start", n]);
        if code != 0 && code != 2 {
            bad.push(format!("{n}: {}", last_lines(&t)));
        }
    }
    if bad.is_empty() { Ok("Done. Check whether it works now.".into()) } else { Err(format!("A service didn't start. {}", bad.join(" "))) }
}
fn fix(key: &str) -> Result<String, String> {
    let done = |(code, t): (i32, String)| if code == 0 { Ok("Done. Check whether it works now.".to_string()) } else { Err(last_lines(&t)) };
    match key {
        // the last is started first
        "audio" => restart_services(&["Audiosrv", "AudioEndpointBuilder"], || {}),
        "network" => {
            tool("ipconfig.exe", &["/flushdns"]);
            // fails for adapters without a cable: not a problem
            tool("ipconfig.exe", &["/renew"]);
            done(tool("ipconfig.exe", &["/registerdns"]))
        }
        "printer" => restart_services(&["Spooler"], || {
            let Ok(rd) = std::fs::read_dir(sys32("spool\\PRINTERS")) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("spl") || x.eq_ignore_ascii_case("shd")) {
                    let _ = std::fs::remove_file(p);
                }
            }
        }),
        "update" => restart_services(&["wuauserv", "bits"], || {
            let (dirs, age) = junk_dirs("update");
            dirs.iter().for_each(|d| {
                clean_dir(d, age);
            });
        }),
        "bluetooth" => restart_services(&["bthserv"], || {}),
        "camera" => restart_services(&["FrameServer"], || {}),
        "search" => restart_services(&["WSearch"], || {}),
        "time" => {
            tool("net.exe", &["start", "w32time"]);
            done(tool("w32tm.exe", &["/resync", "/force"]))
        }
        _ => Err(String::new()),
    }
}
const X_FILES: u32 = 50;
struct Fixes {
    job: Job,
    /// Windows' compatibility troubleshooter needs .NET Framework.
    compat: bool,
}
impl Default for Fixes {
    fn default() -> Fixes {
        let net = reg_get_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\NET Framework Setup\\NDP\\v4\\Full", "Release").is_some();
        Fixes { job: Job::default(), compat: net && path_exists(&sys32("msdt.exe")) && is_dir(&format!("{}\\diagnostics\\system\\PCW", windir())) }
    }
}
impl Native for Fixes {
    fn draw(&self, p: &mut Pen) {
        self.job.draw(p);
        let idle = self.job.idle();
        for (i, f) in FIXES.iter().enumerate() {
            p.native_row(f.name, f.desc, 0, btn("Run"), idle, i as u32);
        }
        p.native_row("System files", "Checks Windows' files and repairs the damaged ones (SFC and DISM, in a window)", 0, btn("Run"), idle, X_FILES);
        if self.compat {
            p.nav_row("Program Compatibility Troubleshooter", "Find settings that make an older program work", 0, Hot::Act(Action::Run("msdt.exe /id PCWDiagnostic".into())));
        }
        p.section("More help");
        p.nav_row("Network reset", "Removes all network adapters and sets everything back to the start", 0, go("Network/NetworkReset"));
        p.nav_row("Recovery", "Reset this PC, advanced startup and System Restore", 0, go("RestoreRestore"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if id == X_FILES {
            if confirm(hwnd, "System files", "Check and repair Windows' files?\n\nIt takes several minutes and needs an internet connection. You can keep using the PC.") {
                shell_exec(hwnd, &sys32("cmd.exe"), "/k dism /online /cleanup-image /restorehealth & sfc /scannow", Some("runas"), None);
            }
            return;
        }
        let Some(f) = FIXES.get(id as usize) else { return };
        if !f.ask.is_empty() && !confirm(hwnd, f.name, f.ask) {
            return;
        }
        if f.key == "store" {
            shell_exec(hwnd, &sys32("WSReset.exe"), "", None, None);
            return;
        }
        self.job.run(hwnd, &format!("{}: fixing...", f.name), || admin(&["fix", f.key]));
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ activation
const WINDOWS_APP: &str = "55c92734-d682-4d71-983e-d6ec3f16059f";
struct Licence {
    edition: String,
    active: bool,
    status: String,
    channel: String,
    key: String,
    product: String,
    server: String,
    /// The PC came with a key in its firmware.
    oem: bool,
}
/// The installed Windows licence: ID, status, minutes left, end of the key, description, reason.
fn licence_row(s: &Com) -> Option<Vec<String>> {
    let q = format!("SELECT ID, LicenseStatus, GracePeriodRemaining, PartialProductKey, Description, LicenseStatusReason FROM SoftwareLicensingProduct WHERE ApplicationID='{WINDOWS_APP}' AND PartialProductKey IS NOT NULL");
    let rows = wmi_query(s, &q, &["ID", "LicenseStatus", "GracePeriodRemaining", "PartialProductKey", "Description", "LicenseStatusReason"])?;
    let i = rows.iter().position(|r| r[1] == "1").unwrap_or(0);
    rows.into_iter().nth(i)
}
fn licence() -> Licence {
    let si = sysdata::system_info();
    let mut l = Licence { active: si.activation == "Windows is activated", edition: si.edition, status: si.activation, channel: String::new(), key: String::new(), product: si.product_id, server: String::new(), oem: false };
    let Some(s) = wmi("root\\cimv2") else { return l };
    if let Some(r) = licence_row(&s) {
        l.active = r[1] == "1";
        let days = num(&r[2]).div_ceil(1440);
        l.status = match r[1].as_str() {
            "1" if days > 0 => format!("Active for {days} more days"),
            "1" => "Active".into(),
            "2" | "3" | "6" => format!("Not activated: {days} days left to activate"),
            "4" => "Not activated: this copy of Windows isn't genuine".into(),
            _ => "Not activated".into(),
        };
        if !l.active {
            if let Some(code) = r[5].parse::<u32>().ok().filter(|&c| c != 0) {
                l.status = format!("{} (error {code:#010X})", l.status);
            }
        }
        l.key = r[3].clone();
        let d = r[4].to_uppercase();
        l.channel = [("VOLUME_KMSCLIENT", "Volume (activated by your organization's server)"), ("VOLUME_MAK", "Volume (MAK)"), ("OEM", "Came with the PC (OEM)"), ("RETAIL", "Retail"), ("TIMEBASED", "Evaluation")].iter().find(|c| d.contains(c.0)).map_or(String::new(), |c| c.1.into());
    }
    if let Some(r) = wmi_query(&s, "SELECT * FROM SoftwareLicensingService", &["OA3xOriginalProductKey", "KeyManagementServiceMachine"]).and_then(|v| v.into_iter().next()) {
        l.oem = !r[0].is_empty();
        l.server = r[1].clone();
    }
    l
}
/// What `slmgr /ato` does: ask Microsoft's (or the organization's) server to activate.
fn activate() -> Result<String, String> {
    let s = wmi("root\\cimv2").ok_or("Windows' licensing service doesn't answer.")?;
    let r = licence_row(&s).ok_or("There is no product key. Enter one first.")?;
    let hr = wmi_call(&s, &format!("SoftwareLicensingProduct.ID=\"{}\"", r[0]), "Activate");
    if hr < 0 {
        return Err(format!("Windows couldn't be activated (error {hr:#010X})."));
    }
    if let Some(v) = wmi_query(&s, "SELECT Version FROM SoftwareLicensingService", &["Version"]).and_then(|v| v.into_iter().next()) {
        wmi_call(&s, &format!("SoftwareLicensingService.Version=\"{}\"", v[0]), "RefreshLicenseStatus");
    }
    if licence_row(&s).is_some_and(|r| r[1] == "1") { Ok("Windows is activated.".into()) } else { Err("Windows still isn't activated.".into()) }
}
const A_KEY: u32 = 1;
const A_NOW: u32 = 2;
const A_PHONE: u32 = 3;
struct Activation {
    data: Arc<Load<Licence>>,
    job: Job,
}
impl Native for Activation {
    fn draw(&self, p: &mut Pen) {
        self.job.draw(p);
        let idle = self.job.idle();
        let g = self.data.get();
        let Some(l) = &*g else { return p.para("Loading...", p.t.dim) };
        p.section("Windows");
        p.kv("Edition", &l.edition);
        p.kv("Activation state", &l.status);
        for (k, v) in [("License type", &l.channel), ("Product ID", &l.product), ("Activation server", &l.server)] {
            if !v.is_empty() {
                p.kv(k, v);
            }
        }
        if !l.key.is_empty() {
            p.kv("Product key", &format!("Ends in {}", l.key));
        }
        if l.oem {
            p.kv("Original key", "This PC has a product key in its firmware");
        }
        if !l.active {
            p.section("Activate Windows now");
            p.native_row("Activate", "Connects to the activation server with the installed product key", 0, btn("Activate"), idle, A_NOW);
            p.native_row("Activate by phone", "", 0, btn("Open"), idle, A_PHONE);
        }
        p.section("Product key and edition");
        p.native_row("Change product key", "Enter a different key to activate Windows or upgrade its edition", 0, btn("Change"), idle, A_KEY);
        p.nav_row("Microsoft Store", "Buy a license or upgrade your edition of Windows", 0, open("ms-windows-store://windowsupgrade/"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        match id {
            A_NOW => {
                let data = self.data.clone();
                self.job.run(hwnd, "Activating Windows...", move || {
                    let r = admin(&["activate"]);
                    data.again(hwnd, licence);
                    r
                });
            }
            // Windows' own dialogs for the key (3) and the phone (4)
            A_KEY => {
                if !shell_exec(hwnd, &sys32("slui.exe"), "3", None, None) && !shell_exec(hwnd, &sys32("changepk.exe"), "", None, None) {
                    crate::dialogs::error(hwnd, "Couldn't open Windows' product key dialog.");
                }
            }
            A_PHONE => {
                shell_exec(hwnd, &sys32("slui.exe"), "4", None, None);
            }
            _ => {}
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ Remote Desktop
const TS: &str = "SYSTEM\\CurrentControlSet\\Control\\Terminal Server";
const TS_TCP: &str = "SYSTEM\\CurrentControlSet\\Control\\Terminal Server\\WinStations\\RDP-Tcp";
const TS_POLICY: &str = "SOFTWARE\\Policies\\Microsoft\\Windows NT\\Terminal Services";
/// Our firewall rule for a port other than 3389.
const RDP_RULE: &str = "Remote Desktop - custom port (Rusty Explorer)";
const RDP_GROUP: &str = "S-1-5-32-555";

struct RemoteData {
    home: bool,
    managed: bool,
    on: bool,
    nla: bool,
    port: u32,
    pc: String,
    /// Members of Remote Desktop Users: SID, name.
    users: Vec<(String, String)>,
}
fn with_sid<T>(sid: &str, f: impl FnOnce(*mut c_void) -> T) -> Option<T> {
    unsafe {
        let mut p: Obj = std::ptr::null_mut();
        if ConvertStringSidToSidW(wz(sid).as_ptr(), &mut p) == 0 || p.is_null() {
            return None;
        }
        let r = f(p);
        LocalFree(p as isize);
        Some(r)
    }
}
/// The group's name in the language of this Windows.
fn rdp_group() -> Option<String> {
    with_sid(RDP_GROUP, |sid| unsafe {
        let (mut name, mut dom) = ([0u16; 257], [0u16; 257]);
        let (mut n, mut d, mut kind) = (257u32, 257u32, 0u32);
        (LookupAccountSidW(std::ptr::null(), sid, name.as_mut_ptr(), &mut n, dom.as_mut_ptr(), &mut d, &mut kind) != 0).then(|| from_wz(&name))
    })
    .flatten()
}
fn rdp_users() -> Vec<(String, String)> {
    // LOCALGROUP_MEMBERS_INFO_2
    #[repr(C)]
    struct Member {
        sid: *mut c_void,
        kind: u32,
        name: *const u16,
    }
    let mut v = vec![];
    let Some(group) = rdp_group() else { return v };
    unsafe {
        let mut buf: *mut u8 = std::ptr::null_mut();
        let (mut n, mut total) = (0u32, 0u32);
        if NetLocalGroupGetMembers(std::ptr::null(), wz(&group).as_ptr(), 2, &mut buf, u32::MAX, &mut n, &mut total, std::ptr::null_mut()) == 0 && !buf.is_null() {
            for m in std::slice::from_raw_parts(buf as *const Member, n as usize) {
                let mut s: *mut u16 = std::ptr::null_mut();
                if ConvertSidToStringSidW(m.sid, &mut s) != 0 {
                    let sid = from_ptr(s);
                    LocalFree(s as isize);
                    let name = if m.name.is_null() { String::new() } else { from_ptr(m.name) };
                    v.push((sid.clone(), if name.trim_matches('\\').is_empty() { sid } else { name }));
                }
            }
        }
        if !buf.is_null() {
            NetApiBufferFree(buf as *mut c_void);
        }
    }
    v
}
fn remote() -> RemoteData {
    let get = |k: &str, v: &str| reg_get_dword(HKEY_LOCAL_MACHINE, k, v);
    let edition = reg_get_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "EditionID").unwrap_or_default();
    let policy = get(TS_POLICY, "fDenyTSConnections");
    RemoteData {
        home: edition.starts_with("Core"),
        managed: policy.is_some(),
        on: policy.or_else(|| get(TS, "fDenyTSConnections")) == Some(0),
        nla: get(TS_TCP, "UserAuthentication") != Some(0),
        port: get(TS_TCP, "PortNumber").unwrap_or(3389),
        pc: sysdata::system_info().full_name,
        users: rdp_users(),
    }
}
/// Open or close the firewall for Remote Desktop: Windows' own rules, and ours for another port.
fn rdp_firewall(on: bool, port: u32) -> bool {
    let yes = if on { "enable=yes" } else { "enable=no" };
    let ok = tool("netsh.exe", &["advfirewall", "firewall", "set", "rule", "group=@FirewallAPI.dll,-28752", "new", yes]).0 == 0;
    tool("netsh.exe", &["advfirewall", "firewall", "delete", "rule", &format!("name={RDP_RULE}")]);
    if on && port != 3389 {
        for proto in ["protocol=TCP", "protocol=UDP"] {
            tool("netsh.exe", &["advfirewall", "firewall", "add", "rule", &format!("name={RDP_RULE}"), "dir=in", "action=allow", proto, &format!("localport={port}"), &format!("program={}", sys32("svchost.exe")), "service=termservice"]);
        }
    }
    ok
}
fn rdp_member(add: bool, who: &str) -> Result<String, String> {
    let group = wz(&rdp_group().ok_or("This Windows has no Remote Desktop Users group.")?);
    let r = if add {
        // LOCALGROUP_MEMBERS_INFO_3: a name
        let name = wz(who);
        let p = name.as_ptr();
        unsafe { NetLocalGroupAddMembers(std::ptr::null(), group.as_ptr(), 3, &p as *const *const u16 as *const u8, 1) }
    } else {
        // LOCALGROUP_MEMBERS_INFO_0: a SID
        with_sid(who, |sid| unsafe { NetLocalGroupDelMembers(std::ptr::null(), group.as_ptr(), 0, &sid as *const *mut c_void as *const u8, 1) }).unwrap_or(1387)
    };
    match r {
        0 => Ok(String::new()),
        1378 => Ok("This user is already in the list.".into()),
        1387 | 1388 => Err("There is no user with this name.".into()),
        e => Err(error_text(e)),
    }
}
const M_ON: u32 = 1;
const M_NLA: u32 = 2;
const M_PORT: u32 = 3;
const M_ADD: u32 = 4;
const M_COPY: u32 = 5;
const M_USER: u32 = 100;
struct Remote {
    data: Arc<Load<RemoteData>>,
    job: Job,
}
impl Remote {
    fn change(&self, hwnd: HWND, args: Vec<String>) {
        let data = self.data.clone();
        self.job.run(hwnd, "Saving...", move || {
            let r = admin(&args.iter().map(String::as_str).collect::<Vec<_>>());
            data.again(hwnd, remote);
            r
        });
    }
}
impl Native for Remote {
    fn draw(&self, p: &mut Pen) {
        self.job.draw(p);
        let g = self.data.get();
        let Some(d) = &*g else { return p.para("Loading...", p.t.dim) };
        if d.home {
            p.para("Your Home edition of Windows doesn't support Remote Desktop connections to this PC. You can still connect from it to others.", p.t.danger);
            p.nav_row("Connect to another PC", "", 0, Hot::Act(Action::Run("mstsc.exe".into())));
            return p.nav_row("Activation", "Upgrade your edition of Windows", 0, go("Activate2"));
        }
        if d.managed {
            p.para("Remote Desktop is managed by your organization.", p.t.danger);
        }
        let ok = self.job.idle() && !d.managed;
        p.native_row("Remote Desktop", "Connect to and use this PC from another device using the Remote Desktop app", 0, Ctl::Switch(d.on), ok, M_ON);
        p.native_row("Require devices to use Network Level Authentication to connect (Recommended)", "", 1, Ctl::Switch(d.nla), ok, M_NLA);
        p.native_row("Remote Desktop port", "A new port is used after a restart", 1, Ctl::Edit(d.port.to_string()), ok, M_PORT);
        p.section("How to connect to this PC");
        p.native_row("PC name", "Use this name to connect from another device", 0, btn(&d.pc), !d.pc.is_empty(), M_COPY);
        p.nav_row("Connect to another PC", "Remote Desktop Connection", 0, Hot::Act(Action::Run("mstsc.exe".into())));
        p.section("Remote Desktop users");
        p.para("Administrators can always connect. Other users need to be in this list, and every user needs a password.", p.t.dim);
        for (i, u) in d.users.iter().enumerate() {
            p.native_row(&u.1, "", 0, btn("Remove"), self.job.idle(), M_USER + i as u32);
        }
        p.native_row("Add a user", "", 0, btn("Add"), self.job.idle(), M_ADD);
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let (on, nla, port, pc, user) = {
            let g = self.data.get();
            let Some(d) = &*g else { return };
            (d.on, d.nla, d.port, d.pc.clone(), d.users.get(id.wrapping_sub(M_USER) as usize).cloned())
        };
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match id {
            M_ON => {
                let q = if on { "Turn off Remote Desktop?\n\nYou won't be able to connect to this PC, and whoever is connected now is disconnected." } else { "Turn on Remote Desktop?\n\nYou and the users in the list below will be able to connect to this PC with their password." };
                if confirm(hwnd, "Remote Desktop", q) {
                    self.change(hwnd, args(&["rdp", if on { "0" } else { "1" }]));
                }
            }
            M_NLA => {
                if !nla || confirm(hwnd, "Remote Desktop", "Without Network Level Authentication anyone who reaches this PC gets to its sign-in screen before proving who they are.\n\nTurn it off?") {
                    self.change(hwnd, args(&["rdpnla", if nla { "0" } else { "1" }]));
                }
            }
            M_PORT => {
                let Some(s) = prompt(hwnd, "Remote Desktop", "Port (3389 is the usual one):", &port.to_string()) else { return };
                match s.trim().parse::<u32>() {
                    Ok(n) if n == port => {}
                    Ok(n) if n == 3389 || (1024..=65535).contains(&n) => self.change(hwnd, args(&["rdpport", &n.to_string()])),
                    _ => crate::dialogs::error(hwnd, "Enter 3389 or a number from 1024 to 65535."),
                }
            }
            M_COPY => {
                crate::fileops::set_clipboard_text(hwnd, &pc);
                info(hwnd, &format!("Copied: {pc}"));
            }
            M_ADD => {
                if let Some(n) = prompt(hwnd, "Remote Desktop users", "User name (or DOMAIN\\name):", "").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) {
                    self.change(hwnd, args(&["rdpuser+", &n]));
                }
            }
            _ => {
                if let Some((sid, name)) = user {
                    if confirm(hwnd, "Remote Desktop users", &format!("Remove {name} from the users who can connect? The account itself stays.")) {
                        self.change(hwnd, args(&["rdpuser-", &sid]));
                    }
                }
            }
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ About
type Rows = Vec<(&'static str, String)>;
struct AboutData {
    pc: String,
    model: String,
    domain: bool,
    device: Rows,
    windows: Rows,
    support: Rows,
    url: String,
}
fn about() -> AboutData {
    let si = sysdata::system_info();
    let nt = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", 0x100);
    let mut hw = vec![String::new(); 2];
    let mut serial = String::new();
    if let Some(s) = wmi("root\\cimv2") {
        hw = wmi_query(&s, "SELECT Manufacturer, Model FROM Win32_ComputerSystem", &["Manufacturer", "Model"]).and_then(|v| v.into_iter().next()).unwrap_or(hw);
        serial = wmi_query(&s, "SELECT SerialNumber FROM Win32_BIOS", &["SerialNumber"]).and_then(|v| v.into_iter().next()).map_or(serial, |r| r[0].trim().to_string());
    }
    // what a PC built from parts says
    let real = |s: &str| !s.is_empty() && !["to be filled", "default string", "system product", "system manufacturer", "system serial", "o.e.m."].iter().any(|x| s.to_lowercase().contains(x));
    let model = hw.iter().map(|s| s.trim()).filter(|s| real(s)).collect::<Vec<_>>().join(" ");
    let gpus: Vec<String> = Key::open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}", 0)
        .map(|k| k.subkeys().iter().filter(|(n, _)| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit())).filter_map(|(n, _)| k.sub(n)).map(|s| s.string("DriverDesc")).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    let mut gpus = gpus;
    gpus.sort();
    gpus.dedup();
    let (total, free) = drives().iter().filter(|d| !d.removable).fold((0, 0), |a, d| (a.0 + d.total, a.1 + d.free));
    let (digit, points) = unsafe { (GetSystemMetrics(94 /*SM_DIGITIZER*/), GetSystemMetrics(95 /*SM_MAXIMUMTOUCHES*/)) };
    let touch = match (digit & 0xc != 0, digit & 0x3 != 0) {
        (true, true) => format!("Pen and touch support with {points} touch points"),
        (true, false) => "Pen support".into(),
        (false, true) => format!("Touch support with {points} touch points"),
        _ => "No pen or touch input is available for this display".into(),
    };
    let tcp = Key::open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters", 0);
    let pending = tcp.map(|k| k.string("NV Hostname")).filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(&si.computer)).map(|n| format!("{n} (after a restart)")).unwrap_or_default();
    let ram = if si.ram_installed > 0 { format!("{} ({} usable)", fmt_size(si.ram_installed), fmt_size(si.ram_usable)) } else { fmt_size(si.ram_usable) };
    let id = reg_get_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\SQMClient", "MachineId").unwrap_or_default();
    let device = vec![
        ("Device name", si.computer.clone()),
        ("New device name", pending),
        ("Full device name", if si.full_name.eq_ignore_ascii_case(&si.computer) { String::new() } else { si.full_name.clone() }),
        ("Model", model.clone()),
        ("Processor", si.processor.clone()),
        ("Installed RAM", ram),
        ("Graphics card", gpus.join(", ")),
        ("Storage", format!("{} free of {}", fmt_size(free), fmt_size(total))),
        ("Device ID", id.trim_matches(|c| c == '{' || c == '}').to_string()),
        ("Product ID", si.product_id.clone()),
        ("System type", si.system_type.clone()),
        ("Pen and touch", touch),
        (if si.join_kind == "Domain" { "Domain" } else { "Workgroup" }, si.join_name.clone()),
    ];
    let installed = nt.as_ref().and_then(|k| k.dword("InstallDate")).map(|t| fmt_date_st(&filetime_to_local((t as u64 + 11_644_473_600) * 10_000_000))).unwrap_or_default();
    let pack = packs().into_iter().find(|p| p.name == "MicrosoftWindows.Client.CBS").map(|p| format!("Windows Feature Experience Pack {}", p.version)).unwrap_or_default();
    let windows = vec![("Edition", si.edition.clone()), ("Version", si.display_version.clone()), ("Installed on", installed), ("OS build", si.build.clone()), ("Serial number", if real(&serial) { serial } else { String::new() }), ("Experience", pack), ("Registered to", si.owner.clone())];
    let oem = Key::open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\OEMInformation", 0x100);
    let o = |v: &str| oem.as_ref().map(|k| k.string(v)).unwrap_or_default();
    let keep = |v: Rows| v.into_iter().filter(|x| !x.1.is_empty()).collect::<Rows>();
    let url = o("SupportURL");
    AboutData {
        pc: si.computer,
        model,
        domain: si.join_kind == "Domain",
        device: keep(device),
        windows: keep(windows),
        support: keep(vec![("Manufacturer", o("Manufacturer")), ("Phone number", o("SupportPhone")), ("Support hours", o("SupportHours"))]),
        url: if url.starts_with("http://") || url.starts_with("https://") { url } else { String::new() },
    }
}
fn pc_name_error(n: &str) -> Option<&'static str> {
    if n.is_empty() || n.len() > 15 {
        return Some("The name must have 1 to 15 characters.");
    }
    if !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || n.starts_with('-') || n.ends_with('-') {
        return Some("Use letters, numbers and hyphens (not at the start or end).");
    }
    n.bytes().all(|b| b.is_ascii_digit()).then_some("The name can't have only numbers.")
}
const B_NAME: u32 = 1;
const B_DEV: u32 = 2;
const B_WIN: u32 = 3;
struct About {
    data: Arc<Load<AboutData>>,
    job: Job,
}
impl Native for About {
    fn draw(&self, p: &mut Pen) {
        self.job.draw(p);
        let g = self.data.get();
        let Some(d) = &*g else { return p.para("Loading...", p.t.dim) };
        let run = |s: &str| Hot::Act(Action::Run(s.into()));
        p.native_row(&d.pc, &d.model, 0, btn("Rename this PC"), self.job.idle(), B_NAME);
        p.section("Device specifications");
        d.device.iter().for_each(|x| p.kv(x.0, &x.1));
        p.native_row("Copy the device specifications", "", 0, btn("Copy"), true, B_DEV);
        p.links_flow(&[("Domain or workgroup".into(), run("SystemPropertiesComputerName.exe")), ("System protection".into(), run("SystemPropertiesProtection.exe")), ("Advanced system settings".into(), run("SystemPropertiesAdvanced.exe"))], p.f.ui);
        p.section("Windows specifications");
        d.windows.iter().for_each(|x| p.kv(x.0, &x.1));
        p.native_row("Copy the Windows specifications", "", 0, btn("Copy"), true, B_WIN);
        p.links_flow(&[("Microsoft Services Agreement".into(), open("https://go.microsoft.com/fwlink/?linkid=246338")), ("Microsoft Software License Terms".into(), open(&sys32("license.rtf")))], p.f.ui);
        if !d.support.is_empty() || !d.url.is_empty() {
            p.section("Support");
            d.support.iter().for_each(|x| p.kv(x.0, &x.1));
            if !d.url.is_empty() {
                p.nav_row("Online support", &d.url, 0, open(&d.url));
            }
        }
        p.section("Related");
        p.nav_row("Product key and activation", "Change product key or upgrade your edition of Windows", 0, go("Activate2"));
        p.nav_row("Remote Desktop", "Control this device from another device", 0, go("SystemRemoteDesktop2"));
        p.nav_row("Device Manager", "Printers and other drivers, hardware properties", 0, run("mmc.exe devmgmt.msc"));
        p.nav_row("Device encryption", "Protect your files if the device is lost", 0, go("DeviceEncryption2"));
        p.nav_row("Storage", "", 0, go("StorageSenseStorageOverview"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let (pc, domain, text) = {
            let g = self.data.get();
            let Some(d) = &*g else { return };
            let rows = if id == B_WIN { &d.windows } else { &d.device };
            (d.pc.clone(), d.domain, rows.iter().map(|x| format!("{}\t{}", x.0, x.1)).collect::<Vec<_>>().join("\r\n"))
        };
        match id {
            B_DEV | B_WIN => crate::fileops::set_clipboard_text(hwnd, &text),
            // the domain has to agree: Windows' own dialog asks for its password
            B_NAME if domain => {
                shell_exec(hwnd, &sys32("SystemPropertiesComputerName.exe"), "", None, None);
            }
            B_NAME => {
                let Some(v) = form(hwnd, "Rename this PC", "You can use letters, numbers and hyphens. The new name is used after a restart.", vec![Field::text("New name:", &pc), Field::check("Restart now", false)], "Rename") else { return };
                let (name, restart) = (v[0].text().trim().to_string(), v[1].bool());
                if name.eq_ignore_ascii_case(&pc) {
                    return;
                }
                if let Some(e) = pc_name_error(&name) {
                    return crate::dialogs::error(hwnd, e);
                }
                if restart && !confirm(hwnd, "Rename this PC", "Your PC restarts after the change. Save your work first.\n\nContinue?") {
                    return;
                }
                let data = self.data.clone();
                self.job.run(hwnd, "Renaming this PC...", move || {
                    admin(&["rename", &name])?;
                    data.again(hwnd, about);
                    if restart { shutdown(&["/r", "/t", "0"]) } else { Ok(format!("After the next restart this PC is called {name}.")) }
                });
            }
            _ => {}
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ with administrator rights
/// The last argument is the file for the text.
pub fn elevated(args: &[String]) -> i32 {
    let Some((out, args)) = args.split_last() else { return 2 };
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = as_admin(&a);
    let (code, text) = match &r {
        Ok(t) => (0, t),
        Err(t) => (1, t),
    };
    // only a new file: an existing one could be a link to something else
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(out) {
        let _ = std::io::Write::write_all(&mut f, text.as_bytes());
    }
    code
}
fn as_admin(a: &[&str]) -> Result<String, String> {
    let ok = |b: bool| if b { Ok(String::new()) } else { Err("Windows didn't accept the change.".to_string()) };
    match a {
        ["shutdown", rest @ ..] => {
            let (code, t) = tool("shutdown.exe", rest);
            if code == 0 { Ok("Windows is restarting...".into()) } else { Err(last_lines(&t)) }
        }
        ["appdrive", d] if d.len() == 2 && d.ends_with(':') => {
            let d = d.to_uppercase();
            mta(move || set_app_drive(&d)).unwrap_or_else(|| Err("Something went wrong.".into()))
        }
        ["clean", keys @ ..] => Ok(keys.iter().filter(|k| ADMIN_JUNK.contains(k)).map(|k| clean(k)).sum::<u64>().to_string()),
        ["components"] => {
            let (code, t) = tool("dism.exe", &["/online", "/english", "/cleanup-image", "/startcomponentcleanup"]);
            if matches!(code, 0 | 3010) { Ok("Windows' components were cleaned up.".into()) } else { Err(format!("The clean-up failed. {}", last_lines(&t))) }
        }
        ["label", d, name] if d.len() == 1 && d.as_bytes()[0].is_ascii_alphabetic() => {
            if unsafe { SetVolumeLabelW(wz(&format!("{d}:\\")).as_ptr(), wz(name).as_ptr()) } != 0 { Ok(String::new()) } else { Err(last_error()) }
        }
        ["features"] => dism_features(),
        [op @ ("feature+" | "feature-"), id] if id.contains('~') && id.chars().all(|c| c.is_ascii_alphanumeric() || "~.-_".contains(c)) => {
            let verb = if *op == "feature+" { "/add-capability" } else { "/remove-capability" };
            let (code, t) = tool("dism.exe", &["/online", "/english", verb, &format!("/capabilityname:{id}"), "/norestart"]);
            let msg = match code {
                0 => "done.",
                3010 => "done. Restart the PC to finish.",
                _ => return Err(format!("Windows couldn't do it. {}", last_lines(&t))),
            };
            Ok(format!("{msg}\n{}", dism_features().unwrap_or_default()))
        }
        // documented; Windows restarts by itself
        ["goback"] => {
            let (code, t) = tool("dism.exe", &["/online", "/english", "/quiet", "/initiate-osuninstall"]);
            if matches!(code, 0 | 3010) { Ok("Windows restarts to go back to the previous version.".into()) } else { Err(format!("Windows can't go back to the previous version. {}", last_lines(&t))) }
        }
        ["qmr"] => Ok(qmr_text(parse_qmr(&qmr_read()?))),
        ["qmr", v] => qmr_write(qmr_from(v).ok_or("Bad settings.")?),
        ["mitigation", n @ ("1" | "2" | "3" | "4")] => ok(set_dword(HKEY_LOCAL_MACHINE, MITIGATION, "UserPreference", num(n) as u32)),
        ["fix", key] => fix(key),
        ["activate"] => {
            com_init();
            activate()
        }
        ["rdp", v @ ("0" | "1")] => {
            let on = *v == "1";
            if !set_dword(HKEY_LOCAL_MACHINE, TS, "fDenyTSConnections", !on as u32) {
                return ok(false);
            }
            let port = reg_get_dword(HKEY_LOCAL_MACHINE, TS_TCP, "PortNumber").unwrap_or(3389);
            if !rdp_firewall(on, port) && on {
                return Ok("Remote Desktop is on, but Windows Firewall couldn't be opened for it.".into());
            }
            Ok(String::new())
        }
        ["rdpnla", v @ ("0" | "1")] => ok(set_dword(HKEY_LOCAL_MACHINE, TS_TCP, "UserAuthentication", num(v) as u32)),
        ["rdpport", n] => {
            let port = n.parse::<u32>().ok().filter(|&p| p == 3389 || (1024..=65535).contains(&p)).ok_or("Bad port.")?;
            if !set_dword(HKEY_LOCAL_MACHINE, TS_TCP, "PortNumber", port) {
                return ok(false);
            }
            if reg_get_dword(HKEY_LOCAL_MACHINE, TS, "fDenyTSConnections") == Some(0) {
                rdp_firewall(true, port);
            }
            Ok(format!("Remote Desktop uses port {port} after the next restart."))
        }
        ["rdpuser+", name] => rdp_member(true, name),
        ["rdpuser-", sid] => rdp_member(false, sid),
        ["rename", name] if pc_name_error(name).is_none() => {
            // 5: ComputerNamePhysicalDnsHostname (sets the NetBIOS name too)
            if unsafe { SetComputerNameExW(5, wz(name).as_ptr()) } != 0 { Ok(String::new()) } else { Err(last_error()) }
        }
        _ => Err("Unknown request.".into()),
    }
}
