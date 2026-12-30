//! Rusty Calculator: standard, scientific, programmer and unit converter.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
mod calc;
mod convert;
#[path = "../../../shared/gui.rs"]
mod gui;
mod ui;

fn main() {
    i18n::init("rusty-calculator", lang_files!("lang"));
    gui::log_panics("RustyCalculator");
    gui::use_gpu("RustyCalculator");
    ui::run();
}
