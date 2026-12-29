//! Rusty Calculator: standard, scientific, programmer and unit converter.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod calc;
mod convert;
#[path = "../../../shared/gui.rs"]
mod gui;
mod ui;

fn main() {
    gui::log_panics("RustyCalculator");
    gui::use_gpu("RustyCalculator");
    ui::run();
}
