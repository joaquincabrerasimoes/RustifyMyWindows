//! Device Portal and device discovery, on the "For developers" page (behavior.rs draws it there).
//! Both belong to an optional component of Windows (Windows Developer Mode); its
//! debugregsvcapi.dll turns them on and off. The component is only ever installed on request.
use super::privacy::service;
use super::recovery::export;
use super::system::{admin, last_lines, sys32, tool, Job};
use super::*;
use std::mem::transmute;

const COMPONENT: &str = "Tools.DeveloperMode.Core~~~~0.0.1.0";
const PORTAL: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WebManagement\\Service";
const DEV_MODE: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock";

struct Facts {
    /// Developer Mode is on.
    mode: bool,
    installed: bool,
    portal: bool,
    /// Asks for a user name and password.
    auth: bool,
    local: bool,
    /// HTTP and HTTPS port, when Windows says them.
    ports: (u32, u32),
    discovery: Option<bool>,
}
fn dll() -> String {
    sys32("debugregsvcapi.dll")
}
fn facts() -> Facts {
    let n = |v: &str| reg_get_dword(HKEY_LOCAL_MACHINE, PORTAL, v);
    Facts {
        mode: reg_get_dword(HKEY_LOCAL_MACHINE, DEV_MODE, "AllowDevelopmentWithoutDevLicense") == Some(1),
        installed: path_exists(&dll()),
        portal: service("webmanagement").is_some_and(|s| s.0),
        auth: n("UseDefaultAuthorizer") != Some(0),
        local: n("AllowLoopbackOnly") == Some(1),
        ports: (n("HttpPort").unwrap_or(0), n("HttpsPort").unwrap_or(0)),
        discovery: discovery(),
    }
}
fn discovery() -> Option<bool> {
    let mut v = 0u32;
    unsafe {
        let f: unsafe extern "system" fn(*mut u32) -> HRESULT = transmute(export(&dll(), "GetDeviceDebugState")?);
        (f(&mut v) >= 0).then_some(v != 0)
    }
}

pub(super) const FIRST: u32 = 900;
pub(super) const END: u32 = 920;
const INSTALL: u32 = FIRST;
const SWITCH: u32 = FIRST + 1;
const LOCAL: u32 = FIRST + 2;
const AUTH: u32 = FIRST + 3;
const LOGIN: u32 = FIRST + 4;
const DISCOVERY: u32 = FIRST + 5;
const REMOVE: u32 = FIRST + 6;

