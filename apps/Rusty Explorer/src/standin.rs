//! Windows' Calculator, Notepad and Snipping Tool open ours: their entries in Start, the pins of them and what
//! is typed in Run. Each has a switch (Control Panel > Rusty Explorer > General), and only counts while ours is
//! installed. Nothing of Windows is changed: started by another program they are what they were.
use crate::config::Config;
use crate::util::*;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum App {
    Calculator,
    Notepad,
    Snipping,
}
use App::*;

impl App {
    /// The package of Windows' app, its exe, and other names it is started with.
    fn windows(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Calculator => ("microsoft.windowscalculator_", "calc", "calculator:"),
            Notepad => ("microsoft.windowsnotepad_", "notepad", ""),
            Snipping => ("microsoft.screensketch_", "snippingtool", "ms-screensketch:"),
        }
    }
    /// Its id in `appicons::APPS`.
    fn id(self) -> &'static str {
        match self {
            Calculator => "rusty-calculator",
            Notepad => "rusty-notepad",
            Snipping => "snipping-tool",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Calculator => "Rusty Calculator",
            Notepad => "Rusty Notepad",
            Snipping => "Rusty Snipping Tool",
        }
    }
    pub fn icon(self) -> usize {
        crate::appicons::APPS.iter().position(|a| a.id == self.id()).unwrap_or(0)
    }
    /// Ours, when it is installed.
    pub fn exe(self) -> Option<String> {
        if self == Snipping { Some(exe_path()) } else { crate::appicons::exe_of(self.icon()) }
    }
    /// What the taskbar knows its windows by: the id or the exe, in lower case.
    pub fn key(self) -> Option<String> {
        if self == Snipping { Some(crate::applink::SNIPPING_TOOL.to_ascii_lowercase()) } else { self.exe().map(|e| e.to_ascii_lowercase()) }
    }
    /// Switched on, and ours is there.
    pub fn active(self) -> bool {
        ON.load(Ordering::SeqCst) & 1 << self as u8 != 0 && self.exe().is_some()
    }
}

/// The switches, a bit each. Not read from the config: this is asked where that may be locked already.
static ON: AtomicU8 = AtomicU8::new(0b111);
/// The ones the icons of Start and the taskbar were made for.
static SHOWN: AtomicU8 = AtomicU8::new(0b111);
pub fn set(c: &Config) {
    ON.store(c.our_calc as u8 | (c.our_notepad as u8) << 1 | (c.our_snip as u8) << 2, Ordering::SeqCst);
}
/// Were they switched since the last time this was asked?
pub fn switched() -> bool {
    let now = ON.load(Ordering::SeqCst);
    SHOWN.swap(now, Ordering::SeqCst) != now
}

/// The app that a Start entry, a pin or a command means, and its arguments. Not by shortcut (see `launch`).
fn meant(p: &str) -> Option<(App, String)> {
    let p = p.trim();
    let low = p.to_ascii_lowercase();
    let id = low.strip_prefix("shell:appsfolder\\").unwrap_or(&low);
    for a in [Calculator, Notepad, Snipping] {
        let (package, exe, other) = a.windows();
        if id.starts_with(package) || (!other.is_empty() && low == other) {
            return Some((a, String::new()));
        }
        // {known folder}\notepad.exe
        if id.starts_with('{') && file_name(id).strip_suffix(".exe") == Some(exe) {
            return Some((a, String::new()));
        }
    }
    let (program, args) = split_command(p);
    let program = expand_env(&program).to_ascii_lowercase();
    let name = file_name(&program);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    let a = [Calculator, Notepad, Snipping].into_iter().find(|a| a.windows().1 == name)?;
    // a path: only in the folders of Windows, another program may have the same name
    let windows = expand_env("%SystemRoot%").to_ascii_lowercase();
    let own = !program.contains(['\\', '/']) || program.starts_with(&format!("{windows}\\")) || program.contains(r"\microsoft\windowsapps\");
    own.then_some((a, args))
}
/// Which of the three an entry of Start is, also while it is switched off.
pub fn entry(parsing: &str) -> Option<App> {
    meant(parsing).map(|m| m.0)
}

/// The app of ours that opens instead of this entry, pin (also a shortcut) or command, its exe and arguments.
pub fn command(p: &str) -> Option<(App, String, String)> {
    let link = p.trim().trim_matches('"');
    let (a, args) = if link.to_ascii_lowercase().ends_with(".lnk") {
        let (exe, args) = crate::openwith::link_of(&expand_env(link))?;
        (meant(&format!("\"{exe}\""))?.0, args)
    } else {
        meant(p)?
    };
    if !a.active() {
        return None;
    }
    let args = match a {
        Snipping => "--snip-editor".to_string(),
        Calculator => String::new(),
        Notepad => args,
    };
    Some((a, a.exe()?, args))
}
pub fn of(p: &str) -> Option<App> {
    command(p).map(|c| c.0)
}
/// Open ours, when that is what `p` means here.
pub fn launch(p: &str) -> bool {
    command(p).is_some_and(|(_, exe, args)| shell_exec(0, &exe, &args, None, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_them() {
        let is = |p: &str| meant(p).map(|m| m.0);
        for p in ["calc", "CALC.EXE", "calculator:", r"C:\Windows\System32\calc.exe", r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"] {
            assert_eq!(is(p), Some(Calculator), "{p}");
        }
        assert_eq!(is(r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"), Some(Notepad));
        assert_eq!(is("Microsoft.ScreenSketch_8wekyb3d8bbwe!App"), Some(Snipping));
        assert_eq!(meant(r"notepad C:\a b.txt"), Some((Notepad, r"C:\a b.txt".into())));
        for p in ["notepad++", r"D:\tools\notepad.exe", "calculator", "rusty-notepad.exe", ""] {
            assert_eq!(is(p), None, "{p}");
        }
    }
}
