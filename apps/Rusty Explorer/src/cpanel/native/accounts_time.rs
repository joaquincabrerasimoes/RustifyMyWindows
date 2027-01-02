//! Accounts, and Time & language. Every page is a `Pg`: `read` collects its data on a
//! thread, `draw` paints it, and `act` asks what is needed on the UI thread and returns
//! the work to do on a thread, after which the data is read again.
//! Passwords are only asked for in the process that uses them: never in a command line or a log.
use super::*;
use crate::cpanel::sysdata::Key;
use crate::dialogs::{self, Field};
use crate::gfx;
use crate::quick::winrt::{self, HStr};
use core::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

pub(super) type Job = Option<Box<dyn FnOnce() + Send>>;
type Res = Result<(), String>;

struct Pg<T> {
    d: Load<T>,
    read: fn() -> T,
    draw: fn(&T, &mut Pen),
    act: fn(&T, u32, HWND, i32, i32) -> Job,
    /// Generic rows this part has; None = it has the whole page.
    hide: Option<&'static [&'static str]>,
}
impl<T: Clone + Send + 'static> Native for Pg<T> {
    fn draw(&self, p: &mut Pen) {
        match &*self.d.get() {
            Some(d) => (self.draw)(d, p),
            None => p.para(tr!("Loading..."), p.t.dim),
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        // a copy: a dialog must not hold the lock, the page is painted under it
        let Some(d) = self.d.get().clone() else { return };
        if let Some(job) = (self.act)(&d, id, hwnd, x, y) {
            let read = self.read;
            self.d.again(hwnd, move || {
                job();
                read()
            });
        }
    }
    fn hides(&self, id: &str) -> bool {
        self.hide.is_some_and(|h| h.contains(&id))
    }
    fn replaces(&self) -> bool {
        self.hide.is_none()
    }
}
pub(super) fn pg<T: Clone + Send + 'static>(hwnd: HWND, hide: Option<&'static [&'static str]>, read: fn() -> T, draw: fn(&T, &mut Pen), act: fn(&T, u32, HWND, i32, i32) -> Job) -> Option<Box<dyn Native>> {
    Some(Box::new(Pg { d: Load::new(hwnd, read), read, draw, act, hide }))
}

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    match key {
        "AccountsPicture2" => pg(hwnd, None, read_me, draw_info, act_info),
        "AccountsEmailApp2" => pg(hwnd, None, read_mail, draw_mail, no_act),
        "SignInOptions2" => pg(hwnd, None, read_signin, draw_signin, act_signin),
        "Workplace" | "WorkAccess2" => pg(hwnd, None, read_work, draw_work, act_work),
        "Provisioning" => pg(hwnd, None, read_packages, draw_packages, act_packages),
        "SecureAssessment2" => pg(hwnd, None, read_test, draw_test, act_test),
        "AccountsYourFamilyGroup2" => pg(hwnd, None, read_users, draw_family, act_users),
        "AccountsOtherUsers2" | "AccountsUsers2" => pg(hwnd, None, read_users, draw_users, act_users),
        "AccountsLockdownAtomicConfiguration2" => pg(hwnd, None, || (), draw_kiosk, no_act),
        // the switches are in Microsoft's cloud store: only its own code reads them
        "AccountsSync2" => pg(hwnd, Some(&[]), read_me, draw_sync, no_act),
        "PasskeysManagement" => pg(hwnd, None, read_passkeys, draw_passkeys, act_passkeys),
        "TimeRegionDateTime" => pg(hwnd, None, read_time, draw_time, act_time),
        "TimeRegionLanguage" => pg(hwnd, None, read_lang, draw_lang, act_lang),
        // a sub-page of our own: "LanguageOptions/<tag>"
        _ if key.starts_with(LANG_PAGE) => {
            let tag = key[LANG_PAGE.len()..].to_string();
            valid_tag(&tag).then(|| Box::new(LangOptions { d: Load::new(hwnd, { let t = tag.clone(); move || read_options(&t) }), tag }) as Box<dyn Native>)
        }
        "TimeRegionRegionAdvanced" => pg(hwnd, None, || read_fmt(DATE_FMT), draw_fmt_date, |d, i, h, x, y| act_fmt(DATE_FMT, d, i, h, x, y)),
        "TimeRegionLanguageNumberFormat" => pg(hwnd, None, || read_fmt(NUM_FMT), draw_fmt_num, |d, i, h, x, y| act_fmt(NUM_FMT, d, i, h, x, y)),
        "TimeRegionLanguageCurrencyFormat" => pg(hwnd, None, || read_fmt(CUR_FMT), draw_fmt_cur, |d, i, h, x, y| act_fmt(CUR_FMT, d, i, h, x, y)),
        "TimeRegionSpelling2" => pg(hwnd, None, read_typing, draw_typing, act_typing),
        "TimeLanguageKeyboard" => pg(hwnd, None, || (read_lang(), read_typing()), draw_keyboards, act_keyboards),
        "TimeRegionKeyboardAdvanced" => pg(hwnd, None, read_kbadv, draw_kbadv, act_kbadv),
        "TimeRegionKeyboardInsights" => pg(hwnd, Some(&["SystemSettings_Keyboard_Insights_Enabled"]), read_typing, draw_insights, act_typing),
        "Speech" => pg(hwnd, Some(&["SystemSettings_Speech_TextToSpeechVoice", "SystemSettings_Speech_TextToSpeechPreviewButton", "SystemSettings_Speech_AddVoicesButton", "SystemSettings_Speech_InstalledVoices"]), read_speech, draw_speech, act_speech),
        _ => None,
    }
}
fn no_act<T>(_: &T, _: u32, _: HWND, _: i32, _: i32) -> Job {
    None
}

// ------------------------------------------------------------------ Windows API
#[link(name = "netapi32", kind = "raw-dylib")]
extern "system" {
    fn NetUserEnum(server: *const u16, level: u32, filter: u32, buf: *mut *mut u8, max: u32, read: *mut u32, total: *mut u32, resume: *mut u32) -> u32;
    fn NetUserGetInfo(server: *const u16, name: *const u16, level: u32, buf: *mut *mut u8) -> u32;
    fn NetUserSetInfo(server: *const u16, name: *const u16, level: u32, buf: *const c_void, err: *mut u32) -> u32;
    fn NetUserAdd(server: *const u16, level: u32, buf: *const c_void, err: *mut u32) -> u32;
    fn NetUserDel(server: *const u16, name: *const u16) -> u32;
    fn NetUserChangePassword(domain: *const u16, user: *const u16, old: *const u16, new: *const u16) -> u32;
    fn NetLocalGroupGetMembers(server: *const u16, group: *const u16, level: u32, buf: *mut *mut u8, max: u32, read: *mut u32, total: *mut u32, resume: *mut usize) -> u32;
    fn NetLocalGroupAddMembers(server: *const u16, group: *const u16, level: u32, buf: *const c_void, n: u32) -> u32;
    fn NetLocalGroupDelMembers(server: *const u16, group: *const u16, level: u32, buf: *const c_void, n: u32) -> u32;
    fn NetGetJoinInformation(server: *const u16, name: *mut *mut u16, status: *mut u32) -> u32;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn ConvertStringSidToSidW(s: *const u16, sid: *mut *mut c_void) -> BOOL;
    fn LookupAccountSidW(sys: *const u16, sid: *const c_void, name: *mut u16, n: *mut u32, domain: *mut u16, dn: *mut u32, kind: *mut u32) -> BOOL;
    fn GetLengthSid(sid: *const c_void) -> u32;
}
#[link(name = "userenv", kind = "raw-dylib")]
extern "system" {
    fn DeleteProfileW(sid: *const u16, path: *const u16, computer: *const u16) -> BOOL;
}
#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    fn GetPwrCapabilities(caps: *mut [u8; 128]) -> u8;
    fn PowerGetActiveScheme(root: HKEY, active: *mut *mut GUID) -> u32;
    fn PowerReadACValueIndex(root: HKEY, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn SetLocalTime(t: *const SYSTEMTIME) -> BOOL;
    fn SetLocaleInfoW(lcid: u32, kind: u32, data: *const u16) -> BOOL;
    fn GetUserDefaultGeoName(name: *mut u16, n: i32) -> i32;
    fn ResolveLocaleName(name: *const u16, out: *mut u16, n: i32) -> i32;
    fn SetUserGeoName(name: *const u16) -> BOOL;
    fn GetGeoInfoEx(name: *const u16, kind: u32, data: *mut u16, n: i32) -> i32;
    fn GetGeoInfoW(id: i32, kind: u32, data: *mut u16, n: i32, lang: u16) -> i32;
    fn EnumSystemGeoNames(class: u32, f: unsafe extern "system" fn(*const u16, LPARAM) -> BOOL, data: LPARAM) -> BOOL;
    fn EnumSystemLocalesEx(f: unsafe extern "system" fn(*const u16, u32, LPARAM) -> BOOL, flags: u32, data: LPARAM, r: *mut c_void) -> BOOL;
    fn EnumDateFormatsExEx(f: unsafe extern "system" fn(*const u16, u32, LPARAM) -> BOOL, locale: *const u16, flags: u32, data: LPARAM) -> BOOL;
    fn EnumTimeFormatsEx(f: unsafe extern "system" fn(*const u16, LPARAM) -> BOOL, locale: *const u16, flags: u32, data: LPARAM) -> BOOL;
    fn EnumCalendarInfoExEx(f: unsafe extern "system" fn(*const u16, u32, *const u16, LPARAM) -> BOOL, locale: *const u16, cal: u32, r: *const u16, kind: u32, data: LPARAM) -> BOOL;
}
#[repr(C)]
struct OPENFILENAMEW {
    size: u32,
    owner: HWND,
    inst: isize,
    filter: *const u16,
    custom: *mut u16,
    max_custom: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    title_buf: *mut u16,
    max_title: u32,
    dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    ext_offset: u16,
    def_ext: *const u16,
    data: isize,
    hook: usize,
    template: *const u16,
    reserved: *mut c_void,
    reserved2: u32,
    flags_ex: u32,
}
#[link(name = "comdlg32", kind = "raw-dylib")]
extern "system" {
    fn GetOpenFileNameW(o: *mut OPENFILENAMEW) -> BOOL;
}

// ------------------------------------------------------------------ helpers
const POL_SYSTEM: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System";
const WINLOGON: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon";
const HKEY_USERS: HKEY = 0x8000_0003u32 as i32 as isize;
const REG_MULTI: u32 = 7;

pub(super) fn reg_set(root: HKEY, key: &str, name: &str, kind: u32, data: &[u8]) -> bool {
    reg_set_opt(root, key, name, kind, data, 0)
}
/// `opt` 4 = REG_OPTION_BACKUP_RESTORE: for keys only SYSTEM may write (with `restore_rights`).
fn reg_set_opt(root: HKEY, key: &str, name: &str, kind: u32, data: &[u8], opt: u32) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, null(), opt, KEY_WRITE, null_mut(), &mut k, null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(name).as_ptr(), 0, kind, data.as_ptr(), data.len() as u32);
        RegCloseKey(k);
        r == 0
    }
}
pub(super) fn set_dword(root: HKEY, key: &str, name: &str, v: u32) -> bool {
    reg_set(root, key, name, REG_DWORD, &v.to_le_bytes())
}
fn get_multi(root: HKEY, key: &str, name: &str) -> Vec<String> {
    let b = reg_get_binary(root, key, name).unwrap_or_default();
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    u.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}
fn set_multi(root: HKEY, key: &str, name: &str, v: &[String]) -> bool {
    let mut b: Vec<u8> = v.iter().flat_map(|s| wz(s)).flat_map(|c| c.to_le_bytes()).collect();
    b.extend([0, 0]);
    reg_set(root, key, name, REG_MULTI, &b)
}
/// Names of a key's DWORD values.
fn dword_names(root: HKEY, key: &str) -> Vec<(String, u32)> {
    let mut out = vec![];
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return out;
        }
        for i in 0..1000 {
            let (mut name, mut n, mut t, mut data, mut dn) = ([0u16; 512], 512u32, 0u32, [0u8; 1024], 1024u32);
            match RegEnumValueW(k, i, name.as_mut_ptr(), &mut n, null_mut(), &mut t, data.as_mut_ptr(), &mut dn) {
                0 if t == REG_DWORD => out.push((from_wz(&name), u32::from_le_bytes([data[0], data[1], data[2], data[3]]))),
                0 | 234 /*ERROR_MORE_DATA*/ => {}
                _ => break,
            }
        }
        RegCloseKey(k);
    }
    out
}

pub(super) fn tool_path(exe: &str) -> String {
    expand_env(&format!("%SystemRoot%\\System32\\{exe}"))
}
/// Run a program of System32 without a window: exit code.
fn tool(exe: &str, args: &[&str]) -> Option<i32> {
    let mut c = std::process::Command::new(tool_path(exe));
    c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/);
    c.status().ok()?.code()
}
/// `elevated` below; failures were already shown there.
fn admin(args: &[&str]) -> bool {
    run_elevated("accounts_time", args)
}
pub(super) fn job(f: impl FnOnce() + Send + 'static) -> Job {
    Some(Box::new(f))
}
/// A job that is only an elevated step.
fn admin_job(args: &[&str]) -> Job {
    let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    job(move || {
        admin(&v.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    })
}
/// A long list in a dialog (a menu is better up to 30 choices or so).
fn pick(hwnd: HWND, title: &str, label: &str, opts: &[String], cur: Option<usize>) -> Option<usize> {
    if opts.is_empty() {
        return None;
    }
    let v = dialogs::form(hwnd, title, "", vec![Field::choice(label, opts.to_vec(), cur.unwrap_or(0))], "OK")?;
    Some(v[0].index()).filter(|&i| i < opts.len() && Some(i) != cur)
}
fn link(s: &str, h: Hot) -> (String, Hot) {
    (s.to_string(), h)
}
/// A page only Windows' own Settings app has.
pub(super) fn windows(uri: &str) -> Hot {
    Hot::Act(Action::WindowsSettings(uri.into()))
}
fn run(cmd: &str) -> Hot {
    Hot::Act(Action::Run(cmd.into()))
}
fn browse(hwnd: HWND, title: &str, filter: &str) -> Option<String> {
    let f: Vec<u16> = filter.split('|').flat_map(wz).chain(Some(0)).collect();
    let (mut file, t) = (vec![0u16; 4096], wz(title));
    let mut o: OPENFILENAMEW = zeroed();
    o.size = std::mem::size_of::<OPENFILENAMEW>() as u32;
    o.owner = hwnd;
    o.filter = f.as_ptr();
    o.file = file.as_mut_ptr();
    o.max_file = file.len() as u32;
    let dir = known_folder(&folders::PICTURES).map(|d| wz(&d));
    if let Some(d) = &dir {
        o.dir = d.as_ptr();
    }
    o.title = t.as_ptr();
    o.flags = 0x0008_0000 | 0x1000 | 0x800 | 0x8 | 0x4; // explorer, file and path must exist, keep the folder, no read-only box
    (unsafe { GetOpenFileNameW(&mut o) } != 0).then(|| from_wz(&file)).filter(|s| !s.is_empty())
}
/// Overwrite a password in memory.
fn wipe<T: Copy + Default>(v: &mut [T]) {
    for x in v {
        unsafe { std::ptr::write_volatile(x, T::default()) };
    }
}
struct Secret(Vec<u16>);
impl Secret {
    fn new(s: String) -> Secret {
        let mut b = s.into_bytes();
        let r = Secret(wz(std::str::from_utf8(&b).unwrap_or("")));
        wipe(&mut b);
        r
    }
    fn is_empty(&self) -> bool {
        self.0.len() < 2
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
fn enable_privilege(name: &str) {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES, &mut tok) == 0 {
            return;
        }
        let mut tp: TOKEN_PRIVILEGES = zeroed();
        tp.PrivilegeCount = 1;
        tp.Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(null(), wz(name).as_ptr(), &mut tp.Luid) != 0 {
            AdjustTokenPrivileges(tok, 0, &tp, 0, null_mut(), null_mut());
        }
        CloseHandle(tok);
    }
}
fn restore_rights() {
    enable_privilege("SeBackupPrivilege");
    enable_privilege("SeRestorePrivilege");
}

// ------------------------------------------------------------------ users
#[derive(Clone, Debug, Default)]
struct User {
    name: String,
    full: String,
    sid: String,
    flags: u32,
    admin: bool,
    /// Address of the Microsoft account it signs in with.
    ms: Option<String>,
}
const UF_DISABLED: u32 = 2;
impl User {
    fn on(&self) -> bool {
        self.flags & UF_DISABLED == 0
    }
    fn shown(&self) -> &str {
        if self.full.is_empty() { &self.name } else { &self.full }
    }
    fn builtin(&self) -> bool {
        self.sid.ends_with("-500") || self.sid.ends_with("-501")
    }
    fn kind(&self) -> &'static str {
        if self.admin { tr!("Administrator") } else { tr!("Standard user") }
    }
}

unsafe fn sid_text(sid: *mut c_void) -> String {
    let mut p: *mut u16 = null_mut();
    if sid.is_null() || ConvertSidToStringSidW(sid, &mut p) == 0 || p.is_null() {
        return String::new();
    }
    let s = from_ptr(p);
    LocalFree(p as isize);
    s
}
/// Call `f` with the binary form of a SID.
fn with_sid<R>(sid: &str, f: impl FnOnce(*mut c_void) -> R) -> Option<R> {
    unsafe {
        let mut p: *mut c_void = null_mut();
        if ConvertStringSidToSidW(wz(sid).as_ptr(), &mut p) == 0 || p.is_null() {
            return None;
        }
        let r = f(p);
        LocalFree(p as isize);
        Some(r)
    }
}
fn my_sid() -> String {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return String::new();
        }
        let (mut buf, mut n) = ([0u64; 32], 0u32);
        let ok = GetTokenInformation(tok, 1 /*TokenUser*/, buf.as_mut_ptr() as *mut c_void, 256, &mut n);
        CloseHandle(tok);
        if ok == 0 { String::new() } else { sid_text(buf[0] as *mut c_void) }
    }
}
/// A local group's name in this Windows' language.
fn group_name(sid: &str) -> Option<String> {
    with_sid(sid, |p| unsafe {
        let (mut name, mut n, mut dom, mut dn, mut kind) = ([0u16; 256], 256u32, [0u16; 256], 256u32, 0u32);
        (LookupAccountSidW(null(), p, name.as_mut_ptr(), &mut n, dom.as_mut_ptr(), &mut dn, &mut kind) != 0).then(|| from_wz(&name))
    })?
}
const ADMINS: &str = "S-1-5-32-544";
const USERS: &str = "S-1-5-32-545";

fn members(group: &str) -> Vec<String> {
    let Some(g) = group_name(group) else { return vec![] };
    unsafe {
        let (mut buf, mut n, mut total) = (null_mut(), 0u32, 0u32);
        let r = NetLocalGroupGetMembers(null(), wz(&g).as_ptr(), 0, &mut buf, u32::MAX, &mut n, &mut total, null_mut());
        if buf.is_null() {
            return vec![];
        }
        let v = if r == 0 { std::slice::from_raw_parts(buf as *const *mut c_void, n as usize).iter().map(|&s| sid_text(s)).collect() } else { vec![] };
        NetApiBufferFree(buf as *mut c_void);
        v
    }
}
fn set_member(group: &str, sid: &str, on: bool) -> u32 {
    let Some(g) = group_name(group) else { return 1 };
    with_sid(sid, |p| unsafe {
        let info = [p]; // LOCALGROUP_MEMBERS_INFO_0
        let g = wz(&g);
        let r = if on { NetLocalGroupAddMembers(null(), g.as_ptr(), 0, info.as_ptr() as *const c_void, 1) } else { NetLocalGroupDelMembers(null(), g.as_ptr(), 0, info.as_ptr() as *const c_void, 1) };
        // already as asked
        if matches!(r, 1378 | 1377) { 0 } else { r }
    })
    .unwrap_or(1)
}

