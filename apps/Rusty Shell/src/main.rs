//! `rusty-shell <part> [...]`: tries one part of a shell of our own. Without more it only prints what it finds on this
//! Windows; what changes something has to be asked for (`serve`), and is undone when it ends. Never on a PC in use.
//! See docs/shell. `serve` alone runs all of them together, for Rusty Explorer (serve.rs).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;

mod activation;
mod appmodel;
mod apps;
mod appviews;
mod banner;
mod broker;
mod clip;
mod compat;
#[path = "../../../shared/crash.rs"]
mod crash;
mod dialogs;
mod duties;
mod fastlist;
mod host;
mod input;
mod lifecycle;
mod minor;
mod miracast;
mod modal;
mod notify;
mod prompts;
mod rights;
mod serve;
mod services;
mod session;
mod switching;
mod sysui;
mod textinput;
mod toasts;
mod windows;
mod winman;

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SetProcessDpiAwarenessContext(context: isize) -> i32;
}

/// `RUSTY_SHELL_TRACE=1`: each step of an app's start, without names or contents.
pub fn trace(text: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<(bool, std::time::Instant)> = std::sync::OnceLock::new();
    let (on, since) = ON.get_or_init(|| (std::env::var_os("RUSTY_SHELL_TRACE").is_some(), std::time::Instant::now()));
    if *on { println!("{:7.3} {}", since.elapsed().as_secs_f64(), text()); }
}

/// The builds of Windows whose private tables were compared and are the same where we use them: 25H2 and 26H2 (26300).
pub fn known_build(build: u32) -> bool {
    matches!(build, 26200 | 26300)
}

fn main() {
    i18n::init("rusty-shell", lang_files!("lang"));
    if let Some(folder) = std::env::var_os("LOCALAPPDATA") {
        crash::install(std::path::PathBuf::from(folder).join("RustyShell"), "Rusty Shell", env!("CARGO_PKG_VERSION"));
    }
    // Per monitor, version 2: otherwise Windows tells scaled sizes of the displays, and we would pass them on.
    unsafe { SetProcessDpiAwarenessContext(-4) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or_default();
    let r = match args.first().map(String::as_str) {
        Some("activation") => activation::run(rest),
        Some("apps") => apps::run(rest),
        Some("appviews") => appviews::run(rest),
        Some("broker") => broker::run(rest),
        Some("clip") => clip::run(rest),
        Some("compat") => compat::run(rest),
        Some("dialogs") => dialogs::run(rest),
        Some("duties") => duties::run(rest),
        Some("fastlist") => fastlist::run(rest),
        Some("host") => host::run(rest),
        Some("input") => input::run(rest),
        Some("lifecycle") => lifecycle::run(rest),
        Some("minor") => minor::run(rest),
        Some("miracast") => miracast::run(rest),
        Some("modal") => modal::run(rest),
        Some("notify") => notify::run(rest),
        Some("prompts") => prompts::run(rest),
        Some("rights") => rights::run(rest),
        Some("serve") => serve::run(rest),
        Some("session") => session::run(rest),
        Some("sysui") => sysui::run(rest),
        Some("toasts") => toasts::run(rest),
        Some("windows") => windows::run(rest),
        Some("winman") => winman::run(rest),
        _ => Err("rusty-shell activation|apps|appviews|broker|clip|compat|dialogs|duties|fastlist|host|input|lifecycle|minor|miracast|modal|notify|prompts|rights|serve|session|sysui|toasts|windows|winman [...]".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
