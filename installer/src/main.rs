//! Rustify My Windows: installs, updates and removes the Rustify My Windows apps, with a System
//! Restore point before each change.
//!
//! ```text
//! rustify-my-windows.exe                      choose apps in a window
//! rustify-my-windows.exe --uninstall-ui       the same window, with every app unticked
//! rustify-my-windows.exe --list               apps, versions and what is installed
//! rustify-my-windows.exe --install <ids|all>  install or update (asks for administrator rights)
//! rustify-my-windows.exe --reinstall <ids|all>  from scratch, also in the same version; all = the
//!                                             installed ones (settings stay)
//! rustify-my-windows.exe --uninstall <ids|all>
//!     --plugins <ids|all|none>                which plugins the installed apps have (a new
//!                                             install without it gets them all)
//!     --no-restore-point                      skip the restore point
//!     --cloud-files                           repair Windows' cloud files driver when it's missing
//!                                             or disabled (online-only files need it); also alone
//! rustify-my-windows.exe --check-updates      list newer releases on GitHub
//! rustify-my-windows.exe --update             download and install them
//! rustify-my-windows.exe --watch              from sign-in: looks for updates and tells (watch.rs)
//! rustify-my-windows.exe --status <file>      versions of everything as JSON; --refresh reads GitHub first
//! rustify-my-windows.exe --do <plan>          a change without a window (ops::run_args), progress in log=
//! rustify-my-windows.exe --release-files <folder>   the files of a GitHub release (index.rs)
//! ```

#[macro_use]
#[path = "../../shared/i18n.rs"]
mod i18n;
mod catalog;
mod cldflt;
mod ffi;
#[path = "../../shared/http.rs"]
mod http;
#[path = "../../shared/json.rs"]
mod json;
mod index;
mod ops;
mod note;
mod restore;
mod service;
mod shortcut;
mod state;
mod ui;
mod update;
mod version;
mod watch;
mod wmi;

use ffi::*;

