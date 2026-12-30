//! Rusty Photos: a viewer, gallery and editor for pictures.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
mod com;
mod edit;
mod exif;
mod files;
#[path = "../../../shared/gui.rs"]
mod gui;
mod install;
mod library;
mod pic;
mod shell;
mod shot;
#[cfg(test)]
mod tests;
mod ui;
mod video;
mod wic;
mod work;

fn main() {
    i18n::init("rusty-photos", lang_files!("lang"));
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match args.first().map(String::as_str) {
        Some("--install") => std::process::exit(install::run(false)),
        Some("--uninstall") => std::process::exit(install::run(true)),
        Some("--screenshot") => std::process::exit(shot::run(&args[1..])),
        _ => {}
    }
    gui::log_panics(library::APP);
    gui::use_gpu(library::APP);
    ui::run(args.into_iter().find(|a| !a.starts_with("--")).map(Into::into));
}
