//! Focusrite's audio interfaces for Rusty Explorer: the inputs of a Scarlett Solo, 2i2 or 4i4 of the 4th generation, read
//! from the interface and changed on it, without Focusrite Control.
//!
//! The interface is asked through Focusrite's own driver. How comes from FocusMute (Apache 2.0) and from the driver of the
//! same interfaces in Linux; nothing of their code is here. `driver.rs` has the messages, `schema.rs` where each setting is
//! (the interface tells), `scarlett.rs` the panel. The rest is `plugins/sdk/gear.rs`.
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/panel.rs"]
mod panel;
#[path = "../../sdk/gear.rs"]
mod gear;
mod driver;
mod scarlett;
mod schema;

fn main() {
    i18n::init("focusrite", lang_files!("lang"));
    // `--sample`: a content to look at with `rusty-explorer.exe --panel-shot`
    if std::env::args().any(|a| a == "--sample") {
        println!("{}", scarlett::sample().json().to_string());
        return;
    }
    rpc::run_exe(gear::Frame::new(gear::Brand { name: "Focusrite", exe: "focusrite.exe", make: |_| Box::new(scarlett::Scarlett::default()) }));
}