pub(super) struct Portal {
    data: Arc<Load<Facts>>,
    job: Job,
}
impl Portal {
    pub(super) fn new(hwnd: HWND) -> Portal {
        Portal { data: Arc::new(Load::new(hwnd, facts)), job: Job::default() }
    }
    fn run(&self, hwnd: HWND, what: &str, args: &[&str]) {
        let args: Vec<String> = std::iter::once("dev").chain(args.iter().copied()).map(String::from).collect();
        let data = self.data.clone();
        self.job.run(hwnd, what, move || {
            let r = admin(&args.iter().map(String::as_str).collect::<Vec<_>>());
            let new = facts();
            *data.get() = Some(new);
            r
        });
    }
    pub(super) fn draw(&self, p: &mut Pen) {
        p.section(tr!("Device Portal and device discovery"));
        self.job.draw(p);
        let g = self.data.get();
        let Some(f) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        let idle = self.job.idle();
        if !f.installed {
            return p.native_row(tr!("Windows Developer Mode package"), tr!("Device Portal shows and controls this PC from a web browser, and device discovery lets developer tools find it. Both need this optional component, downloaded by Windows Update"), 0, Ctl::Button(tr!("Install").into()), idle, INSTALL);
        }
        if !f.mode {
            p.para(tr!("Turn on Developer Mode above to use these."), p.t.dim);
        }
        let on = idle && f.mode;
        p.native_row(tr!("Device Portal"), tr!("Diagnose and manage this PC from a web browser"), 0, Ctl::Switch(f.portal), idle && (f.mode || f.portal), SWITCH);
        p.native_row(tr!("Only allow connections from this PC"), "", 1, Ctl::Switch(f.local), on, LOCAL);
        p.native_row(tr!("Ask for a user name and password"), "", 1, Ctl::Switch(f.auth), on, AUTH);
        p.native_row(tr!("User name and password"), tr!("Used to sign in to Device Portal"), 1, Ctl::Button(tr!("Change").into()), on && f.auth, LOGIN);
        if f.portal {
            if f.ports.0 != 0 {
                let uri = format!("http://localhost:{}", f.ports.0);
                p.nav_row(tr!("Open Device Portal"), &uri, 1, open(&uri));
            }
            if !f.local && f.ports.1 != 0 {
                p.set_row(tr!("From another device"), &format!("https://{}:{}", expand_env("%COMPUTERNAME%").to_lowercase(), f.ports.1), 1, Ctl::None, true, &|_| Hot::Refresh, None);
            }
        }
        match f.discovery {
            Some(v) => p.native_row(tr!("Device discovery"), tr!("Let developer tools on your network find this PC and connect to it. Pairing a tool with a code is only possible in Windows' own Settings"), 0, Ctl::Switch(v), idle && (f.mode || v), DISCOVERY),
            None => p.para(tr!("Windows didn't give the state of device discovery."), p.t.dim),
        }
        p.native_row(tr!("Remove the Developer Mode package"), tr!("Also turns off Device Portal and device discovery"), 0, Ctl::Button(tr!("Remove").into()), idle, REMOVE);
    }
    pub(super) fn act(&self, id: u32, hwnd: HWND) {
        use crate::dialogs::{confirm, error, form, Field};
        const TITLE: &str = "Device Portal";
        let Some((portal, local, auth, found)) = self.data.get().as_ref().map(|f| (f.portal, f.local, f.auth, f.discovery == Some(true))) else { return };
        let v = |now: bool| if now { "0" } else { "1" };
        match id {
            INSTALL => self.run(hwnd, tr!("Installing the Developer Mode package. This can take a few minutes..."), &["install"]),
            REMOVE if confirm(hwnd, TITLE, tr!("Remove the Developer Mode package?\n\nDevice Portal and device discovery are turned off.")) => self.run(hwnd, tr!("Removing the Developer Mode package..."), &["remove"]),
            SWITCH if portal || confirm(hwnd, TITLE, tr!("Turn on Device Portal?\n\nWho can sign in to it can see and change much of this PC: files, programs, processes. Use it only on networks you trust.")) => self.run(hwnd, tr!("Changing Device Portal..."), &["portal", v(portal)]),
            LOCAL if !local || confirm(hwnd, TITLE, tr!("Allow connections from other devices?\n\nAnyone on your network who can sign in to Device Portal could control this PC.")) => self.run(hwnd, tr!("Changing Device Portal..."), &["local", v(local)]),
            AUTH if !auth || confirm(hwnd, TITLE, tr!("Stop asking for a user name and password?\n\nAnyone who can reach Device Portal could then control this PC.")) => self.run(hwnd, tr!("Changing Device Portal..."), &["auth", v(auth)]),
            DISCOVERY if found || confirm(hwnd, tr!("Device discovery"), tr!("Turn on device discovery?\n\nThis PC becomes visible to developer tools on your network, which can connect to it. Use it only on networks you trust.")) => self.run(hwnd, tr!("Changing device discovery..."), &["discovery", v(found)]),
            LOGIN => {
                let Some(v) = form(hwnd, TITLE, tr!("Choose the user name and password that Device Portal asks for. Don't use the password of your account."), vec![Field::text(tr!("User name"), ""), Field::password(tr!("Password"), ""), Field::password(tr!("Password again"), "")], tr!("Save")) else { return };
                let get = |i: usize| v.get(i).map(|v| v.text()).unwrap_or_default();
                let (user, pass) = (get(0).trim().to_string(), get(1));
                if let Some(e) = login_error(&user, &pass) {
                    return error(hwnd, e);
                }
                if pass != get(2) {
                    return error(hwnd, tr!("The passwords don't match."));
                }
                let data = self.data.clone();
                self.job.run(hwnd, tr!("Saving..."), move || {
                    // through a file only this user and administrators can read: other programs see command lines
                    let file = join_path(&temp_dir(), &format!("rusty-portal-{}-{}.txt", std::process::id(), now_filetime()));
                    use std::io::Write;
                    let made = std::fs::OpenOptions::new().write(true).create_new(true).open(&file).and_then(|mut f| f.write_all(format!("{user}\n{pass}").as_bytes()));
                    let r = if made.is_ok() { admin(&["dev", "login", &file]) } else { Err(tr!("Couldn't save the password.").into()) };
                    let _ = std::fs::remove_file(&file);
                    let new = facts();
                    *data.get() = Some(new);
                    r.map(|_| tr!("The user name and password were saved.").into())
                });
            }
            _ => {}
        }
    }
}
fn login_error(user: &str, pass: &str) -> Option<&'static str> {
    if user.is_empty() || pass.is_empty() {
        return Some(tr!("Type a user name and a password."));
    }
    if user.contains(':') {
        return Some(tr!("The user name can't have a colon."));
    }
    (user.chars().chain(pass.chars()).any(char::is_control) || user.len() + pass.len() > 500).then_some(tr!("This user name or password can't be used."))
}

