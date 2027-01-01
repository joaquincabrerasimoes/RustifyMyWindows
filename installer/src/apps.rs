// The apps the installer knows about. This file is the single list: build.rs `include!`s it to
// find and embed each app's release build, and the installer `include!`s it for everything else.
//
// Adding a program to Rustify My Windows:
//   1. put its Cargo project under apps/<name>
//   2. add an entry below
//   3. if the app changes Windows settings, give it --install / --uninstall style flags that
//      work without UI, and list them in the *_install / *_uninstall fields.

/// One installable program.
#[allow(dead_code)]
pub struct AppDef {
    /// Stable id: the state file key, the CLI name and the release tag prefix
    /// (`<id>-v<version>`). Installed copies know it, so it never changes.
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
    /// Shown as a warning on the app's card, and confirmed before it is first installed (an
    /// unstable app). Empty for none.
    pub warning: &'static str,
    /// Arguments run (and waited for) on the installed exe with administrator rights after it
    /// was copied, and before its files are deleted when it is removed.
    pub admin_install: &'static [&'static str],
    pub admin_uninstall: &'static [&'static str],
    /// The same, run as the signed-in user without elevation (per-user settings, HKCU).
    pub user_install: &'static [&'static str],
    pub user_uninstall: &'static [&'static str],
    /// Start menu shortcuts: (name, arguments).
    pub shortcuts: &'static [(&'static str, &'static str)],
    /// Plugins installed with the app, into `<install folder>\plugins\<id>\`: folder names under
    /// plugins/ in the repository (each with a plugin.ini and its built entry file).
    /// Each can be ticked on its own in the installer.
    pub plugins: &'static [&'static str],
    /// Arguments that start the freshly installed app in place of a running copy (the user is
    /// asked first, after it was installed or updated). Empty: nothing to start.
    pub relaunch: &'static [&'static str],
    /// The question asked before running `relaunch`.
    pub relaunch_ask: &'static str,
}

pub const APPS: &[AppDef] = &[
    AppDef {
        id: "rusty-explorer",
        name: "Rusty Explorer",
        exe: "rusty-explorer.exe",
        source: "apps/Rusty Explorer",
        summary: "Replaces explorer.exe: taskbar, Start, tray, notifications, desktop, file manager, snapping, screenshots and Control Panel.",
        changes: "Becomes your sign-in shell and opens folders. Takes effect at your next sign-in; explorer.exe is not modified.",
        warning: "Beta, and it replaces the whole desktop. Expect bugs and crashes (it restarts by itself after one). If it gets in your way, untick it here (or run C:\\Windows\\explorer.exe from Ctrl+Shift+Esc > Run new task) and sign out. Logs to send with a report are in %LOCALAPPDATA%\\RustyExplorer\\logs.",
        admin_install: &[],
        admin_uninstall: &[],
        user_install: &["--install", "--silent"],
        user_uninstall: &["--uninstall", "--silent"],
        shortcuts: &[("Rusty Explorer", "--explorer"), ("Rusty Snipping Tool", "--snip-editor")],
        plugins: &["onedrive", "onedrive-sync", "google-drive", "google-calendar", "microsoft-calendar", "voicemeeter", "phone-link", "battery-monitor", "widgets", "spotify", "logitech", "aula", "steelseries", "focusrite"],
        relaunch: &["--replace"],
        relaunch_ask: "Switch to Rusty Explorer now? The current taskbar and desktop (Windows Explorer or an older Rusty Explorer) close and Rusty Explorer starts in their place. Your open windows stay open.\n\nOtherwise it starts at your next sign-in.",
    },
    AppDef {
        id: "rusty-taskmanager",
        name: "Rusty Task Manager",
        exe: "rusty-taskmanager.exe",
        source: "apps/Rusty Task Manager",
        summary: "Replaces Task Manager and Resource Monitor: processes, performance, GPU, virtualization, startup, services.",
        changes: "Ctrl+Shift+Esc and every Task Manager shortcut open it. Taskmgr.exe itself is not modified.",
        warning: "",
        admin_install: &["--install"],
        admin_uninstall: &["--uninstall"],
        user_install: &[],
        user_uninstall: &[],
        shortcuts: &[("Rusty Task Manager", "")],
        plugins: &[],
        relaunch: &[],
        relaunch_ask: "",
    },
    AppDef {
        id: "rusty-calculator",
        name: "Rusty Calculator",
        exe: "rusty-calculator.exe",
        source: "apps/Rusty Calculator",
        summary: "Replaces Calculator: standard, scientific, programmer and unit converter.",
        changes: "Adds a Start menu shortcut. Windows' Calculator stays installed.",
        warning: "",
        admin_install: &[],
        admin_uninstall: &[],
        user_install: &[],
        user_uninstall: &[],
        shortcuts: &[("Rusty Calculator", "")],
        plugins: &[],
        relaunch: &[],
        relaunch_ask: "",
    },
    AppDef {
        id: "rusty-camera",
        name: "Rusty Camera",
        exe: "rusty-camera.exe",
        source: "apps/Rusty Camera",
        summary: "Replaces Camera: photos and videos with sound from any webcam.",
        changes: "Adds a Start menu shortcut. Windows' Camera app stays installed.",
        warning: "",
        admin_install: &[],
        admin_uninstall: &[],
        user_install: &[],
        user_uninstall: &[],
        shortcuts: &[("Rusty Camera", "")],
        plugins: &[],
        relaunch: &[],
        relaunch_ask: "",
    },
    AppDef {
        id: "rusty-photos",
        name: "Rusty Photos",
        exe: "rusty-photos.exe",
        source: "apps/Rusty Photos",
        summary: "Replaces Photos: picture viewer, gallery and editor.",
        changes: "Adds a Start menu shortcut and a choice for opening pictures in Settings > Default apps. You pick the default; Windows' Photos stays installed.",
        warning: "",
        admin_install: &["--install"],
        admin_uninstall: &["--uninstall"],
        user_install: &[],
        user_uninstall: &[],
        shortcuts: &[("Rusty Photos", "")],
        plugins: &[],
        relaunch: &[],
        relaunch_ask: "",
    },
    AppDef {
        id: "rusty-paint",
        name: "Rusty Paint",
        exe: "rusty-paint.exe",
        source: "apps/Rusty Paint",
        summary: "Replaces Paint: drawing and simple editing with layers and transparency, for any picture Windows can read.",
        changes: "Adds a Start menu shortcut and offers itself in Open with and Default apps. Windows' Paint stays installed, and your default apps stay as they are.",
        warning: "",
        admin_install: &["--install"],
        admin_uninstall: &["--uninstall"],
        user_install: &[],
        user_uninstall: &[],
        shortcuts: &[("Rusty Paint", "")],
        plugins: &[],
        relaunch: &[],
        relaunch_ask: "",
    },
    AppDef {
        id: "rusty-notepad",
        name: "Rusty Notepad",
        exe: "rusty-notepad.exe",
        source: "apps/Rusty Notepad",
        summary: "Replaces Notepad: the classic one, small and fast, with tabs for those who want them.",
        changes: "Adds a Start menu shortcut and offers itself in Open with and Default apps. Windows' Notepad stays installed, and your default apps stay as they are.",
        warning: "",
        admin_install: &["--install"],
        admin_uninstall: &["--uninstall"],
        user_install: &[],
        user_uninstall: &[],
        shortcuts: &[("Rusty Notepad", "")],
        plugins: &[],
        relaunch: &[],
        relaunch_ask: "",
    },
];
