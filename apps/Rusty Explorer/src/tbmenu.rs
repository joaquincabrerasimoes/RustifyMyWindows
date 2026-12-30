//! The right-click menu of the taskbar. It is made of the same entries as the menu of files (ctxmenu.rs) and changed
//! in the same editor (ctxedit.rs), and is kept apart, in `taskbarmenu.ini`.
use crate::config;
use crate::ctxmenu::{self, b, Builtin, Ctx, Entry, Kind, MenuDef, ON_TASKBAR as TB};
use crate::popmenu::{self, Icon, PItem, Sub};
use crate::sys::*;
use crate::util::*;
use crate::{shell, startmenu, taskbar};

/// A command that is on or off has no icon ('\0'), so that its check mark has a place.
const SWITCH: char = '\0';
pub const BUILTINS: &[Builtin] = &[
    b("tb_task_manager", "Task Manager", '\u{E9D9}', TB, "", ""),
    b("tb_files", "File Explorer", '\u{EC50}', TB, "", ""),
    b("tb_run", "Run...", '\u{E7AC}', TB, "", ""),
    b("tb_autohide", "Automatically hide the taskbar", SWITCH, TB, "", ""),
    b("tb_labels", "Show window titles", SWITCH, TB, "", ""),
    b("tb_previews", "Show window previews", SWITCH, TB, "", ""),
    b("tb_position", "Taskbar position", SWITCH, TB, "", ""),
    b("tb_alignment", "Taskbar alignment", SWITCH, TB, "", ""),
    b("tb_all_displays", "Show on all displays", SWITCH, TB, "", ""),
    b("tb_seconds", "Show seconds on the clock", SWITCH, TB, "", ""),
    b("tb_quiet", "Do not disturb", SWITCH, TB, "", ""),
    b("tb_snap", "Snap windows", SWITCH, TB, "", ""),
    b("tb_snap_assist", "Snap assist", SWITCH, TB, "", ""),
    b("tb_settings", "Rusty Explorer settings", '\u{E713}', TB, "", ""),
    b("tb_desktop", "Show the desktop", '\u{E8FC}', TB, "", ""),
    b("tb_restart", "Restart Rusty Explorer", '\u{E72C}', TB, "", ""),
    b("tb_exit", "Exit Rusty Explorer (switch back to Explorer)", '\u{E7E8}', TB, "", ""),
    b("tb_customize", "Customize this menu...", '\u{E70F}', TB, "", ""),
    // not in the menu until somebody adds them
    b("tb_control_panel", "Control Panel", '\u{E9F5}', TB, "", ""),
    b("tb_windows_settings", "Settings", '\u{E713}', TB, "", ""),
    b("tb_terminal", "Terminal", '\u{E756}', TB, "", ""),
    b("tb_terminal_admin", "Terminal (Admin)", '\u{E756}', TB, "", ""),
    b("tb_lock", "Lock", '\u{E72E}', TB, "", ""),
    b("tb_sleep", "Sleep", '\u{E708}', TB, "", ""),
    b("tb_shut_down", "Shut down", '\u{E7E8}', TB, "", ""),
    b("tb_restart_pc", "Restart", '\u{E777}', TB, "", ""),
];

pub fn default_def() -> MenuDef {
    let ids = [
        "tb_task_manager", "tb_files", "tb_run", "-", "tb_autohide", "tb_labels", "tb_previews", "tb_position", "tb_alignment", "tb_all_displays", "tb_seconds", "tb_quiet", "tb_snap", "tb_snap_assist", "-", "tb_settings", "tb_desktop", "tb_customize", "-", "tb_restart", "tb_exit",
    ];
    MenuDef { entries: ids.iter().map(|id| if *id == "-" { Entry::new(Kind::Sep) } else { Entry::builtin(id) }).collect(), classic: false, hidden: vec![] }
}
pub fn path() -> String {
    join_path(&config::config_dir(), "taskbarmenu.ini")
}
pub fn load() -> MenuDef {
    // (without entries `parse` answers with the menu of files)
    std::fs::read_to_string(path()).ok().filter(|s| s.contains("[item]")).map_or_else(default_def, |s| ctxmenu::parse(&s))
}
pub fn save(d: &MenuDef) -> bool {
    ctxmenu::save_to(d, &path())
}

