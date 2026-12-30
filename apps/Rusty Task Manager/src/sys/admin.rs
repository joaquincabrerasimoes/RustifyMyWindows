//! Services, startup applications and logged-on user sessions.
use crate::ffi::*;
use crate::util::*;
use std::ffi::c_void;
use std::ptr::null_mut;

// ---------------------------------------------------------------------------------------------
// Services
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub state: u32,
    pub pid: u32,
    pub kind: u32,
    pub group: String,
    pub start_type: u32,
    pub path: String,
    pub account: String,
    pub description: String,
}

pub fn state_name(s: u32) -> &'static str {
    match s {
        SERVICE_STOPPED => tr!("Stopped"),
        SERVICE_START_PENDING => tr!("Starting"),
        SERVICE_STOP_PENDING => tr!("Stopping"),
        SERVICE_RUNNING => tr!("Running"),
        SERVICE_CONTINUE_PENDING => tr!("Continuing"),
        SERVICE_PAUSE_PENDING => tr!("Pausing"),
        SERVICE_PAUSED => tr!("Paused"),
        _ => "",
    }
}

pub fn start_type_name(s: u32) -> &'static str {
    match s {
        0 => tr!("Boot"),
        1 => tr!("System"),
        2 => tr!("Automatic"),
        3 => tr!("Manual"),
        4 => tr!("Disabled"),
        _ => "",
    }
}

/// Lightweight enumeration (status + pid); `with_config` additionally reads group/start type/path
/// (cached by the caller because it costs one OpenService per service).
pub fn services() -> Vec<Service> {
    let mut out = Vec::new();
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT);
        if scm == 0 {
            return out;
        }
        let mut needed = 0u32;
        let mut count = 0u32;
        let mut resume = 0u32;
        // The SCM rejects buffers larger than 256 KB (RPC_X_BAD_STUB_DATA); page with `resume`.
        let mut buf: Vec<u64> = vec![0; 32 * 1024];
        loop {
            let ok = EnumServicesStatusExW(scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, buf.as_mut_ptr() as *mut u8, (buf.len() * 8) as u32, &mut needed, &mut count, &mut resume, std::ptr::null());
            let items = std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize);
            for it in items {
                out.push(Service {
                    name: from_wide_ptr(it.lpServiceName),
                    display: from_wide_ptr(it.lpDisplayName),
                    state: it.ServiceStatusProcess.dwCurrentState,
                    pid: it.ServiceStatusProcess.dwProcessId,
                    kind: it.ServiceStatusProcess.dwServiceType,
                    ..Default::default()
                });
            }
            if ok != 0 {
                break;
            }
            if GetLastError() != ERROR_MORE_DATA {
                break;
            }
        }
        CloseServiceHandle(scm);
    }
    out
}

/// (group, start type, binary path, account, description)
pub fn service_config(name: &str) -> (String, u32, String, String, String) {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm == 0 {
            return Default::default();
        }
        let n = wz(name);
        let svc = OpenServiceW(scm, n.as_ptr(), SERVICE_QUERY_CONFIG);
        let mut r = (String::new(), 0, String::new(), String::new(), String::new());
        if svc != 0 {
            let mut buf = vec![0u64; 1024];
            let mut needed = 0u32;
            if QueryServiceConfigW(svc, buf.as_mut_ptr() as *mut u8, 8192, &mut needed) != 0 {
                let c = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
                r.1 = c.dwStartType;
                r.2 = from_wide_ptr(c.lpBinaryPathName);
                r.3 = from_wide_ptr(c.lpServiceStartName);
            }
            CloseServiceHandle(svc);
        }
        CloseServiceHandle(scm);
        // Group as Task Manager shows it: the svchost -k group from the image path.
        if let Some(pos) = r.2.find(" -k ") {
            r.0 = r.2[pos + 4..].split_whitespace().next().unwrap_or("").to_string();
        }
        if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, &format!("SYSTEM\\CurrentControlSet\\Services\\{}", name), KEY_READ) {
            let d = reg_str(&k, "Description").unwrap_or_default();
            r.4 = if d.starts_with('@') { resolve_indirect(&d) } else { d };
        }
        r
    }
}

#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn SHLoadIndirectString(src: PCWSTR, out: PWSTR, cch: u32, res: *mut c_void) -> i32;
}

fn resolve_indirect(s: &str) -> String {
    let w = wz(s);
    let mut buf = [0u16; 1024];
    unsafe {
        if SHLoadIndirectString(w.as_ptr(), buf.as_mut_ptr(), 1024, null_mut()) >= 0 {
            return from_wide(&buf);
        }
    }
    String::new()
}

