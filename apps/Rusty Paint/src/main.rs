//! Rusty Paint: a simple paint program with layers and transparency.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
    gui::log_panics(ui::DATA);
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match args.first().map(|a| a.to_string_lossy().into_owned()).as_deref() {
        Some("--screenshot") => std::process::exit(shot::run(&args[1..])),
        Some("--install") => std::process::exit(assoc::install()),
        Some("--uninstall") => std::process::exit(assoc::uninstall()),
        // "%1" of a file type, or a name typed in a folder
        Some(_) => ui::run(Some(std::path::absolute(&args[0]).unwrap_or(PathBuf::from(&args[0])))),
        None => ui::run(None),
    }
}
