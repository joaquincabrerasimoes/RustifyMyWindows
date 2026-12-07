// The apps the installer knows about. This file is the single list: build.rs `include!`s it to
// find and embed each app's release build, and the installer `include!`s it for everything else.
//
// Adding a program to Rustify My Windows:
//   1. add its repository as a submodule under apps/<id> (README.md has the commands)
//   2. add an entry below
//   3. if the app changes Windows settings, give it --install / --uninstall style flags that
//      work without UI, and list them in the *_install / *_uninstall fields.

/// One installable program.
#[allow(dead_code)]
pub struct AppDef {
    /// Stable id: the submodule folder name, the state file key, and the CLI name.
    pub id: &'static str,
    pub name: &'static str,
    /// File name of the executable in the app's `target/release` and in its install folder.
    pub exe: &'static str,
    /// Folder of the app's sources, relative to the repository root.
    pub source: &'static str,
    /// One line for the list.
    pub summary: &'static str,
    /// What installing it changes in Windows, shown under the summary.
    pub changes: &'static str,
    /// Arguments run (and waited for) on the installed exe with administrator rights after it
    /// was copied, and before its files are deleted when it is removed.
    pub admin_install: &'static [&'static str],
    pub admin_uninstall: &'static [&'static str],
    /// The same, run as the signed-in user without elevation (per-user settings, HKCU).
    pub user_install: &'static [&'static str],
    pub user_uninstall: &'static [&'static str],
    /// Start menu shortcuts: (name, arguments).
    pub shortcuts: &'static [(&'static str, &'static str)],
}

pub const APPS: &[AppDef] = &[
    AppDef {
        id: "rusty-explorer",
        name: "Rusty Explorer",
        exe: "rusty-explorer.exe",
        source: "apps/rusty-explorer",
        summary: "Replaces explorer.exe: taskbar, Start, tray, notifications, desktop, file manager, snapping, screenshots and Control Panel.",
        changes: "Becomes your sign-in shell and opens folders. Takes effect at your next sign-in; explorer.exe is not modified.",
        admin_install: &[],
        admin_uninstall: &[],
        user_install: &["--install", "--silent"],
        user_uninstall: &["--uninstall", "--silent"],
        shortcuts: &[("Rusty Explorer", "--explorer")],
    },
    AppDef {
        id: "rusty-taskmanager",
        name: "Rusty Task Manager",
        exe: "rusty-taskmanager.exe",
        source: "apps/rusty-taskmanager",
        summary: "Replaces Task Manager and Resource Monitor: processes, performance, GPU, virtualization, startup, services.",
        changes: "Ctrl+Shift+Esc and every Task Manager shortcut open it. Taskmgr.exe itself is not modified.",
        admin_install: &["--install"],
        admin_uninstall: &["--uninstall"],
        user_install: &[],
        user_uninstall: &[],
        shortcuts: &[("Rusty Task Manager", "")],
    },
];
