//! Automatic updates: a Windows service of ours that only runs while it updates. Turning them on asks for
//! administrator rights once and creates it; turning them off deletes it, so that it exists is the setting.
//!
//! The sign-in program (`watch.rs`) starts it when it finds an update; any signed-in user may start it, and
//! nobody but administrators can change it. It takes nothing from who starts it except whether to make a
//! restore point: it reads GitHub itself and keeps its downloads in a folder only administrators and Windows
//! can write. It changes files only: programs that are open go on with their old version until they are
//! opened again, and what an app sets up for the user is done by the sign-in program afterwards.

use crate::ffi::*;
use crate::{ops, state, update};

const NAME: &str = "RustifyMyWindowsUpdate";
const KEY: &str = r"SYSTEM\CurrentControlSet\Services\RustifyMyWindowsUpdate";
/// Why the last automatic update failed, in the uninstall key.
const ERROR: &str = "AutoUpdateError";
/// SDDL: Windows and administrators everything, signed-in users may look at it and start it.
const ACCESS: &str = "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;LCRPRC;;;IU)";

/// Automatic updates are on.
pub fn on() -> bool {
    reg_open(HKEY_LOCAL_MACHINE, KEY, KEY_READ | KEY_WOW64_64KEY).is_some_and(|k| reg_get_dword(&k, "DeleteFlag").is_none())
}

pub fn last_error() -> String {
    reg_open(HKEY_LOCAL_MACHINE, state::UNINSTALL_KEY, KEY_READ | KEY_WOW64_64KEY).and_then(|k| reg_get_str(&k, ERROR)).unwrap_or_default()
}
fn set_error(e: &str) {
    if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, state::UNINSTALL_KEY, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY) {
        if e.is_empty() {
            reg_delete_value(&k, ERROR);
        } else {
            reg_set_str(&k, ERROR, e);
        }
    }
}

/// This process is the service, or was started by it: it runs as Windows itself (S-1-5-18), for no user.
pub fn is_system() -> bool {
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        // TOKEN_USER: a pointer to the SID, its attributes, and the SID itself
        let (mut buf, mut len) = ([0u64; 16], 0u32);
        let ok = GetTokenInformation(tok, 1 /*TokenUser*/, buf.as_mut_ptr() as *mut _, 128, &mut len);
        CloseHandle(tok);
        ok != 0 && *(buf[0] as *const [u8; 12]) == [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]
    })
}
/// Where it keeps its downloads.
pub fn system_data() -> String {
    format!(r"{}\System32\config\systemprofile\AppData\Local\RustifyMyWindows", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
}

/// A service handle, closed on drop.
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}
fn ok(h: HANDLE) -> Result<Handle, u32> {
    if h == 0 { Err(unsafe { GetLastError() }) } else { Ok(Handle(h)) }
}
fn open(access: u32) -> Result<Handle, u32> {
    let m = ok(unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) })?;
    ok(unsafe { OpenServiceW(m.0, wz(NAME).as_ptr(), access) })
}

/// Turn automatic updates on or off. Asks for administrator rights.
pub fn set(want: bool, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    if !is_elevated() {
        if want != on() {
            let file = ops::log_file();
            let _ = std::fs::remove_file(&file);
            let mut tail = ops::Tail::new(&file);
            let code = ops::run_self_elevated(&["--do".into(), format!("auto={}", want as u8), format!("log={file}")], || tail.pump(log))?;
            tail.finish(log, code as i32)?;
        }
        crate::watch::start();
        return Ok(());
    }
    if want {
        create()?;
        log("Updates are installed automatically from now on.");
    } else {
        remove()?;
        log("Updates are no longer installed automatically.");
    }
    Ok(())
}