#[repr(C)]
struct UserInfo23 {
    name: *const u16,
    full: *const u16,
    comment: *const u16,
    flags: u32,
    sid: *mut c_void,
}
#[repr(C)]
struct UserInfo24 {
    internet: BOOL,
    flags: u32,
    provider: *const u16,
    principal: *const u16,
    sid: *mut c_void,
}
fn users() -> Vec<User> {
    let admins = members(ADMINS);
    let mut out = vec![];
    unsafe {
        let (mut buf, mut n, mut total, mut resume) = (null_mut(), 0u32, 0u32, 0u32);
        NetUserEnum(null(), 0, 2 /*FILTER_NORMAL_ACCOUNT*/, &mut buf, u32::MAX, &mut n, &mut total, &mut resume);
        if buf.is_null() {
            return out;
        }
        for &name in std::slice::from_raw_parts(buf as *const *const u16, n as usize) {
            let mut b = null_mut();
            if NetUserGetInfo(null(), name, 23, &mut b) != 0 || b.is_null() {
                continue;
            }
            let i = &*(b as *const UserInfo23);
            let mut u = User { name: from_ptr(i.name), full: from_ptr(i.full), sid: sid_text(i.sid), flags: i.flags, ..Default::default() };
            NetApiBufferFree(b as *mut c_void);
            let mut b = null_mut();
            if NetUserGetInfo(null(), name, 24, &mut b) == 0 && !b.is_null() {
                let i = &*(b as *const UserInfo24);
                if i.internet != 0 {
                    u.ms = Some(from_ptr(i.principal));
                }
                NetApiBufferFree(b as *mut c_void);
            }
            u.admin = admins.contains(&u.sid);
            // DefaultAccount and the Application Guard account belong to Windows
            if !u.sid.ends_with("-503") && !u.sid.ends_with("-504") {
                out.push(u);
            }
        }
        NetApiBufferFree(buf as *mut c_void);
    }
    out
}
/// Another enabled administrator besides `sid`.
fn other_admin(users: &[User], sid: &str) -> bool {
    users.iter().any(|u| u.admin && u.on() && u.sid != sid)
}
fn net_error(e: u32) -> String {
    match e {
        5 => tr!("You don't have permission to do this.").into(),
        86 | 1326 => tr!("The current password isn't right.").into(),
        1325 | 2245 => tr!("The new password doesn't meet this PC's rules (length, complexity or history). Try another one.").into(),
        1907 | 2243 | 1331 => tr!("This account's password can't be changed now.").into(),
        1909 => tr!("The account is locked after too many wrong passwords. Try again later.").into(),
        2224 => tr!("There is already an account with this name.").into(),
        2223 | 1379 => tr!("There is already a group with this name.").into(),
        2202 => tr!("This user name can't be used.").into(),
        2221 => tr!("The account no longer exists.").into(),
        2351 => tr!("This user name can't be used.").into(),
        _ => format!("{} ({e})", error_text(e)),
    }
}
fn profile_path(sid: &str) -> Option<String> {
    reg_get_string(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList\\{sid}"), "ProfileImagePath")
}
/// Its part of the registry is loaded: signed in, or running something.
fn signed_in(sid: &str) -> bool {
    Key::open(HKEY_USERS, sid, 0).is_some()
}

// ---- password
const SEE_PASSWORD_RULES: &str = "Leave the new password empty to sign in without one. An account without a password can be used by anyone at this PC.";

/// Ask for a new password twice.
fn new_password(hwnd: HWND, title: &str, intro: &str, old: bool) -> Option<(Secret, Secret)> {
    loop {
        let mut f = vec![];
        if old {
            f.push(Field::password(tr!("Current password (empty if there is none)"), ""));
        }
        f.push(Field::password(tr!("New password"), ""));
        f.push(Field::password(tr!("Confirm password"), ""));
        f.push(Field::Note(SEE_PASSWORD_RULES.into()));
        let v = dialogs::form(hwnd, title, intro, f, tr!("Save"))?;
        let mut s = v.into_iter().map(|x| match x {
            dialogs::Value::Text(t) => Secret::new(t),
            _ => Secret(vec![0]),
        });
        let cur = if old { s.next()? } else { Secret(vec![0]) };
        let (a, b) = (s.next()?, s.next()?);
        if a.0 == b.0 {
            return Some((cur, a));
        }
        dialogs::error(hwnd, tr!("The passwords don't match. Try again."));
    }
}
fn change_password(hwnd: HWND, u: &User) -> Job {
    let (old, new) = new_password(hwnd, tr!("Change your password"), &tf!("Account: {0}", u.shown()), true)?;
    if new.is_empty() && !dialogs::confirm(hwnd, tr!("Change your password"), tr!("Remove the password?\n\nAnyone will be able to sign in to your account at this PC.")) {
        return None;
    }
    let name = u.name.clone();
    job(move || {
        // this PC, whatever domain it is in
        let pc = wz(&std::env::var("COMPUTERNAME").unwrap_or_else(|_| ".".into()));
        let r = unsafe { NetUserChangePassword(pc.as_ptr(), wz(&name).as_ptr(), old.0.as_ptr(), new.0.as_ptr()) };
        drop((old, new));
        if r == 0 {
            dialogs::info(hwnd, tr!("Your password was changed."));
        } else {
            dialogs::error(hwnd, &tf!("Couldn't change the password.\n{0}", net_error(r)));
        }
    })
}

// ------------------------------------------------------------------ your info
#[derive(Clone)]
struct Me {
    user: Option<User>,
    name: String,
    /// 192 x 192 premultiplied BGRA.
    pic: Option<Arc<Vec<u8>>>,
    /// The file of the picture.
    path: Option<String>,
}
const PIC: u32 = 192;
const PIC_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users";
const PIC_SIZES: [u32; 11] = [32, 40, 48, 64, 96, 192, 208, 240, 424, 448, 1080];

fn read_me() -> Me {
    let sid = my_sid();
    let user = users().into_iter().find(|u| u.sid == sid);
    let key = format!("{PIC_KEY}\\{sid}");
    let path = [240, 448, 208, 192, 1080, 96].iter().find_map(|n| reg_get_string(HKEY_LOCAL_MACHINE, &key, &format!("Image{0}", n)).filter(|p| path_exists(p)));
    let path = path.unwrap_or_else(|| expand_env("%ProgramData%\\Microsoft\\User Account Pictures\\user-192.png"));
    Me { name: user.as_ref().map_or_else(user_name, |u| u.shown().to_string()), user, pic: decode_square(&path, PIC).map(Arc::new), path: Some(path) }
}
/// The user's full name and round picture, `px` wide, for Start. It may ask a server: not on the UI thread.
pub fn user_card(px: i32) -> (String, Option<crate::thumbs::Thumb>) {
    com_init();
    let me = read_me();
    let name = if me.user.is_some() { me.name } else { directory_name().unwrap_or(me.name) };
    let pic = me.path.and_then(|p| decode_square(&p, px.max(1) as u32)).map(|b| crate::thumbs::from_pixels(px.max(1), px.max(1), &b).round());
    (name, pic)
}
/// The full name of an account of a company, which this PC's list of users doesn't have.
fn directory_name() -> Option<String> {
    type Get = unsafe extern "system" fn(i32, *mut u16, *mut u32) -> u8;
    let p = dynproc("secur32.dll", b"GetUserNameExW\0")?;
    let (mut buf, mut n) = ([0u16; 512], 512u32);
    let ok = unsafe { std::mem::transmute::<*const c_void, Get>(p)(3 /*NameDisplay*/, buf.as_mut_ptr(), &mut n) } != 0;
    ok.then(|| from_wz(&buf)).filter(|s| !s.is_empty())
}
fn com_new(clsid: &GUID, iid: &GUID, ctx: u32) -> Option<Com> {
    let mut p = null_mut();
    (unsafe { CoCreateInstance(clsid, null_mut(), ctx, iid, &mut p) } == 0 && !p.is_null()).then(|| Com(p))
}
/// The middle square of a picture, scaled to `side`: premultiplied BGRA.
fn decode_square(path: &str, side: u32) -> Option<Vec<u8>> {
    const WIC: GUID = guid(0xCACAF262, 0x9370, 0x4615, [0xA1, 0x3B, 0x9F, 0x55, 0x39, 0xDA, 0x4C, 0x0A]);
    const IWIC: GUID = guid(0xEC5EC8A9, 0xC395, 0x4314, [0x9C, 0x77, 0x54, 0xD7, 0xA9, 0x35, 0xFF, 0x70]);
    const PBGRA: GUID = guid(0x6FDDC324, 0x4E03, 0x4BFE, [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x10]);
    type Decoder = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, u32, u32, *mut *mut c_void) -> HRESULT;
    type Frame = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
    type Make = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type Convert = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, u32, *mut c_void, f64, u32) -> HRESULT;
    type Scale = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> HRESULT;
    type Clip = unsafe extern "system" fn(*mut c_void, *mut c_void, *const [i32; 4]) -> HRESULT;
    type Size = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> HRESULT;
    type Copy = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> HRESULT;
    unsafe {
        let f = com_new(&WIC, &IWIC, CLSCTX_INPROC_SERVER)?;
        let mut p = null_mut();
        let ok = |r: HRESULT, p: *mut c_void| (r == 0 && !p.is_null()).then(|| Com(p));
        let dec = ok(f.f::<Decoder>(3)(f.0, wz(path).as_ptr(), null(), 0x8000_0000 /*GENERIC_READ*/, 1, &mut p), p)?;
        let frame = ok(dec.f::<Frame>(13)(dec.0, 0, &mut p), p)?;
        let (mut w, mut h) = (0u32, 0u32);
        if frame.f::<Size>(3)(frame.0, &mut w, &mut h) != 0 || w == 0 || h == 0 {
            return None;
        }
        let conv = ok(f.f::<Make>(10)(f.0, &mut p), p)?;
        if conv.f::<Convert>(8)(conv.0, frame.0, &PBGRA, 0, null_mut(), 0.0, 0) != 0 {
            return None;
        }
        let q = w.min(h);
        let clip = ok(f.f::<Make>(12)(f.0, &mut p), p)?;
        if clip.f::<Clip>(8)(clip.0, conv.0, &[((w - q) / 2) as i32, ((h - q) / 2) as i32, q as i32, q as i32]) != 0 {
            return None;
        }
        let scaler = ok(f.f::<Make>(11)(f.0, &mut p), p)?;
        if scaler.f::<Scale>(8)(scaler.0, clip.0, side, side, 3 /*Fant*/) != 0 {
            return None;
        }
        let mut px = vec![0u8; (side * side * 4) as usize];
        (scaler.f::<Copy>(7)(scaler.0, null(), side * 4, px.len() as u32, px.as_mut_ptr()) == 0).then_some(px)
    }
}
/// The user's picture as a circle, and who they are beside it.
fn draw_me(m: &Me, p: &mut Pen) {
    let side = p.s(88);
    let (x, y) = (p.x, p.y);
    if let Some(px) = &m.pic {
        let bg = [(p.t.bg >> 16) as u8, (p.t.bg >> 8) as u8, p.t.bg as u8];
        let (mut out, c) = (px.to_vec(), PIC as f32 / 2.0);
        for (i, q) in out.chunks_exact_mut(4).enumerate() {
            let (dx, dy) = ((i as u32 % PIC) as f32 + 0.5 - c, (i as u32 / PIC) as f32 + 0.5 - c);
            let k = (c - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            let a = k * q[3] as f32 / 255.0;
            for j in 0..3 {
                q[j] = (q[j] as f32 * k + bg[j] as f32 * (1.0 - a)).min(255.0) as u8;
            }
        }
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: PIC as i32, biHeight: -(PIC as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
        unsafe {
            SetStretchBltMode(p.dc, HALFTONE);
            StretchDIBits(p.dc, x, y, side, side, 0, 0, PIC as i32, PIC as i32, out.as_ptr() as *const c_void, &bi, 0, SRCCOPY);
        }
    }
    let (tx, right) = (x + side + p.s(20), p.x + p.w);
    gfx::label(p.dc, &m.name, &gfx::rc(tx, y + p.s(8), right, y + p.s(36)), p.t.text, p.f.title);
    let (what, kind) = match &m.user {
        Some(u) => (u.ms.clone().unwrap_or_else(|| tr!("Local account").into()), u.kind()),
        None => (tr!("Work or school account").into(), ""),
    };
    gfx::label(p.dc, &what, &gfx::rc(tx, y + p.s(36), right, y + p.s(58)), p.t.dim, p.f.ui);
    gfx::label(p.dc, kind, &gfx::rc(tx, y + p.s(58), right, y + p.s(80)), p.t.dim, p.f.ui);
    p.y += side + p.s(12);
}
fn draw_info(m: &Me, p: &mut Pen) {
    draw_me(m, p);
    p.section(tr!("Adjust your photo"));
    p.nav_row(tr!("Take a photo"), tr!("Opens the camera. Choose the photo here afterwards"), 0, open("microsoft.windows.camera:"));
    p.native_row(tr!("Choose a file"), tr!("The middle of the picture is used"), 0, Ctl::Button(tr!("Browse files").into()), true, 1);
    p.section(tr!("Account settings"));
    match &m.user {
        Some(u) => {
            p.native_row(tr!("Name"), tr!("Shown on the sign-in screen. The name of your folder doesn't change"), 0, Ctl::Edit(u.shown().into()), true, 2);
            if u.ms.is_some() {
                p.nav_row(tr!("Microsoft account"), tr!("Manage your account online"), 0, open("https://account.microsoft.com/"));
            } else {
                p.nav_row(tr!("Microsoft account"), tr!("Sign in with a Microsoft account instead (in Windows Settings)"), 0, windows("ms-settings:yourinfo"));
            }
        }
        None => p.para(tr!("Your organization manages this account."), p.t.dim),
    }
    p.nav_row(tr!("Sign-in options"), tr!("Password, Windows Hello, dynamic lock"), 0, go("SignInOptions2"));
    p.nav_row(tr!("Other users"), tr!("Accounts on this PC"), 0, go("AccountsOtherUsers2"));
}
fn act_info(m: &Me, id: u32, hwnd: HWND, _x: i32, _y: i32) -> Job {
    match id {
        1 => {
            let path = browse(hwnd, tr!("Choose a picture"), tr!("Pictures|*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.webp|All files|*.*"))?;
            job(move || {
                // made here, unelevated; the elevated run only copies the results
                let dir = join_path(&temp_dir(), &format!("rusty-picture-{}", now_filetime()));
                let ok = std::fs::create_dir_all(&dir).is_ok() && make_pictures(&path, &dir);
                if ok {
                    admin(&["picture", &my_sid(), &dir]);
                } else {
                    dialogs::error(hwnd, tr!("This picture can't be read."));
                }
                for n in PIC_SIZES {
                    let _ = std::fs::remove_file(join_path(&dir, &format!("Image{0}.png", n)));
                }
                let _ = std::fs::remove_dir(&dir);
            })
        }
        2 => {
            let u = m.user.as_ref()?;
            let n = dialogs::prompt(hwnd, tr!("Your info"), tr!("Name"), u.shown())?.trim().to_string();
            if n.is_empty() || n == u.shown() {
                return None;
            }
            admin_job(&["full-name", &u.sid, &n])
        }
        _ => None,
    }
}
fn make_pictures(path: &str, dir: &str) -> bool {
    PIC_SIZES.iter().all(|&n| {
        let Some(mut px) = decode_square(path, n) else { return false };
        for q in px.chunks_exact_mut(4) {
            let white = 255 - q[3];
            (0..3).for_each(|j| q[j] = q[j].saturating_add(white));
        }
        crate::capture::save_png(&join_path(dir, &format!("Image{0}.png", n)), n, n, &px).is_ok()
    })
}
fn install_pictures(sid: &str, dir: &str) -> Res {
    let to = expand_env(&format!("%PUBLIC%\\AccountPictures\\{sid}"));
    let bad = |e: std::io::Error| tf!("Couldn't save the picture.\n{0}", e);
    std::fs::create_dir_all(&to).map_err(bad)?;
    let tag = now_filetime();
    for n in PIC_SIZES {
        std::fs::copy(join_path(dir, &format!("Image{0}.png", n)), join_path(&to, &format!("{tag:x}-Image{n}.png"))).map_err(bad)?;
    }
    restore_rights();
    for n in PIC_SIZES {
        let v: Vec<u8> = wz(&join_path(&to, &format!("{tag:x}-Image{n}.png"))).iter().flat_map(|c| c.to_le_bytes()).collect();
        if !reg_set_opt(HKEY_LOCAL_MACHINE, &format!("{PIC_KEY}\\{sid}"), &format!("Image{0}", n), REG_SZ, &v, 4) {
            return Err(tr!("Windows didn't let the account picture be changed.").into());
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ email & accounts
fn read_mail() -> (Me, Vec<String>) {
    let me = read_me();
    let mut v: Vec<String> = Key::open(HKEY_CURRENT_USER, "Software\\Microsoft\\IdentityCRL\\UserExtendedProperties", 0).map(|k| k.subkeys().into_iter().map(|s| s.0).collect()).unwrap_or_default();
    if let Some(m) = me.user.as_ref().and_then(|u| u.ms.clone()) {
        v.retain(|x| !x.eq_ignore_ascii_case(&m));
        v.insert(0, m);
    }
    (me, v)
}
fn draw_mail(d: &(Me, Vec<String>), p: &mut Pen) {
    p.section(tr!("Accounts used by email, calendar, contacts and other apps"));
    for a in &d.1 {
        let main = d.0.user.as_ref().and_then(|u| u.ms.as_ref()) == Some(a);
        p.native_row(a, if main { tr!("Microsoft account  •  you sign in to Windows with it") } else { tr!("Microsoft account") }, 0, Ctl::None, true, 0);
    }
    if d.1.is_empty() {
        p.para(tr!("No Microsoft account is used on this PC."), p.t.dim);
    }
    p.nav_row(tr!("Add or remove an account"), tr!("Only Windows' own sign-in can do this: opens Windows Settings"), 0, windows("ms-settings:emailandaccounts"));
    p.section(tr!("Related settings"));
    p.nav_row(tr!("Saved passwords"), tr!("User names and passwords Windows keeps for websites and other computers"), 0, run("rundll32.exe keymgr.dll,KRShowKeyMgr"));
    p.nav_row(tr!("Access work or school"), "", 0, go("WorkAccess2"));
}

// ------------------------------------------------------------------ sign-in options
#[derive(Clone)]
struct SignIn {
    user: Option<User>,
    sid: String,
    pin: bool,
    /// (this PC has a reader, it is set up)
    face: (bool, bool),
    finger: (bool, bool),
    passwordless: bool,
    /// None: nothing on this PC sleeps.
    delay: Option<Delay>,
    restart_apps: bool,
    dynamic: bool,
    email: bool,
    email_policy: bool,
    arso: bool,
    arso_policy: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum Delay {
    /// Modern standby: seconds away before a password is asked for (MAX = never).
    After(u32),
    /// Older sleep: whether waking asks for it.
    OnWake(bool),
}
const DELAYS: [(u32, &str); 6] = [(0, "Every time"), (60, "1 minute"), (180, "3 minutes"), (300, "5 minutes"), (900, "15 minutes"), (u32::MAX, "Never")];
const HKCU_WINLOGON: &str = "Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon";
const PASSWORDLESS: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\PasswordLess\\Device";

fn read_delay() -> Option<Delay> {
    let mut c = [0u8; 128];
    if unsafe { GetPwrCapabilities(&mut c) } == 0 {
        return None;
    }
    // SYSTEM_POWER_CAPABILITIES: S1..S4 at 3..6, AoAc at 20
    if c[20] != 0 {
        return Some(Delay::After(reg_get_dword(HKEY_CURRENT_USER, "Control Panel\\Desktop", "DelayLockInterval").unwrap_or(0)));
    }
    if c[3..=6].iter().all(|&b| b == 0) {
        return None;
    }
    const SUB_NONE: GUID = winrt::iid("fea3413e-7e05-4911-9a71-700331f1c294");
    const CONSOLELOCK: GUID = winrt::iid("0e796bdb-100d-47d6-a2d5-f7d2daa51f51");
    let mut v = 1u32;
    unsafe {
        let mut g: *mut GUID = null_mut();
        if PowerGetActiveScheme(0, &mut g) == 0 && !g.is_null() {
            PowerReadACValueIndex(0, g, &SUB_NONE, &CONSOLELOCK, &mut v);
            LocalFree(g as isize);
        }
    }
    Some(Delay::OnWake(v != 0))
}
/// Whether there is a reader of this kind (WINBIO_TYPE_*), and whether the user set it up.
fn biometrics(sid: &str) -> impl Fn(u32) -> (bool, bool) {
    type Enum = unsafe extern "system" fn(u32, *mut *mut c_void, *mut usize) -> HRESULT;
    type Factors = unsafe extern "system" fn(*const Identity, *mut u32) -> HRESULT;
    type Free = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    #[repr(C)]
    struct Identity {
        kind: u32,
        size: u32,
        data: [u8; 68],
    }
    let mut enrolled = 0u32;
    if let Some(f) = dynproc("winbio.dll", b"WinBioGetEnrolledFactors\0") {
        with_sid(sid, |s| unsafe {
            let n = GetLengthSid(s).min(68);
            let mut id = Identity { kind: 3 /*WINBIO_ID_TYPE_SID*/, size: n, data: [0; 68] };
            std::ptr::copy_nonoverlapping(s as *const u8, id.data.as_mut_ptr(), n as usize);
            let f: Factors = std::mem::transmute(f);
            if f(&id, &mut enrolled) != 0 {
                enrolled = 0;
            }
        });
    }
    move |kind| {
        let (Some(e), Some(free)) = (dynproc("winbio.dll", b"WinBioEnumBiometricUnits\0"), dynproc("winbio.dll", b"WinBioFree\0")) else { return (false, false) };
        unsafe {
            let (e, free): (Enum, Free) = (std::mem::transmute(e), std::mem::transmute(free));
            let (mut p, mut n) = (null_mut(), 0usize);
            let there = e(kind, &mut p, &mut n) == 0 && n > 0;
            if !p.is_null() {
                free(p);
            }
            (there, enrolled & kind != 0)
        }
    }
}
fn read_signin() -> SignIn {
    let sid = my_sid();
    let bio = biometrics(&sid);
    let hklm = |k: &str, v: &str| reg_get_dword(HKEY_LOCAL_MACHINE, k, v);
    let hkcu = |v: &str| reg_get_dword(HKEY_CURRENT_USER, HKCU_WINLOGON, v) == Some(1);
    SignIn {
        user: users().into_iter().find(|u| u.sid == sid),
        pin: hklm(&format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Authentication\\LogonUI\\NgcPin\\Credentials\\{sid}"), "LogonCredsAvailable") == Some(1),
        face: bio(2),
        finger: bio(8),
        passwordless: hklm(PASSWORDLESS, "DevicePasswordLessBuildVersion") == Some(2),
        delay: read_delay(),
        restart_apps: hkcu("RestartApps"),
        dynamic: hkcu("EnableGoodbye"),
        email: hklm(&email_key(&sid), "ShowEmail") == Some(1),
        email_policy: hklm("SOFTWARE\\Policies\\Microsoft\\Windows\\System", "BlockUserFromShowingAccountDetailsOnSignin") == Some(1),
        arso: hklm(&format!("{WINLOGON}\\UserARSO\\{sid}"), "OptOut") != Some(1),
        arso_policy: hklm(POL_SYSTEM, "DisableAutomaticRestartSignOn") == Some(1),
        sid,
    }
}
fn email_key(sid: &str) -> String {
    format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\SystemProtectedUserData\\{sid}\\AnyoneRead\\Logon")
}
const ORG: &str = "Set by your organization";
fn draw_signin(d: &SignIn, p: &mut Pen) {
    let ms = d.user.as_ref().is_some_and(|u| u.ms.is_some());
    p.section(tr!("Ways to sign in"));
    let hello = |v: (bool, bool), what: &str| match v {
        (false, _) => tf!("No Windows Hello {0} was found on this PC", what),
        (_, true) => tr!("Set up. Change or remove it in Windows Settings").into(),
        _ => tr!("Not set up. Windows' own setup opens in Windows Settings").into(),
    };
    for (name, v, what, uri) in [(tr!("Facial recognition (Windows Hello)"), d.face, "camera", "ms-settings:signinoptions-launchfaceenrollment"), (tr!("Fingerprint recognition (Windows Hello)"), d.finger, tr!("fingerprint reader"), "ms-settings:signinoptions-launchfingerprintenrollment")] {
        if v.0 {
            p.nav_row(name, &hello(v, what), 0, windows(uri));
        } else {
            p.native_row(name, &hello(v, what), 0, Ctl::None, true, 0);
        }
    }
    p.nav_row(tr!("PIN (Windows Hello)"), if d.pin { tr!("Set up. Change or remove it in Windows Settings") } else { tr!("Not set up. Windows' own setup opens in Windows Settings") }, 0, windows("ms-settings:signinoptions"));
    p.nav_row(tr!("Security key"), tr!("Sign in to apps with a physical key: set up in Windows Settings"), 0, windows("ms-settings:signinoptions-launchsecuritykeyenrollment"));
    match &d.user {
        Some(u) if u.ms.is_some() => p.nav_row(tr!("Password"), tr!("Change the password of your Microsoft account online"), 0, open("https://account.live.com/password/change")),
        Some(_) => p.native_row(tr!("Password"), tr!("Change or remove your account's password"), 0, Ctl::Button(tr!("Change").into()), true, 1),
        None => p.native_row(tr!("Password"), tr!("Press Ctrl+Alt+Del and choose Change a password"), 0, Ctl::None, true, 0),
    }
    p.section(tr!("Additional settings"));
    if ms {
        let ok = d.pin || d.passwordless;
        p.native_row(tr!("For improved security, only allow Windows Hello sign-in for Microsoft accounts on this device"), if ok { "" } else { tr!("Set up a PIN first") }, 0, Ctl::Switch(d.passwordless), ok, 2);
    }
    match d.delay {
        Some(Delay::After(s)) => {
            let t = DELAYS.iter().find(|x| x.0 == s).map_or_else(|| tf!("{0} seconds", s), |x| x.1.to_string());
            p.native_row(tr!("If you've been away, when should Windows require you to sign in again?"), "", 0, Ctl::Combo(t), true, 3);
        }
        Some(Delay::OnWake(on)) => p.native_row(tr!("If you've been away, when should Windows require you to sign in again?"), "", 0, Ctl::Combo(if on { tr!("When PC wakes up from sleep") } else { tr!("Never") }.into()), true, 3),
        None => {}
    }
    p.native_row(tr!("Dynamic lock"), tr!("Lock this PC when a phone paired over Bluetooth goes out of range"), 0, Ctl::Switch(d.dynamic), true, 4);
    if d.dynamic {
        p.nav_row(tr!("Pair a phone"), tr!("Dynamic lock needs one"), 1, go("DevicesSettings2"));
    }
    p.native_row(tr!("Automatically save my restartable apps and restart them when I sign back in"), "", 0, Ctl::Switch(d.restart_apps), true, 5);
    if ms {
        p.native_row(tr!("Show account details such as my email address on the sign-in screen"), if d.email_policy { ORG } else { "" }, 0, Ctl::Switch(d.email && !d.email_policy), !d.email_policy, 6);
    }
    p.native_row(tr!("Use my sign-in info to automatically finish setting up after an update"), if d.arso_policy { ORG } else { tr!("Windows signs you in, finishes and locks the PC after an update restarts it") }, 0, Ctl::Switch(d.arso && !d.arso_policy), !d.arso_policy, 7);
    p.section(tr!("Related settings"));
    p.nav_row(tr!("Lock screen"), "", 0, go("PersonalizeLockScreen2"));
}
fn act_signin(d: &SignIn, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    let bit = |b: bool| if b { "1" } else { "0" };
    let user_value = |name: &'static str, on: bool| {
        job(move || {
            set_dword(HKEY_CURRENT_USER, HKCU_WINLOGON, name, on as u32);
        })
    };
    match id {
        1 => change_password(hwnd, d.user.as_ref()?),
        2 => {
            if !d.passwordless && !dialogs::confirm(hwnd, tr!("Sign-in options"), tr!("Microsoft accounts on this PC will only be able to sign in with Windows Hello (PIN, face or fingerprint), not with their password.\n\nTurn it on?")) {
                return None;
            }
            admin_job(&["passwordless", bit(!d.passwordless)])
        }
        3 => match d.delay? {
            Delay::After(s) => {
                let i = choose(hwnd, x, y, &DELAYS.map(|x| x.1.to_string()), DELAYS.iter().position(|x| x.0 == s))?;
                job(move || {
                    set_dword(HKEY_CURRENT_USER, "Control Panel\\Desktop", "DelayLockInterval", DELAYS[i].0);
                })
            }
            Delay::OnWake(on) => {
                let i = choose(hwnd, x, y, &[tr!("When PC wakes up from sleep").into(), tr!("Never").into()], Some(!on as usize))?;
                admin_job(&["wake-lock", bit(i == 0)])
            }
        },
        4 => user_value("EnableGoodbye", !d.dynamic),
        5 => user_value("RestartApps", !d.restart_apps),
        6 => admin_job(&["show-email", &d.sid, bit(!d.email)]),
        7 => admin_job(&["arso", &d.sid, bit(!d.arso)]),
        _ => None,
    }
}

// ------------------------------------------------------------------ work or school
#[derive(Clone, Default)]
struct Work {
    /// NETSETUP_JOIN_STATUS: 2 workgroup, 3 domain
    status: u32,
    name: String,
    /// (1 the whole device, 2 only an account; organization, user)
    aad: Option<(u32, String, String)>,
    local_admin: bool,
}
#[repr(C)]
struct JoinInfo {
    kind: u32,
    cert: *const c_void,
    device: *const u16,
    idp: *const u16,
    tenant: *const u16,
    email: *const u16,
    tenant_name: *const u16,
    // more fields follow
}
fn read_work() -> Work {
    let mut w = Work { local_admin: other_admin(&users(), ""), ..Default::default() };
    unsafe {
        let mut n: *mut u16 = null_mut();
        if NetGetJoinInformation(null(), &mut n, &mut w.status) == 0 && !n.is_null() {
            w.name = from_ptr(n);
            NetApiBufferFree(n as *mut c_void);
        }
        if let (Some(get), Some(free)) = (dynproc("netapi32.dll", b"NetGetAadJoinInformation\0"), dynproc("netapi32.dll", b"NetFreeAadJoinInformation\0")) {
            let get: unsafe extern "system" fn(*const u16, *mut *mut JoinInfo) -> HRESULT = std::mem::transmute(get);
            let free: unsafe extern "system" fn(*mut JoinInfo) = std::mem::transmute(free);
            let text = |p: *const u16| if p.is_null() { String::new() } else { from_ptr(p) };
            let mut j: *mut JoinInfo = null_mut();
            if get(null(), &mut j) == 0 && !j.is_null() {
                let i = &*j;
                if i.kind != 0 {
                    let org = Some(text(i.tenant_name)).filter(|s| !s.is_empty()).unwrap_or_else(|| text(i.idp));
                    w.aad = Some((i.kind, org, text(i.email)));
                }
                free(j);
            }
        }
    }
    w
}
fn draw_work(d: &Work, p: &mut Pen) {
    p.para(tr!("Get access to resources like email, apps and the network. Connecting means your work or school might control some things on this device."), p.t.dim);
    if let Some((kind, org, mail)) = &d.aad {
        p.native_row(&tf!("Connected to {0}", org), &format!("{}{mail}", if *kind == 1 { tr!("This PC is joined to the organization  •  ") } else { tr!("Work or school account  •  ") }), 0, if *kind == 1 { Ctl::Button(tr!("Disconnect").into()) } else { Ctl::None }, true, 1);
        if *kind != 1 {
            p.nav_row(tr!("Disconnect the account"), tr!("In Windows Settings"), 1, windows("ms-settings:workplace"));
        }
    }
    if d.status == 3 {
        p.native_row(&tf!("Connected to the {0} domain", d.name), "", 0, Ctl::None, true, 0);
    } else if d.aad.is_none() {
        p.native_row(tr!("Not connected"), &if d.name.is_empty() { String::new() } else { tf!("Workgroup: {0}", d.name) }, 0, Ctl::None, true, 0);
    }
    p.section(tr!("Add an account"));
    p.nav_row(tr!("Add a work or school account"), tr!("Starts Windows' own sign-in"), 0, open("ms-device-enrollment:?mode=awa"));
    p.nav_row(tr!("Enroll only in device management"), "", 0, open("ms-device-enrollment:?mode=mdm"));
    p.nav_row(tr!("Join or leave a domain, or rename this PC"), "", 0, run("SystemPropertiesComputerName.exe"));
    p.section(tr!("Related settings"));
    p.native_row(tr!("Export your management log files"), tr!("Saved in the public Documents folder"), 0, Ctl::Button(tr!("Export").into()), true, 2);
    p.nav_row(tr!("Add or remove a provisioning package"), "", 0, go("Provisioning"));
    p.nav_row(tr!("Set up an account for taking tests"), "", 0, go("SecureAssessment2"));
}
fn act_work(d: &Work, id: u32, hwnd: HWND, _x: i32, _y: i32) -> Job {
    match id {
        1 => {
            if !d.local_admin {
                dialogs::error(hwnd, tr!("This PC has no other administrator account. Add a local administrator first, or nobody could sign in after disconnecting."));
                return None;
            }
            let q = tr!("Disconnect this PC from your organization?\n\nAccounts of the organization won't be able to sign in here any more, and you may lose access to its files, apps and network. Make sure you know the password of a local administrator account before you go on.");
            if !dialogs::confirm(hwnd, tr!("Access work or school"), q) {
                return None;
            }
            admin_job(&["leave"])
        }
        2 => job(move || {
            let dir = expand_env("%PUBLIC%\\Documents\\MDMDiagnostics");
            if admin(&["mdm-log", &dir]) {
                shell_exec(hwnd, &dir, "", None, None);
            }
        }),
        _ => None,
    }
}

// ---- provisioning packages
fn package_dir() -> String {
    expand_env("%ProgramData%\\Microsoft\\Provisioning")
}
fn read_packages() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(package_dir()).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| ext_of(n).trim_start_matches('.').eq_ignore_ascii_case("ppkg")).collect()).unwrap_or_default();
    v.sort();
    v
}
fn draw_packages(d: &Vec<String>, p: &mut Pen) {
    p.para(tr!("Provisioning packages set up a device for work or school. Only add packages from sources you trust."), p.t.dim);
    p.native_row(tr!("Add a package"), tr!("Windows shows what it contains and asks before applying it"), 0, Ctl::Button(tr!("Browse files").into()), true, 1);
    p.section(tr!("Packages on this PC"));
    for n in d {
        p.native_row(split_ext(n).0, "", 0, Ctl::None, true, 0);
    }
    if d.is_empty() {
        p.para(tr!("There are none."), p.t.dim);
    }
}
fn act_packages(_: &Vec<String>, _: u32, hwnd: HWND, _x: i32, _y: i32) -> Job {
    let f = browse(hwnd, tr!("Add a provisioning package"), tr!("Provisioning packages|*.ppkg"))?;
    if !shell_exec(hwnd, &f, "", None, None) {
        dialogs::error(hwnd, tr!("This Windows can't open provisioning packages."));
    }
    job(|| ())
}

// ---- Take a Test
#[derive(Clone, Default)]
struct Test {
    there: bool,
    url: String,
    /// lock down, print, screen capture, text suggestions
    on: [bool; 4],
}
static TEST: Mutex<Option<Test>> = Mutex::new(None);
fn read_test() -> Test {
    let there = Key::open(HKEY_CLASSES_ROOT, "ms-edu-secureassessment", 0).is_some();
    Test { there, ..TEST.lock().unwrap().clone().unwrap_or(Test { on: [true, false, false, false], ..Default::default() }) }
}
const TEST_OPTS: [(&str, &str, &str); 4] = [
    ("Lock the PC down", "Nothing else can be opened during the test. Ctrl+Alt+Del ends it", "enforceLockdown"),
    ("Require printing", "", "requirePrinting"),
    ("Allow teachers to monitor the screen, and screen capture", "", "enableScreenCapture"),
    ("Allow text suggestions", "", "enableTextSuggestions"),
];
fn draw_test(d: &Test, p: &mut Pen) {
    if !d.there {
        return p.para(tr!("The Take a Test app isn't on this PC."), p.t.dim);
    }
    p.para(tr!("Opens an online test full screen with the Take a Test app."), p.t.dim);
    p.native_row(tr!("Test address"), "", 0, Ctl::Edit(d.url.clone()), true, 1);
    for (i, o) in TEST_OPTS.iter().enumerate() {
        p.native_row(o.0, o.1, 0, Ctl::Switch(d.on[i]), true, 10 + i as u32);
    }
    let ok = !d.url.is_empty();
    p.native_row(tr!("Start the test"), "", 0, Ctl::Button(tr!("Start").into()), ok, 2);
    p.native_row(tr!("Create a shortcut on the desktop"), "", 0, Ctl::Button(tr!("Create").into()), ok, 3);
    p.gap(8);
    p.para(tr!("An account that only takes tests is set up in Windows Settings."), p.t.dim);
    p.links_flow(&[link(tr!("Set up a test-taking account"), windows("ms-settings:workplace-provisioning"))], p.f.ui);
}
fn act_test(d: &Test, id: u32, hwnd: HWND, _x: i32, _y: i32) -> Job {
    let mut n = d.clone();
    let on: Vec<&str> = TEST_OPTS.iter().zip(d.on).filter(|x| x.1).map(|x| x.0 .2).collect();
    let uri = format!("ms-edu-secureassessment:{}{}{}", d.url, if on.is_empty() { "" } else { "#" }, on.join("&"));
    match id {
        1 => {
            let u = dialogs::prompt(hwnd, tr!("Take a Test"), tr!("Test address (https://...)"), &d.url)?.trim().to_string();
            if !u.is_empty() && !(u.starts_with("https://") || u.starts_with("http://")) || u.contains(|c: char| c.is_control() || c.is_whitespace() || c == '"') {
                dialogs::error(hwnd, tr!("Enter a web address that starts with https://"));
                return None;
            }
            n.url = u;
        }
        2 => {
            if !shell_exec(hwnd, &uri, "", None, None) {
                dialogs::error(hwnd, tr!("Couldn't start Take a Test."));
            }
            return None;
        }
        3 => {
            const DESKTOP: GUID = winrt::iid("b4bfcc3a-db2c-424c-b029-7fe99a87c641");
            let f = join_path(&known_folder(&DESKTOP)?, "Take a Test.url");
            if path_exists(&f) && !dialogs::confirm(hwnd, tr!("Take a Test"), tr!("Replace the \"Take a Test\" shortcut on the desktop?")) {
                return None;
            }
            if let Err(e) = std::fs::write(&f, format!("[InternetShortcut]\r\nURL={uri}\r\n")) {
                dialogs::error(hwnd, &tf!("Couldn't create the shortcut.\n{0}", e));
            }
            return None;
        }
        10..=13 => n.on[id as usize - 10] ^= true,
        _ => return None,
    }
    *TEST.lock().unwrap() = Some(n);
    job(|| ())
}

// ---- kiosk
fn draw_kiosk(_: &(), p: &mut Pen) {
    let ed = reg_get_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "EditionID").unwrap_or_default();
    p.para(tr!("A kiosk turns this PC into a digital sign or an interactive display: one account that only runs one app."), p.t.dim);
    if ed.starts_with("Core") {
        return p.para(tr!("Windows Home can't do this."), p.t.dim);
    }
    p.nav_row(tr!("Set up a kiosk"), tr!("Windows only lets its own Settings or a management service change this"), 0, windows("ms-settings:assignedaccess"));
}

// ---- backup
fn draw_sync(m: &Me, p: &mut Pen) {
    if m.user.as_ref().is_some_and(|u| u.ms.is_none()) {
        p.para(tr!("Windows backs up your apps, settings and preferences to a Microsoft account. You sign in to this PC with a local account, so nothing is backed up."), p.t.dim);
        p.nav_row(tr!("Microsoft account"), tr!("Sign in with one to use Windows Backup"), 0, go("AccountsPicture2"));
    }
}

// ------------------------------------------------------------------ family and other users
#[derive(Clone)]
struct UsersPage {
    users: Vec<User>,
    me: String,
}
fn read_users() -> UsersPage {
    let mut u = users();
    // Administrator and Guest only when somebody turned them on
    u.retain(|u| u.on() || !u.builtin());
    UsersPage { users: u, me: my_sid() }
}
const USER0: u32 = 100;
fn draw_user_rows(d: &UsersPage, p: &mut Pen) {
    for (i, u) in d.users.iter().enumerate() {
        let mut s = vec![u.kind().to_string(), u.ms.clone().unwrap_or_else(|| tr!("Local account").into())];
        if u.shown() != u.name && u.ms.is_none() {
            s.push(u.name.clone());
        }
        if !u.on() {
            s.push(tr!("Turned off").into());
        }
        let me = u.sid == d.me;
        if me {
            s.insert(0, tr!("You").into());
        }
        p.native_row(u.shown(), &s.join("  \u{2022}  "), 0, Ctl::Button(tr!("Options").into()), true, USER0 + i as u32);
    }
}
fn draw_users(d: &UsersPage, p: &mut Pen) {
    p.para(tr!("Let people sign in to this PC with their own account. Their files and settings stay apart from yours."), p.t.dim);
    p.native_row(tr!("Add other user"), tr!("A local account, with a name and a password"), 0, Ctl::Button(tr!("Add account").into()), true, 1);
    p.gap(6);
    draw_user_rows(d, p);
    p.section(tr!("More"));
    p.nav_row(tr!("Add someone with a Microsoft account"), tr!("In Windows Settings"), 0, windows("ms-settings:otherusers"));
    p.nav_row(tr!("Set up a kiosk"), tr!("Use this device as a digital sign or an interactive display"), 0, go("AccountsLockdownAtomicConfiguration2"));
    p.nav_row(tr!("Advanced user accounts"), tr!("Groups, automatic sign-in, saved passwords"), 0, run("netplwiz.exe"));
}
fn draw_family(d: &UsersPage, p: &mut Pen) {
    p.para(tr!("With Microsoft Family Safety you can add family members, set screen time limits and filter websites. It is managed online with your Microsoft account."), p.t.dim);
    p.nav_row(tr!("Manage your family online"), "family.microsoft.com", 0, open("https://family.microsoft.com/"));
    p.nav_row(tr!("Add someone from your family"), tr!("In Windows Settings: they need a Microsoft account"), 0, windows("ms-settings:family-group"));
    p.section(tr!("Accounts on this PC"));
    draw_user_rows(d, p);
    p.nav_row(tr!("Other users"), tr!("Add accounts without a Microsoft account"), 0, go("AccountsOtherUsers2"));
}
fn act_users(d: &UsersPage, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    if id == 1 {
        return admin_job(&["user-add"]);
    }
    let u = d.users.get(id.checked_sub(USER0)? as usize)?;
    let me = u.sid == d.me;
    #[derive(Clone, Copy)]
    enum Do {
        Type,
        Name,
        Password,
        Enable,
        Remove,
    }
    let mut m: Vec<(String, Do)> = vec![];
    let last = u.admin && !other_admin(&d.users, &u.sid);
    if !last && !u.builtin() {
        m.push((if u.admin { tr!("Change to standard user") } else { tr!("Change to administrator") }.into(), Do::Type));
    }
    if !u.builtin() {
        m.push((tr!("Change the name...").into(), Do::Name));
    }
    if u.ms.is_none() {
        m.push((if me { tr!("Change the password...") } else { tr!("Reset the password...") }.into(), Do::Password));
    }
    if !me && !(last && u.on()) {
        m.push((if u.on() { tr!("Turn off this account") } else { tr!("Turn on this account") }.into(), Do::Enable));
        if !u.builtin() {
            m.push((tr!("Remove...").into(), Do::Remove));
        }
    }
    let i = choose(hwnd, x, y, &m.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), None)?;
    let (sid, name) = (u.sid.as_str(), u.shown());
    match m[i].1 {
        Do::Type => {
            let q = match (me, u.admin) {
                (true, true) => tr!("You won't be able to change settings of this PC or manage other accounts without the password of another administrator, after you sign out.\n\nMake your own account a standard user?").into(),
                (_, true) => tf!("Make {0} a standard user? They won't be able to change settings that affect everyone.", name),
                _ => tf!("Make {0} an administrator? They will have full control of this PC, everyone's files included.", name),
            };
            if !dialogs::confirm(hwnd, tr!("Change account type"), &q) {
                return None;
            }
            admin_job(&["user-type", sid, if u.admin { "user" } else { "admin" }, &d.me])
        }
        Do::Name => {
            let n = dialogs::prompt(hwnd, tr!("Change the name"), tr!("Name"), name)?.trim().to_string();
            if n.is_empty() || n == name {
                return None;
            }
            admin_job(&["full-name", sid, &n])
        }
        Do::Password if me => change_password(hwnd, u),
        Do::Password => {
            let q = tf!("Reset the password of {0}?\n\nThey will lose their encrypted files and the passwords Windows and their browser saved for them. If they know their password, it's better that they sign in and change it themselves.", name);
            if !dialogs::confirm(hwnd, tr!("Reset the password"), &q) {
                return None;
            }
            admin_job(&["user-password", sid, &d.me])
        }
        Do::Enable => {
            if u.on() && !dialogs::confirm(hwnd, tr!("Turn off this account"), &tf!("{0} won't be able to sign in. Their files are kept, and you can turn the account on again.\n\nTurn it off?", name)) {
                return None;
            }
            admin_job(&["user-enable", sid, if u.on() { "0" } else { "1" }, &d.me])
        }
        Do::Remove => {
            if signed_in(sid) {
                dialogs::error(hwnd, &tf!("{0} is signed in. They must sign out first.", name));
                return None;
            }
            let dir = profile_path(sid);
            let mut f = vec![];
            if let Some(dir) = &dir {
                f.push(Field::choice(tr!("Their files"), vec![tr!("Keep them on this PC").into(), tr!("Delete them for ever").into()], 0));
                f.push(Field::Note(tf!("Their desktop, documents, pictures and other files are in {0}.", dir)));
            } else {
                f.push(Field::Note(tr!("They never signed in to this PC, so there are no files of theirs.").into()));
            }
            let v = dialogs::form(hwnd, tr!("Remove account"), &tf!("Remove {0} from this PC? The account can't be brought back.", name), f, tr!("Remove"))?;
            let files = dir.is_some() && v[0].index() == 1;
            let q = match &dir {
                Some(dir) if files => tf!("Delete the account of {0} AND ALL THEIR FILES?\n\nEverything in {1} is deleted for ever: desktop, documents, downloads, pictures, music, videos and app data. It doesn't go to the Recycle Bin.", name, dir),
                Some(dir) => tf!("Remove the account of {0}?\n\nTheir files stay in {1}, where an administrator can open them. Files they encrypted can't be opened any more.", name, dir),
                None => String::new(),
            };
            if dir.is_some() && !dialogs::confirm(hwnd, tr!("Remove account"), &q) {
                return None;
            }
            admin_job(&["user-remove", sid, if files { "files" } else { "keep" }, &d.me])
        }
    }
}

// ---- the elevated side
fn find_user(sid: &str) -> Result<(User, Vec<User>), String> {
    let v = users();
    let u = v.iter().find(|u| u.sid == sid).cloned().ok_or(tr!("The account no longer exists."))?;
    Ok((u, v))
}
fn net(r: u32) -> Res {
    if r == 0 { Ok(()) } else { Err(net_error(r)) }
}
/// Nothing may be done to the account in use, nor to the only administrator.
fn guard(u: &User, all: &[User], caller: &str) -> Res {
    if u.sid == caller || u.sid == my_sid() {
        return Err(tr!("This can't be done to the account in use.").into());
    }
    if u.admin && u.on() && !other_admin(all, &u.sid) {
        return Err(tr!("This is the only administrator account of this PC. Make another account an administrator first.").into());
    }
    Ok(())
}
#[repr(C)]
struct UserInfo1 {
    name: *const u16,
    password: *const u16,
    age: u32,
    privilege: u32,
    home: *const u16,
    comment: *const u16,
    flags: u32,
    script: *const u16,
}
fn user_add() -> Res {
    let (mut name, mut kind) = (String::new(), 0);
    loop {
        let f = vec![
            Field::text(tr!("User name"), &name),
            Field::password(tr!("Password"), ""),
            Field::password(tr!("Confirm password"), ""),
            Field::choice(tr!("Account type"), vec![tr!("Standard user").into(), tr!("Administrator").into()], kind),
            Field::Note(tr!("Without a password anyone at this PC can use the account.").into()),
        ];
        let Some(v) = dialogs::form(0, tr!("Add an account"), tr!("Who's going to use this PC?"), f, tr!("Add")) else { return Err(String::new()) };
        name = v[0].text().trim().to_string();
        kind = v[3].index();
        let mut v = v.into_iter().skip(1).map(|x| if let dialogs::Value::Text(t) = x { Secret::new(t) } else { Secret(vec![0]) });
        let (Some(a), Some(b)) = (v.next(), v.next()) else { return Err(String::new()) };
        let bad = if name.is_empty() {
            tr!("Enter a user name.")
        } else if name.chars().count() > 20 {
            tr!("A user name has 20 characters at most.")
        } else if name.contains(|c: char| c.is_control() || "\"/\\[]:;|=,+*?<>@%".contains(c)) || name.chars().all(|c| c == '.' || c == ' ') {
            tr!("A user name can't have any of these: \" / \\ [ ] : ; | = , + * ? < > @ %")
        } else if a.0 != b.0 {
            tr!("The passwords don't match.")
        } else {
            ""
        };
        if !bad.is_empty() {
            dialogs::error(0, bad);
            continue;
        }
        let (n, empty) = (wz(&name), [0u16]);
        // UF_SCRIPT | UF_NORMAL_ACCOUNT | UF_DONT_EXPIRE_PASSWD
        let i = UserInfo1 { name: n.as_ptr(), password: a.0.as_ptr(), age: 0, privilege: 1, home: null(), comment: empty.as_ptr(), flags: 0x1 | 0x200 | 0x10000, script: null() };
        let r = unsafe { NetUserAdd(null(), 1, &i as *const UserInfo1 as *const c_void, null_mut()) };
        if r != 0 {
            dialogs::error(0, &tf!("Couldn't add the account.\n{0}", net_error(r)));
            continue;
        }
        let Some(u) = users().into_iter().find(|u| u.name.eq_ignore_ascii_case(&name)) else { return Err(tr!("The account was added, but it can't be found.").into()) };
        net(set_member(USERS, &u.sid, true))?;
        if kind == 1 {
            net(set_member(ADMINS, &u.sid, true))?;
        }
        return Ok(());
    }
}
fn user_remove(sid: &str, files: bool, caller: &str) -> Res {
    let (u, all) = find_user(sid)?;
    guard(&u, &all, caller)?;
    if u.builtin() {
        return Err(tr!("This account belongs to Windows and can't be removed.").into());
    }
    if signed_in(sid) {
        return Err(tf!("{0} is signed in. They must sign out first.", u.shown()));
    }
    let dir = profile_path(sid);
    // the account first: if that fails, the files are still there
    net(unsafe { NetUserDel(null(), wz(&u.name).as_ptr()) })?;
    if files && dir.is_some() && unsafe { DeleteProfileW(wz(sid).as_ptr(), null(), null()) } == 0 {
        return Err(tf!("The account was removed, but not all of its files:\n{0}\n\nSome may still be in {1}.", last_error(), dir.unwrap_or_default()));
    }
    Ok(())
}

pub fn elevated(args: &[String]) -> i32 {
    crate::settings::apply_theme_quiet();
    match elevated_do(args) {
        Ok(()) => 0,
        Err(e) => {
            if !e.is_empty() {
                dialogs::error(0, &e);
            }
            1
        }
    }
}
fn elevated_do(args: &[String]) -> Res {
    let a = |n: usize| args.get(n).map_or("", |s| s.as_str());
    let ok = |b: bool, what: &str| if b { Ok(()) } else { Err(what.to_string()) };
    // SIDs become parts of paths and registry keys
    let sid = || Some(a(1)).filter(|s| s.starts_with("S-1-") && s[4..].bytes().all(|b| b.is_ascii_digit() || b == b'-')).ok_or(tr!("The account isn't valid.").to_string());
    let on = |n: usize| a(n) == "1";
    const NO: &str = "Windows didn't let this setting be changed.";
    match a(0) {
        "picture" => install_pictures(sid()?, a(2)),
        "full-name" => {
            let (u, _) = find_user(sid()?)?;
            let n = wz(a(2));
            let info = [n.as_ptr()]; // USER_INFO_1011
            net(unsafe { NetUserSetInfo(null(), wz(&u.name).as_ptr(), 1011, info.as_ptr() as *const c_void, null_mut()) })
        }
        "user-add" => user_add(),
        "user-remove" => user_remove(sid()?, a(2) == "files", a(3)),
        "user-type" => {
            let (u, all) = find_user(sid()?)?;
            if a(2) == "admin" {
                return net(set_member(ADMINS, &u.sid, true));
            }
            ok(other_admin(&all, &u.sid), tr!("This is the only administrator account of this PC. Make another account an administrator first."))?;
            net(set_member(USERS, &u.sid, true))?;
            net(set_member(ADMINS, &u.sid, false))
        }
        "user-enable" => {
            let (u, all) = find_user(sid()?)?;
            if !on(2) {
                guard(&u, &all, a(3))?;
            }
            let flags = if on(2) { u.flags & !UF_DISABLED } else { u.flags | UF_DISABLED };
            net(unsafe { NetUserSetInfo(null(), wz(&u.name).as_ptr(), 1008, &flags as *const u32 as *const c_void, null_mut()) })
        }
        "user-password" => {
            let (u, _) = find_user(sid()?)?;
            ok(u.sid != a(2) && u.ms.is_none(), tr!("This account's password can't be reset here."))?;
            let Some((_, new)) = new_password(0, tr!("Reset the password"), &tf!("Account: {0}", u.shown()), false) else { return Err(String::new()) };
            let info = [new.0.as_ptr()]; // USER_INFO_1003
            net(unsafe { NetUserSetInfo(null(), wz(&u.name).as_ptr(), 1003, info.as_ptr() as *const c_void, null_mut()) })
        }
        "passwordless" => ok(set_dword(HKEY_LOCAL_MACHINE, PASSWORDLESS, "DevicePasswordLessBuildVersion", if on(1) { 2 } else { 0 }), NO),
        "wake-lock" => {
            let v = if on(1) { "1" } else { "0" };
            let p = |verb: &str| tool("powercfg.exe", &[verb, "SCHEME_CURRENT", "SUB_NONE", "CONSOLELOCK", v]) == Some(0);
            ok(p("/setacvalueindex") && p("/setdcvalueindex") && tool("powercfg.exe", &["/setactive", "SCHEME_CURRENT"]) == Some(0), NO)
        }
        "show-email" => {
            restore_rights();
            ok(reg_set_opt(HKEY_LOCAL_MACHINE, &email_key(sid()?), "ShowEmail", REG_DWORD, &(on(2) as u32).to_le_bytes(), 4), NO)
        }
        "arso" => ok(set_dword(HKEY_LOCAL_MACHINE, &format!("{WINLOGON}\\UserARSO\\{}", sid()?), "OptOut", !on(2) as u32), NO),
        "leave" => {
            ok(other_admin(&users(), ""), tr!("This PC has no local administrator account."))?;
            ok(tool("dsregcmd.exe", &["/leave"]) == Some(0), tr!("Windows couldn't disconnect this PC from the organization."))
        }
        "mdm-log" => ok(tool("MdmDiagnosticsTool.exe", &["-out", a(1)]) == Some(0), tr!("Windows couldn't export the management logs.")),
        "auto-time" => auto_time(on(1)),
        "auto-zone" => {
            let done = tool("sc.exe", &["config", "tzautoupdate", "start=", if on(1) { "demand" } else { "disabled" }]) == Some(0);
            ok(done, NO)?;
            tool("sc.exe", &[if on(1) { "start" } else { "stop" }, "tzautoupdate"]);
            Ok(())
        }
        "set-time" => {
            let n: Vec<u16> = a(1).split(',').filter_map(|x| x.parse().ok()).collect();
            ok(n.len() == 6, tr!("The date or the time isn't valid."))?;
            let t = SYSTEMTIME { wYear: n[0], wMonth: n[1], wDay: n[2], wHour: n[3], wMinute: n[4], wSecond: n[5], ..Default::default() };
            enable_privilege("SeSystemtimePrivilege");
            // twice: the first may be off by an hour across a daylight saving change
            ok(unsafe { SetLocalTime(&t) != 0 && SetLocalTime(&t) != 0 }, &tf!("Couldn't set the time.\n{0}", last_error()))
        }
        "sync-time" => {
            start_time_service();
            ok(tool("w32tm.exe", &["/resync", "/force"]) == Some(0), tr!("The time couldn't be synchronized. Check the internet connection and the time server."))
        }
        "time-server" => {
            ok(valid_host(a(1)), tr!("The server's address isn't valid."))?;
            ok(reg_set_string(HKEY_LOCAL_MACHINE, W32TIME, "NtpServer", &format!("{},0x9", a(1))), NO)?;
            start_time_service();
            Ok(())
        }
        "system-locale" => {
            ok(valid_tag(a(1)), tr!("The language isn't valid."))?;
            intl(&format!("<gs:SystemLocale Name=\"{}\"/>", a(1)), "")
        }
        "utf8" => utf8(on(1)),
        "copy-intl" => {
            ok(my_sid() == a(1), tr!("This has to be approved with your own account, because its settings are the ones copied."))?;
            intl("", &format!(" CopySettingsToSystemAcct=\"{}\" CopySettingsToDefaultUserAcct=\"{}\"", on(2), on(3)))
        }
        "lang-features" => {
            ok(valid_tag(a(1)), tr!("The language isn't valid."))?;
            let (tag, add) = (cap_tag(a(1)), a(3) != "remove");
            let (mut done, mut restart) = (0, false);
            for f in a(2).split(',').filter(|f| FEATURES.iter().any(|x| x.0 == *f)) {
                // the ones Microsoft doesn't have for this language fail
                let r = dism_feature(f, &tag, add);
                done += matches!(r, Some(0 | 3010)) as u32;
                restart |= r == Some(3010);
            }
            reg_delete_value(HKEY_LOCAL_MACHINE, OWN_KEY, FEATURE_PROGRESS);
            if restart {
                dialogs::info(0, tr!("Restart the PC to finish."));
            }
            ok(done > 0, if add { tr!("Nothing could be installed. Microsoft may not have these features for this language, or Windows Update can't be reached.") } else { tr!("Windows couldn't remove this feature.") })
        }
        _ => Err(tr!("Unknown setting.").into()),
    }
}

// ------------------------------------------------------------------ passkeys
#[derive(Clone)]
struct Passkey {
    id: Vec<u8>,
    site: String,
    user: String,
    removable: bool,
}
#[repr(C)]
struct CredRp {
    version: u32,
    id: *const u16,
    name: *const u16,
    icon: *const u16,
}
#[repr(C)]
struct CredUser {
    version: u32,
    n: u32,
    id: *const u8,
    name: *const u16,
    icon: *const u16,
    display: *const u16,
}
#[repr(C)]
struct CredDetails {
    version: u32,
    n: u32,
    id: *const u8,
    rp: *const CredRp,
    user: *const CredUser,
    removable: BOOL,
}
#[repr(C)]
struct CredList {
    n: u32,
    v: *const *const CredDetails,
}
#[repr(C)]
struct CredOptions {
    version: u32,
    rp: *const u16,
    private: BOOL,
}
/// None: this Windows can't list them.
fn read_passkeys() -> Option<Vec<Passkey>> {
    let get = dynproc("webauthn.dll", b"WebAuthNGetPlatformCredentialList\0")?;
    let free = dynproc("webauthn.dll", b"WebAuthNFreePlatformCredentialList\0")?;
    let text = |p: *const u16| if p.is_null() { String::new() } else { unsafe { from_ptr(p) } };
    unsafe {
        let get: unsafe extern "system" fn(*const CredOptions, *mut *mut CredList) -> HRESULT = std::mem::transmute(get);
        let free: unsafe extern "system" fn(*mut CredList) = std::mem::transmute(free);
        let mut l: *mut CredList = null_mut();
        let r = get(&CredOptions { version: 1, rp: null(), private: 0 }, &mut l);
        if r != 0 || l.is_null() {
            return (r as u32 == 0x8009_0011 /*NTE_NOT_FOUND*/ || r == 0).then(Vec::new);
        }
        let mut v = vec![];
        if !(*l).v.is_null() {
            for &c in std::slice::from_raw_parts((*l).v, (*l).n as usize) {
                let Some(c) = c.as_ref().filter(|c| !c.id.is_null()) else { continue };
                let site = c.rp.as_ref().map(|r| text(r.id)).unwrap_or_default();
                let user = c.user.as_ref().map(|u| Some(text(u.name)).filter(|s| !s.is_empty()).unwrap_or_else(|| text(u.display))).unwrap_or_default();
                v.push(Passkey { id: std::slice::from_raw_parts(c.id, c.n as usize).to_vec(), site, user, removable: c.removable != 0 });
            }
        }
        free(l);
        v.sort_by(|a, b| (a.site.to_lowercase(), &a.user).cmp(&(b.site.to_lowercase(), &b.user)));
        Some(v)
    }
}
fn draw_passkeys(d: &Option<Vec<Passkey>>, p: &mut Pen) {
    p.para(tr!("Passkeys let you sign in to websites and apps with your face, fingerprint or PIN instead of a password. New ones are made by the websites and apps themselves."), p.t.dim);
    let Some(v) = d else { return p.para(tr!("This version of Windows can't list its passkeys."), p.t.dim) };
    p.section(&match v.len() {
        0 => tr!("No passkeys saved on this PC").into(),
        1 => tr!("1 passkey saved on this PC").to_string(),
        n => tf!("{0} passkeys saved on this PC", n),
    });
    for (i, k) in v.iter().enumerate() {
        p.native_row(&k.site, &k.user, 0, if k.removable { Ctl::Button(tr!("Delete").into()) } else { Ctl::None }, true, i as u32);
    }
    p.section(tr!("Related settings"));
    p.nav_row(tr!("Sign-in options"), tr!("Windows Hello protects the passkeys"), 0, go("SignInOptions2"));
}
fn act_passkeys(d: &Option<Vec<Passkey>>, id: u32, hwnd: HWND, _x: i32, _y: i32) -> Job {
    let k = d.as_ref()?.get(id as usize)?.clone();
    if !dialogs::confirm(hwnd, tr!("Delete passkey"), &tf!("Delete the passkey of {0} for {1}?\n\nYou won't be able to sign in with it any more, and it can't be brought back. Make sure you have another way to sign in there.", k.user, k.site)) {
        return None;
    }
    job(move || {
        let Some(f) = dynproc("webauthn.dll", b"WebAuthNDeletePlatformCredential\0") else { return };
        let f: unsafe extern "system" fn(u32, *const u8) -> HRESULT = unsafe { std::mem::transmute(f) };
        let r = unsafe { f(k.id.len() as u32, k.id.as_ptr()) };
        if r != 0 {
            dialogs::error(hwnd, &tf!("Couldn't delete the passkey.\n{0}", error_text(r as u32)));
        }
    })
}

// ------------------------------------------------------------------ date & time
const W32TIME: &str = "SYSTEM\\CurrentControlSet\\Services\\W32Time\\Parameters";
const ZONES: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Time Zones";
const ZONE_INFO: &str = "SYSTEM\\CurrentControlSet\\Control\\TimeZoneInformation";
const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

#[derive(Clone)]
struct Zone {
    key: String,
    name: String,
    bias: i32,
    dst: bool,
}
#[derive(Clone)]
struct Clock {
    on: bool,
    name: String,
    zone: String,
}
#[derive(Clone)]
struct Time {
    zones: Vec<Zone>,
    zone: String,
    dst_on: bool,
    auto_zone: bool,
    location: bool,
    auto_time: bool,
    domain: bool,
    server: String,
    last_sync: Option<u64>,
    clocks: [Clock; 2],
    seconds: bool,
    face: u8,
    /// Calendars, the plugin each comes from, and if it's shown.
    cals: Vec<(crate::calendar::Calendar, String, bool)>,
    cal_default: String,
    /// The formats of DATE_FMT.
    formats: Fmts,
    tray: bool,
}
fn zones() -> Vec<Zone> {
    let Some(k) = Key::open(HKEY_LOCAL_MACHINE, ZONES, 0) else { return vec![] };
    let mut v: Vec<Zone> = k
        .subkeys()
        .into_iter()
        .filter_map(|(key, _)| {
            let path = format!("{ZONES}\\{key}");
            // REG_TZI_FORMAT: three biases, then the standard and daylight dates
            let tzi = reg_get_binary(HKEY_LOCAL_MACHINE, &path, "TZI").filter(|b| b.len() >= 44)?;
            let bias = i32::from_le_bytes([tzi[0], tzi[1], tzi[2], tzi[3]]);
            let dst = tzi[14] != 0 || Key::open(HKEY_LOCAL_MACHINE, &format!("{path}\\Dynamic DST"), 0).is_some();
            let name = reg_get_string(HKEY_LOCAL_MACHINE, &path, "Display").filter(|s| !s.is_empty()).unwrap_or_else(|| key.clone());
            Some(Zone { key, name, bias, dst })
        })
        .collect();
    v.sort_by(|a, b| b.bias.cmp(&a.bias).then_with(|| a.name.cmp(&b.name)));
    v
}
fn clock_key(i: usize) -> String {
    format!("Control Panel\\TimeDate\\AdditionalClocks\\{}", i + 1)
}
fn read_time() -> Time {
    let kind = reg_get_string(HKEY_LOCAL_MACHINE, W32TIME, "Type").unwrap_or_default();
    let status = reg_get_string(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\W32Time\\Config\\Status", "LastGoodSampleInfo").unwrap_or_default();
    let clock = |i: usize| {
        let k = clock_key(i);
        Clock { on: reg_get_dword(HKEY_CURRENT_USER, &k, "Enable") == Some(1), name: reg_get_string(HKEY_CURRENT_USER, &k, "DisplayName").unwrap_or_else(|| tf!("Clock {0}", i + 1)), zone: reg_get_string(HKEY_CURRENT_USER, &k, "TzRegKeyName").unwrap_or_default() }
    };
    let cfg = crate::config::snapshot();
    let cals = crate::calendar::calendars()
        .into_iter()
        .map(|c| {
            let from = if c.key == crate::calendar::LOCAL { String::new() } else { crate::calendar::owner(&c.key).title() };
            let shown = !cfg.cal_hidden.contains(&c.key);
            (c, from, shown)
        })
        .collect();
    Time {
        zones: zones(),
        zone: reg_get_string(HKEY_LOCAL_MACHINE, ZONE_INFO, "TimeZoneKeyName").unwrap_or_default(),
        dst_on: reg_get_dword(HKEY_LOCAL_MACHINE, ZONE_INFO, "DynamicDaylightTimeDisabled") != Some(1),
        auto_zone: reg_get_dword(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\tzautoupdate", "Start").is_some_and(|s| s != 4),
        location: reg_get_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location", "Value").as_deref() != Some("Deny"),
        auto_time: !kind.eq_ignore_ascii_case("NoSync"),
        domain: kind.eq_ignore_ascii_case("NT5DS"),
        server: reg_get_string(HKEY_LOCAL_MACHINE, W32TIME, "NtpServer").unwrap_or_default().split([',', ' ']).next().unwrap_or("").to_string(),
        last_sync: status.split(';').next().and_then(|s| s.parse().ok()).filter(|&t: &u64| t > 0),
        clocks: [clock(0), clock(1)],
        seconds: cfg.clock_seconds,
        face: cfg.clock_face,
        cals,
        cal_default: crate::calendar::default_calendar(),
        formats: read_fmt(DATE_FMT),
        tray: reg_get_dword(HKEY_CURRENT_USER, ADVANCED, "ShowSystrayDateTimeValueName") != Some(0),
    }
}
fn zone_name<'a>(d: &'a Time, key: &'a str) -> &'a str {
    d.zones.iter().find(|z| z.key == key).map_or(key, |z| &z.name)
}
/// The ids of the calendars on the Date & time page start here.
const CAL0: u32 = 1000;
/// The ids of the formats on the Date & time page start here.
const FMT0: u32 = 40;
fn draw_time(d: &Time, p: &mut Pen) {
    let mut now = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    let h = p.s(44);
    gfx::label(p.dc, &fmt_clock_st(&now, false), &gfx::rcw(p.x, p.y, p.w, h), p.t.text, p.f.big);
    p.y += h;
    p.para(&format!("{}\n{}", stamp(&now, tr!("dddd, d MMMM yyyy"), false), zone_name(d, &d.zone)), p.t.dim);

    p.section(tr!("Clock and calendar"));
    p.native_row(tr!("Watch above the calendar"), tr!("Click the clock in the taskbar to see it, with the seconds"), 0, Ctl::Combo(crate::watch::NAMES[d.face.min(2) as usize].into()), true, 10);
    p.native_row(tr!("Show seconds in the taskbar"), tr!("Uses slightly more power"), 0, Ctl::Switch(d.seconds), true, 8);
    p.native_row(tr!("Show the date and time in the system tray"), tr!("In Windows' own taskbar"), 0, Ctl::Switch(d.tray), true, 9);
    p.section(tr!("Calendars"));
    let (name, from) = d.cals.iter().find(|c| c.0.key == d.cal_default).map_or(Default::default(), |c| (c.0.name.clone(), c.1.clone()));
    let about = if from.is_empty() { tr!("Where new events go").to_string() } else { tf!("Where new events go: {0}", from) };
    p.native_row(tr!("Default calendar"), &about, 0, Ctl::Combo(name), true, 11);
    p.para(tr!("Events shown in the calendar, with their reminders"), p.t.dim);
    for (i, (c, from, shown)) in d.cals.iter().enumerate() {
        let desc = if c.birthdays {
            tf!("{0} · From the birthdays of your contacts", from)
        } else if c.readonly { tf!("{0} · Can't be changed", from) } else { from.clone() };
        p.native_row(&c.name, &desc, 0, Ctl::Switch(*shown), true, CAL0 + i as u32);
    }
    p.section(tr!("Date and time formats"));
    p.para(tr!("For Windows, Rusty Explorer and most programs"), p.t.dim);
    for (i, (f, v)) in DATE_FMT.iter().zip(&d.formats).enumerate() {
        p.native_row(f.0, "", 0, Ctl::Combo(v.1.clone()), true, FMT0 + 10 + i as u32);
    }
    p.native_row(tr!("Reset all formats"), tr!("Dates, times, numbers and currency go back to those of your regional format"), 0, Ctl::Button(tr!("Reset").into()), true, FMT0 + 1);
    p.section(tr!("Time zone"));
    let loc = if d.location { tr!("Uses the location of this PC") } else { tr!("Turn on location services to use this") };
    p.native_row(tr!("Set time zone automatically"), loc, 0, Ctl::Switch(d.auto_zone), d.location || d.auto_zone, 1);
    if !d.location {
        p.nav_row(tr!("Location"), "", 1, go("PrivacyLocation2"));
    }
    p.native_row(tr!("Time zone"), "", 1, Ctl::Combo(zone_name(d, &d.zone).into()), !d.auto_zone, 2);
    if d.zones.iter().any(|z| z.key == d.zone && z.dst) {
        p.native_row(tr!("Adjust for daylight saving time automatically"), "", 1, Ctl::Switch(d.dst_on), true, 3);
    }
    p.section(tr!("Time"));
    if d.domain {
        p.native_row(tr!("Set time automatically"), tr!("Your organization's domain sets the time"), 0, Ctl::Switch(true), false, 4);
    } else {
        p.native_row(tr!("Set time automatically"), "", 0, Ctl::Switch(d.auto_time), true, 4);
    }
    p.native_row(tr!("Set the date and time manually"), "", 1, Ctl::Button(tr!("Change").into()), !d.auto_time, 5);
    let last = d.last_sync.map_or(tr!("Not synchronized yet").into(), |t| tf!("Last successful time synchronization: {0}", fmt_time(t)));
    p.native_row(tr!("Sync now"), &last, 0, Ctl::Button(tr!("Sync now").into()), d.auto_time, 6);
    if !d.domain {
        p.native_row(tr!("Time server"), "", 1, Ctl::Edit(d.server.clone()), true, 7);
    }
    p.section(tr!("Additional clocks"));
    for (i, c) in d.clocks.iter().enumerate() {
        let b = 20 + 10 * i as u32;
        p.native_row(&tf!("Clock {0}", i + 1), if c.on { zone_name(d, &c.zone) } else { tr!("Show the time of another time zone") }, 0, Ctl::Switch(c.on), true, b);
        if c.on {
            p.native_row(tr!("Time zone"), "", 1, Ctl::Combo(zone_name(d, &c.zone).into()), true, b + 1);
            p.native_row(tr!("Name"), "", 1, Ctl::Edit(c.name.clone()), true, b + 2);
        }
    }
    p.section(tr!("Related settings"));
    p.nav_row(tr!("Language and region"), "", 0, go("TimeRegionLanguage"));
}
fn act_time(d: &Time, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    let bit = |b: bool| if b { "1" } else { "0" };
    let names: Vec<String> = d.zones.iter().map(|z| z.name.clone()).collect();
    let at = |key: &str| d.zones.iter().position(|z| z.key == key);
    match id {
        1 => admin_job(&["auto-zone", bit(!d.auto_zone)]),
        2 => {
            let i = pick(hwnd, tr!("Time zone"), tr!("Time zone"), &names, at(&d.zone))?;
            set_zone(hwnd, d.zones[i].key.clone(), true)
        }
        3 => set_zone(hwnd, d.zone.clone(), !d.dst_on),
        4 => admin_job(&["auto-time", bit(!d.auto_time)]),
        5 => {
            let mut t = SYSTEMTIME::default();
            unsafe { GetLocalTime(&mut t) };
            let (mut day, mut clock) = (format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay), format!("{:02}:{:02}", t.wHour, t.wMinute));
            loop {
                let v = dialogs::form(hwnd, tr!("Change date and time"), "", vec![Field::text(tr!("Date (year-month-day)"), &day), Field::text(tr!("Time (24 hours, hour:minute)"), &clock)], tr!("Change"))?;
                (day, clock) = (v[0].text(), v[1].text());
                if let Some(n) = parse_time(&day, &clock) {
                    return admin_job(&["set-time", &n.map(|x| x.to_string()).join(",")]);
                }
                dialogs::error(hwnd, tr!("The date or the time isn't valid. Example: 2026-03-28 and 17:05."));
            }
        }
        6 => admin_job(&["sync-time"]),
        7 => {
            let list = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\DateTime\\Servers";
            let mut v: Vec<String> = reg_values(HKEY_LOCAL_MACHINE, list, false).into_iter().filter(|x| !x.0.is_empty()).map(|x| x.1).collect();
            let cur = v.iter().position(|s| s.eq_ignore_ascii_case(&d.server));
            v.push(tr!("Another server...").into());
            let i = choose(hwnd, x, y, &v, cur)?;
            let s = if i + 1 == v.len() { dialogs::prompt(hwnd, tr!("Time server"), tr!("Address of the server"), &d.server)?.trim().to_string() } else { v.swap_remove(i) };
            if !valid_host(&s) {
                dialogs::error(hwnd, tr!("The server's address isn't valid."));
                return None;
            }
            admin_job(&["time-server", &s])
        }
        8 => {
            let on = !d.seconds;
            crate::config::update(|c| c.clock_seconds = on);
            job(move || {
                set_dword(HKEY_CURRENT_USER, ADVANCED, "ShowSecondsInSystemClock", on as u32);
                announce("TraySettings");
            })
        }
        9 => {
            let on = !d.tray;
            job(move || {
                set_dword(HKEY_CURRENT_USER, ADVANCED, "ShowSystrayDateTimeValueName", on as u32);
                announce("TraySettings");
            })
        }
        10 => {
            let names = crate::watch::NAMES.map(String::from);
            let n = choose(hwnd, x, y, &names, Some(d.face as usize))? as u8;
            job(move || crate::config::update(|c| c.clock_face = n))
        }
        11 => {
            let v: Vec<_> = d.cals.iter().filter(|c| c.2 && !c.0.readonly).map(|c| &c.0).collect();
            let names: Vec<String> = v.iter().map(|c| crate::calendar::full_name(c)).collect();
            let key = v.get(choose(hwnd, x, y, &names, v.iter().position(|c| c.key == d.cal_default))?)?.key.clone();
            job(move || crate::config::update(|c| c.cal_default = key))
        }
        CAL0.. => {
            let (c, _, shown) = d.cals.get((id - CAL0) as usize)?;
            let (key, on) = (c.key.clone(), !shown);
            job(move || crate::calendar::show(&key, on))
        }
        FMT0.. => act_fmt(DATE_FMT, &d.formats, id - FMT0, hwnd, x, y),
        20..=39 => {
            let i = (id as usize - 20) / 10;
            let mut c = d.clocks[i].clone();
            match id % 10 {
                0 => {
                    c.on = !c.on;
                    if c.zone.is_empty() {
                        c.zone = d.zone.clone();
                    }
                }
                1 => c.zone = d.zones[pick(hwnd, &c.name, tr!("Time zone"), &names, at(&c.zone))?].key.clone(),
                _ => c.name = dialogs::prompt(hwnd, tr!("Additional clock"), tr!("Name"), &c.name)?.trim().chars().take(15).collect(),
            }
            job(move || {
                let k = clock_key(i);
                reg_set_string(HKEY_CURRENT_USER, &k, "DisplayName", &c.name);
                reg_set_string(HKEY_CURRENT_USER, &k, "TzRegKeyName", &c.zone);
                set_dword(HKEY_CURRENT_USER, &k, "Enable", c.on as u32);
            })
        }
        _ => None,
    }
}
/// tzutil does it without administrator rights; "_dstoff" is its way to leave daylight saving out.
fn set_zone(hwnd: HWND, key: String, dst: bool) -> Job {
    job(move || {
        let z = if dst { key } else { format!("{key}_dstoff") };
        if tool("tzutil.exe", &["/s", &z]) != Some(0) {
            dialogs::error(hwnd, tr!("Couldn't change the time zone."));
        }
        unsafe { PostMessageW(HWND_BROADCAST, 0x001E /*WM_TIMECHANGE*/, 0, 0) };
        announce("intl");
    })
}
fn parse_time(day: &str, clock: &str) -> Option<[u16; 6]> {
    let nums = |s: &str, c: &[char]| s.trim().split(c).map(|x| x.trim().parse::<u16>().ok()).collect::<Option<Vec<_>>>();
    let (d, t) = (nums(day, &['-', '/', '.'])?, nums(clock, &[':', '.'])?);
    if d.len() != 3 || !(2..=3).contains(&t.len()) {
        return None;
    }
    let leap = d[0] % 4 == 0 && (d[0] % 100 != 0 || d[0] % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let last = *days.get((d[1] as usize).checked_sub(1)?)?;
    let s = t.get(2).copied().unwrap_or(0);
    ((1980..=2099).contains(&d[0]) && (1..=last).contains(&d[2]) && t[0] < 24 && t[1] < 60 && s < 60).then_some([d[0], d[1], d[2], t[0], t[1], s])
}
fn valid_host(s: &str) -> bool {
    !s.is_empty() && s.len() < 254 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
}
/// Start the Windows Time service with its current settings.
fn start_time_service() {
    if reg_get_dword(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\W32Time", "Start") == Some(4) {
        tool("sc.exe", &["config", "w32time", "start=", "demand"]);
    }
    tool("net.exe", &["start", "w32time"]);
    tool("w32tm.exe", &["/config", "/update"]);
}
fn auto_time(on: bool) -> Res {
    if reg_get_string(HKEY_LOCAL_MACHINE, W32TIME, "Type").is_some_and(|t| t.eq_ignore_ascii_case("NT5DS")) {
        return Err(tr!("Your organization's domain sets the time.").into());
    }
    if !reg_set_string(HKEY_LOCAL_MACHINE, W32TIME, "Type", if on { "NTP" } else { "NoSync" }) {
        return Err(tr!("Windows didn't let this setting be changed.").into());
    }
    start_time_service();
    if on {
        tool("w32tm.exe", &["/resync", "/nowait"]);
    }
    Ok(())
}

// ------------------------------------------------------------------ locales
fn loc(name: &str, kind: u32) -> String {
    let mut b = [0u16; 512];
    let n = if name.is_empty() { None } else { Some(wz(name)) };
    unsafe { GetLocaleInfoEx(n.as_ref().map_or(null(), |n| n.as_ptr()), kind, b.as_mut_ptr(), 512) };
    from_wz(&b)
}
const DISPLAY_NAME: u32 = 0x72;
fn loc_name(tag: &str) -> String {
    Some(loc(tag, DISPLAY_NAME)).filter(|s| !s.is_empty()).unwrap_or_else(|| tag.to_string())
}
fn valid_tag(s: &str) -> bool {
    (2..=84).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}
unsafe extern "system" fn collect_ex(s: *const u16, _: u32, out: LPARAM) -> BOOL {
    (*(out as *mut Vec<String>)).push(from_ptr(s));
    1
}
unsafe extern "system" fn collect(s: *const u16, out: LPARAM) -> BOOL {
    (*(out as *mut Vec<String>)).push(from_ptr(s));
    1
}
/// (name in English, tag), by name.
fn locales() -> Vec<(String, String)> {
    let mut v: Vec<String> = vec![];
    unsafe { EnumSystemLocalesEx(collect_ex, 0x20 /*LOCALE_SPECIFICDATA*/, &mut v as *mut _ as LPARAM, null_mut()) };
    let mut v: Vec<_> = v.into_iter().filter(|t| valid_tag(t)).map(|t| (loc_name(&t), t)).collect();
    v.sort();
    v
}
fn geo_name(code: &str) -> String {
    let mut b = [0u16; 256];
    unsafe { GetGeoInfoEx(wz(code).as_ptr(), 8 /*GEO_FRIENDLYNAME*/, b.as_mut_ptr(), 256) };
    Some(from_wz(&b)).filter(|s| !s.is_empty()).unwrap_or_else(|| code.to_string())
}
fn countries() -> Vec<(String, String)> {
    let mut v: Vec<String> = vec![];
    unsafe { EnumSystemGeoNames(16 /*GEOCLASS_NATION*/, collect, &mut v as *mut _ as LPARAM) };
    let mut v: Vec<_> = v.into_iter().map(|c| (geo_name(&c), c)).collect();
    v.sort();
    v
}
/// Settings of Region through its documented answer file: elements, and attributes of the user.
fn intl(elements: &str, user: &str) -> Res {
    let xml = format!("<gs:GlobalizationServices xmlns:gs=\"urn:longhornGlobalizationUnattend\">\r\n<gs:UserList><gs:User UserID=\"Current\"{user}/></gs:UserList>\r\n{elements}\r\n</gs:GlobalizationServices>\r\n");
    let file = join_path(&temp_dir(), &format!("rusty-region-{}.xml", now_filetime()));
    std::fs::write(&file, xml).map_err(|e| e.to_string())?;
    let r = std::process::Command::new(expand_env("%SystemRoot%\\System32\\rundll32.exe")).raw_arg(format!("shell32.dll,Control_RunDLL intl.cpl,,/f:\"{file}\"")).creation_flags(0x0800_0000).status();
    let _ = std::fs::remove_file(&file);
    r.map(|_| ()).map_err(|e| e.to_string())
}
const CODEPAGE: &str = "SYSTEM\\CurrentControlSet\\Control\\Nls\\CodePage";
fn utf8(on: bool) -> Res {
    // turning it off goes back to the code pages of the system locale
    let sys = reg_get_string(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Nls\\Language", "Default").and_then(|s| u32::from_str_radix(&s, 16).ok()).unwrap_or(0x409);
    let tag = lcid_tag(sys).ok_or(tr!("The system language isn't known."))?;
    let mut set = vec![];
    // GetLocaleInfoEx may answer 65001 while this is on: then the ones kept when it was turned on
    for (name, kind) in [("ACP", 0x1004u32), ("OEMCP", 0xB), ("MACCP", 0x1011)] {
        let old = format!("RustyBefore{0}", name);
        let v = if on {
            if let Some(cur) = reg_get_string(HKEY_LOCAL_MACHINE, CODEPAGE, name).filter(|c| c != "65001") {
                reg_set_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\RustyExplorer", &old, &cur);
            }
            "65001".to_string()
        } else {
            let def = Some(loc(&tag, kind | 0x8000_0000)).filter(|s| s.parse::<u32>().is_ok_and(|n| n > 1 && n != 65001));
            def.or_else(|| reg_get_string(HKEY_LOCAL_MACHINE, "SOFTWARE\\RustyExplorer", &old)).ok_or(tr!("Choose the language for non-Unicode programs again to turn this off."))?
        };
        set.push((name, v));
    }
    if set.iter().all(|(n, v)| reg_set_string(HKEY_LOCAL_MACHINE, CODEPAGE, n, v)) { Ok(()) } else { Err(tr!("Windows didn't let this setting be changed.").into()) }
}
fn lcid_tag(id: u32) -> Option<String> {
    let hex = format!("{id:04x}");
    let mut v: Vec<String> = vec![];
    unsafe { EnumSystemLocalesEx(collect_ex, 0x20, &mut v as *mut _ as LPARAM, null_mut()) };
    v.into_iter().find(|t| loc(t, 1 /*LOCALE_ILANGUAGE*/).trim_start_matches('0').eq_ignore_ascii_case(hex.trim_start_matches('0')))
}

// ------------------------------------------------------------------ languages and keyboards
const PROFILE: &str = "Control Panel\\International\\User Profile";
const LAYOUTS: &str = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts";

#[derive(Clone)]
pub(super) struct Lang {
    pub(super) tag: String,
    name: String,
    /// ("0409:00000409" or "0411:{..}{..}", name)
    pub(super) inputs: Vec<(String, String)>,
}
#[derive(Clone)]
struct LangPage {
    langs: Vec<Lang>,
    /// Installed display languages, the one in use now and the one chosen.
    ui: Vec<String>,
    ui_now: String,
    ui_next: String,
    region: String,
    format: String,
    system: String,
    utf8: bool,
    device_region: String,
}
fn input_name(id: &str) -> String {
    let Some((lang, rest)) = id.split_once(':') else { return id.into() };
    let n = if rest.starts_with('{') && rest.len() >= 76 && rest.is_ascii() {
        reg_get_string(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\CTF\\TIP\\{}\\LanguageProfile\\0x0000{lang}\\{}", &rest[..38], &rest[38..]), "Description")
    } else {
        reg_get_string(HKEY_LOCAL_MACHINE, &format!("{LAYOUTS}\\{rest}"), "Layout Text")
    };
    n.filter(|s| !s.is_empty()).unwrap_or_else(|| id.into())
}
pub(super) fn languages() -> Vec<Lang> {
    get_multi(HKEY_CURRENT_USER, PROFILE, "Languages")
        .into_iter()
        .map(|tag| {
            let mut i: Vec<_> = dword_names(HKEY_CURRENT_USER, &format!("{PROFILE}\\{tag}")).into_iter().filter(|(n, _)| n.as_bytes().get(4) == Some(&b':') && n.len() > 12).collect();
            i.sort_by_key(|x| x.1);
            Lang { name: loc_name(&tag), inputs: i.into_iter().map(|(n, _)| (input_name(&n), n)).map(|(a, b)| (b, a)).collect(), tag }
        })
        .collect()
}
fn read_lang() -> LangPage {
    let mut ui: Vec<String> = Key::open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\MUI\\UILanguages", 0).map(|k| k.subkeys().into_iter().map(|s| s.0).collect()).unwrap_or_default();
    ui.sort();
    let first = |v: Vec<String>| v.into_iter().next();
    let desk = "Control Panel\\Desktop";
    let now = first(get_multi(HKEY_CURRENT_USER, desk, "PreferredUILanguages")).or_else(|| first(get_multi(HKEY_CURRENT_USER, &format!("{desk}\\MuiCached"), "MachinePreferredUILanguages"))).or_else(|| ui.first().cloned()).unwrap_or_default();
    let mut geo = [0u16; 16];
    unsafe { GetUserDefaultGeoName(geo.as_mut_ptr(), 16) };
    let sys = reg_get_string(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Nls\\Language", "Default").and_then(|s| u32::from_str_radix(&s, 16).ok()).and_then(lcid_tag).unwrap_or_default();
    let device = reg_get_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Control Panel\\DeviceRegion", "DeviceRegion").map(|id| {
        let mut b = [0u16; 256];
        unsafe { GetGeoInfoW(id as i32, 8, b.as_mut_ptr(), 256, 0) };
        from_wz(&b)
    });
    LangPage {
        langs: languages(),
        ui,
        ui_next: first(get_multi(HKEY_CURRENT_USER, desk, "PreferredUILanguagesPending")).unwrap_or_else(|| now.clone()),
        ui_now: now,
        region: from_wz(&geo),
        format: reg_get_string(HKEY_CURRENT_USER, "Control Panel\\International", "LocaleName").unwrap_or_default(),
        system: sys,
        utf8: reg_get_string(HKEY_LOCAL_MACHINE, CODEPAGE, "ACP").as_deref() == Some("65001"),
        device_region: device.unwrap_or_default(),
    }
}
const LANG0: u32 = 100;
const KB_ADD0: u32 = 300;
const KB0: u32 = 1000;

fn draw_lang(d: &LangPage, p: &mut Pen) {
    p.section(tr!("Language"));
    let next = d.ui_next != d.ui_now;
    p.native_row(tr!("Windows display language"), &if next { tf!("{0} from the next time you sign in", loc_name(&d.ui_next)) } else { tr!("Settings and other Windows parts appear in this language").into() }, 0, Ctl::Combo(loc_name(&d.ui_next)), d.ui.len() > 1, 1);
    p.native_row(tr!("Install a display language"), tr!("From a language pack file (.cab)"), 1, Ctl::Button(tr!("Install").into()), true, 2);
    p.native_row(tr!("Preferred languages"), tr!("Apps and websites appear in the first language of the list they support"), 0, Ctl::Button(tr!("Add a language").into()), true, 3);
    for (i, l) in d.langs.iter().enumerate() {
        let k: Vec<&str> = l.inputs.iter().map(|x| x.1.as_str()).collect();
        p.native_row(&l.name, &if k.is_empty() { l.tag.clone() } else { format!("{}  \u{2022}  Keyboards: {}", l.tag, k.join(", ")) }, 1, Ctl::Button(tr!("Options").into()), true, LANG0 + i as u32);
    }
    p.section(tr!("Region"));
    p.native_row(tr!("Country or region"), tr!("Windows and apps might use it to give you local content"), 0, Ctl::Combo(geo_name(&d.region)), true, 4);
    p.native_row(tr!("Regional format"), tr!("Windows and apps format dates, times and numbers by it"), 0, Ctl::Combo(loc_name(&d.format)), true, 5);
    let mut now = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    p.native_row(tr!("Example"), &format!("{}  \u{2022}  {}  \u{2022}  {}", stamp(&now, &loc("", 0x1F), false), stamp(&now, &loc("", 0x20), false), stamp(&now, &loc("", 0x1003), true)), 1, Ctl::None, true, 0);
    p.nav_row(tr!("Date and time formats"), "", 1, go("TimeRegionRegionAdvanced"));
    p.nav_row(tr!("Number formats"), "", 1, go("TimeRegionLanguageNumberFormat"));
    p.nav_row(tr!("Currency formats"), "", 1, go("TimeRegionLanguageCurrencyFormat"));
    if !d.device_region.is_empty() {
        p.native_row(tr!("Device setup region"), tr!("Chosen when Windows was installed"), 0, Ctl::Text(d.device_region.clone()), true, 0);
    }
    p.section(tr!("Administrative language settings"));
    p.native_row(tr!("Language for non-Unicode programs"), tr!("Older programs show their text in it. Needs a restart"), 0, Ctl::Combo(loc_name(&d.system)), true, 6);
    p.native_row(tr!("Use Unicode UTF-8 for worldwide language support"), tr!("Beta: some older programs show wrong characters with it. Needs a restart"), 0, Ctl::Switch(d.utf8), true, 7);
    p.native_row(tr!("Copy your language and region settings"), tr!("To the welcome screen and system accounts, or to accounts added later"), 0, Ctl::Button(tr!("Copy settings").into()), true, 8);
    p.section(tr!("Related settings"));
    p.nav_row(tr!("Date and time"), "", 0, go("TimeRegionDateTime"));
    p.nav_row(tr!("Keyboard"), "", 0, go("TimeLanguageKeyboard"));
    p.nav_row(tr!("Typing"), "", 0, go("TimeRegionSpelling2"));
}
fn act_lang(d: &LangPage, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    match id {
        1 => {
            let i = choose(hwnd, x, y, &d.ui.iter().map(|t| loc_name(t)).collect::<Vec<_>>(), d.ui.iter().position(|t| t.eq_ignore_ascii_case(&d.ui_next)))?;
            let tag = d.ui[i].clone();
            job(move || match intl(&format!("<gs:MUILanguagePreferences><gs:MUILanguage Value=\"{tag}\"/></gs:MUILanguagePreferences>"), "") {
                Ok(()) => dialogs::info(hwnd, tr!("Sign out and back in to see Windows in this language.")),
                Err(e) => dialogs::error(hwnd, &e),
            })
        }
        2 => {
            shell_exec(hwnd, &expand_env("%SystemRoot%\\System32\\lpksetup.exe"), "/i", None, None);
            None
        }
        3 => {
            let v: Vec<_> = locales().into_iter().filter(|l| !d.langs.iter().any(|x| x.tag.eq_ignore_ascii_case(&l.1))).collect();
            let i = pick(hwnd, tr!("Add a language"), tr!("Language (type its first letters)"), &v.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), None)?;
            let (tag, mut all) = (v[i].1.clone(), tags(d));
            all.push(tag.clone());
            job(move || {
                if !set_languages(&all) {
                    return dialogs::error(hwnd, tr!("Windows didn't add the language."));
                }
                // its usual keyboard, unless Windows already added one
                if !languages().iter().any(|l| l.tag.eq_ignore_ascii_case(&tag) && !l.inputs.is_empty()) {
                    if let Some(k) = loc(&tag, 0x5E /*LOCALE_SKEYBOARDSTOINSTALL*/).split(';').next().filter(|k| k.contains(':')) {
                        add_input(&tag, k);
                    }
                }
            })
        }
        4 => {
            let v = countries();
            let i = pick(hwnd, tr!("Country or region"), tr!("Country or region"), &v.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), v.iter().position(|c| c.1 == d.region))?;
            let c = v[i].1.clone();
            job(move || {
                if unsafe { SetUserGeoName(wz(&c).as_ptr()) } == 0 {
                    dialogs::error(hwnd, &tf!("Couldn't change the region.\n{0}", last_error()));
                }
                announce("intl");
            })
        }
        5 => {
            let v = locales();
            let i = pick(hwnd, tr!("Regional format"), tr!("Regional format"), &v.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), v.iter().position(|l| l.1.eq_ignore_ascii_case(&d.format)))?;
            set_format(hwnd, v[i].1.clone())
        }
        6 => {
            let v = locales();
            let i = pick(hwnd, tr!("Language for non-Unicode programs"), tr!("Language"), &v.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), v.iter().position(|l| l.1.eq_ignore_ascii_case(&d.system)))?;
            admin_job(&["system-locale", &v[i].1])
        }
        7 => admin_job(&["utf8", if d.utf8 { "0" } else { "1" }]),
        8 => {
            let v = dialogs::form(hwnd, tr!("Copy your settings"), tr!("Copy your display language, input languages, formats and location to:"), vec![Field::check(tr!("Welcome screen and system accounts"), true), Field::check(tr!("New user accounts"), false)], tr!("Copy"))?;
            let bit = |i: usize| if v[i].bool() { "1" } else { "0" };
            if !v[0].bool() && !v[1].bool() {
                return None;
            }
            admin_job(&["copy-intl", &my_sid(), bit(0), bit(1)])
        }
        _ => {
            let i = id.checked_sub(LANG0)? as usize;
            let l = d.langs.get(i)?.clone();
            let mut all = tags(d);
            const M: [&str; 5] = ["Move up", "Move down", "Add a keyboard...", "Language options", "Remove"];
            let m: Vec<usize> = (0..5).filter(|&k| !(k == 0 && i == 0 || k == 1 && i + 1 == all.len() || k == 4 && all.len() < 2)).collect();
            let k = m[choose(hwnd, x, y, &m.iter().map(|&k| M[k].to_string()).collect::<Vec<_>>(), None)?];
            match k {
                0 | 1 => {
                    all.swap(i, if k == 0 { i - 1 } else { i + 1 });
                    job(move || {
                        set_languages(&all);
                    })
                }
                2 => ask_keyboard(hwnd, &l),
                3 => {
                    crate::cpanel::open_setting_page(&format!("{LANG_PAGE}{}", l.tag));
                    None
                }
                _ => {
                    if !dialogs::confirm(hwnd, tr!("Remove language"), &tf!("Remove {0} and its keyboards from your languages?", l.name)) {
                        return None;
                    }
                    all.remove(i);
                    job(move || {
                        l.inputs.iter().for_each(|k| remove_input(&l.tag, &k.0));
                        if set_languages(&all) {
                            reg_delete_tree(HKEY_CURRENT_USER, &format!("{PROFILE}\\{}", l.tag));
                        }
                    })
                }
            }
        }
    }
}
fn set_format(hwnd: HWND, tag: String) -> Job {
    job(move || {
        let r = intl(&format!("<gs:UserLocale><gs:Locale Name=\"{tag}\" SetAsCurrent=\"true\" ResetAllSettings=\"true\"/></gs:UserLocale>"), "");
        let now = reg_get_string(HKEY_CURRENT_USER, "Control Panel\\International", "LocaleName").unwrap_or_default();
        if r.is_err() || !now.eq_ignore_ascii_case(&tag) {
            dialogs::error(hwnd, tr!("Windows didn't change the regional format."));
        }
        announce("intl");
    })
}
fn tags(d: &LangPage) -> Vec<String> {
    d.langs.iter().map(|l| l.tag.clone()).collect()
}

