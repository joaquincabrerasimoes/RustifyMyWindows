//! Logitech mice (and what else speaks HID++) for Rusty Explorer: battery, pointer speeds, reports, lights, buttons and
//! profiles, read from the device and changed on it, without G HUB.
//!
//! The way of asking comes from PeriControl, which was checked with a G903. `hidpp.rs` has the messages, `profile.rs` what
//! a mouse keeps in its memory, `mouse.rs` the panel. The rest is `plugins/sdk/gear.rs`.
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
#[path = "../../sdk/hid.rs"]
mod hid;
#[path = "../../sdk/gear.rs"]
mod gear;
mod hidpp;
mod mouse;
mod profile;

fn main() {
    i18n::init("logitech", lang_files!("lang"));
    // `--sample`: a content to look at with `rusty-explorer.exe --panel-shot`
    if std::env::args().any(|a| a == "--sample") {
        println!("{}", mouse::sample().json().to_string());
        return;
    }
    rpc::run_exe(gear::Frame::new(gear::Brand { name: "Logitech", exe: "logitech.exe", make: |host| Box::new(mouse::Logitech::new(host)) }));
}