fn main() {
    i18n::init("rustify-my-windows", lang_files!("../installer/lang"));
    http::set_agent(&format!("RustifyMyWindows/{}", env!("CARGO_PKG_VERSION")));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    let value = |f: &str| args.iter().position(|a| a.eq_ignore_ascii_case(f)).and_then(|i| args.get(i + 1)).cloned();

    match args.first().map(String::as_str) {
        Some("--apply") => std::process::exit(logged(&args[1..], |a, log| ops::Plan::from_args(a).and_then(|plan| ops::apply_elevated(&plan, log)))),
        Some("--service") => return service::run(),
        Some("--do") => std::process::exit(logged(&args[1..], |a, log| {
            if let Some(v) = a.iter().find_map(|x| x.strip_prefix("auto=")) {
                return service::set(v == "1", log);
            }
            // what is installed comes from the newest release, whose installer knows it
            let gets = a.iter().any(|x| x.split_once('=').is_some_and(|(k, v)| matches!(k, "update" | "install" | "plugins+") && !v.is_empty()));
            if gets { update::run_newest(a, log) } else { ops::run_args(a, log) }
        })),
        _ => {}
    }
    // (--update-notify: the sign-in command of versions before 0.9)
    if has("--watch") || has("--update-notify") {
        unsafe { SetProcessDpiAwarenessContext(-4) };
        return watch::run();
    }
    if let Some(file) = value("--status") {
        let error = if has("--refresh") { update::check().err().unwrap_or_default() } else { String::new() };
        let ok = std::fs::write(&file, update::status(&error).to_string()).is_ok();
        std::process::exit(!ok as i32);
    }
    if let Some(dir) = value("--release-files") {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        if let Err(e) = index::write(&dir) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(v) = value("--auto-update") {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        if let Err(e) = service::set(v.eq_ignore_ascii_case("on"), &mut |l| println!("{l}")) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if has("--check-updates") || has("--update") {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        std::process::exit(cli_update(has("--update"), has("--no-restore-point")));
    }
    if has("--list") || has("--install") || has("--reinstall") || has("--uninstall") || has("--cloud-files") || has("--help") || has("-h") || has("/?") {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        std::process::exit(cli(&args, has("--list"), value("--install"), value("--reinstall"), value("--uninstall"), value("--plugins"), has("--no-restore-point"), has("--cloud-files")));
    }
    unsafe { SetProcessDpiAwarenessContext(-4) };
    if let Some(v) = state::newer_installer_installed() {
        let ask = tf!("A newer Rustify My Windows is already installed: {0} (this one is {1}).\n\nOpen the installed one instead?", v, env!("CARGO_PKG_VERSION"));
        if message_box(0, &ask, tr!("Rustify My Windows"), MB_YESNO | MB_ICONQUESTION) == IDYES && ops::open_installed_installer() {
            return;
        }
    }
    ui::run(has("--uninstall-ui"));
}

/// A run without a window, for another process of ours. Progress goes to the `log=` file; a failure
/// ends with an `ERROR: ` line.
fn logged(args: &[String], f: impl FnOnce(&[String], &mut dyn FnMut(&str)) -> Result<(), String>) -> i32 {
    let (file, args): (Vec<String>, Vec<String>) = args.iter().cloned().partition(|a| a.starts_with("log="));
    let file = file.first().and_then(|a| a.strip_prefix("log=")).map(str::to_string);
    let mut write = |line: &str| {
        if let Some(f) = &file {
            use std::io::Write;
            if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
                let _ = h.write_all(format!("{}\n", line).as_bytes());
            }
        }
    };
    match f(&args, &mut write) {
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
  rustify-my-windows.exe --reinstall <ids|all>  from scratch, also in the same version
                                              (all = the installed ones; settings stay)
  rustify-my-windows.exe --uninstall <ids|all>
      --plugins <ids|all|none>                which plugins the installed apps have
                                              (a new install without it gets them all)
      --no-restore-point                      skip the System Restore point
      --cloud-files                           repair Windows' cloud files driver when it's missing
                                              or disabled (online-only files need it); also alone
  rustify-my-windows.exe --check-updates      list newer releases on GitHub
  rustify-my-windows.exe --update             download and install them
  rustify-my-windows.exe --auto-update <on|off>  install new versions by themselves (off by default)
";

fn describe_updates(u: &[update::Update]) -> String {
    u.iter().map(|u| format!("  {}  {} -> {}", u.name, u.from, u.to)).collect::<Vec<_>>().join("\n")
}

fn cli_update(install: bool, no_rp: bool) -> i32 {
    let updates = match update::check() {
        Ok(_) => update::pending(),
        Err(e) => {
            eprintln!("Could not check GitHub for updates: {}", e);
            return 1;
        }
    };
    if updates.is_empty() {
        println!("Everything installed is up to date.");
        return 0;
    }
    println!("Updates on GitHub:\n{}", describe_updates(&updates));
    if !install {
        return 0;
    }
    match update::run_newest(&["update=all".into(), format!("rp={}", !no_rp as u8)], &mut |l| println!("{}", l)) {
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

#[allow(clippy::too_many_arguments)]
fn cli(args: &[String], list: bool, install: Option<String>, reinstall: Option<String>, uninstall: Option<String>, plugins: Option<String>, no_rp: bool, cloud_files: bool) -> i32 {
    if list {
        for app in catalog::APPS {
            let st = match ops::status(app) {
                ops::Status::NotInstalled => tr!("not installed"),
                ops::Status::Installed => "installed",
                ops::Status::UpdateAvailable => tr!("installed, update available"),
                ops::Status::Newer => tr!("installed, newer than this build"),
            };
            let bundled = if catalog::has_payload(app) { "" } else { tr!(" (not in this build)") };
            println!("{:<20} {:<8} {}{}", app.id, catalog::version(app), st, bundled);
            for p in catalog::plugins(app) {
                let st = match ops::plugin_status(app, p.id) {
                    ops::Status::NotInstalled => tr!("not installed"),
                    ops::Status::Installed => "installed",
                    ops::Status::UpdateAvailable => tr!("installed, update available"),
                ops::Status::Newer => tr!("installed, newer than this build"),
                };
                println!("  plugin {:<18} {:<8} {}", p.id, p.version, st);
            }
        }
        if let Some(v) = state::installed_installer() {
            println!("\nInstaller: {} installed, this one is {}", v, env!("CARGO_PKG_VERSION"));
        }
        println!("\nWindows cloud files driver (online-only files): {}", cldflt::status().text());
        if let Some(rp) = state::State::load().first_restore_point() {
            println!("\nFirst restore point: {} ({}) {}", rp.seq, state::format_time(rp.time), rp.desc);
        }
        return 0;
    }
    if install.is_none() && reinstall.is_none() && uninstall.is_none() && plugins.is_none() && !cloud_files {
        print!("{}", HELP);
        return if args.iter().any(|a| a == "--help" || a == "-h" || a == "/?") { 0 } else { 2 };
    }
    let parse = |v: Option<String>| v.map(|s| ops::parse_ids(&s)).transpose();
    let mut plan = match (parse(install), parse(uninstall)) {
        (Ok(i), Ok(u)) => ops::Plan { install: i.unwrap_or_default(), remove: u.unwrap_or_default(), restore_point: !no_rp, ..Default::default() },
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{}", e);
            return 2;
        }
    };
    match reinstall.as_deref().map(ops::parse_ids) {
        Some(Ok(mut ids)) => {
            if reinstall.as_deref().is_some_and(|r| r.trim().eq_ignore_ascii_case("all")) {
                let have = ops::installed_ids();
                ids.retain(|i| have.contains(i));
            }
            plan.install.retain(|i| !ids.contains(i));
            plan.install.extend(&ids);
            plan.reinstall = ids;
        }
        Some(Err(e)) => {
            eprintln!("{}", e);
            return 2;
        }
        None => {}
    }
    match plugins.as_deref().map(ops::parse_plugin_ids) {
        // exactly these plugins, for the apps installed or being installed
        Some(Ok(want)) => {
            for app in catalog::APPS.iter().filter(|a| plan.install.contains(&a.id) || (ops::status(a) != ops::Status::NotInstalled && !plan.remove.contains(&a.id))) {
                for &p in app.plugins {
                    if want.contains(&p) {
                        plan.plugins_add.push(p);
                    } else if ops::plugin_status(app, p) != ops::Status::NotInstalled {
                        plan.plugins_remove.push(p);
                    }
                }
            }
        }
        Some(Err(e)) => {
            eprintln!("{}", e);
            return 2;
        }
        // a new install gets every plugin; an update keeps the ones it has
        None => {
            for app in catalog::APPS.iter().filter(|a| plan.install.contains(&a.id) && ops::status(a) == ops::Status::NotInstalled) {
                plan.plugins_add.extend(app.plugins.iter().copied());
            }
        }
    }
    let driver = cldflt::status();
    plan.cldflt = cloud_files && driver != cldflt::Status::Running;
    if !cloud_files && plan.plugins_add.contains(&cldflt::PLUGIN) && driver != cldflt::Status::Running {
        println!("Windows' cloud files driver is {}: OneDrive Sync will download every file. --cloud-files tries to repair it.", driver.text());
    }
    plan.installer = state::replaces_installed_installer();
    if plan.is_empty() {
        println!("Nothing to change.");
        return 0;
    }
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
