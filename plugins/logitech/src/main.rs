//! Logitech mice (and what else speaks HID++) and cameras for Rusty Explorer: battery, pointer speeds, reports, lights,
//! buttons and profiles, and the picture of a camera, read from the device and changed on it, without G HUB.
//!
//! The way of asking comes from PeriControl, which was checked with a G903. `hidpp.rs` has the messages, `profile.rs` what
//! a mouse keeps in its memory, `mouse.rs` the panel, `camera.rs` the cameras. The rest is `plugins/sdk/gear.rs`.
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
mod camera;
mod hidpp;
mod mouse;
mod profile;

fn main() {
    i18n::init("logitech", lang_files!("lang"));
    // `--sample [camera]`: a content to look at with `rusty-explorer.exe --panel-shot`
    if std::env::args().any(|a| a == "--sample") {
        let c = if std::env::args().any(|a| a == "camera") { mouse::sample_camera() } else { mouse::sample() };
        println!("{}", c.json().to_string());
        return;
    }
    rpc::run_exe(gear::Frame::new(gear::Brand { name: "Logitech", exe: "logitech.exe", make: |host| Box::new(mouse::Logitech::new(host)) }));
}
