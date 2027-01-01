//! SteelSeries headsets for Rusty Explorer: the Arctis Nova Pro Wireless, with both batteries, the equalizer, microphone,
//! mix and base station, read from the base station and changed on it, without SteelSeries GG.
//!
//! The way of asking comes from PeriControl, which was checked with one. `nova.rs` has it all; the rest is
//! `plugins/sdk/gear.rs`.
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
mod nova;

fn main() {
    i18n::init("steelseries", lang_files!("lang"));
    // `--sample`: a content to look at with `rusty-explorer.exe --panel-shot`
    if std::env::args().any(|a| a == "--sample") {
        println!("{}", nova::sample().json().to_string());
        return;
    }
    rpc::run_exe(gear::Frame::new(gear::Brand { name: "SteelSeries", exe: "steelseries.exe", make: |host| Box::new(nova::Nova::new(host.data_dir())) }));
}
