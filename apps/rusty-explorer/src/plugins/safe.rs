//! Crash tracking, safe mode and getting the shell back after a crash.
//!
//! `%LOCALAPPDATA%\RustyExplorer\crashes.txt` gets a line for every crash of a Rusty Explorer
//! process (written by the crash handler in logging.rs) and an `ok` line when a process has run
//! for a few minutes or exits normally:
//!
//! ```text
//! crash 1796660000 shell onedrive.dll
//! ok 1796660300 shell
//! ```
//!
//! * A crash inside a plugin's DLL turns that plugin off at the next start (and says so).
//! * 3 crashes in a row with DLL plugins on: **safe mode**, every DLL plugin stays off until the
//!   user turns safe mode off in the Plugins window (it is kept in config.ini).
//! * After a crash of the session shell, a new shell is started (`--session --after-crash`);
//!   after 6 crashes in a row Windows Explorer is started instead, so the user keeps a desktop.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const STREAK_SAFE_MODE: usize = 3;
const STREAK_GIVE_UP: usize = 6;
/// A process that ran this long without crashing ends the streak.
const STABLE_SECS: u64 = 180;

pub fn crash_file() -> String {
    format!(r"{}\RustyExplorer\crashes.txt", std::env::var("LOCALAPPDATA").unwrap_or_default())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

static ROLE: OnceLock<String> = OnceLock::new();
/// This process runs as the session shell (restarted after a crash).
static SESSION_SHELL: AtomicBool = AtomicBool::new(false);
/// Plugin DLL file names loaded in this process (for crash attribution), lower case.
static LOADED_DLLS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

pub fn set_role(role: &str, session_shell: bool) {
    let _ = ROLE.set(role.to_string());
    SESSION_SHELL.store(session_shell, Ordering::SeqCst);
}

pub fn dll_loaded(plugin: &str, dll_path: &str) {
    let name = dll_path.rsplit('\\').next().unwrap_or(dll_path).to_ascii_lowercase();
    LOADED_DLLS.lock().unwrap().push((name, plugin.to_string()));
}

fn append(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(crash_file()) {
        let _ = writeln!(f, "{line}");
    }
}

/// From the crash handler: record the crash (and which module it was in); restart the shell.
/// Must not take locks that the crashing thread may hold, so the DLL list is only tried.
pub fn on_crash(module: &str) {
    let role = ROLE.get().map(|s| s.as_str()).unwrap_or("?");
    let module = module.split('+').next().unwrap_or(module).to_ascii_lowercase();
    let plugin = LOADED_DLLS.try_lock().ok().and_then(|l| l.iter().find(|(n, _)| *n == module).map(|(_, p)| p.clone()));
    append(&format!("crash {} {} {}{}", now(), role, module, plugin.map(|p| format!(" plugin={p}")).unwrap_or_default()));
    if SESSION_SHELL.load(Ordering::SeqCst) {
        let streak = streak(&read());
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        let cmd = if streak >= STREAK_GIVE_UP {
            append(&format!("gave-up {}", now()));
            r"C:\Windows\explorer.exe".to_string()
        } else {
            exe
        };
        let mut c = std::process::Command::new(&cmd);
        if streak < STREAK_GIVE_UP {
            c.args(["--session", "--after-crash"]);
        }
        let _ = c.spawn();
    }
}

/// A process ran fine (long enough, or until a normal exit).
pub fn mark_ok() {
    let role = ROLE.get().map(|s| s.as_str()).unwrap_or("?");
    append(&format!("ok {} {}", now(), role));
}

/// After STABLE_SECS of running: the crash streak is over.
pub fn start_stable_timer() {
    std::thread::Builder::new()
        .name("stable-timer".into())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(STABLE_SECS));
            mark_ok();
        })
        .ok();
}

#[derive(Debug, PartialEq)]
pub(crate) struct Entry {
    pub ok: bool,
    pub plugin: Option<String>,
    pub time: u64,
}

fn read() -> Vec<Entry> {
    parse(&std::fs::read_to_string(crash_file()).unwrap_or_default())
}

pub(crate) fn parse(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let kind = f.next()?;
            let time = f.next().and_then(|t| t.parse().ok()).unwrap_or(0);
            match kind {
                "crash" => Some(Entry { ok: false, time, plugin: l.split_whitespace().find_map(|x| x.strip_prefix("plugin=")).map(|s| s.to_string()) }),
                // a safe mode start or giving up also ends the streak
                "ok" | "safe" | "gave-up" => Some(Entry { ok: true, time, plugin: None }),
                _ => None,
            }
        })
        .collect()
}

/// Crashes since the last `ok`.
pub(crate) fn streak(entries: &[Entry]) -> usize {
    entries.iter().rev().take_while(|e| !e.ok).count()
}

/// What a starting process should do about earlier crashes.
#[derive(Debug, Default, PartialEq)]
pub struct Verdict {
    /// Plugins whose DLL crashed Rusty Explorer since the last check: turn them off.
    pub culprits: Vec<String>,
    /// Enter safe mode.
    pub safe_mode: bool,
}

pub(crate) fn judge(entries: &[Entry], checked_until: u64, dll_plugins_on: bool) -> Verdict {
    let mut v = Verdict::default();
    for e in entries.iter().filter(|e| !e.ok && e.time > checked_until) {
        if let Some(p) = &e.plugin {
            if !v.culprits.contains(p) {
                v.culprits.push(p.clone());
            }
        }
    }
    v.safe_mode = dll_plugins_on && streak(entries) >= STREAK_SAFE_MODE;
    v
}

/// At the start of a shell or file manager process: act on the crash log. Returns the verdict
/// (the caller turns plugins off and tells the user).
pub fn check(dll_plugins_on: bool) -> Verdict {
    let entries = read();
    // crashes already handled are not counted twice for culprits
    let mark = format!(r"{}\RustyExplorer\crashes.checked", std::env::var("LOCALAPPDATA").unwrap_or_default());
    let checked: u64 = std::fs::read_to_string(&mark).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let v = judge(&entries, checked, dll_plugins_on);
    let _ = std::fs::write(&mark, now().to_string());
    if v.safe_mode {
        append(&format!("safe {}", now()));
    }
    // keep the file small
    if entries.len() > 200 {
        let text = std::fs::read_to_string(crash_file()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let _ = std::fs::write(crash_file(), lines[lines.len() - 100..].join("\n") + "\n");
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaks_and_culprits() {
        let log = "crash 10 shell rusty-explorer.exe\nok 20 shell\ncrash 30 shell onedrive.dll plugin=onedrive\ncrash 40 files ntdll.dll\ncrash 50 shell rusty-explorer.exe\n";
        let e = parse(log);
        assert_eq!(e.len(), 5);
        assert_eq!(streak(&e), 3);
        let v = judge(&e, 0, true);
        assert!(v.safe_mode);
        assert_eq!(v.culprits, vec!["onedrive".to_string()]);
        // no DLL plugins: nothing to turn off
        assert!(!judge(&e, 0, false).safe_mode);
        // already-handled crashes don't name culprits again
        assert!(judge(&e, 35, true).culprits.is_empty());
        // safe mode ends the streak
        let e2 = parse(&format!("{log}safe 60\ncrash 70 shell x.dll\n"));
        assert_eq!(streak(&e2), 1);
        assert!(!judge(&e2, 0, true).safe_mode);
    }
}