fn create() -> Result<(), String> {
    let copy = state::installer_copy();
    let knows = reg_open(HKEY_LOCAL_MACHINE, state::UNINSTALL_KEY, KEY_READ | KEY_WOW64_64KEY).and_then(|k| reg_get_dword(&k, "Updater")) == Some(1);
    if !knows || !std::path::Path::new(&copy).is_file() {
        return Err(tr!("Install an app with this version of Rustify My Windows first.").into());
    }
    let fail = |what: &str, e: u32| tf!("Automatic updates could not be turned on: {0} (error {1}).", what, e);
    unsafe {
        let m = ok(OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT | 2 /*SC_MANAGER_CREATE_SERVICE*/)).map_err(|e| fail(tr!("Windows' services can't be changed"), e))?;
        let (name, title, cmd) = (wz(NAME), wz(tr!("Rustify My Windows automatic updates")), wz(&format!("\"{copy}\" --service")));
        // all rights, a process of its own, started on demand, as LocalSystem
        let s = CreateServiceW(m.0, name.as_ptr(), title.as_ptr(), 0xF_01FF, 0x10, 3, 1, cmd.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null());
        let s = match ok(s) {
            Ok(s) => s,
            Err(1073 /*ERROR_SERVICE_EXISTS*/) => return Ok(()),
            Err(1072 /*ERROR_SERVICE_MARKED_FOR_DELETE*/) => return Err(tr!("The automatic updates are still being turned off. Try again in a moment.").into()),
            Err(e) => return Err(fail(tr!("the service was not created"), e)),
        };
        let mut sd: *mut std::ffi::c_void = std::ptr::null_mut();
        let done = ConvertStringSecurityDescriptorToSecurityDescriptorW(wz(ACCESS).as_ptr(), 1, &mut sd, std::ptr::null_mut()) != 0 && SetServiceObjectSecurity(s.0, 4 /*DACL_SECURITY_INFORMATION*/, sd) != 0;
        let e = GetLastError();
        if !sd.is_null() {
            LocalFree(sd);
        }
        if !done {
            // without them nobody could start it
            DeleteService(s.0);
            return Err(fail(tr!("its permissions could not be set"), e));
        }
    }
    if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, KEY, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY) {
        reg_set_str(&k, "Description", tr!("Installs new versions of the Rustify My Windows apps. It only runs while there is something to install; it is turned off in Control Panel > Rustify My Windows > Updates."));
    }
    Ok(())
}

/// Also when everything is uninstalled.
pub fn remove() -> Result<(), String> {
    match open(0x1_0000 /*DELETE*/) {
        Err(1060 /*ERROR_SERVICE_DOES_NOT_EXIST*/) => {}
        Err(e) => return Err(tf!("Automatic updates could not be turned off (error {0}).", e)),
        Ok(s) => {
            // (one that is updating right now ends first)
            if unsafe { DeleteService(s.0) } == 0 {
                let e = unsafe { GetLastError() };
                if e != 1072 {
                    return Err(tf!("Automatic updates could not be turned off (error {0}).", e));
                }
            }
        }
    }
    set_error("");
    if !is_system() {
        let _ = std::fs::remove_dir_all(system_data());
    }
    Ok(())
}

/// Start it and wait until it has finished. As any user.
pub fn update_now(restore_point: bool) -> Result<(), String> {
    let s = open(SERVICE_QUERY_STATUS | 0x10 /*SERVICE_START*/).map_err(|e| tf!("the service can't be opened (error {0})", e))?;
    let rp = wz(if restore_point { "rp=1" } else { "rp=0" });
    unsafe {
        if StartServiceW(s.0, 1, [rp.as_ptr()].as_ptr()) == 0 {
            let e = GetLastError();
            // it runs already, for another user
            if e != 1056 {
                return Err(tf!("the service didn't start (error {0})", e));
            }
        }
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let mut st = [0u32; 7];
            if QueryServiceStatus(s.0, st.as_mut_ptr()) == 0 {
                return Err(tr!("the service is gone").into());
            }
            if st[1] == 1 /*SERVICE_STOPPED*/ {
                return if st[3] == 0 { Ok(()) } else { Err(last_error()) };
            }
        }
    }
}

// ---- the service itself ------------------------------------------------------------------------

/// `--service`: Windows starts it.
pub fn run() {
    let name = wz(NAME);
    let table = [SERVICE_TABLE_ENTRYW { lpServiceName: name.as_ptr(), lpServiceProc: Some(main_) }, SERVICE_TABLE_ENTRYW { lpServiceName: std::ptr::null(), lpServiceProc: None }];
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) };
}

unsafe extern "system" fn control(_code: u32) {}

unsafe extern "system" fn main_(argc: u32, argv: *const PCWSTR) {
    let h = RegisterServiceCtrlHandlerW(wz(NAME).as_ptr(), control);
    if h == 0 {
        return;
    }
    // type, state, accepted controls (none: a change isn't stopped half way), exit codes, checkpoint, wait
    let report = |state: u32, code: u32| {
        let s = [0x10u32, state, 0, code, 0, 0, 0];
        SetServiceStatus(h, s.as_ptr());
    };
    report(SERVICE_RUNNING, 0);
    let no_rp = (1..argc as usize).any(|i| {
        let p = *argv.add(i);
        let n = (0..8).take_while(|&n| *p.add(n) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n)) == "rp=0"
    });
    set_error("");
    let file = format!(r"{}\update.log", system_data());
    let _ = std::fs::create_dir_all(system_data());
    let mut lines = String::new();
    let r = update::run_newest(&["update=all".into(), format!("rp={}", !no_rp as u8)], &mut |l| lines += &format!("{l}\n"));
    if let Err(e) = &r {
        lines += &format!("Failed: {e}\n");
        set_error(&e.replace('\n', " "));
    }
    let _ = std::fs::write(file, lines);
    report(1 /*SERVICE_STOPPED*/, r.is_err() as u32);
}
