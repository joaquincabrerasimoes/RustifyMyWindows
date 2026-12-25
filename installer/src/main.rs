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
//! rustify-my-windows.exe --update-notify      at sign-in: ask before installing updates, else silent
//! ```

mod catalog;
mod cldflt;
mod ffi;
#[path = "../../shared/http.rs"]
mod http;
#[path = "../../shared/json.rs"]
mod json;
mod ops;
mod restore;
mod shortcut;
mod state;
mod ui;
mod update;
mod wmi;

use ffi::*;

fn main() {
    http::set_agent(&format!("RustifyMyWindows/{}", env!("CARGO_PKG_VERSION")));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    let value = |f: &str| args.iter().position(|a| a.eq_ignore_ascii_case(f)).and_then(|i| args.get(i + 1)).cloned();

    if args.first().map(|a| a == "--apply").unwrap_or(false) {
        std::process::exit(elevated_apply(&args[1..]));
    }
    if has("--update-notify") {
        unsafe { SetProcessDpiAwarenessContext(-4) };
        std::process::exit(update_notify(has("--no-restore-point")));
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
        let ask = format!("A newer Rustify My Windows is already installed: {} (this one is {}).\n\nOpen the installed one instead?", v, env!("CARGO_PKG_VERSION"));
        if message_box(0, &ask, "Rustify My Windows", MB_YESNO | MB_ICONQUESTION) == IDYES && ops::open_installed_installer() {
            return;
        }
    }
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
";

fn describe_updates(u: &[update::Update]) -> String {
    u.iter().map(|u| format!("  {}  {} -> {}", u.name, u.from, u.to)).collect::<Vec<_>>().join("\n")
}

fn cli_update(install: bool, no_rp: bool) -> i32 {
    let updates = match update::check() {
        Ok(u) => u,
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
    match update::install(&updates, !no_rp, &mut |l| println!("{}", l)) {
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

/// Run at sign-in (Run key written by the installer): quiet unless GitHub has something newer,
/// then asks first.
fn update_notify(no_rp: bool) -> i32 {
    // give the network a moment after sign-in
    std::thread::sleep(std::time::Duration::from_secs(20));
    let Ok(updates) = update::check() else { return 0 };
    if updates.is_empty() {
        return 0;
    }
    let ask = format!(
        "Updates are available for Rustify My Windows:\n\n{}\n\nInstall them now? Windows asks for administrator permission, and a System Restore point is made first.",
        describe_updates(&updates)
    );
    if message_box(0, &ask, "Rustify My Windows", MB_YESNO | MB_ICONINFORMATION) != IDYES {
        return 0;
    }
    match update::install(&updates, !no_rp, &mut |_| {}) {
        Ok(()) => {
            let mut asked = false;
            for app in catalog::APPS.iter().filter(|a| !a.relaunch.is_empty() && updates.iter().any(|u| u.id == a.id)) {
                asked = true;
                if message_box(0, &format!("Updated.\n\n{}", app.relaunch_ask), "Rustify My Windows", MB_YESNO | MB_ICONQUESTION) == IDYES {
                    if let Err(e) = ops::relaunch(app) {
                        message_box(0, &e, "Rustify My Windows", MB_OK | MB_ICONINFORMATION);
                    }
                }
            }
            if !asked {
                message_box(0, "Updated.", "Rustify My Windows", MB_OK | MB_ICONINFORMATION);
            }
            0
        }
        Err(e) => {
            message_box(0, &format!("The update failed:\n\n{}", e), "Rustify My Windows", MB_OK | MB_ICONWARNING);
            1
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn cli(args: &[String], list: bool, install: Option<String>, reinstall: Option<String>, uninstall: Option<String>, plugins: Option<String>, no_rp: bool, cloud_files: bool) -> i32 {
    if list {
        for app in catalog::APPS {
            let st = match ops::status(app) {
                ops::Status::NotInstalled => "not installed",
                ops::Status::Installed => "installed",
                ops::Status::UpdateAvailable => "installed, update available",
                ops::Status::Newer => "installed, newer than this build",
            };
            let bundled = if catalog::has_payload(app) { "" } else { " (not in this build)" };
            println!("{:<20} {:<8} {}{}", app.id, catalog::version(app), st, bundled);
            for p in catalog::plugins(app) {
                let st = match ops::plugin_status(app, p.id) {
                    ops::Status::NotInstalled => "not installed",
                    ops::Status::Installed => "installed",
                    ops::Status::UpdateAvailable => "installed, update available",
                ops::Status::Newer => "installed, newer than this build",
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
