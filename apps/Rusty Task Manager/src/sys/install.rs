//! "Replace Task Manager": copy Rusty Task Manager to Program Files and register it as the Image File
//! Execution Options "Debugger" of taskmgr.exe (the mechanism Process Explorer uses). From then on
//! Windows starts Rusty Task Manager whenever anything launches Task Manager: Ctrl+Shift+Esc, the taskbar
//! menu, Ctrl+Alt+Del, Settings links. Windows' own Taskmgr.exe is never modified, so updates and
//! `sfc` leave the install alone, and uninstalling is just removing one registry value.
use crate::ffi::*;
use crate::util::*;
use std::ffi::c_void;
use std::ptr::null_mut;

pub const WM_APP_INSTALL: u32 = 0x8000 + 6;
const IFEO: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegDeleteValueW(k: HKEY, name: PCWSTR) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn MoveFileExW(from: PCWSTR, to: PCWSTR, flags: u32) -> BOOL;
}
const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 0x4;

fn program_files() -> String {
    std::env::var("ProgramW6432").or_else(|_| std::env::var("ProgramFiles")).unwrap_or_else(|_| r"C:\Program Files".into())
}

/// Shared with the Rustify My Windows installer, which puts the app in the same folder.
pub fn install_dir() -> String {
    format!(r"{}\Rustify My Windows\Rusty Task Manager", program_files())
}

pub fn installed_exe() -> String {
    format!(r"{}\rusty-taskmanager.exe", install_dir())
}

/// Where versions released as "TaskMaster" installed themselves. A redirect to it counts as ours,
/// so installing replaces it and uninstalling removes it.
fn legacy_dir() -> String {
    format!(r"{}\TaskMaster", program_files())
}

fn legacy_exe() -> String {
    format!(r"{}\TaskMaster.exe", legacy_dir())
}

fn same_path(a: &str, b: &str) -> bool {
    let n = |s: &str| s.trim().trim_matches('"').replace('/', "\\").to_lowercase();
    n(a) == n(b)
}

#[derive(Clone, Debug, Default)]
pub struct InstallStatus {
    /// current Debugger value of taskmgr.exe, if any
    pub debugger: Option<String>,
    /// the Debugger points at our installed copy
    pub redirected: bool,
    /// the Debugger points at something else (Process Explorer, System Informer, …)
    pub other: bool,
    pub installed_exists: bool,
    /// this process *is* the installed copy
    pub running_installed: bool,
    /// the installed copy differs from the running executable (offer "Update")
    pub outdated: bool,
}

/// The command a Debugger value launches (its first token, without quotes).
fn debugger_exe(v: &str) -> String {
    let v = v.trim();
    if let Some(rest) = v.strip_prefix('"') {
        rest.split('"').next().unwrap_or("").to_string()
    } else {
        v.split_whitespace().next().unwrap_or("").to_string()
    }
}

pub fn status() -> InstallStatus {
    let mut st = InstallStatus::default();
    if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, IFEO, KEY_READ | KEY_WOW64_64KEY) {
        st.debugger = reg_str(&k, "Debugger").filter(|s| !s.trim().is_empty());
    }
    let target = installed_exe();
    let mut legacy = false;
    if let Some(d) = &st.debugger {
        legacy = same_path(&debugger_exe(d), &legacy_exe());
        st.redirected = legacy || same_path(&debugger_exe(d), &target);
        st.other = !st.redirected;
    }
    st.installed_exists = std::path::Path::new(&target).exists();
    let me = exe_path();
    st.running_installed = same_path(&me, &target);
    if legacy {
        // still pointing at the old TaskMaster copy: offer "Update" to move to the new location
        st.outdated = true;
    } else if st.installed_exists && !st.running_installed {
        let (a, b) = (std::fs::metadata(&me).map(|m| m.len()).ok(), std::fs::metadata(&target).map(|m| m.len()).ok());
        st.outdated = a != b || std::fs::read(&me).ok() != std::fs::read(&target).ok();
    }
    st
}

fn set_debugger(value: Option<&str>) -> Result<(), String> {
    // the 64-bit view is what matters; the 32-bit view covers 32-bit callers on WOW64
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let path = wz(IFEO);
        let mut k: HKEY = 0;
        let r = unsafe { RegCreateKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, null_mut(), 0, KEY_READ | KEY_WRITE | view, null_mut::<c_void>(), &mut k, null_mut()) };
        if r != 0 {
            if view == KEY_WOW64_32KEY {
                continue;
            }
            return Err(format!("Could not open the Image File Execution Options key (error {}). Administrator rights are required.", r));
        }
        let key = RegKey(k);
        let name = wz("Debugger");
        let r = match value {
            Some(v) => {
                let data = wz(v);
                unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32) }
            }
            None => match unsafe { RegDeleteValueW(key.0, name.as_ptr()) } {
                2 => 0, // ERROR_FILE_NOT_FOUND: nothing to remove
                e => e,
            },
        };
        if r != 0 && view == KEY_WOW64_64KEY {
            return Err(format!("Could not write the Task Manager redirect (error {}).", r));
        }
    }
    Ok(())
}