pub fn control_service(name: &str, start: bool) -> Result<(), u32> {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm == 0 {
            return Err(GetLastError());
        }
        let n = wz(name);
        let svc = OpenServiceW(scm, n.as_ptr(), if start { SERVICE_START } else { SERVICE_STOP } | SERVICE_QUERY_STATUS);
        if svc == 0 {
            let e = GetLastError();
            CloseServiceHandle(scm);
            return Err(e);
        }
        let ok = if start {
            StartServiceW(svc, 0, std::ptr::null())
        } else {
            let mut st: SERVICE_STATUS = std::mem::zeroed();
            ControlService(svc, SERVICE_CONTROL_STOP, &mut st)
        };
        let e = GetLastError();
        CloseServiceHandle(svc);
        CloseServiceHandle(scm);
        if ok != 0 {
            Ok(())
        } else {
            Err(e)
        }
    }
}

pub fn service_state(name: &str) -> u32 {
    unsafe {
        let scm = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if scm == 0 {
            return 0;
        }
        let n = wz(name);
        let svc = OpenServiceW(scm, n.as_ptr(), SERVICE_QUERY_STATUS);
        let mut st = 0;
        if svc != 0 {
            let mut buf = [0u32; 9];
            let mut needed = 0u32;
            if QueryServiceStatusEx(svc, SC_STATUS_PROCESS_INFO, buf.as_mut_ptr() as *mut u8, 36, &mut needed) != 0 {
                st = buf[1];
            }
            CloseServiceHandle(svc);
        }
        CloseServiceHandle(scm);
        st
    }
}

// ---------------------------------------------------------------------------------------------
// Startup apps
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct StartupItem {
    pub name: String,
    pub command: String,
    pub path: String,
    pub publisher: String,
    pub location: String,
    pub enabled: bool,
    pub approved_root: HKEY,
    pub approved_key: &'static str,
    pub approved_value: String,
    pub icon: isize,
    pub disabled_time: u64,
}

const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\";

/// Extracts the executable path from a command line.
pub fn exe_from_command(cmd: &str) -> String {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().unwrap_or("").to_string();
    }
    let lower = c.to_lowercase();
    for ext in [".exe", ".bat", ".cmd", ".com", ".lnk", ".vbs", ".ps1"] {
        if let Some(p) = lower.find(ext) {
            return c[..p + ext.len()].to_string();
        }
    }
    c.split_whitespace().next().unwrap_or("").to_string()
}

fn approved_state(root: HKEY, sub: &str, value: &str) -> (bool, u64) {
    if let Some(k) = reg_open(root, &format!("{}{}", APPROVED, sub), KEY_READ) {
        if let Some(RegVal::Bin(b)) = reg_query(&k, value) {
            if !b.is_empty() {
                let disabled = b[0] & 1 == 1;
                let t = if b.len() >= 12 { u64::from_le_bytes(b[4..12].try_into().unwrap()) } else { 0 };
                return (!disabled, t);
            }
        }
    }
    (true, 0)
}

