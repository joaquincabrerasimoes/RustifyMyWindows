//! The online installer: gets the newest installer window from GitHub and opens it.
//!
//! ```text
//! rustify-my-windows-online.exe           opens the newest installer
//! rustify-my-windows-online.exe <args>    runs it with these (`--install all`...) and ends with its code
//! ```
//!
//! What it opens is the installer without the apps inside (`updater/`), which downloads what is chosen. That one is of
//! the newest release, so it knows every app and plugin there is; this program knows none of them, and an old copy of it
//! still installs what is new. `get.rs` has what it needs from a release: keep that working in every one.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
#[path = "../../shared/i18n.rs"]
mod i18n;
mod get;
#[path = "../../shared/gui.rs"]
mod gui;
#[path = "../../shared/http.rs"]
mod http;
#[path = "../../shared/json.rs"]
#[allow(dead_code)]
mod json;
mod ui;
#[path = "../../installer/src/version.rs"]
#[allow(dead_code)]
mod version;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn AttachConsole(pid: u32) -> i32;
}

fn main() {
    i18n::init("rustify-my-windows-online", lang_files!("lang"));
    gui::log_panics("RustifyMyWindows");
    http::set_agent(&format!("RustifyMyWindowsOnline/{}", env!("CARGO_PKG_VERSION")));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return ui::run();
    }
    // (the console of who started it; the installer takes it from this program)
    unsafe { AttachConsole(u32::MAX) };
    let code = match get::newest().and_then(|exe| std::process::Command::new(exe).args(&args).status().map_err(|e| e.to_string())) {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("{e}");
            1
        }
    };
    std::process::exit(code);
}