// ------------------------------------------------------------------ with administrator rights
fn call(name: &str, v: u32) -> Result<(), String> {
    let f = export(&dll(), name).ok_or(tr!("The Developer Mode package isn't installed."))?;
    let f: unsafe extern "system" fn(u32) -> HRESULT = unsafe { transmute(f) };
    match unsafe { f(v) } {
        r if r >= 0 => Ok(()),
        r => Err(tf!("Windows didn't accept the change (error {0}).", format!("{:08X}", r))),
    }
}
/// Change a value of the portal; it reads them when it starts.
fn portal_value(name: &str, v: u32) -> Result<(), String> {
    if !super::system::set_dword(HKEY_LOCAL_MACHINE, PORTAL, name, v) {
        return Err(tr!("Windows didn't accept the change.").into());
    }
    if service("webmanagement").is_some_and(|s| s.0) {
        call("SetWebManagementState", 0)?;
        call("SetWebManagementState", 1)?;
    }
    Ok(())
}
pub(super) fn as_admin(a: &[&str]) -> Result<String, String> {
    com_init();
    let bit = |v: &str| (v == "1") as u32;
    match a {
        [verb @ ("install" | "remove")] => {
            if *verb == "remove" && path_exists(&dll()) {
                // the package leaves its services as they are
                let _ = call("SetDeviceDebugState", 0);
                let _ = call("SetWebManagementState", 0);
            }
            let (code, t) = tool("dism.exe", &["/online", "/english", if *verb == "install" { "/add-capability" } else { "/remove-capability" }, &format!("/capabilityname:{COMPONENT}"), "/norestart"]);
            match code {
                0 => Ok(tr!("Done.").into()),
                3010 => Ok(tr!("Restart the PC to finish.").into()),
                _ => Err(tf!("Windows couldn't do it. {0}", last_lines(&t))),
            }
        }
        ["portal", v @ ("0" | "1")] => call("SetWebManagementState", bit(v)).map(|_| String::new()),
        ["discovery", v @ ("0" | "1")] => call("SetDeviceDebugState", bit(v)).map(|_| String::new()),
        ["local", v @ ("0" | "1")] => portal_value("AllowLoopbackOnly", bit(v)).map(|_| String::new()),
        ["auth", v @ ("0" | "1")] => portal_value("UseDefaultAuthorizer", bit(v)).map(|_| String::new()),
        ["login", file] => {
            let text = std::fs::metadata(file).ok().filter(|m| m.is_file() && m.len() < 2000).and_then(|_| std::fs::read_to_string(file).ok()).ok_or(tr!("Couldn't read the password."))?;
            let (user, pass) = text.split_once('\n').ok_or(tr!("Couldn't read the password."))?;
            if let Some(e) = login_error(user, pass) {
                return Err(e.into());
            }
            let f = export(&dll(), "SetDevicePortalCredentials").ok_or(tr!("The Developer Mode package isn't installed."))?;
            let f: unsafe extern "system" fn(*const u16, *const u16) -> HRESULT = unsafe { transmute(f) };
            match unsafe { f(wz(user).as_ptr(), wz(pass).as_ptr()) } {
                r if r >= 0 => Ok(String::new()),
                r => Err(tf!("Windows didn't accept the password (error {0}).", format!("{:08X}", r))),
            }
        }
        _ => Err(tr!("Unknown request.").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portal_login_is_checked() {
        assert!(login_error("me", "secret word").is_none());
        assert!(login_error("", "x").is_some());
        assert!(login_error("a:b", "x").is_some());
        assert!(login_error("a", "x\ny").is_some());
    }
}
