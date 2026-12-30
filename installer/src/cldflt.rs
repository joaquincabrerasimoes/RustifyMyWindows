//! Windows' cloud files driver (cldflt.sys, with cldapi.dll): online-only files need it. Some
//! stripped-down Windows lack it or have it disabled. The repair only uses Windows' own tools:
//! the missing files come from the component store or Windows Update (DISM and SFC), never from
//! elsewhere, since a driver has to match the build of Windows.
use crate::ffi::*;
use std::os::windows::process::CommandExt;

/// The plugin that needs the driver.
pub const PLUGIN: &str = "onedrive-sync";
const KEY: &str = r"SYSTEM\CurrentControlSet\Services\cldflt";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Running,
    /// Installed, not running.
    Stopped,
    Disabled,
    /// The files are there, the service isn't.
    Unregistered,
    MissingFiles,
}

impl Status {
    pub fn text(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Stopped => tr!("installed, not running"),
            Status::Disabled => "disabled",
            Status::Unregistered => tr!("not registered in Windows"),
            Status::MissingFiles => tr!("missing from this Windows"),
        }
    }
}

fn system32(f: &str) -> String {
    format!(r"{}\System32\{}", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()), f)
}
fn missing() -> Vec<String> {
    [r"drivers\cldflt.sys", "cldapi.dll"].iter().map(|f| system32(f)).filter(|p| !std::path::Path::new(p).is_file()).collect()
}

pub fn status() -> Status {
    if !missing().is_empty() {
        return Status::MissingFiles;
    }
    let Some(k) = reg_open(HKEY_LOCAL_MACHINE, KEY, KEY_READ | KEY_WOW64_64KEY) else { return Status::Unregistered };
    if running() {
        return Status::Running;
    }
    match reg_get_dword(&k, "Start") {
        None => Status::Unregistered,
        Some(4) => Status::Disabled,
        Some(_) => Status::Stopped,
    }
}

fn running() -> bool {
    unsafe {
        let m = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if m == 0 {
            return false;
        }
        let s = OpenServiceW(m, wz("cldflt").as_ptr(), SERVICE_QUERY_STATUS);
        let mut st = [0u32; 7]; // SERVICE_STATUS: type, state...
        let ok = s != 0 && QueryServiceStatus(s, st.as_mut_ptr()) != 0;
        if s != 0 {
            CloseServiceHandle(s);
        }
        CloseServiceHandle(m);
        ok && st[1] == SERVICE_RUNNING
    }
}

/// Run one of Windows' tools without a window; its exit code.
fn tool(exe: &str, args: &[&str]) -> Option<i32> {
    let null = std::process::Stdio::null;
    std::process::Command::new(system32(exe)).args(args).stdin(null()).stdout(null()).stderr(null()).creation_flags(0x08000000).status().ok()?.code()
}

/// Bring the driver back. Needs administrator rights. The outcome goes to the log: without the
/// driver everything else still works, so this never makes an install fail.
pub fn repair(log: &mut dyn FnMut(&str)) {
    let before = status();
    log(&tf!("Windows cloud files driver: {0}", before.text()));
    if before == Status::Running {
        return;
    }
    if before == Status::MissingFiles && !restore_files(log) {
        log("  Its files could not be restored: this Windows was probably made without them, or without a working Windows Update. Repairing Windows with an installation image of the same version brings them back.");
        log("  OneDrive Sync works all the same, but downloads every file.");
        return;
    }
    if let Err(e) = register() {
        log(&tf!("  The driver could not be registered (error {0}).", e));
        return;
    }
    // loads it now; also when the service manager only learns of the new key at the next start
    let loaded = tool("fltMC.exe", &["load", "cldflt"]) == Some(0) || running();
    log(if loaded { "  The driver is running." } else { "  The driver is installed. Restart Windows to start it; until then OneDrive Sync downloads every file." });
}

fn restore_files(log: &mut dyn FnMut(&str)) -> bool {
    log("  Looking for its files in Windows' component store");
    scan();
    if missing().is_empty() {
        return true;
    }
    log("  Asking Windows Update for the missing files (DISM; this can take 10 minutes or more)");
    match tool("Dism.exe", &["/Online", "/Cleanup-Image", "/RestoreHealth", "/NoRestart", "/Quiet"]) {
        Some(0) | Some(3010) => {}
        Some(c) => log(&tf!("  DISM could not repair Windows (error {0})", format!("{:#x}", c as u32))),
        None => log("  DISM could not be started"),
    }
    scan();
    missing().is_empty()
}
fn scan() {
    for p in missing() {
        tool("sfc.exe", &[&format!("/scanfile={p}")]);
    }
}

/// The service as Windows registers it; what is already there stays, except a disabled start.
fn register() -> Result<(), u32> {
    let check = |r: u32| if r == 0 { Ok(()) } else { Err(r) };
    let k = reg_create(HKEY_LOCAL_MACHINE, KEY)?;
    if reg_get_str(&k, "ImagePath").is_none() {
        check(reg_set_raw(&k, "ImagePath", REG_EXPAND_SZ, &wz(r"system32\drivers\cldflt.sys")))?;
        check(reg_set_raw(&k, "DependOnService", REG_MULTI_SZ, &wz("FltMgr\0")))?;
        check(reg_set_str(&k, "DisplayName", "Windows Cloud Files Filter Driver"))?;
        check(reg_set_str(&k, "Group", "FSFilter HSM"))?;
        for (n, v) in [("ErrorControl", 1), ("SupportedFeatures", 0xf), ("Tag", 1), ("Type", 2)] {
            check(reg_set_dword(&k, n, v))?;
        }
    }
    check(reg_set_dword(&k, "Start", 2))?;
    let inst = reg_create(HKEY_LOCAL_MACHINE, &format!(r"{KEY}\Instances"))?;
    if reg_get_str(&inst, "DefaultInstance").is_none() {
        check(reg_set_str(&inst, "DefaultInstance", "CldFlt"))?;
        let i = reg_create(HKEY_LOCAL_MACHINE, &format!(r"{KEY}\Instances\CldFlt"))?;
        check(reg_set_str(&i, "Altitude", "180451"))?;
        check(reg_set_dword(&i, "Flags", 0))?;
        let p = reg_create(HKEY_LOCAL_MACHINE, &format!(r"{KEY}\Parameters"))?;
        check(reg_set_dword(&p, "USMsgTimeoutMillis", 0x3e8))?;
    }
    Ok(())
}
