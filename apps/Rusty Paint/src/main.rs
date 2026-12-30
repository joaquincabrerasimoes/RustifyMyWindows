//! Rusty Paint: a simple paint program with layers and transparency.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
mod assoc;
mod dialog;
mod doc;
mod draw;
mod files;
#[path = "../../../shared/gui.rs"]
mod gui;
mod icons;
mod ops;
mod ora;
mod pix;
mod shape;
mod shot;
#[cfg(test)]
mod tests;
mod text;
mod ui;
mod view;
mod wic;
mod win;
mod zip;

use std::path::PathBuf;

fn main() {
    i18n::init("rusty-paint", lang_files!("lang"));
    gui::log_panics(ui::DATA);
    let run = |file| {
        gui::use_gpu(ui::DATA);
        ui::run(file)
    };
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match args.first().map(|a| a.to_string_lossy().into_owned()).as_deref() {
        Some("--screenshot") => std::process::exit(shot::run(&args[1..])),
        Some("--install") => std::process::exit(assoc::install()),
        Some("--uninstall") => std::process::exit(assoc::uninstall()),
        // "%1" of a file type, or a name typed in a folder
        Some(_) => run(Some(std::path::absolute(&args[0]).unwrap_or(PathBuf::from(&args[0])))),
        None => run(None),
    }
}