/// Copy the running executable to Program Files (when it is not already running from there) and
/// redirect taskmgr.exe to it. Needs administrator rights.
pub fn install() -> Result<String, String> {
    let me = exe_path();
    let dir = install_dir();
    let target = installed_exe();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {}", dir, e))?;
    if !same_path(&me, &target) {
        if std::path::Path::new(&target).exists() && std::fs::remove_file(&target).is_err() {
            // the installed copy is running: a running exe can be renamed but not overwritten
            let old = format!("{}.old", target);
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&target, &old).map_err(|e| format!("The installed copy is in use and could not be replaced: {}", e))?;
        }
        std::fs::copy(&me, &target).map_err(|e| format!("Could not copy Rusty Task Manager to {}: {}", target, e))?;
    }
    set_debugger(Some(&format!("\"{}\"", target)))?;
    remove_legacy();
    Ok(format!("Rusty Task Manager is now your task manager. Ctrl+Shift+Esc and every \"Task Manager\" shortcut open it from {}.", target))
}

/// Remove the redirect (Windows' Task Manager is back immediately) and the installed files.
pub fn uninstall() -> Result<String, String> {
    let st = status();
    if st.redirected {
        set_debugger(None)?;
    }
    let target = installed_exe();
    let mut later = !remove_copy(&target, &install_dir());
    later |= !remove_legacy();
    Ok(if later {
        "Windows Task Manager is restored. The installed Rusty Task Manager copy is in use and will be deleted at the next restart.".into()
    } else {
        "Windows Task Manager is restored and the installed copy was removed.".into()
    })
}

/// Delete an installed exe (and its `.old` twin), then its folder if that is now empty. Files in
/// use are deleted at the next restart; returns false when that happened.
fn remove_copy(exe: &str, dir: &str) -> bool {
    let old = format!("{}.old", exe);
    let mut now = true;
    for f in [exe, old.as_str()] {
        if std::path::Path::new(f).exists() && std::fs::remove_file(f).is_err() {
            let w = wz(f);
            unsafe { MoveFileExW(w.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
            now = false;
        }
    }
    if now {
        let _ = std::fs::remove_dir(dir);
    }
    now
}

fn remove_legacy() -> bool {
    remove_copy(&legacy_exe(), &legacy_dir())
}

fn result_file() -> String {
    format!(r"{}\RustyTaskManager-install.txt", std::env::var("TEMP").unwrap_or_else(|_| ".".into()))
}

/// `rusty-taskmanager.exe --install | --uninstall`, run elevated. Writes the message for the caller and
/// returns the process exit code.
pub fn run_cli(uninstall_mode: bool) -> i32 {
    let r = if uninstall_mode { uninstall() } else { install() };
    let (code, msg) = match r {
        Ok(m) => (0, m),
        Err(e) => (1, e),
    };
    let _ = std::fs::write(result_file(), msg.as_bytes());
    code
}

/// Run install/uninstall, elevating through UAC when needed. Blocks until done; call it off the
/// UI thread.
pub fn run_elevated(uninstall_mode: bool) -> Result<String, String> {
    if is_admin() {
        return if uninstall_mode { uninstall() } else { install() };
    }
    let _ = std::fs::remove_file(result_file());
    let exe = wz(&exe_path());
    let verb = wz("runas");
    let params = wz(if uninstall_mode { "--uninstall" } else { "--install" });
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = exe.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;
    if unsafe { ShellExecuteExW(&mut info) } == 0 || info.hProcess == 0 {
        return Err("Administrator permission was not granted.".into());
    }
    let mut code = 1u32;
    unsafe {
        WaitForSingleObject(info.hProcess, 120_000);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    // the elevated process runs as the same user, so it wrote to the same %TEMP%
    let msg = std::fs::read_to_string(result_file()).unwrap_or_default();
    let _ = std::fs::remove_file(result_file());
    if code == 0 {
        Ok(msg)
    } else if msg.is_empty() {
        Err(format!("The installer exited with code {}.", code))
    } else {
        Err(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn debugger_parsing() {
        assert_eq!(debugger_exe(r#""C:\Program Files\Rustify My Windows\Rusty Task Manager\rusty-taskmanager.exe" -x"#), r"C:\Program Files\Rustify My Windows\Rusty Task Manager\rusty-taskmanager.exe");
        assert_eq!(debugger_exe(r"C:\Tools\procexp64.exe /e"), r"C:\Tools\procexp64.exe");
        assert!(same_path(r#""C:/Program Files/Rusty Task Manager/rusty-taskmanager.exe""#, r"c:\program files\rusty task manager\RUSTY-TASKMANAGER.exe"));
    }
}