pub fn startup_items(icons: &mut crate::sys::procs::StaticCache) -> Vec<StartupItem> {
    let mut out = Vec::new();
    let runs: [(HKEY, &str, u32, &str, &'static str); 4] = [
        (HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Run", 0, "HKCU\\...\\Run", "Run"),
        (HKEY_LOCAL_MACHINE, "Software\\Microsoft\\Windows\\CurrentVersion\\Run", KEY_WOW64_64KEY, "HKLM\\...\\Run", "Run"),
        (HKEY_LOCAL_MACHINE, "Software\\Microsoft\\Windows\\CurrentVersion\\Run", KEY_WOW64_32KEY, "HKLM\\WOW6432Node\\...\\Run", "Run32"),
        (HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Run32", 0, "HKCU\\...\\Run32", "Run32"),
    ];
    for (root, path, wow, loc, akey) in runs {
        let Some(k) = reg_open(root, path, KEY_READ | wow) else { continue };
        for (name, val) in reg_values(&k) {
            let RegVal::Str(cmd) = val else { continue };
            if name.is_empty() {
                continue;
            }
            let exe = expand_env(&exe_from_command(&cmd));
            let (enabled, t) = approved_state(root, akey, &name);
            let (desc, publisher, _) = if exe.is_empty() { Default::default() } else { icons.version_info(&exe) };
            let icon = if exe.is_empty() { 0 } else { icons.icon_for(&exe) };
            out.push(StartupItem {
                name: if desc.is_empty() { name.clone() } else { desc },
                command: cmd,
                path: exe,
                publisher,
                location: loc.to_string(),
                enabled,
                approved_root: root,
                approved_key: akey,
                approved_value: name,
                icon,
                disabled_time: t,
            });
        }
    }
    let folders = [
        (env_var("APPDATA").map(|a| format!("{}\\Microsoft\\Windows\\Start Menu\\Programs\\Startup", a)), HKEY_CURRENT_USER, tr!("Startup folder (user)")),
        (env_var("ProgramData").map(|a| format!("{}\\Microsoft\\Windows\\Start Menu\\Programs\\StartUp", a)), HKEY_LOCAL_MACHINE, tr!("Startup folder (all users)")),
    ];
    for (dir, root, loc) in folders {
        let Some(dir) = dir else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let fname = e.file_name().to_string_lossy().to_string();
            if fname.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let full = format!("{}\\{}", dir, fname);
            let (enabled, t) = approved_state(root, "StartupFolder", &fname);
            let icon = icons.icon_for(&full);
            let name = fname.trim_end_matches(".lnk").to_string();
            out.push(StartupItem {
                name,
                command: full.clone(),
                path: full,
                publisher: String::new(),
                location: loc.to_string(),
                enabled,
                approved_root: root,
                approved_key: "StartupFolder",
                approved_value: fname,
                icon,
                disabled_time: t,
            });
        }
    }
    out
}

pub fn set_startup_enabled(item: &StartupItem, enable: bool) -> Result<(), u32> {
    let mut data = [0u8; 12];
    data[0] = if enable { 2 } else { 3 };
    if !enable {
        data[4..12].copy_from_slice(&now_100ns().to_le_bytes());
    }
    unsafe {
        let mut k: HKEY = 0;
        let sub = wz(&format!("{}{}", APPROVED, item.approved_key));
        let r = RegCreateKeyExW(item.approved_root, sub.as_ptr(), 0, null_mut(), 0, KEY_WRITE, null_mut(), &mut k, null_mut());
        if r != 0 {
            return Err(r);
        }
        let n = wz(&item.approved_value);
        let r = RegSetValueExW(k, n.as_ptr(), 0, REG_BINARY, data.as_ptr(), 12);
        RegCloseKey(k);
        if r != 0 {
            Err(r)
        } else {
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------------------------
// User sessions
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Session {
    pub id: u32,
    pub user: String,
    pub domain: String,
    pub station: String,
    pub state: &'static str,
    pub client: String,
}

pub fn sessions() -> Vec<Session> {
    let mut out = Vec::new();
    unsafe {
        let mut info: *mut WTS_SESSION_INFOW = null_mut();
        let mut count = 0u32;
        if WTSEnumerateSessionsW(0, 0, 1, &mut info, &mut count) == 0 {
            return out;
        }
        for s in std::slice::from_raw_parts(info, count as usize) {
            let q = |class: u32| -> String {
                let mut p: PWSTR = null_mut();
                let mut len = 0u32;
                if WTSQuerySessionInformationW(0, s.SessionId, class, &mut p, &mut len) != 0 && !p.is_null() {
                    let r = from_wide_ptr(p);
                    WTSFreeMemory(p as *mut c_void);
                    r
                } else {
                    String::new()
                }
            };
            let user = q(5); // WTSUserName
            if user.is_empty() {
                continue;
            }
            out.push(Session {
                id: s.SessionId,
                domain: q(7),
                client: q(10),
                station: from_wide_ptr(s.pWinStationName),
                state: match s.State {
                    0 => tr!("Active"),
                    1 => tr!("Connected"),
                    4 => tr!("Disconnected"),
                    5 => tr!("Idle"),
                    _ => "",
                },
                user,
            });
        }
        WTSFreeMemory(info as *mut c_void);
    }
    out
}

pub fn disconnect_session(id: u32) -> bool {
    unsafe { WTSDisconnectSession(0, id, 0) != 0 }
}

pub fn logoff_session(id: u32) -> bool {
    unsafe { WTSLogoffSession(0, id, 0) != 0 }
}

pub fn send_message(id: u32, title: &str, text: &str) -> bool {
    let t: Vec<u16> = title.encode_utf16().collect();
    let m: Vec<u16> = text.encode_utf16().collect();
    let mut resp = 0u32;
    unsafe { WTSSendMessageW(0, id, t.as_ptr(), (t.len() * 2) as u32, m.as_ptr(), (m.len() * 2) as u32, 0x40, 0, &mut resp, 0) != 0 }
}
