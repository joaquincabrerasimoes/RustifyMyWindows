//! AULA keyboards for Rusty Explorer: effects, brightness, speed and the color of each key, read from the keyboard and
//! changed on it, without AULA's program.
//!
//! The way of asking comes from PeriControl, which was checked with an F99 Pro on its cable. `board.rs` has the messages,
//! `layout.rs` where the keys are, `keyboard.rs` the panel. The rest is `plugins/sdk/gear.rs`.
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
mod board;
mod keyboard;
mod layout;

fn main() {
    i18n::init("aula", lang_files!("lang"));
    // `--sample effect|keys|map`: a content to look at with `rusty-explorer.exe --panel-shot`
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--sample") {
        println!("{}", keyboard::sample(args.get(i + 1).map_or("effect", |a| a.as_str())).json().to_string());
        return;
    }
    rpc::run_exe(gear::Frame::new(gear::Brand { name: "AULA", exe: "aula.exe", make: |host| Box::new(keyboard::Aula::new(host)) }));
}