/// The user's languages, through GlobalizationPreferences; the registry when it says no.
pub(super) fn set_languages(v: &[String]) -> bool {
    if v.is_empty() {
        return false;
    }
    const STATICS2: GUID = winrt::iid("fcce85f1-4300-4cd0-9cac-1a8e7b7e18f4");
    let same = || {
        let now = get_multi(HKEY_CURRENT_USER, PROFILE, "Languages");
        now.len() == v.len() && now.iter().zip(v).all(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    if let Some(f) = winrt::factory("Windows.System.UserProfile.GlobalizationPreferences", &STATICS2) {
        let list = StrList::new(v.to_vec(), false);
        let mut ok = 0u8;
        let set: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u8) -> HRESULT = unsafe { f.f(7) };
        if unsafe { set(f.0, list.0, &mut ok) } == 0 && ok != 0 && same() {
            return true;
        }
    }
    let ok = set_multi(HKEY_CURRENT_USER, PROFILE, "Languages", v);
    announce("intl");
    ok && same()
}

/// IIterable<String> / IIterator<String> over a list.
#[repr(C)]
struct StrList {
    vt: *const usize,
    rc: AtomicU32,
    iterator: bool,
    at: AtomicU32,
    v: Vec<String>,
}
impl StrList {
    fn new(v: Vec<String>, iterator: bool) -> Com {
        static VT: OnceLock<[[usize; 10]; 2]> = OnceLock::new();
        let vt = VT.get_or_init(|| {
            let base = |a: usize, b: usize, c: usize, d: usize| [Self::qi as *const () as usize, Self::add_ref as *const () as usize, Self::release as *const () as usize, Self::iids as *const () as usize, Self::class_name as *const () as usize, Self::trust as *const () as usize, a, b, c, d];
            [base(Self::first as *const () as usize, 0, 0, 0), base(Self::current as *const () as usize, Self::has as *const () as usize, Self::next as *const () as usize, Self::many as *const () as usize)]
        });
        Com(Box::into_raw(Box::new(StrList { vt: vt[iterator as usize].as_ptr(), rc: AtomicU32::new(1), iterator, at: AtomicU32::new(0), v })) as *mut c_void)
    }
    unsafe extern "system" fn qi(this: *mut StrList, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        const UNKNOWN: GUID = winrt::iid("00000000-0000-0000-c000-000000000046");
        const INSPECTABLE: GUID = winrt::iid("af86e2e0-b12d-4c6a-9c5a-d7aa65101e90");
        const AGILE: GUID = winrt::iid("94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90");
        const ITERABLE: GUID = winrt::iid("e2fcc7c1-3bfc-5a0b-b2b0-72e769d1cb7e");
        const ITERATOR: GUID = winrt::iid("8c304ebb-6615-50a4-8829-879ecd443236");
        let mine = if (*this).iterator { ITERATOR } else { ITERABLE };
        if [UNKNOWN, INSPECTABLE, AGILE, mine].contains(&*iid) {
            Self::add_ref(this);
            *out = this as *mut c_void;
            0
        } else {
            *out = null_mut();
            0x8000_4002u32 as HRESULT // E_NOINTERFACE
        }
    }
    unsafe extern "system" fn add_ref(this: *mut StrList) -> u32 {
        (*this).rc.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn release(this: *mut StrList) -> u32 {
        let n = (*this).rc.fetch_sub(1, Ordering::AcqRel) - 1;
        if n == 0 {
            drop(Box::from_raw(this));
        }
        n
    }
    unsafe extern "system" fn iids(_: *mut StrList, n: *mut u32, out: *mut *mut GUID) -> HRESULT {
        *n = 0;
        *out = null_mut();
        0
    }
    unsafe extern "system" fn class_name(_: *mut StrList, out: *mut *mut c_void) -> HRESULT {
        *out = null_mut();
        0
    }
    unsafe extern "system" fn trust(_: *mut StrList, out: *mut i32) -> HRESULT {
        *out = 0;
        0
    }
    unsafe extern "system" fn first(this: *mut StrList, out: *mut *mut c_void) -> HRESULT {
        let it = StrList::new((*this).v.clone(), true);
        *out = it.0;
        std::mem::forget(it);
        0
    }
    unsafe fn put(s: &str, out: *mut *mut c_void) {
        let h = HStr::new(s);
        *out = h.0;
        std::mem::forget(h);
    }
    unsafe extern "system" fn current(this: *mut StrList, out: *mut *mut c_void) -> HRESULT {
        match (&(*this).v).get((*this).at.load(Ordering::Relaxed) as usize) {
            Some(s) => {
                Self::put(s, out);
                0
            }
            None => 0x8000_000Bu32 as HRESULT, // E_BOUNDS
        }
    }
    unsafe extern "system" fn has(this: *mut StrList, out: *mut u8) -> HRESULT {
        *out = (((*this).at.load(Ordering::Relaxed) as usize) < (*this).v.len()) as u8;
        0
    }
    unsafe extern "system" fn next(this: *mut StrList, out: *mut u8) -> HRESULT {
        if ((*this).at.load(Ordering::Relaxed) as usize) < (*this).v.len() {
            (*this).at.fetch_add(1, Ordering::Relaxed);
        }
        Self::has(this, out)
    }
    unsafe extern "system" fn many(this: *mut StrList, cap: u32, items: *mut *mut c_void, got: *mut u32) -> HRESULT {
        let mut n = 0;
        while n < cap {
            let Some(s) = (&(*this).v).get((*this).at.load(Ordering::Relaxed) as usize) else { break };
            Self::put(s, items.add(n as usize));
            (*this).at.fetch_add(1, Ordering::Relaxed);
            n += 1;
        }
        *got = n;
        0
    }
}

/// input.dll's documented way to add (0) or remove (1) a keyboard for the user.
fn install_input(id: &str, flags: u32) -> bool {
    let Some(f) = dynproc("input.dll", b"InstallLayoutOrTip\0") else { return false };
    let f: unsafe extern "system" fn(*const u16, u32) -> BOOL = unsafe { std::mem::transmute(f) };
    unsafe { f(wz(id).as_ptr(), flags) != 0 }
}
pub(super) fn add_input(tag: &str, id: &str) -> bool {
    let done = install_input(id, 0);
    // Windows' language list has it too
    let key = format!("{PROFILE}\\{tag}");
    let have = dword_names(HKEY_CURRENT_USER, &key);
    if done && !have.iter().any(|x| x.0.eq_ignore_ascii_case(id)) {
        let next = have.iter().filter(|x| x.0.contains(':')).map(|x| x.1).max().unwrap_or(0) + 1;
        set_dword(HKEY_CURRENT_USER, &key, id, next);
    }
    done
}
fn remove_input(tag: &str, id: &str) {
    install_input(id, 1 /*ILOT_UNINSTALL*/);
    reg_delete_value(HKEY_CURRENT_USER, &format!("{PROFILE}\\{tag}"), id);
}
/// What can be typed with in a language: its input methods, then every keyboard layout.
fn inputs_for(l: &Lang) -> Vec<(String, String)> {
    let lang = l.inputs.first().map(|x| x.0[..4].to_string()).unwrap_or_else(|| {
        let s = loc(&l.tag, 1);
        format!("{:0>4}", s.trim_start_matches('0').to_uppercase())
    });
    let mut tips = vec![];
    let tip = "SOFTWARE\\Microsoft\\CTF\\TIP";
    for (clsid, _) in Key::open(HKEY_LOCAL_MACHINE, tip, 0).map(|k| k.subkeys()).unwrap_or_default() {
        let path = format!("{tip}\\{clsid}\\LanguageProfile\\0x0000{lang}");
        for (g, _) in Key::open(HKEY_LOCAL_MACHINE, &path, 0).map(|k| k.subkeys()).unwrap_or_default() {
            if let Some(n) = reg_get_string(HKEY_LOCAL_MACHINE, &format!("{path}\\{g}"), "Description").filter(|n| !n.is_empty()) {
                if clsid.len() == 38 && g.len() == 38 {
                    tips.push((format!("{lang}:{clsid}{g}"), n));
                }
            }
        }
    }
    let mut keys: Vec<(String, String)> = Key::open(HKEY_LOCAL_MACHINE, LAYOUTS, 0)
        .map(|k| k.subkeys())
        .unwrap_or_default()
        .into_iter()
        // the layouts under E0.. are the old input methods
        .filter(|k| k.0.len() == 8 && k.0.starts_with('0'))
        .filter_map(|k| reg_get_string(HKEY_LOCAL_MACHINE, &format!("{LAYOUTS}\\{}", k.0), "Layout Text").map(|n| (format!("{lang}:{}", k.0.to_uppercase()), n)))
        .collect();
    keys.sort_by(|a, b| a.1.cmp(&b.1));
    tips.append(&mut keys);
    tips.retain(|t| !l.inputs.iter().any(|x| x.0.eq_ignore_ascii_case(&t.0)));
    tips
}
fn ask_keyboard(hwnd: HWND, l: &Lang) -> Job {
    let v = inputs_for(l);
    let i = pick(hwnd, tr!("Add a keyboard"), &tf!("Keyboard for {0}", l.name), &v.iter().map(|x| x.1.clone()).collect::<Vec<_>>(), None)?;
    let (tag, id) = (l.tag.clone(), v[i].0.clone());
    job(move || {
        if !add_input(&tag, &id) {
            dialogs::error(hwnd, tr!("Windows didn't add the keyboard."));
        }
    })
}

// ---- options of a language: its features and keyboards
pub const LANG_PAGE: &str = "LanguageOptions/";
/// (name of the Windows capability, name, description)
const FEATURES: [(&str, &str, &str); 5] = [
    ("Basic", "Basic typing", "Spelling, text suggestions and input methods. The other features need it"),
    ("Handwriting", "Handwriting", "Write with a pen or a finger"),
    ("OCR", "Text recognition", "Read the text in pictures"),
    ("Speech", "Speech recognition", "Dictate and speak to Windows"),
    ("TextToSpeech", "Text to speech", "Voices that read aloud"),
];
const OWN_KEY: &str = "SOFTWARE\\RustyExplorer";
/// Written by the elevated step while it works: "Speech 45".
const FEATURE_PROGRESS: &str = "LanguageFeature";
/// The language being changed, and how far it is. One at a time.
static FEATURE_JOB: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);

/// The key of the page that installs the features of a language.
pub fn language_page(tag: &str) -> String {
    format!("{LANG_PAGE}{tag}")
}
/// Is Windows' speech recognition for this language installed?
pub fn has_speech(tag: &str) -> bool {
    installed_features(&cap_tag(tag))[3]
}
/// A feature with those it needs that aren't there yet, in the order to install them.
fn with_needed(feature: &str, have: &[bool; 5]) -> String {
    let needs: &[&str] = match feature {
        "Basic" => &[],
        "Speech" => &["Basic", "TextToSpeech"],
        _ => &["Basic"],
    };
    let there = |n: &str| FEATURES.iter().position(|f| f.0 == n).is_some_and(|i| have[i]);
    let mut v: Vec<&str> = needs.iter().copied().filter(|n| !there(n)).collect();
    v.push(feature);
    v.join(",")
}
pub fn lang_title(key: &str) -> Option<String> {
    key.strip_prefix(LANG_PAGE).filter(|t| valid_tag(t)).map(loc_name)
}
/// The name Windows' capabilities have for a language: "ja" is ja-JP, "zh-Hans-CN" is zh-CN.
pub(super) fn cap_tag(tag: &str) -> String {
    let mut b = [0u16; 85];
    let n = unsafe { ResolveLocaleName(wz(tag).as_ptr(), b.as_mut_ptr(), 85) };
    if n > 1 { from_wz(&b) } else { tag.to_string() }
}
/// Install or remove a feature: DISM's exit code.
fn dism_feature(f: &str, tag: &str, add: bool) -> Option<i32> {
    use std::io::Read;
    reg_set_string(HKEY_LOCAL_MACHINE, OWN_KEY, FEATURE_PROGRESS, f);
    let mut c = std::process::Command::new(tool_path("dism.exe"));
    c.args(["/English", "/Online", "/NoRestart", if add { "/Add-Capability" } else { "/Remove-Capability" }, &format!("/CapabilityName:Language.{f}~~~{tag}~0.0.1.0")]);
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/);
    let mut child = c.spawn().ok()?;
    let (mut tail, mut buf, mut last) = (String::new(), [0u8; 512], None);
    if let Some(mut out) = child.stdout.take() {
        while let Ok(n @ 1..) = out.read(&mut buf) {
            tail.extend(buf[..n].iter().filter(|b| b.is_ascii()).map(|b| *b as char));
            let now = last_percent(&tail);
            if now.is_some() && now != last {
                last = now;
                reg_set_string(HKEY_LOCAL_MACHINE, OWN_KEY, FEATURE_PROGRESS, &format!("{f} {}", now.unwrap_or(0)));
            }
            // a number may be cut in two
            let cut = tail.len().saturating_sub(80);
            tail.drain(..cut);
        }
    }
    child.wait().ok()?.code()
}
/// The last "45.0%" of DISM's progress bar.
fn last_percent(s: &str) -> Option<u32> {
    let s = &s[..s.rfind('%')?];
    let from = s.rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |i| i + 1);
    s[from..].parse::<f32>().ok().map(|v| v.min(100.0) as u32)
}
/// "Speech 45" as "Speech recognition: 45%".
fn progress_text(s: &str) -> String {
    let mut w = s.split(' ');
    let f = w.next().unwrap_or("");
    let name = FEATURES.iter().find(|x| x.0 == f).map_or(f, |x| x.1);
    w.next().map_or_else(|| tf!("{0}: starting", name), |n| format!("{name}: {n}%"))
}
/// Whether a package of Windows' list is this feature of this language.
fn is_feature(package: &str, feature: &str, tag: &str) -> bool {
    let p = package.to_ascii_lowercase();
    p.strip_prefix(&format!("microsoft-windows-languagefeatures-{feature}-{tag}-package~").to_ascii_lowercase()).is_some_and(|rest| !rest.contains("~wow64~"))
}
fn installed_features(tag: &str) -> [bool; 5] {
    const PACKAGES: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\Packages";
    let all = Key::open(HKEY_LOCAL_MACHINE, PACKAGES, 0).map(|k| k.subkeys()).unwrap_or_default();
    let installed = |n: &str| reg_get_dword(HKEY_LOCAL_MACHINE, &format!("{PACKAGES}\\{n}"), "CurrentState") == Some(0x70);
    FEATURES.map(|f| all.iter().any(|p| is_feature(&p.0, f.0, tag) && installed(&p.0)))
}

