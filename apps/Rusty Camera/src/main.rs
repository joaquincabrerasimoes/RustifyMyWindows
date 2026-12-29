//! Rusty Camera: photos and videos from any webcam.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod camera;
#[path = "../../../shared/gui.rs"]
mod gui;
mod mf;
mod ui;

fn main() {
    gui::log_panics("RustyCamera");
    // a camera serves one window at a time
    if gui::activate_running(ui::CLASS) {
        return;
    }
    gui::use_gpu("RustyCamera");
    ui::run();
}
