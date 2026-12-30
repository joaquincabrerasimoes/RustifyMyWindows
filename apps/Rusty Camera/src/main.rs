//! Rusty Camera: photos and videos from any webcam.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
mod camera;
#[path = "../../../shared/gui.rs"]
mod gui;
#[path = "../../../shared/live.rs"]
mod live;
mod mf;
mod ui;

fn main() {
    i18n::init("rusty-camera", lang_files!("lang"));
    gui::log_panics("RustyCamera");
    // a camera serves one window at a time
    if gui::activate_running(ui::CLASS) {
        return;
    }
    gui::use_gpu("RustyCamera");
    ui::run();
}
