//! Windows integration (login shell, default folder handler) and the theme. The settings
//! themselves are in the Control Panel (`cpanel/own.rs`).
use crate::config;
use crate::sys::*;
use crate::util::*;

const WINLOGON: &str = "Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon";

/// Per-user shell override: Windows starts Rusty Explorer instead of explorer.exe at sign-in.
pub fn install_shell(enable: bool) -> bool {
    if enable {
        forget_later(false);
        reg_set_string(HKEY_CURRENT_USER, WINLOGON, "Shell", &format!("\"{}\" --session", exe_path()))
    } else {
        reg_delete_value(HKEY_CURRENT_USER, WINLOGON, "Shell");
        true
    }
}
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
/// Delete all that is kept for Rusty Explorer at the next sign-in: until then it runs, and writes it again. Installed
/// once more before that, it stays.
pub fn forget_later(on: bool) -> bool {
    const NAME: &str = "RustyExplorerForget";
    if on {
        reg_set_string(HKEY_CURRENT_USER, RUN_ONCE, NAME, r#"cmd.exe /d /c rd /s /q "%APPDATA%\RustyExplorer" "%LOCALAPPDATA%\RustyExplorer""#)
    } else {
        reg_delete_value(HKEY_CURRENT_USER, RUN_ONCE, NAME);
        true
    }
}
pub fn is_installed_shell() -> bool {
    reg_get_string(HKEY_CURRENT_USER, WINLOGON, "Shell").is_some_and(|s| is_own_exe(&s))
}

/// A command line that starts this app, under its current name or the one it had before
/// (BetterShell), so an old registration is still recognised and removed.
pub fn is_own_exe(cmd: &str) -> bool {
    let c = cmd.to_ascii_lowercase();
    c.contains("rusty-explorer") || c.contains("bettershell")
}

/// Verb key under Directory\shell and Drive\shell.
const FOLDER_VERB: &str = "RustyExplorer";
const LEGACY_FOLDER_VERB: &str = "BetterShell";

/// Make Rusty Explorer the default handler for opening folders and drives.
pub fn set_folder_handler(enable: bool) -> bool {
    let cmd = format!("\"{}\" \"%1\"", exe_path());
    let mut ok = true;
    for cls in ["Directory", "Drive"] {
        let base = format!("Software\\Classes\\{cls}\\shell");
        reg_delete_tree(HKEY_CURRENT_USER, &format!("{base}\\{LEGACY_FOLDER_VERB}"));
        if enable {
            ok &= reg_set_string(HKEY_CURRENT_USER, &base, "", FOLDER_VERB);
            ok &= reg_set_string(HKEY_CURRENT_USER, &format!("{base}\\{FOLDER_VERB}"), "", "Open in Rusty Explorer");
            ok &= reg_set_string(HKEY_CURRENT_USER, &format!("{base}\\{FOLDER_VERB}\\command"), "", &cmd);
        } else {
            reg_delete_tree(HKEY_CURRENT_USER, &format!("{base}\\{FOLDER_VERB}"));
            if reg_get_string(HKEY_CURRENT_USER, &base, "").is_some_and(|s| s == FOLDER_VERB || s == LEGACY_FOLDER_VERB) {
                reg_delete_value(HKEY_CURRENT_USER, &base, "");
            }
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    ok
}
pub fn is_folder_handler() -> bool {
    reg_get_string(HKEY_CURRENT_USER, "Software\\Classes\\Directory\\shell", "").is_some_and(|s| s == FOLDER_VERB || s == LEGACY_FOLDER_VERB)
}

/// Re-evaluate the theme from config + system and tell every window.
pub fn apply_theme() {
    let t = config::get().theme;
    let force = match t {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    };
    crate::gfx::refresh_theme(force);
    crate::app::broadcast(crate::app::WM_APP_THEME, 0, 0);
}

/// Initialise the theme from config without notifying windows (startup).
pub fn apply_theme_quiet() {
    let force = match config::get().theme {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    };
    crate::gfx::refresh_theme(force);
}

/// Windows' colours changed (WM_SETTINGCHANGE). In the shell the taskbar listens; the file
/// manager and the Control Panel in a process of their own ask through their windows.
pub fn windows_colors_changed() {
    if !crate::app::IS_SHELL.load(std::sync::atomic::Ordering::Relaxed) {
        let before = (crate::gfx::is_dark(), crate::gfx::theme().accent);
        apply_theme_quiet();
        if (crate::gfx::is_dark(), crate::gfx::theme().accent) != before {
            crate::app::broadcast(crate::app::WM_APP_THEME, 0, 0);
        }
    }
}

/// Persist a change and apply it everywhere right away.
pub fn change(f: impl FnOnce(&mut config::Config)) {
    let before = config::get().theme;
    let show_folder = config::snapshot().show_folder;
    config::update(f);
    if config::snapshot().show_folder != show_folder { crate::showfolder::sync(); }
    if config::get().theme != before {
        apply_theme();
    }
}
