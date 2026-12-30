//! Rusty Notepad: the classic Notepad, small and fast.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
mod assoc;
mod find;
mod form;
#[path = "../../../shared/gui.rs"]
mod gui;
mod history;
mod print;
mod text;
mod ui;
mod win;

fn main() {
    i18n::init("rusty-notepad", lang_files!("lang"));
    gui::log_panics(ui::DATA);
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match args.first().map(|a| a.to_string_lossy().into_owned()).as_deref() {
        Some("--install") => std::process::exit(assoc::install()),
        Some("--uninstall") => std::process::exit(assoc::uninstall()),
        Some("--screenshot") => std::process::exit(ui::screenshot(&args[1..])),
        _ => ui::run(args),
    }
}
