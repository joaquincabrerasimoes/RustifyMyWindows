//! The desktop shell: Rusty Explorer when it is the user's shell, else Windows Explorer. "Run new
//! task > explorer" brings it back, and "Restart" in its menu starts it again. Always without
//! administrator rights, even when Task Manager has them: a shell passes its rights on to
//! everything it starts.
use crate::ffi::*;
use crate::util::*;
use std::ffi::c_void;

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    pos: [u32; 7],
    flags: u32,
    show: u16,
    cb2: u16,
    reserved2: *mut u8,
    std: [HANDLE; 3],
}
#[repr(C)]
struct ProcessInformation {
    process: HANDLE,
    thread: HANDLE,
    pid: u32,
    tid: u32,
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn DuplicateTokenEx(t: HANDLE, access: u32, sa: *const c_void, level: u32, kind: u32, out: *mut HANDLE) -> BOOL;
    fn CreateProcessWithTokenW(t: HANDLE, logon: u32, app: PCWSTR, cmd: PWSTR, flags: u32, env: *const c_void, dir: PCWSTR, si: *const StartupInfoW, pi: *mut ProcessInformation) -> BOOL;
}

const RUSTY: &str = "rusty-explorer.exe";

/// Rusty Explorer's exe, when it is the user's shell.
pub fn rusty() -> Option<String> {
    let k = reg_open(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon", KEY_READ)?;
    let exe = super::admin::exe_from_command(&reg_str(&k, "Shell")?);
    (file_name(&exe).eq_ignore_ascii_case(RUSTY) && std::path::Path::new(&exe).exists()).then_some(exe)
}
/// Process of the running Rusty Explorer shell.
fn rusty_shell_pid() -> u32 {
    window_owner("RustyExplorer_Ipc", Some("Rusty Explorer Shell"))
}
fn window_owner(class: &str, title: Option<&str>) -> u32 {
    let (c, t) = (wz(class), title.map(wz));
    let mut pid = 0;
    unsafe {
        let h = FindWindowW(c.as_ptr(), t.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()));
        if h != 0 {
            GetWindowThreadProcessId(h, &mut pid);
        }
    }
    pid
}

/// What the user typed in Run is just "explorer" (a full path still opens Windows' own).
pub fn is_explorer(typed: &str) -> bool {
    matches!(typed.trim().trim_matches('"').to_ascii_lowercase().as_str(), "explorer" | "explorer.exe")
}
/// "explorer" in Run: bring Rusty Explorer back, or open a window of it. False when it isn't
/// the user's shell.
pub fn run_explorer(pids: &[(u32, String)]) -> bool {
    let Some(exe) = rusty() else { return false };
    start(&exe, if rusty_shell_pid() != 0 { "--explorer" } else { "--replace" }, pids)
}

/// Whether "Restart" applies to this process: the shell, or a Rusty Explorer process.
pub fn is_shell(pid: u32, name: &str) -> bool {
    if name.eq_ignore_ascii_case(RUSTY) {
        let shell = rusty_shell_pid();
        return shell == 0 || shell == pid || rusty().is_some();
    }
    name.eq_ignore_ascii_case("explorer.exe") && window_owner("Shell_TrayWnd", None) == pid
}
/// Close the shell and start it again.
pub fn restart(pid: u32, name: &str, path: &str, pids: &[(u32, String)]) -> bool {
    if name.eq_ignore_ascii_case(RUSTY) {
        // it closes the running one itself, or ends it when it doesn't answer
        return start(path, "--replace", pids);
    }
    super::procs::terminate(pid).is_ok() && {
        unsafe { Sleep(700) };
        window_owner("Shell_TrayWnd", None) != 0 || start(path, "", pids)
    }
}

/// Start a program with the user's normal rights.
fn start(exe: &str, args: &str, pids: &[(u32, String)]) -> bool {
    if is_admin() {
        // borrow the token of a program of this session that has no administrator rights
        for want in ["sihost.exe", "ctfmon.exe", "taskhostw.exe", "runtimebroker.exe"] {
            for (pid, _) in pids.iter().filter(|p| p.1.eq_ignore_ascii_case(want)) {
                if start_as(*pid, exe, args) {
                    return true;
                }
            }
        }
    }
    let mut c = std::process::Command::new(exe);
    if !args.is_empty() {
        c.arg(args);
    }
    c.current_dir(parent_dir(exe)).spawn().is_ok()
}
fn start_as(pid: u32, exe: &str, args: &str) -> bool {
    unsafe {
        let (mut mine, mut theirs) = (0u32, 1u32);
        if ProcessIdToSessionId(std::process::id(), &mut mine) == 0 || ProcessIdToSessionId(pid, &mut theirs) == 0 || mine != theirs {
            return false;
        }
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p == 0 {
            return false;
        }
        let (mut tok, mut dup) = (0 as HANDLE, 0 as HANDLE);
        let mut ok = OpenProcessToken(p, TOKEN_QUERY | 0x2 /*TOKEN_DUPLICATE*/, &mut tok) != 0;
        CloseHandle(p);
        if !ok {
            return false;
        }
        let (mut elevated, mut n) = (1u32, 0u32);
        ok = GetTokenInformation(tok, 20 /*TokenElevation*/, &mut elevated as *mut u32 as *mut c_void, 4, &mut n) != 0 && elevated == 0;
        // TOKEN_QUERY | DUPLICATE | ASSIGN_PRIMARY | ADJUST_DEFAULT | ADJUST_SESSIONID
        ok = ok && DuplicateTokenEx(tok, 0x8 | 0x2 | 0x1 | 0x80 | 0x100, std::ptr::null(), 2 /*SecurityImpersonation*/, 1 /*TokenPrimary*/, &mut dup) != 0;
        CloseHandle(tok);
        if !ok {
            return false;
        }
        let (app, mut cmd, dir) = (wz(exe), wz(&format!("\"{exe}\" {args}")), wz(parent_dir(exe)));
        let mut si: StartupInfoW = std::mem::zeroed();
        si.cb = std::mem::size_of::<StartupInfoW>() as u32;
        let mut pi: ProcessInformation = std::mem::zeroed();
        ok = CreateProcessWithTokenW(dup, 1 /*LOGON_WITH_PROFILE*/, app.as_ptr(), cmd.as_mut_ptr(), 0, std::ptr::null(), dir.as_ptr(), &si, &mut pi) != 0;
        CloseHandle(dup);
        if ok {
            CloseHandle(pi.process);
            CloseHandle(pi.thread);
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_explorer() {
        assert!(is_explorer(" Explorer.exe ") && is_explorer("explorer") && is_explorer("\"explorer.exe\""));
        assert!(!is_explorer(r"C:\Windows\explorer.exe") && !is_explorer("explorer.exe C:\\") && !is_explorer("iexplore"));
        assert_eq!(std::mem::size_of::<StartupInfoW>(), 104);
    }
}
