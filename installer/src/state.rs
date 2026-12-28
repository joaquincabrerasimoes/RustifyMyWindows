//! Where things go, and the small state file that remembers versions and restore points.
//!
//! `%ProgramFiles%\Rustify My Windows\state.ini`:
//! ```text
//! app=rusty-explorer 0.1.0
//! restore=231 1765100000 Before installing Rusty Explorer
//! ```

use crate::catalog::AppDef;

pub const PRODUCT: &str = "Rustify My Windows";
pub const INSTALLER_EXE: &str = "rustify-my-windows.exe";
pub const UNINSTALL_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RustifyMyWindows";

/// Version of an installed app that isn't in the state file: older than any release.
pub const UNKNOWN_VERSION: &str = "0";

/// Version of the installer in Program Files, when there is one.
pub fn installed_installer() -> Option<String> {
    if !std::path::Path::new(&installer_copy()).is_file() {
        return None;
    }
    let k = crate::ffi::reg_open(crate::ffi::HKEY_LOCAL_MACHINE, UNINSTALL_KEY, crate::ffi::KEY_READ | crate::ffi::KEY_WOW64_64KEY);
    Some(k.and_then(|k| crate::ffi::reg_get_str(&k, "DisplayVersion")).unwrap_or_else(|| UNKNOWN_VERSION.into()))
}

/// The installed installer is a newer version than this one.
pub fn newer_installer_installed() -> Option<String> {
    installed_installer().filter(|v| crate::update::compare(v, env!("CARGO_PKG_VERSION")).is_gt())
}

/// This installer should take the place of the one in Program Files: a newer version, or
/// another build of the same one.
pub fn replaces_installed_installer() -> bool {
    let Some(have) = installed_installer() else { return false };
    let Ok(me) = std::env::current_exe() else { return false };
    if me.display().to_string().eq_ignore_ascii_case(&installer_copy()) {
        return false;
    }
    match crate::update::compare(env!("CARGO_PKG_VERSION"), &have) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => crate::catalog::manager().map(|d| d.into_owned()) != std::fs::read(installer_copy()).ok(),
    }
}

pub fn program_files() -> String {
    std::env::var("ProgramW6432").or_else(|_| std::env::var("ProgramFiles")).unwrap_or_else(|_| r"C:\Program Files".into())
}

/// Also where Rusty Task Manager's own "make default" puts itself (its install.rs), so either way
/// of installing it ends in the same folder.
pub fn install_root() -> String {
    format!(r"{}\{}", program_files(), PRODUCT)
}

pub fn app_dir(app: &AppDef) -> String {
    format!(r"{}\{}", install_root(), app.name)
}

pub fn app_exe(app: &AppDef) -> String {
    format!(r"{}\{}", app_dir(app), app.exe)
}

pub fn installer_copy() -> String {
    format!(r"{}\{}", install_root(), INSTALLER_EXE)
}

pub fn start_menu_dir() -> String {
    let pd = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into());
    format!(r"{}\Microsoft\Windows\Start Menu\Programs\{}", pd, PRODUCT)
}

fn state_path() -> String {
    format!(r"{}\state.ini", install_root())
}

#[derive(Clone, Debug, PartialEq)]
pub struct RestorePoint {
    pub seq: i64,
    /// Unix time.
    pub time: u64,
    pub desc: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// (id, version)
    pub apps: Vec<(String, String)>,
    /// Oldest first.
    pub restore_points: Vec<RestorePoint>,
}

impl State {
    pub fn parse(text: &str) -> State {
        let mut s = State::default();
        for line in text.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("app=") {
                let mut it = v.splitn(2, ' ');
                let id = it.next().unwrap_or("").trim();
                if !id.is_empty() {
                    s.set_app(id, it.next().unwrap_or("").trim());
                }
            } else if let Some(v) = line.strip_prefix("restore=") {
                let mut it = v.splitn(3, ' ');
                let seq = it.next().and_then(|x| x.parse().ok());
                let time = it.next().and_then(|x| x.parse().ok());
                if let (Some(seq), Some(time)) = (seq, time) {
                    s.restore_points.push(RestorePoint { seq, time, desc: it.next().unwrap_or("").trim().to_string() });
                }
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut o = String::from("# Rustify My Windows install state. Written by the installer.\n");
        for (id, v) in &self.apps {
            o += &format!("app={} {}\n", id, v);
        }
        for r in &self.restore_points {
            o += &format!("restore={} {} {}\n", r.seq, r.time, r.desc.replace(['\r', '\n'], " "));
        }
        o
    }

    pub fn load() -> State {
        let mut s = State::parse(&std::fs::read_to_string(state_path()).unwrap_or_default());
        // apps found on disk but not in the file (lost or damaged): still ours to update and remove
        for app in crate::catalog::APPS {
            if s.version_of(app.id).is_none() && std::path::Path::new(&app_exe(app)).is_file() {
                s.set_app(app.id, UNKNOWN_VERSION);
            }
        }
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(install_root())?;
        // whole or not at all: a power cut can't leave half a file
        let tmp = format!("{}.new", state_path());
        std::fs::write(&tmp, self.to_text())?;
        std::fs::rename(&tmp, state_path())
    }

    pub fn version_of(&self, id: &str) -> Option<&str> {
        self.apps.iter().find(|(a, _)| a == id).map(|(_, v)| v.as_str())
    }

    pub fn set_app(&mut self, id: &str, version: &str) {
        match self.apps.iter_mut().find(|(a, _)| a == id) {
            Some(e) => e.1 = version.to_string(),
            None => self.apps.push((id.to_string(), version.to_string())),
        }
    }

    pub fn remove_app(&mut self, id: &str) {
        self.apps.retain(|(a, _)| a != id);
    }

    /// The point made before the first install: rolling back to it undoes everything.
    pub fn first_restore_point(&self) -> Option<&RestorePoint> {
        self.restore_points.first()
    }
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// "2026-12-07 14:05" (UTC) from Unix time, without a date library.
pub fn format_time(t: u64) -> String {
    let days = (t / 86400) as i64;
    let secs = t % 86400;
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", y, m, d, secs / 3600, secs % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trip() {
        let mut s = State::default();
        s.set_app("rusty-explorer", "0.1.0");
        s.set_app("rusty-taskmanager", "1.0.0");
        s.set_app("rusty-explorer", "0.2.0");
        s.restore_points.push(RestorePoint { seq: 231, time: 1765100000, desc: "Before installing\nRusty Explorer".into() });
        let back = State::parse(&s.to_text());
        assert_eq!(back.version_of("rusty-explorer"), Some("0.2.0"));
        assert_eq!(back.apps.len(), 2);
        assert_eq!(back.restore_points[0].seq, 231);
        assert_eq!(back.restore_points[0].desc, "Before installing Rusty Explorer");
        let mut s2 = back.clone();
        s2.remove_app("rusty-explorer");
        assert_eq!(s2.version_of("rusty-explorer"), None);
    }

    #[test]
    fn state_ignores_junk() {
        let s = State::parse("# c\napp=\nrestore=x 1 a\nrestore=5 7\nfoo=bar\napp=a\n");
        assert_eq!(s.apps, vec![("a".to_string(), String::new())]);
        assert_eq!(s.restore_points, vec![RestorePoint { seq: 5, time: 7, desc: String::new() }]);
    }

    #[test]
    fn time_format() {
        assert_eq!(format_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_time(1765100000), "2025-12-07 09:33 UTC");
        assert_eq!(format_time(951782400), "2000-02-29 00:00 UTC");
    }
}
