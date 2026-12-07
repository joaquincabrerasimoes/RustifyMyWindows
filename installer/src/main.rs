//! Rustify My Windows: installs, updates and removes the Rustify My Windows apps, with a System
//! Restore point before each change.
//!
//! ```text
//! rustify-my-windows.exe                      choose apps in a window
//! rustify-my-windows.exe --uninstall-ui       the same window, with every app unticked
//! rustify-my-windows.exe --list               apps, versions and what is installed
//! rustify-my-windows.exe --install <ids|all>  install or update (asks for administrator rights)
//! rustify-my-windows.exe --uninstall <ids|all>
//!     --no-restore-point                      skip the restore point
//! ```

mod catalog;
mod ffi;
mod ops;
mod restore;
mod shortcut;
mod state;
mod ui;

use ffi::*;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    let value = |f: &str| args.iter().position(|a| a.eq_ignore_ascii_case(f)).and_then(|i| args.get(i + 1)).cloned();

    if args.first().map(|a| a == "--apply").unwrap_or(false) {
        std::process::exit(elevated_apply(&args[1..]));
    }
    if has("--list") || has("--install") || has("--uninstall") || has("--help") || has("-h") || has("/?") {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        std::process::exit(cli(&args, has("--list"), value("--install"), value("--uninstall"), has("--no-restore-point")));
    }
    unsafe { SetProcessDpiAwarenessContext(-4) };
    ui::run(has("--uninstall-ui"));
}

/// The elevated phase, started by `ops::apply`. Progress goes to the `log=` file; a failure ends
/// with an `ERROR: ` line.
fn elevated_apply(args: &[String]) -> i32 {
    let file = args.iter().find_map(|a| a.strip_prefix("log=")).map(str::to_string);
    let mut write = |line: &str| {
        if let Some(f) = &file {
            use std::io::Write;
            if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
                let _ = writeln!(h, "{}", line);
            }
        }
    };
    let result = ops::Plan::from_args(args).and_then(|plan| ops::apply_elevated(&plan, &mut write));
    match result {
        Ok(()) => 0,
        Err(e) => {
            write(&format!("ERROR: {}", e.replace('\n', " | ")));
            1
        }
    }
}

const HELP: &str = "Rustify My Windows installer

  rustify-my-windows.exe                      choose apps in a window
  rustify-my-windows.exe --list               apps, versions and what is installed
  rustify-my-windows.exe --install <ids|all>  install or update
  rustify-my-windows.exe --uninstall <ids|all>
      --no-restore-point                      skip the System Restore point
";

fn cli(args: &[String], list: bool, install: Option<String>, uninstall: Option<String>, no_rp: bool) -> i32 {
    if list {
        for app in catalog::APPS {
            let st = match ops::status(app) {
                ops::Status::NotInstalled => "not installed",
                ops::Status::Installed => "installed",
                ops::Status::UpdateAvailable => "installed, update available",
            };
            let bundled = if catalog::has_payload(app) { "" } else { " (not in this build)" };
            println!("{:<20} {:<8} {}{}", app.id, catalog::version(app), st, bundled);
        }
        if let Some(rp) = state::State::load().first_restore_point() {
            println!("\nFirst restore point: {} ({}) {}", rp.seq, state::format_time(rp.time), rp.desc);
        }
        return 0;
    }
    if install.is_none() && uninstall.is_none() {
        print!("{}", HELP);
        return if args.iter().any(|a| a == "--help" || a == "-h" || a == "/?") { 0 } else { 2 };
    }
    let parse = |v: Option<String>| v.map(|s| ops::parse_ids(&s)).transpose();
    let plan = match (parse(install), parse(uninstall)) {
        (Ok(i), Ok(u)) => ops::Plan { install: i.unwrap_or_default(), remove: u.unwrap_or_default(), restore_point: !no_rp, rollback: None },
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{}", e);
            return 2;
        }
    };
    if let Some(app) = plan.install.iter().filter_map(|i| catalog::find(i)).find(|a| !catalog::has_payload(a)) {
        eprintln!("{} is not included in this installer build.", app.name);
        return 2;
    }
    match ops::apply(&plan, &mut |l| println!("{}", l)) {
        Ok(()) => {
            println!("Done.");
            0
        }
        Err(e) => {
            eprintln!("{}", e);
            1
        }
    }
}
