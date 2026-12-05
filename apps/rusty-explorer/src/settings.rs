//! Settings dialog and Windows integration (login shell, default folder handler).
use crate::config;
use crate::dialogs::{self, Field};
use crate::sys::*;
use crate::util::*;

const WINLOGON: &str = "Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon";

/// Per-user shell override: Windows starts BetterShell instead of explorer.exe at sign-in.
pub fn install_shell(enable: bool) -> bool {
    if enable {
        reg_set_string(HKEY_CURRENT_USER, WINLOGON, "Shell", &format!("\"{}\" --session", exe_path()))
    } else {
        reg_delete_value(HKEY_CURRENT_USER, WINLOGON, "Shell");
        true
    }
}
pub fn is_installed_shell() -> bool {
    reg_get_string(HKEY_CURRENT_USER, WINLOGON, "Shell").is_some_and(|s| s.to_ascii_lowercase().contains("bettershell"))
}

/// Make BetterShell the default handler for opening folders and drives.
pub fn set_folder_handler(enable: bool) -> bool {
    let cmd = format!("\"{}\" \"%1\"", exe_path());
    let mut ok = true;
    for cls in ["Directory", "Drive"] {
        let base = format!("Software\\Classes\\{cls}\\shell");
        if enable {
            ok &= reg_set_string(HKEY_CURRENT_USER, &base, "", "BetterShell");
            ok &= reg_set_string(HKEY_CURRENT_USER, &format!("{base}\\BetterShell"), "", "Open in BetterShell");
            ok &= reg_set_string(HKEY_CURRENT_USER, &format!("{base}\\BetterShell\\command"), "", &cmd);
        } else {
            reg_delete_tree(HKEY_CURRENT_USER, &format!("{base}\\BetterShell"));
            reg_delete_value(HKEY_CURRENT_USER, &base, "");
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    ok
}
pub fn is_folder_handler() -> bool {
    reg_get_string(HKEY_CURRENT_USER, "Software\\Classes\\Directory\\shell", "").is_some_and(|s| s == "BetterShell")
}

pub fn show(owner: HWND) {
    let c = config::snapshot();
    let heights = [36, 44, 52];
    let hsel = heights.iter().position(|&h| h >= c.tb_height).unwrap_or(1);
    let fields = vec![
        Field::choice("Theme", vec!["Follow Windows".into(), "Dark".into(), "Light".into()], c.theme as usize),
        Field::check("Show hidden files and folders", c.show_hidden),
        Field::check("Show file name extensions", c.show_ext),
        Field::check("Ask before permanently deleting files", c.confirm_delete),
        Field::choice("Parallel transfer threads", (1..=16).map(|n| n.to_string()).collect(), (c.transfer_threads.clamp(1, 16) - 1) as usize),
        Field::check("Automatically hide the taskbar", c.tb_autohide),
        Field::choice("Taskbar position", vec!["Bottom".into(), "Top".into(), "Left".into(), "Right".into()], c.tb_edge as usize),
        Field::check("Show window titles on taskbar buttons", c.tb_labels),
        Field::check("Show the taskbar on all displays", c.tb_all_monitors),
        Field::check("Show seconds on the taskbar clock", c.clock_seconds),
        Field::choice("Taskbar size", vec!["Small".into(), "Medium".into(), "Large".into()], hsel),
        Field::check("Show desktop icons", c.desktop_icons),
        Field::check("Open folders with BetterShell (default file manager)", is_folder_handler()),
        Field::check("Use BetterShell as my Windows shell when I sign in", is_installed_shell()),
    ];
    let Some(v) = dialogs::form(owner, "BetterShell settings", "", fields, "Save") else { return };
    let fh = v[12].bool();
    let sh = v[13].bool();
    config::update(|c| {
        c.theme = v[0].index() as u8;
        c.show_hidden = v[1].bool();
        c.show_ext = v[2].bool();
        c.confirm_delete = v[3].bool();
        c.transfer_threads = v[4].index() as u32 + 1;
        c.tb_autohide = v[5].bool();
        c.tb_edge = v[6].index().min(3) as u8;
        c.tb_labels = v[7].bool();
        c.tb_all_monitors = v[8].bool();
        c.clock_seconds = v[9].bool();
        c.tb_height = heights[v[10].index().min(2)];
        c.desktop_icons = v[11].bool();
    });
    if fh != is_folder_handler() {
        set_folder_handler(fh);
    }
    if sh != is_installed_shell() {
        install_shell(sh);
    }
    apply_theme();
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