#[derive(Clone)]
struct OptionsData {
    lang: Lang,
    /// In the user's language list.
    listed: bool,
    /// Windows is shown in it (or can be): it needs the basic typing.
    display: bool,
    have: [bool; 5],
    format: String,
    /// Keyboards of all the user's languages.
    keyboards: usize,
}
struct LangOptions {
    tag: String,
    d: Load<OptionsData>,
}
fn read_options(tag: &str) -> OptionsData {
    let all = languages();
    let lang = all.iter().find(|l| l.tag.eq_ignore_ascii_case(tag)).cloned();
    let cap = cap_tag(tag);
    let ui = Key::open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\MUI\\UILanguages", 0).map(|k| k.subkeys()).unwrap_or_default();
    OptionsData {
        listed: lang.is_some(),
        lang: lang.unwrap_or_else(|| Lang { tag: tag.into(), name: loc_name(tag), inputs: vec![] }),
        display: ui.iter().any(|u| u.0.eq_ignore_ascii_case(&cap)),
        have: installed_features(&cap),
        format: reg_get_string(HKEY_CURRENT_USER, "Control Panel\\International", "LocaleName").unwrap_or_default(),
        keyboards: all.iter().map(|l| l.inputs.len()).sum(),
    }
}
const FEAT_ALL: u32 = 1;
const FORMAT: u32 = 2;
const KB_NEW: u32 = 3;
const FEAT0: u32 = 10;
impl Native for LangOptions {
    fn draw(&self, p: &mut Pen) {
        let d = self.d.get();
        let Some(d) = &*d else { return p.para(tr!("Loading..."), p.t.dim) };
        let busy = FEATURE_JOB.lock().unwrap().clone();
        p.section(tr!("Language features"));
        if let Some((tag, text)) = &busy {
            p.native_row(&if tag.eq_ignore_ascii_case(&self.tag) { tr!("Working").into() } else { tf!("Working on {0}", loc_name(tag)) }, text, 0, Ctl::None, true, 0);
        }
        for (i, (f, have)) in FEATURES.iter().zip(d.have).enumerate() {
            let others = d.have[1..].contains(&true);
            let (desc, can) = match (have, i) {
                (true, 0) if d.display => (tr!("Installed. The display language needs it"), false),
                (true, 0) if others => (tr!("Installed. The other features need it"), false),
                (true, _) => (tr!("Installed"), true),
                _ => (f.2, true),
            };
            p.native_row(f.1, desc, 0, if have && !can { Ctl::None } else { Ctl::Button(if have { tr!("Remove") } else { tr!("Install") }.into()) }, busy.is_none(), FEAT0 + i as u32);
        }
        if d.have.contains(&false) {
            p.native_row(tr!("Everything that is missing"), tr!("Downloads from Windows Update. Not every language has every feature"), 0, Ctl::Button(tr!("Install all").into()), busy.is_none(), FEAT_ALL);
        }
        if d.listed {
            p.section(tr!("Keyboards"));
            for (i, k) in d.lang.inputs.iter().enumerate() {
                p.native_row(&k.1, "", 0, if d.keyboards < 2 { Ctl::None } else { Ctl::Button(tr!("Remove").into()) }, true, KB0 + i as u32);
                if let Some(page) = super::ime::page_of_input(&k.0) {
                    p.nav_row(tr!("Keyboard options"), &k.1, 1, go(page));
                }
            }
            p.native_row(tr!("Add a keyboard"), "", 0, Ctl::Button(tr!("Add").into()), true, KB_NEW);
        }
        p.section(tr!("Regional format"));
        let own = cap_tag(&self.tag);
        let same = d.format.eq_ignore_ascii_case(&own);
        p.native_row(&loc_name(&own), &if same { tr!("Dates, times and numbers use it").to_string() } else { tf!("Now in use: {0}", loc_name(&d.format)) }, 0, if same { Ctl::None } else { Ctl::Button(tr!("Use this format").into()) }, true, FORMAT);
        p.nav_row(tr!("Language and region"), "", 0, go("TimeRegionLanguage"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let Some(d) = self.d.get().clone() else { return };
        let tag = self.tag.clone();
        let work = match id {
            FEAT_ALL => {
                let list: Vec<&str> = FEATURES.iter().zip(d.have).filter(|f| !f.1).map(|f| f.0 .0).collect();
                change_features(hwnd, &tag, list.join(","), true)
            }
            FORMAT => set_format(hwnd, cap_tag(&tag)),
            KB_NEW => ask_keyboard(hwnd, &d.lang),
            KB0.. => (|| {
                let k = d.lang.inputs.get((id - KB0) as usize)?.clone();
                if d.keyboards < 2 || !dialogs::confirm(hwnd, tr!("Remove keyboard"), &tf!("Remove the keyboard \"{0}\" of {1}?", k.1, d.lang.name)) {
                    return None;
                }
                let tag = d.lang.tag.clone();
                job(move || remove_input(&tag, &k.0))
            })(),
            _ => (|| {
                let i = id.checked_sub(FEAT0)? as usize;
                let (f, have) = (FEATURES.get(i)?, *d.have.get(i)?);
                if have && !dialogs::confirm(hwnd, tr!("Remove feature"), &tf!("Remove {0} of {1} from this PC? It affects everyone who uses it.", f.1.to_lowercase(), d.lang.name)) {
                    return None;
                }
                change_features(hwnd, &tag, if have { f.0.into() } else { with_needed(f.0, &d.have) }, !have)
            })(),
        };
        if let Some(work) = work {
            let tag = self.tag.clone();
            self.d.again(hwnd, move || {
                work();
                read_options(&tag)
            });
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
/// Install or remove features in an elevated run, showing how far it is.
fn change_features(hwnd: HWND, tag: &str, list: String, add: bool) -> Job {
    {
        let mut j = FEATURE_JOB.lock().unwrap();
        if j.is_some() {
            return None;
        }
        *j = Some((tag.to_string(), tr!("Starting").into()));
    }
    invalidate(hwnd);
    let tag = tag.to_string();
    job(move || {
        let (stop, wait) = std::sync::mpsc::channel::<()>();
        let watch = std::thread::spawn(move || {
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(std::time::Duration::from_millis(500)) {
                let Some(s) = reg_get_string(HKEY_LOCAL_MACHINE, OWN_KEY, FEATURE_PROGRESS) else { continue };
                if let Some(j) = &mut *FEATURE_JOB.lock().unwrap() {
                    j.1 = progress_text(&s);
                }
                invalidate(hwnd);
            }
        });
        admin(&["lang-features", &tag, &list, if add { "add" } else { "remove" }]);
        drop(stop);
        let _ = watch.join();
        *FEATURE_JOB.lock().unwrap() = None;
    })
}

type Keyboards = (LangPage, Vec<bool>);
fn draw_keyboards(d: &Keyboards, p: &mut Pen) {
    p.section(tr!("Installed keyboards"));
    for (i, l) in d.0.langs.iter().enumerate() {
        p.native_row(&l.name, &l.tag, 0, Ctl::Button(tr!("Add a keyboard").into()), true, KB_ADD0 + i as u32);
        for (j, k) in l.inputs.iter().enumerate() {
            let only = d.0.langs.iter().map(|l| l.inputs.len()).sum::<usize>() < 2;
            p.native_row(&k.1, "", 1, if only { Ctl::None } else { Ctl::Button(tr!("Remove").into()) }, true, KB0 + (i * 50 + j) as u32);
            if let Some(page) = super::ime::page_of_input(&k.0) {
                p.nav_row(tr!("Keyboard options"), &k.1, 1, go(page));
            }
        }
    }
    p.nav_row(tr!("Add a language"), "", 0, go("TimeRegionLanguage"));
    draw_typing(&d.1, p);
}
fn act_keyboards(d: &Keyboards, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    if id >= KB0 {
        let n = (id - KB0) as usize;
        let l = d.0.langs.get(n / 50)?;
        let k = l.inputs.get(n % 50)?.clone();
        if !dialogs::confirm(hwnd, tr!("Remove keyboard"), &tf!("Remove the keyboard \"{0}\" of {1}?", k.1, l.name)) {
            return None;
        }
        let tag = l.tag.clone();
        return job(move || remove_input(&tag, &k.0));
    }
    if id >= KB_ADD0 {
        return ask_keyboard(hwnd, d.0.langs.get((id - KB_ADD0) as usize)?);
    }
    act_typing(&d.1, id, hwnd, x, y)
}

// ---- typing
const TIP: &str = "Software\\Microsoft\\TabletTip\\1.7";
const INPUT: &str = "Software\\Microsoft\\Input\\Settings";
/// (name, description, key, value, on when it isn't set)
const TYPING: [(&str, &str, &str, &str, bool); 9] = [
    ("Show text suggestions when typing on the physical keyboard", "", INPUT, "EnableHwkbTextPrediction", false),
    ("Multilingual text suggestions", "For the languages you type in that use the Latin script", INPUT, "MultilingualEnabled", false),
    ("Autocorrect misspelled words", "", TIP, "EnableAutocorrection", true),
    ("Highlight misspelled words", "", TIP, "EnableSpellchecking", true),
    ("Play key sounds as I type", "", TIP, "EnableKeyAudioFeedback", true),
    ("Capitalize the first letter of each sentence", "", TIP, "EnableAutoShiftEngage", true),
    ("Add a period after I double-tap the Spacebar", "", TIP, "EnableDoubleTapSpace", true),
    ("Show the voice typing mic button", "", TIP, "IsVoiceTypingKeyEnabled", true),
    ("Typing insights", "Counts how autocorrect, suggestions and spell check helped you. Kept on this PC", INPUT, "InsightsEnabled", true),
];
const TAP: [&str; 3] = ["Never", "When no keyboard is attached", "Always"];
/// The switches of TYPING, then two bits with the choice of TAP.
fn read_typing() -> Vec<bool> {
    let mut v: Vec<bool> = TYPING.iter().map(|t| reg_get_dword(HKEY_CURRENT_USER, t.2, t.3).map_or(t.4, |x| x != 0)).collect();
    let tap = reg_get_dword(HKEY_CURRENT_USER, TIP, "TouchKeyboardTapInvoke").unwrap_or(1).min(2);
    v.extend([tap & 1 != 0, tap & 2 != 0]);
    v
}
const TYPE0: u32 = 10;
fn typing_row(d: &[bool], p: &mut Pen, i: usize, level: i32) {
    p.native_row(TYPING[i].0, TYPING[i].1, level, Ctl::Switch(d.get(i) == Some(&true)), true, TYPE0 + i as u32);
}
fn tap_of(d: &[bool]) -> usize {
    (d.get(9) == Some(&true)) as usize + 2 * (d.get(10) == Some(&true)) as usize
}
fn draw_typing(d: &Vec<bool>, p: &mut Pen) {
    p.section(tr!("Typing"));
    (0..4).for_each(|i| typing_row(d, p, i, 0));
    p.section(tr!("Touch keyboard"));
    (4..8).for_each(|i| typing_row(d, p, i, 0));
    p.native_row(tr!("Show the touch keyboard"), tr!("When a text box is tapped"), 0, Ctl::Combo(TAP[tap_of(d).min(2)].into()), true, 1);
    p.nav_row(tr!("Touch keyboard size and theme"), "", 0, go("PersonalizeTextInput"));
    p.section(tr!("More"));
    p.nav_row(tr!("Typing insights"), "", 0, go("TimeRegionKeyboardInsights"));
    p.nav_row(tr!("Advanced keyboard settings"), tr!("Default input method, switching, language bar and hot keys"), 0, go("TimeRegionKeyboardAdvanced"));
    p.nav_row(tr!("Language and region"), "", 0, go("TimeRegionLanguage"));
    p.nav_row(tr!("Inking and typing personalization"), "", 0, go("PrivacyPersonalization2"));
    p.nav_row(tr!("Text cursor"), "", 0, go("EaseOfAccessCursor2"));
}
fn draw_insights(d: &Vec<bool>, p: &mut Pen) {
    typing_row(d, p, 8, 0);
}
fn act_typing(d: &Vec<bool>, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    if id == 1 {
        let i = choose(hwnd, x, y, &TAP.map(String::from), Some(tap_of(d)))?;
        return job(move || {
            set_dword(HKEY_CURRENT_USER, TIP, "TouchKeyboardTapInvoke", i as u32);
        });
    }
    let i = id.checked_sub(TYPE0)? as usize;
    let (t, on) = (TYPING.get(i)?, !*d.get(i)?);
    job(move || {
        set_dword(HKEY_CURRENT_USER, t.2, t.3, on as u32);
    })
}

// ---- advanced keyboard settings
#[derive(Clone)]
struct KbAdv {
    langs: Vec<Lang>,
    default: String,
    per_window: bool,
    emoji: bool,
}
const TEXT_SERVICES: &str = "rundll32.exe shell32.dll,Control_RunDLL input.dll,,{C07337D3-DB2C-4D0B-9A93-B722A6C106E2}";
fn read_kbadv() -> KbAdv {
    let mut on: BOOL = 0;
    unsafe { SystemParametersInfoW(0x104E /*SPI_GETTHREADLOCALINPUTSETTINGS*/, 0, &mut on as *mut BOOL as *mut c_void, 0) };
    KbAdv {
        langs: languages(),
        default: reg_get_string(HKEY_CURRENT_USER, PROFILE, "InputMethodOverride").unwrap_or_default(),
        per_window: on != 0,
        emoji: reg_get_dword(HKEY_CURRENT_USER, INPUT, "EnableExpressiveInputEmojiMultipleSelection") == Some(1),
    }
}
fn all_inputs(d: &KbAdv) -> Vec<(String, String)> {
    d.langs.iter().flat_map(|l| l.inputs.iter().map(move |k| (k.0.clone(), format!("{} - {}", l.name, k.1)))).collect()
}
fn draw_kbadv(d: &KbAdv, p: &mut Pen) {
    let cur = if d.default.is_empty() { tr!("Use language list (recommended)").into() } else { all_inputs(d).into_iter().find(|x| x.0.eq_ignore_ascii_case(&d.default)).map_or_else(|| input_name(&d.default), |x| x.1) };
    p.native_row(tr!("Override for default input method"), tr!("If it should be other than the first of your language list. Applies at the next sign-in"), 0, Ctl::Combo(cur), true, 1);
    p.section(tr!("Switching input methods"));
    p.native_row(tr!("Let me use a different input method for each app window"), "", 0, Ctl::Switch(d.per_window), true, 2);
    p.nav_row(tr!("Language bar options"), "", 0, run(TEXT_SERVICES));
    p.nav_row(tr!("Input language hot keys"), "", 0, run(&format!("{TEXT_SERVICES}{{HOTKEYS}}")));
    p.section(tr!("Emoji panel"));
    p.native_row(tr!("Don't close the panel automatically after an emoji has been entered"), "", 0, Ctl::Switch(d.emoji), true, 3);
}
fn act_kbadv(d: &KbAdv, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    match id {
        1 => {
            let v = all_inputs(d);
            let names: Vec<String> = std::iter::once(tr!("Use language list (recommended)").to_string()).chain(v.iter().map(|x| x.1.clone())).collect();
            let cur = if d.default.is_empty() { Some(0) } else { v.iter().position(|x| x.0.eq_ignore_ascii_case(&d.default)).map(|i| i + 1) };
            let i = choose(hwnd, x, y, &names, cur)?;
            let new = i.checked_sub(1).map(|i| v[i].0.clone());
            job(move || {
                match new {
                    Some(k) => reg_set_string(HKEY_CURRENT_USER, PROFILE, "InputMethodOverride", &k),
                    None => reg_delete_value(HKEY_CURRENT_USER, PROFILE, "InputMethodOverride"),
                };
            })
        }
        2 => {
            let on = !d.per_window;
            job(move || {
                unsafe { SystemParametersInfoW(0x104F /*SPI_SETTHREADLOCALINPUTSETTINGS*/, 0, on as usize as *mut c_void, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) };
            })
        }
        3 => {
            let on = !d.emoji;
            job(move || {
                set_dword(HKEY_CURRENT_USER, INPUT, "EnableExpressiveInputEmojiMultipleSelection", on as u32);
            })
        }
        _ => None,
    }
}

// ------------------------------------------------------------------ formats
#[derive(Clone, Copy, PartialEq)]
enum F {
    Calendar,
    Day,
    ShortDate,
    LongDate,
    ShortTime,
    LongTime,
    /// A text: suggestions and the most characters.
    Text(&'static [&'static str], usize),
    Digits,
    Grouping,
    /// The value is the position in the list.
    List(&'static [&'static str]),
    Native,
}
/// (name, LCTYPE, what it can be)
type Fmt = (&'static str, u32, F);
const DATE_FMT: &[Fmt] = &[
    ("Calendar", 0x1009, F::Calendar),
    ("First day of week", 0x100C, F::Day),
    ("Short date", 0x1F, F::ShortDate),
    ("Long date", 0x20, F::LongDate),
    ("Short time", 0x79, F::ShortTime),
    ("Long time", 0x1003, F::LongTime),
    ("AM symbol", 0x28, F::Text(&["AM", "a.m."], 14)),
    ("PM symbol", 0x29, F::Text(&["PM", "p.m."], 14)),
];
const NUM_FMT: &[Fmt] = &[
    ("Decimal symbol", 0x0E, F::Text(&[".", ","], 3)),
    ("Number of digits after decimal", 0x11, F::Digits),
    ("Digit grouping symbol", 0x0F, F::Text(&[",", ".", "'", " "], 3)),
    ("Digit grouping", 0x10, F::Grouping),
    ("Negative sign symbol", 0x51, F::Text(&["-"], 4)),
    ("Negative number format", 0x1010, F::List(&["(1.1)", "-1.1", "- 1.1", "1.1-", "1.1 -"])),
    ("Display leading zeros", 0x12, F::List(&[".7", "0.7"])),
    ("List separator", 0x0C, F::Text(&[",", ";"], 3)),
    ("Measurement system", 0x0D, F::List(&["Metric", "U.S."])),
    ("Standard digits", 0x13, F::Native),
    ("Use native digits", 0x1014, F::List(&["Context", "Never", "National"])),
];
const CUR_FMT: &[Fmt] = &[
    ("Currency symbol", 0x14, F::Text(&["$", "\u{20AC}", "\u{A3}", "\u{A5}"], 12)),
    ("Positive currency format", 0x1B, F::List(&["\u{A4}1.1", "1.1\u{A4}", "\u{A4} 1.1", "1.1 \u{A4}"])),
    ("Negative currency format", 0x1C, F::List(&["(\u{A4}1.1)", "-\u{A4}1.1", "\u{A4}-1.1", "\u{A4}1.1-", "(1.1\u{A4})", "-1.1\u{A4}", "1.1-\u{A4}", "1.1\u{A4}-", "-1.1 \u{A4}", "-\u{A4} 1.1", "1.1 \u{A4}-", "\u{A4} 1.1-", "\u{A4} -1.1", "1.1- \u{A4}", "(\u{A4} 1.1)", "(1.1 \u{A4})"])),
    ("Decimal symbol", 0x16, F::Text(&[".", ","], 3)),
    ("Number of digits after decimal", 0x19, F::Digits),
    ("Digit grouping symbol", 0x17, F::Text(&[",", ".", "'", " "], 3)),
    ("Digit grouping", 0x18, F::Grouping),
];
const GROUPS: [(&str, &str); 4] = [("0;0", "123456789"), ("3;0", "123,456,789"), ("3;0;0", "123456,789"), ("3;2;0", "12,34,56,789")];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// A date or time drawn with a pattern.
fn stamp(t: &SYSTEMTIME, pattern: &str, time: bool) -> String {
    let (mut b, f) = ([0u16; 256], wz(pattern));
    unsafe {
        if time {
            GetTimeFormatEx(null(), 0, t, f.as_ptr(), b.as_mut_ptr(), 256);
        } else {
            GetDateFormatEx(null(), 0, t, f.as_ptr(), b.as_mut_ptr(), 256, null());
        }
    }
    from_wz(&b)
}
/// Common ones, offered for every region besides its own.
const SHORT_DATES: [&str; 10] = ["dd/MM/yyyy", "d/M/yyyy", "dd/MM/yy", "MM/dd/yyyy", "M/d/yyyy", "yyyy-MM-dd", "yyyy/MM/dd", "dd-MM-yyyy", "dd.MM.yyyy", "dd MMM yyyy"];
const LONG_DATES: [&str; 6] = ["dddd, d MMMM yyyy", "d MMMM yyyy", "ddd, d MMM yyyy", "dddd, MMMM d, yyyy", "MMMM d, yyyy", "yyyy-MM-dd"];
const SHORT_TIMES: [&str; 4] = ["HH:mm", "H:mm", "hh:mm tt", "h:mm tt"];
const LONG_TIMES: [&str; 4] = ["HH:mm:ss", "H:mm:ss", "hh:mm:ss tt", "h:mm:ss tt"];

impl F {
    /// Whether it is a pattern, and one of a time.
    fn pattern(self) -> Option<bool> {
        match self {
            F::ShortDate | F::LongDate => Some(false),
            F::ShortTime | F::LongTime => Some(true),
            _ => None,
        }
    }
}
/// A pattern as typed, the way Windows writes it: `DD/mm/YYYY` is a date too. Text between
/// quotes stays as it is.
fn typed_pattern(s: &str, time: bool) -> Result<String, &'static str> {
    let mut quoted = false;
    let mut parts = 0;
    let out: String = s
        .trim()
        .chars()
        .map(|c| {
            if c == '\'' {
                quoted = !quoted;
            }
            if quoted {
                return c;
            }
            let c = match (time, c) {
                (false, 'm') => 'M',
                (false, 'D' | 'Y') | (true, 'M' | 'S' | 'T') => c.to_ascii_lowercase(),
                _ => c,
            };
            parts += if time { matches!(c, 'h' | 'H') } else { matches!(c, 'd' | 'M' | 'y') } as u32;
            c
        })
        .collect();
    if quoted {
        Err(tr!("A quote (') is missing: text goes between two of them."))
    } else if parts == 0 {
        Err(if time { tr!("Use at least h or H, for the hours.") } else { tr!("Use at least one of d, M and y, for the day, the month or the year.") })
    } else if out.encode_utf16().count() > 79 {
        Err(tr!("The format is too long."))
    } else {
        Ok(out)
    }
}
/// Ask for a pattern, with what it gives now below it.
fn custom_pattern(hwnd: HWND, name: &str, time: bool, cur: &str) -> Option<String> {
    let help = if time {
        tr!("h, hh\t  hours up to 12 (5, 05)\nH, HH\t  hours up to 24 (17, 05)\nm, mm\t  minutes (7, 07)\ns, ss\t  seconds (9, 09)\nt, tt\t  AM or PM (A, AM)\n\nOther characters are shown as they are. Letters go between quotes: HH'h'mm")
    } else {
        tr!("d, dd\t\t  day (5, 05)\nddd, dddd\t  day of the week (Sat, Saturday)\nM, MM\t\t  month (3, 03)\nMMM, MMMM\t  name of the month (Mar, March)\nyy, yyyy\t\t  year (26, 2026)\n\nOther characters are shown as they are. Letters go between quotes: d 'de' MMMM")
    };
    let mut text = cur.to_string();
    loop {
        let show = move |s: &str| match typed_pattern(s, time) {
            Ok(p) => {
                let mut now = SYSTEMTIME::default();
                unsafe { GetLocalTime(&mut now) };
                tf!("Now:  {0}", stamp(&now, &p, time))
            }
            Err(e) => e.to_string(),
        };
        let v = dialogs::form(hwnd, name, help, vec![Field::text(tr!("Format"), &text), Field::Preview(Box::new(show))], tr!("Save"))?;
        text = v[0].text();
        match typed_pattern(&text, time) {
            Ok(p) => return Some(p),
            Err(e) => dialogs::error(hwnd, e),
        }
    }
}
/// What a format can be: (value, shown).
fn fmt_options(f: F, value: &str) -> Vec<(String, String)> {
    let user = loc("", 0x5C /*LOCALE_SNAME*/);
    let locale = wz(&user);
    let mut now = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    let mut v: Vec<String> = vec![];
    let out = &mut v as *mut _ as LPARAM;
    let mut r: Vec<(String, String)> = match f {
        F::ShortDate | F::LongDate => {
            unsafe { EnumDateFormatsExEx(collect_ex, locale.as_ptr(), if f == F::ShortDate { 1 } else { 2 }, out) };
            v.extend(if f == F::ShortDate { &SHORT_DATES[..] } else { &LONG_DATES[..] }.iter().map(|s| s.to_string()));
            v.into_iter().map(|p| (stamp(&now, &p, false), p)).map(|(a, b)| (b, a)).collect()
        }
        F::ShortTime | F::LongTime => {
            unsafe { EnumTimeFormatsEx(collect, locale.as_ptr(), if f == F::ShortTime { 2 /*TIME_NOSECONDS*/ } else { 0 }, out) };
            v.extend(if f == F::ShortTime { &SHORT_TIMES[..] } else { &LONG_TIMES[..] }.iter().map(|s| s.to_string()));
            v.into_iter().map(|p| (stamp(&now, &p, true), p)).map(|(a, b)| (b, a)).collect()
        }
        F::Calendar => {
            unsafe extern "system" fn cal(name: *const u16, id: u32, _: *const u16, out: LPARAM) -> BOOL {
                (*(out as *mut Vec<(String, String)>)).push((id.to_string(), from_ptr(name)));
                1
            }
            let mut c: Vec<(String, String)> = vec![];
            unsafe { EnumCalendarInfoExEx(cal, locale.as_ptr(), u32::MAX, null(), 2 /*CAL_SCALNAME*/, &mut c as *mut _ as LPARAM) };
            c
        }
        F::Day => DAYS.iter().enumerate().map(|(i, d)| (i.to_string(), d.to_string())).collect(),
        F::Text(l, _) => l.iter().map(|s| (s.to_string(), if *s == " " { tr!("Space").into() } else { s.to_string() })).collect(),
        F::Digits => (0..=9).map(|i| (i.to_string(), i.to_string())).collect(),
        F::Grouping => GROUPS.iter().map(|g| (g.0.into(), g.1.into())).collect(),
        F::List(l) => {
            let cur = loc("", 0x14);
            l.iter().enumerate().map(|(i, s)| (i.to_string(), s.replace('\u{A4}', &cur))).collect()
        }
        F::Native => [0x30u32, 0x660, 0x6F0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66, 0xE50, 0xED0, 0xF20, 0x1040, 0x17E0, 0x1810].iter().map(|&z| (z..z + 10).filter_map(char::from_u32).collect::<String>()).map(|s| (s.clone(), s)).collect(),
    };
    let mut seen = std::collections::HashSet::new();
    r.retain(|x| seen.insert(x.0.clone()));
    if !value.is_empty() && !r.iter().any(|x| x.0 == value) {
        let shown = match f {
            F::ShortDate | F::LongDate => stamp(&now, value, false),
            F::ShortTime | F::LongTime => stamp(&now, value, true),
            _ => value.to_string(),
        };
        r.insert(0, (value.into(), shown));
    }
    r
}
/// (value, shown) of each format of a page.
type Fmts = Vec<(String, String)>;
fn read_fmt(list: &[Fmt]) -> Fmts {
    list.iter()
        .map(|f| {
            let v = loc("", f.1);
            let shown = fmt_options(f.2, &v).into_iter().find(|x| x.0 == v).map_or_else(|| v.clone(), |x| x.1);
            (v, shown)
        })
        .collect()
}
fn draw_fmt(list: &[Fmt], d: &Fmts, p: &mut Pen) {
    for (i, (f, v)) in list.iter().zip(d).enumerate() {
        p.native_row(f.0, "", 0, Ctl::Combo(v.1.clone()), true, 10 + i as u32);
    }
    p.gap(8);
    p.native_row(tr!("Reset all formats"), tr!("Dates, times, numbers and currency go back to those of your regional format"), 0, Ctl::Button(tr!("Reset").into()), true, 1);
    p.section(tr!("Related settings"));
}
const FMT_PAGES: [(&str, &str); 3] = [("Date and time formats", "TimeRegionRegionAdvanced"), ("Number formats", "TimeRegionLanguageNumberFormat"), ("Currency formats", "TimeRegionLanguageCurrencyFormat")];
fn fmt_links(p: &mut Pen, me: usize) {
    FMT_PAGES.iter().enumerate().filter(|x| x.0 != me).for_each(|(_, f)| p.nav_row(f.0, "", 0, go(f.1)));
}
fn draw_fmt_date(d: &Fmts, p: &mut Pen) {
    draw_fmt(DATE_FMT, d, p);
    fmt_links(p, 0);
}
fn draw_fmt_num(d: &Fmts, p: &mut Pen) {
    draw_fmt(NUM_FMT, d, p);
    fmt_links(p, 1);
}
fn draw_fmt_cur(d: &Fmts, p: &mut Pen) {
    draw_fmt(CUR_FMT, d, p);
    fmt_links(p, 2);
}
fn act_fmt(list: &'static [Fmt], d: &Fmts, id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    if id == 1 {
        if !dialogs::confirm(hwnd, tr!("Reset all formats"), tr!("Your changes to the formats of dates, times, numbers and currency are lost. Go on?")) {
            return None;
        }
        return set_format(hwnd, reg_get_string(HKEY_CURRENT_USER, "Control Panel\\International", "LocaleName")?);
    }
    let i = id.checked_sub(10)? as usize;
    let (f, cur) = (list.get(i)?, &d.get(i)?.0);
    let mut o = fmt_options(f.2, cur);
    let at = o.iter().position(|x| x.0 == *cur);
    let max = if let F::Text(_, n) = f.2 { n } else { 0 };
    if max > 0 {
        o.push((String::new(), tr!("Other...").into()));
    }
    let n = if f.2.pattern().is_some() {
        // the pattern beside each: 1/2 and 01/02 look the same on some days
        use crate::popmenu::{track, Icon, PItem};
        let plain = |s: &str| s.replace('&', "&&");
        let mut items: Vec<PItem> = o.iter().enumerate().map(|(i, c)| PItem::new(i as u32 + 1, &plain(&c.1), Icon::None).hint(&c.0).checked(at == Some(i))).collect();
        items.push(PItem::sep());
        items.push(PItem::new(o.len() as u32 + 1, tr!("Custom..."), Icon::None));
        track(hwnd, x, y, items, &mut |_| vec![], false)? as usize - 1
    } else {
        choose(hwnd, x, y, &o.iter().map(|x| x.1.clone()).collect::<Vec<_>>(), at)?
    };
    let v = if let Some(time) = f.2.pattern().filter(|_| n == o.len()) {
        custom_pattern(hwnd, f.0, time, cur)?
    } else if max > 0 && n + 1 == o.len() {
        let s = dialogs::prompt(hwnd, f.0, &tf!("{0} ({1} characters at most)", f.0, max), cur)?;
        // Windows takes no digits in the symbols
        if s.is_empty() || s.encode_utf16().count() > max || s.chars().any(|c| c.is_ascii_digit()) {
            dialogs::error(hwnd, tr!("This symbol can't be used."));
            return None;
        }
        s
    } else {
        o.swap_remove(n).0
    };
    let kind = f.1;
    job(move || {
        if unsafe { SetLocaleInfoW(0x400 /*LOCALE_USER_DEFAULT*/, kind, wz(&v).as_ptr()) } == 0 {
            dialogs::error(hwnd, &tf!("Couldn't change the format.\n{0}", last_error()));
        }
        announce("intl");
    })
}

// ------------------------------------------------------------------ speech
const VOICES: &str = "SOFTWARE\\Microsoft\\Speech_OneCore\\Voices";
#[derive(Clone)]
struct Voice {
    /// The whole key, HKEY_LOCAL_MACHINE\... : how Windows names it.
    id: String,
    name: String,
    about: String,
}
fn read_speech() -> (Vec<Voice>, String) {
    let v = Key::open(HKEY_LOCAL_MACHINE, &format!("{VOICES}\\Tokens"), 0).map(|k| k.subkeys()).unwrap_or_default();
    let mut v: Vec<Voice> = v
        .into_iter()
        .map(|(t, _)| {
            let key = format!("{VOICES}\\Tokens\\{t}");
            let at = |n: &str| reg_get_string(HKEY_LOCAL_MACHINE, &format!("{key}\\Attributes"), n).unwrap_or_default();
            let lang = u32::from_str_radix(&at("Language"), 16).ok().and_then(lcid_tag).map(|t| loc_name(&t)).unwrap_or_default();
            let about: Vec<String> = [lang, at("Gender")].into_iter().filter(|s| !s.is_empty()).collect();
            Voice { name: Some(at("Name")).filter(|s| !s.is_empty()).unwrap_or(t), about: about.join("  \u{2022}  "), id: format!("HKEY_LOCAL_MACHINE\\{key}") }
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    (v, reg_get_string(HKEY_CURRENT_USER, VOICES, "DefaultTokenId").unwrap_or_default())
}
fn draw_speech(d: &(Vec<Voice>, String), p: &mut Pen) {
    p.section(tr!("Voices"));
    let cur = d.0.iter().find(|v| v.id.eq_ignore_ascii_case(&d.1));
    p.native_row(tr!("Voice"), tr!("Used by apps that read text aloud"), 0, Ctl::Combo(cur.map_or(tr!("Windows chooses"), |v| &v.name).into()), !d.0.is_empty(), 1);
    p.native_row(tr!("Preview voice"), "", 0, Ctl::Button(tr!("Play").into()), !d.0.is_empty(), 2);
    p.native_row(tr!("Add voices"), tr!("Downloads the voices Microsoft has for a language"), 0, Ctl::Button(tr!("Add voices").into()), true, 3);
    p.section(tr!("Installed voices"));
    for v in &d.0 {
        p.native_row(&v.name, &v.about, 0, Ctl::None, true, 0);
    }
    if d.0.is_empty() {
        p.para(tr!("There are no voices on this PC."), p.t.dim);
    }
    p.section(tr!("More"));
    p.nav_row(tr!("Speech privacy"), "", 0, go("PrivacySpeech"));
}
fn act_speech(d: &(Vec<Voice>, String), id: u32, hwnd: HWND, x: i32, y: i32) -> Job {
    let cur = d.0.iter().position(|v| v.id.eq_ignore_ascii_case(&d.1));
    match id {
        1 => {
            let i = choose(hwnd, x, y, &d.0.iter().map(|v| if v.about.is_empty() { v.name.clone() } else { format!("{} ({})", v.name, v.about.replace("  \u{2022}  ", ", ")) }).collect::<Vec<_>>(), cur)?;
            let id = d.0[i].id.clone();
            job(move || {
                reg_set_string(HKEY_CURRENT_USER, VOICES, "DefaultTokenId", &id);
            })
        }
        2 => {
            let id = d.0.get(cur.unwrap_or(0))?.id.clone();
            job(move || {
                if speak(&id, tr!("You have selected this voice as the computer's default voice.")).is_none() {
                    dialogs::error(hwnd, tr!("The voice couldn't be played."));
                }
            })
        }
        3 => {
            let v = locales();
            let i = pick(hwnd, tr!("Add voices"), tr!("Language"), &v.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), None)?;
            admin_job(&["lang-features", &v[i].1, "TextToSpeech"])
        }
        _ => None,
    }
}
/// Say a text with a voice through SAPI.
fn speak(token: &str, text: &str) -> Option<()> {
    const VOICE: GUID = winrt::iid("96749377-3391-11d2-9ee3-00c04f797396");
    const IVOICE: GUID = winrt::iid("6c44df74-72b9-4992-a1ec-ef996e0422d4");
    const TOKEN: GUID = winrt::iid("ef411752-3736-4cb4-9c8c-8ef4ccb58efe");
    const ITOKEN: GUID = winrt::iid("14056589-e16c-11d2-bb90-00c04f8ee6c0");
    let (voice, tok) = (com_new(&VOICE, &IVOICE, CLSCTX_ALL)?, com_new(&TOKEN, &ITOKEN, CLSCTX_ALL)?);
    let cat = wz(&format!("HKEY_LOCAL_MACHINE\\{VOICES}"));
    unsafe {
        // ISpObjectToken::SetId, ISpVoice::SetVoice, ISpVoice::Speak
        let set_id: unsafe extern "system" fn(*mut c_void, *const u16, *const u16, BOOL) -> HRESULT = tok.f(15);
        let set_voice: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = voice.f(18);
        let say: unsafe extern "system" fn(*mut c_void, *const u16, u32, *mut u32) -> HRESULT = voice.f(20);
        let ok = set_id(tok.0, cat.as_ptr(), wz(token).as_ptr(), 0) >= 0 && set_voice(voice.0, tok.0) >= 0 && say(voice.0, wz(text).as_ptr(), 0x10 /*SPF_IS_NOT_XML*/, null_mut()) >= 0;
        ok.then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_features() {
        assert_eq!(last_percent("[=====      12.3%    ] [==  45.0%   "), Some(45));
        assert_eq!((last_percent("Version: 10.0"), last_percent("100.0%")), (None, Some(100)));
        assert_eq!((progress_text("Speech 45"), progress_text("OCR")), ("Speech recognition: 45%".into(), "Text recognition: starting".into()));
        let p = "Microsoft-Windows-LanguageFeatures-Basic-en-us-Package~31bf3856ad364e35~amd64~~10.0.26100.9974";
        assert!(is_feature(p, "Basic", "en-US") && !is_feature(p, "OCR", "en-US") && !is_feature(p, "Basic", "en"));
        assert!(!is_feature(&p.replace("amd64", "wow64"), "Basic", "en-US"));
        assert_eq!((cap_tag("ja"), cap_tag("zh-Hans-CN"), cap_tag("es-MX")), ("ja-JP".into(), "zh-CN".into(), "es-MX".into()));
    }
}