#[derive(Clone)]
enum Act {
    Builtin(&'static str),
    Position(u8),
    Align(u8),
    Custom(Entry),
}
fn add(acts: &mut Vec<Act>, a: Act) -> u32 {
    acts.push(a);
    acts.len() as u32
}
fn build(entries: &[Entry], cfg: &config::Config, px: i32, acts: &mut Vec<Act>) -> Vec<PItem> {
    let mut out = vec![];
    for e in entries.iter().filter(|e| e.show) {
        let item = |id| PItem::new(id, &e.display_label(), ctxmenu::entry_icon(e, px));
        match &e.kind {
            Kind::Sep => out.push(PItem::sep()),
            Kind::Folder => {
                let mut kids = build(&e.children, cfg, px, acts);
                popmenu::tidy(&mut kids);
                if !kids.is_empty() {
                    out.push(item(0).sub(Sub::Items(kids)));
                }
            }
            Kind::Custom if !e.cmd.trim().is_empty() => out.push(item(add(acts, Act::Custom(e.clone())))),
            Kind::Builtin(id) => {
                let Some(spec) = BUILTINS.iter().find(|b| b.id == id) else { continue };
                let mut choice = |names: &[&'static str], now: u8, act: fn(u8) -> Act| {
                    let kids = names.iter().enumerate().map(|(k, n)| PItem::new(add(acts, act(k as u8)), n, Icon::None).checked(now as usize == k)).collect();
                    Sub::Items(kids)
                };
                let it = match spec.id {
                    "tb_position" => item(0).sub(choice(&[tr!("Bottom"), tr!("Top"), tr!("Left"), tr!("Right")], cfg.tb_edge, Act::Position)),
                    "tb_alignment" => item(0).sub(choice(&[if cfg.tb_vertical() { tr!("Top") } else { tr!("Left") }, tr!("Center")], cfg.tb_align, Act::Align)),
                    id => item(add(acts, Act::Builtin(id))).checked(match id {
                        "tb_autohide" => cfg.tb_autohide,
                        "tb_labels" => cfg.tb_labels,
                        "tb_previews" => cfg.tb_previews,
                        "tb_all_displays" => cfg.tb_all_monitors,
                        "tb_seconds" => cfg.clock_seconds,
                        "tb_quiet" => crate::quiet::on(),
                        "tb_snap" => cfg.snap_enabled,
                        "tb_snap_assist" => cfg.snap_assist,
                        _ => false,
                    }),
                };
                out.push(it);
            }
            _ => {}
        }
    }
    out
}
fn items(def: &MenuDef, px: i32) -> (Vec<PItem>, Vec<Act>) {
    let mut acts = vec![];
    let cfg = config::snapshot();
    let mut v = build(&def.entries, &cfg, px, &mut acts);
    popmenu::tidy(&mut v);
    if v.is_empty() {
        // everything was taken out: at least the way back
        v = build(&[Entry::builtin("tb_customize")], &cfg, px, &mut acts);
    }
    (v, acts)
}
/// For the editor.
pub fn preview_items(def: &MenuDef, px: i32) -> Vec<PItem> {
    items(def, px).0
}

pub struct Chosen(Act);
/// Show it at a point of the screen. What was chosen is for `run`, once the taskbar knows that the menu is closed.
pub fn show(owner: HWND, x: i32, y: i32, px: i32) -> Option<Chosen> {
    let (v, acts) = items(&load(), px);
    let id = popmenu::track(owner, x, y, v, &mut |_| vec![], false)?;
    acts.get((id as usize).checked_sub(1)?).cloned().map(Chosen)
}
pub fn run(owner: HWND, c: Chosen) {
    let id = match c.0 {
        Act::Position(k) => return config::update(|c| c.tb_edge = k),
        Act::Align(k) => return config::update(|c| c.tb_align = k),
        Act::Custom(e) => {
            // there is no file: %path% and %dir% are the user's folder
            let home = expand_env("%USERPROFILE%");
            if let Err(t) = ctxmenu::run_custom(owner, &e, &Ctx::background(&home, false)) {
                crate::dialogs::error(owner, &t);
            }
            return;
        }
        Act::Builtin(id) => id,
    };
    match id {
        "tb_task_manager" => taskbar::launch("taskmgr.exe"),
        "tb_files" => crate::fm::open_window(crate::fm::start_loc(), None),
        "tb_run" => startmenu::run_dialog(),
        "tb_autohide" => config::update(|c| c.tb_autohide = !c.tb_autohide),
        "tb_labels" => config::update(|c| c.tb_labels = !c.tb_labels),
        "tb_previews" => config::update(|c| c.tb_previews = !c.tb_previews),
        "tb_all_displays" => config::update(|c| c.tb_all_monitors = !c.tb_all_monitors),
        "tb_seconds" => config::update(|c| c.clock_seconds = !c.clock_seconds),
        "tb_quiet" => crate::quiet::toggle(),
        "tb_snap" => config::update(|c| c.snap_enabled = !c.snap_enabled),
        "tb_snap_assist" => config::update(|c| c.snap_assist = !c.snap_assist),
        "tb_settings" => crate::cpanel::open_own(""),
        "tb_desktop" => taskbar::toggle_show_desktop(),
        "tb_restart" => shell::restart(),
        "tb_exit" => shell::exit_to_explorer(),
        "tb_customize" => crate::ctxedit::open_taskbar_editor(owner),
        "tb_control_panel" => crate::cpanel::open(None),
        "tb_windows_settings" => taskbar::launch("ms-settings:"),
        "tb_terminal" => shell::open_terminal(false),
        "tb_terminal_admin" => shell::open_terminal(true),
        "tb_lock" => shell::power(shell::Power::Lock),
        "tb_sleep" => shell::power(shell::Power::Sleep),
        "tb_shut_down" => shell::power(shell::Power::Shutdown),
        "tb_restart_pc" => shell::power(shell::Power::Restart),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_and_read_again() {
        let mut d = default_def();
        let mut sub = Entry::new(Kind::Folder);
        sub.label = "Mine".into();
        sub.children.push(Entry::builtin("tb_lock"));
        d.entries.push(sub);
        assert_eq!(ctxmenu::parse(&ctxmenu::serialize(&d)).entries, d.entries);
    }
}
