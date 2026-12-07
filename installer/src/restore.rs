//! System Restore: a restore point around every change, and rolling back to one.

use crate::ffi::*;

const SR_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore";
const FREQ: &str = "SystemRestorePointCreationFrequency";

fn description(text: &str) -> [u16; 256] {
    let mut d = [0u16; 256];
    for (i, c) in text.encode_utf16().take(255).enumerate() {
        d[i] = c;
    }
    d
}

fn call(event: u32, kind: u32, seq: i64, desc: &str) -> (bool, STATEMGRSTATUS) {
    let info = RESTOREPOINTINFOW { dwEventType: event, dwRestorePtType: kind, llSequenceNumber: seq, szDescription: description(desc) };
    let mut st = STATEMGRSTATUS::default();
    let ok = unsafe { SRSetRestorePointW(&info, &mut st) } != 0;
    (ok, st)
}

/// Windows makes at most one restore point a day unless SystemRestorePointCreationFrequency says
/// otherwise; lift that for the call and put the old value back.
fn without_throttle<T>(f: impl FnOnce() -> T) -> T {
    let key = reg_create(HKEY_LOCAL_MACHINE, SR_KEY).ok();
    let old = key.as_ref().and_then(|k| reg_get_dword(k, FREQ));
    if let Some(k) = &key {
        reg_set_dword(k, FREQ, 0);
    }
    let r = f();
    if let Some(k) = &key {
        match old {
            Some(v) => reg_set_dword(k, FREQ, v),
            None => reg_delete_value(k, FREQ),
        };
    }
    r
}

/// Turn System Restore on for the system drive (it is off by default on some installs).
fn enable_system_restore() -> bool {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let script = format!("Enable-ComputerRestore -Drive '{}\\'", drive);
    powershell(&script).map(|c| c == 0).unwrap_or(false)
}

fn powershell(script: &str) -> std::io::Result<i32> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let ps = format!(r"{}\System32\WindowsPowerShell\v1.0\powershell.exe", root);
    let st = std::process::Command::new(ps).args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]).creation_flags(0x08000000).status()?;
    Ok(st.code().unwrap_or(1))
}

/// Start a restore point; returns its sequence number. `log` hears about extra steps.
/// Needs administrator rights.
pub fn begin(desc: &str, uninstall: bool, log: &mut dyn FnMut(&str)) -> Result<i64, String> {
    let kind = if uninstall { APPLICATION_UNINSTALL } else { APPLICATION_INSTALL };
    let (ok, st) = without_throttle(|| call(BEGIN_SYSTEM_CHANGE, kind, 0, desc));
    if ok {
        return Ok(st.llSequenceNumber);
    }
    let status = st.nStatus;
    if status == ERROR_SERVICE_DISABLED {
        log("System Restore is off for the system drive; turning it on.");
        if enable_system_restore() {
            let (ok, st) = without_throttle(|| call(BEGIN_SYSTEM_CHANGE, kind, 0, desc));
            if ok {
                return Ok(st.llSequenceNumber);
            }
            return Err(format!("Could not create a restore point (error {}).", { st.nStatus }));
        }
        return Err("System Restore is turned off and could not be turned on. Turn it on in System Properties > System Protection, or install without a restore point.".into());
    }
    Err(format!("Could not create a restore point (error {}).", status))
}

/// Close the restore point `begin` opened. `cancelled`: nothing was changed, so Windows drops it.
pub fn end(seq: i64, cancelled: bool) {
    let kind = if cancelled { CANCELLED_OPERATION } else { 0 };
    let _ = call(END_SYSTEM_CHANGE, kind, seq, "");
}

/// Roll Windows back to a restore point. Windows restarts to do it, so this only returns on
/// failure. Needs administrator rights.
pub fn roll_back(seq: i64) -> Result<(), String> {
    match powershell(&format!("Restore-Computer -RestorePoint {} -Confirm:$false -ErrorAction Stop", seq)) {
        Ok(0) => Ok(()),
        _ => {
            // the point may be gone (Windows deletes old ones when space runs low): let the user pick
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let _ = std::process::Command::new(format!(r"{}\System32\rstrui.exe", root)).spawn();
            Err(format!("Restore point {} could not be restored; it may have been deleted. System Restore is open so you can pick another point.", seq))
        }
    }
}
