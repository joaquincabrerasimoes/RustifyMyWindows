//! Rusty Explorer: a from-scratch replacement for explorer.exe (taskbar, tray,
//! start menu, notifications, desktop and file manager) with zero external crates.
#![windows_subsystem = "windows"]
#![allow(clippy::missing_safety_doc, clippy::too_many_arguments, clippy::new_without_default)]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[macro_use]
mod logging;
mod app;
mod appicons;
mod apphost;
mod archive;
mod audio;
mod autoplay;
mod capture;
mod clipfiles;
mod clocks;
mod coloremoji;
mod colorpick;
mod comeback;
mod config;
mod cloudfiles;
mod calwin;
mod cpanel;
mod ctxedit;
mod ctxmenu;
mod defaults;
mod deskgrid;
mod deskreg;
mod desktop;
mod calendar;
mod cliphist;
mod dialogs;
mod dictate;
mod diskimage;
mod eject;
mod emoji;
#[path = "../../../shared/displays.rs"]
mod displays;
mod dlgtake;
mod droptarget;
mod evwin;
/// What the file dialog DLL and the picker say to each other (shared with filedialog/).
#[path = "../filedialog/src/proto.rs"]
mod fdproto;
/// HTTP and JSON shared with the installer and the plugins (repository root shared/).
#[path = "../../../shared/http.rs"]
mod http;
#[path = "../../../shared/links.rs"]
mod links;
#[path = "../../../shared/json.rs"]
mod json;
mod jumplist;
mod fileops;
mod filedialog;
mod flyouts;
mod floating;
mod fm;
mod ftp;
mod gfx;
mod guideshot;
#[path = "../../../shared/gpu.rs"]
mod gpu;
mod guard;
mod icons;
mod gauge;
mod hotkeys;
mod inputlang;
mod live;
mod livewall;
mod mediakeys;
mod notify;
mod officekeys;
mod ontop;
mod openwith;
mod osd;
mod palette;
mod panelview;
mod pics;
mod plugins;
mod canvas;
mod plugpanel;
mod popmenu;
mod progmenu;
mod prevhost;
mod preview;
mod quick;
mod quiet;
mod reader;
mod recent;
mod recur;
mod recycle;
mod richtext;
mod search;
mod settings;
mod shell;
mod shortcuts;
mod showfolder;
mod sidebar;
mod slide;
mod snap;
mod standin;
mod startmenu;
mod switcher;
mod sysinfo;
mod sys;
mod toastcard;
mod tooltip;
mod transfer;
mod taskband;
mod taskbar;
mod tbmenu;
mod transferui;
mod applink;
mod thumbs;
mod titlebar;
mod tray;
mod typo;
mod traydrag;
mod undo;
mod util;
mod watch;
mod winimport;
mod wpn;
mod vfs;
#[cfg(test)]
mod tests;

use std::sync::atomic::Ordering;
use sys::*;
use util::*;

struct Ipc;
impl Wnd for Ipc {
    fn handle(&mut self, _hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_COPYDATA => {
                let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
                // (any program can send one)
                if cds.lpData.is_null() || cds.cbData > 4 << 20 {
                    return Some(0);
                }
                let n = cds.cbData as usize / 2;
                let data = unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, n) };
                let s = from_wz(data);
                match cds.dwData {
                    notify::COPYDATA_ARGS => {
                        let args: Vec<String> = s.split('\u{1f}').map(|x| x.to_string()).collect();
                        info!("arguments from another process: {args:?}");
                        handle_args(&args);
                        Some(1)
                    }
                    notify::COPYDATA_EXIT_SHELL if app::is_shell() => {
                        shell::quit_for_replace();
                        Some(1)
                    }
                    notify::COPYDATA_LIVE if app::is_shell() => Some(live::from_program(wp as HWND, &s) as LRESULT),
                    notify::COPYDATA_NOTIFY => {
                        let n = notify::from_payload(&s);
                        let h = app::shell_hwnd();
                        if h != 0 {
                            post_box(h, notify::WM_APP_NOTIFY, 0, n);
                        }
                        Some(1)
                    }
                    notify::COPYDATA_EJECT_RELEASE => {
                        if s.len() == 3 && s.as_bytes().get(1) == Some(&b':') && s.ends_with('\\') {
                            return Some(fm::release_drive(&s) as LRESULT);
                        }
                        Some(1)
                    }
                    notify::COPYDATA_EJECT_BUSY => Some(transfer::active() as LRESULT),
                    _ => Some(0),
                }
            }
            app::WM_APP_ASK => {
                match wp {
                    1 if app::is_shell() => shell::restart(),
                    _ => {}
                }
                Some(0)
            }
            app::WM_APP_CONFIG_RELOAD => {
                debug!("settings changed by another Rusty Explorer process: reloading");
                let theme = config::get().theme;
                config::reload();
                showfolder::sync();
                if config::get().theme != theme {
                    settings::apply_theme();
                }
                // plugins turned on/off or set up in another process
                std::thread::spawn(plugins::sync);
                Some(0)
            }
            WM_TIMER => {
                // File manager only process: exit once nothing is left open.
                if !app::is_shell() && app::FM_WINDOWS.load(Ordering::SeqCst) == 0 && !transfer::active() && !transferui::visible() {
                    unsafe { PostQuitMessage(0) };
                }
                Some(0)
            }
            _ => None,
        }
    }
}

/// Parse explorer-like arguments and open windows. Returns true when something was opened.
fn handle_args(args: &[String]) -> bool {
    let mut opened = false;
    let mut select: Option<String> = None;
    let mut path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].trim();
        let al = a.to_ascii_lowercase();
        if al == "--calendar" {
            calwin::open();
            return true;
        }
        if al == "--open-with" {
            if let Some(f) = args.get(i + 1) {
                openwith::open(f);
            }
            return true;
        }
        if al == "--open-type" {
            if let Some(e) = args.get(i + 1) {
                openwith::open_type(e);
            }
            return true;
        }
        if al == "--control-panel" {
            // --control-panel [page]: Rusty Explorer's Control Panel.
            let page = args.get(i + 1).filter(|p| !p.starts_with("--")).map(|p| p.as_str());
            if !page.is_some_and(|p| cpanel::open_setting_page(p) || cpanel::open_uri(p)) {
                cpanel::open(page);
            }
            return true;
        }
        if al.starts_with("ms-settings:") && cpanel::open_uri(a) {
            return true;
        }
        if let Some(r) = cpanel::route_arg(a) {
            // Control Panel views (shell:::{26EE0668-...}, ::{7b81be6a-...}, ...)
            // are Explorer-hosted; open ours instead.
            cpanel::open_route(r);
            return true;
        }
        if let Some(rest) = al.strip_prefix("/select,") {
            let _ = rest;
            select = Some(a[8..].trim_matches('"').to_string());
        } else if al == "/select" && i + 1 < args.len() {
            i += 1;
            select = Some(args[i].trim_matches('"').trim_start_matches(',').to_string());
        } else if al.starts_with("/e,") || al.starts_with("/root,") || al.starts_with("/n,") {
            let v = a.split_once(',').map(|x| x.1).unwrap_or("").trim_matches('"');
            if !v.is_empty() {
                path = Some(v.to_string());
            }
        } else if al == "--settings" {
            cpanel::open_own(if args.get(i + 1).is_some_and(|p| p.eq_ignore_ascii_case("capture")) { "Screen capture" } else { "" });
            return true;
        } else if al == "/e" || al == "/n" || al == "--explorer" || al.is_empty() || al.starts_with("--") {
        } else {
            path = Some(a.trim_matches('"').to_string());
        }
        i += 1;
    }
    if let Some(s) = select {
        if let Some(p) = parent_path(&s) {
            fm::open_window(vfs::Loc::Local(p), Some(file_name(&s).to_string()));
            opened = true;
        }
    } else if let Some(p) = path {
        match vfs::Loc::parse(&p) {
            Some(vfs::Loc::Local(f)) if path_exists(&f) && !is_dir(&f) => {
                fileops::open_file(0, &f);
            }
            Some(l) => {
                fm::open_window(l, None);
                opened = true;
            }
            None => {
                fm::open_window(fm::start_loc(), None);
                opened = true;
            }
        }
    } else {
        fm::open_window(fm::start_loc(), None);
        opened = true;
    }
    opened
}

fn forward_to_running(args: &[String], title: &str) -> bool {
    unsafe {
        let h = FindWindowW(wz(notify::IPC_CLASS).as_ptr(), wz(title).as_ptr());
        if h == 0 {
            return false;
        }
        let payload = wz(&args.join("\u{1f}"));
        let cds = notify::COPYDATA_STRUCT_NEW(notify::COPYDATA_ARGS, &payload);
        let mut r = 0usize;
        AllowSetForegroundWindow(window_pid(h));
        SendMessageTimeoutW(h, WM_COPYDATA, 0, &cds as *const COPYDATASTRUCT as isize, SMTO_ABORTIFHUNG, 3000, &mut r) != 0 && r == 1
    }
}

fn create_ipc(title: &str) -> HWND {
    if config::get().gpu {
        // the graphics driver runs in this process: started again after a crash, do without it
        let crashed = std::env::args().any(|a| a.eq_ignore_ascii_case("--after-crash"));
        if crashed {
            warn!("gpu: windows are drawn without the graphics card, because Rusty Explorer has just crashed");
        }
        gpu::enable(!crashed, |s| info!("gpu: {s}"));
    }
    register_class::<Ipc>(notify::IPC_CLASS, 0, IDC_ARROW);
    let h = create_window(Ipc, notify::IPC_CLASS, title, 0, 0, 0, 0, 0, 0, HWND_MESSAGE);
    unsafe { ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut()) };
    app::IPC_HWND.store(h, Ordering::SeqCst);
    h
}

fn main() {
    i18n::init("rusty-explorer", lang_files!("lang"));
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
        SetProcessDpiAwarenessContext(-4);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a.eq_ignore_ascii_case(f));
    if has("--show-folder-server") { showfolder::repair(); return; }
    if has("--dictate-languages") { return dictate::print_languages(); }
    if let Some(i) = args.iter().position(|a| a == "--guard") {
        logging::init("guard", &args);
        return guard::run(args.get(i + 1).and_then(|p| p.parse().ok()).unwrap_or(0));
    }
    if has("--thumb-host") {
        return thumbs::host::run();
    }
    if has("--preview-host") {
        return prevhost::run();
    }
    if has("--eject-list") {
        for d in eject::list() { println!("{} {}", d.root, d.name); }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--thumb-shot") {
        let a = |n: usize| args.get(i + n).map_or("", |s| s.as_str());
        com_init();
        return thumbs::host::shot(a(1), a(2), a(3).parse().unwrap_or(256), has("old"));
    }
    if has("--settings-host") {
        return cpanel::host::run(has("--one-by-one"));
    }
    if let Some(i) = args.iter().position(|a| a == "--settings-do") {
        util::HELPER.store(true, std::sync::atomic::Ordering::Relaxed);
        com_init();
        std::process::exit(cpanel::settings_do(args.get(i + 1).map_or("", |s| s.as_str()), args.get(i + 2..).unwrap_or(&[])));
    }
    if let Some(i) = args.iter().position(|a| a == "--settings-apply") {
        util::HELPER.store(true, std::sync::atomic::Ordering::Relaxed);
        let a = |n: usize| args.get(i + n).map_or("", |s| s.as_str());
        std::process::exit(cpanel::host::apply(a(1), a(2).parse().unwrap_or(12), a(3)));
    }
    com_init();
    settings::apply_theme_quiet();

    // Each process that does real work gets its own log (see logging.rs). Processes that only
    // hand their arguments to a running one start theirs after the hand-over failed.
    let start_log = |role: &str, watchdog: bool| {
        logging::init(role, &args);
        if watchdog {
            logging::start_watchdog();
        }
    };
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--guide-shot")) {
        guideshot::run(args.get(i + 1).map_or(".", String::as_str));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--pick")) {
        // Another app's Open / Save As dialog (started by the file dialog DLL, see fm/pick.rs).
        start_log("pick", true);
        let file = args.get(i + 1).cloned().unwrap_or_default();
        let proxy = args.get(i + 2).and_then(|s| s.parse::<isize>().ok()).unwrap_or(0);
        std::process::exit(fm::run_picker(&file, proxy));
    }
    if let Some(i) = args.iter().position(|a| a == "--startup-plan") {
        start_log("startup-plan", false);
        shell::write_startup_plan(args.get(i + 1).map(|s| s.as_str()).unwrap_or("startup-plan.txt"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--file-dialogs")) {
        // --file-dialogs on|off: Rusty Explorer as the Open / Save As dialog of every app.
        start_log("file-dialogs", false);
        let on = !args.get(i + 1).is_some_and(|v| v.eq_ignore_ascii_case("off"));
        std::process::exit(if filedialog::set_enabled(on) { 0 } else { 1 });
    }
    if has("--install") {
        start_log("install", false);
        // --silent: used by the Rustify My Windows installer, which reports on its own
        let ok = settings::install_shell(true) & settings::set_folder_handler(true);
        filedialog::set_enabled(true);
        if !has("--silent") {
            message_box(0, tr!("Rusty Explorer will be your shell the next time you sign in, and it now opens folders."), "Rusty Explorer", MB_ICONINFORMATION);
        }
        std::process::exit(if ok { 0 } else { 1 });
    }
    if has("--uninstall") {
        start_log("uninstall", false);
        settings::install_shell(false);
        settings::set_folder_handler(false);
        showfolder::remove_key();
        filedialog::set_enabled(false);
        cpanel::remove_slideshow_task();
        if !has("--silent") {
            message_box(0, tr!("Windows will use explorer.exe again at the next sign-in."), "Rusty Explorer", MB_ICONINFORMATION);
        }
        return;
    }
    if has("--remove-defaults") {
        // the installer's step with administrator rights, when it uninstalls Rusty Explorer
        start_log("uninstall", false);
        defaults::unregister();
        return;
    }
    if has("--restore-explorer") {
        start_log("restore-explorer", false);
        shell::restore_explorer();
        return;
    }
    if has("--customize-menu") {
        start_log("menu-editor", true);
        ctxedit::run_standalone();
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--emoji-shot")) {
        emoji::screenshots(args.get(i + 1).map_or(".", |s| s.as_str()));
        coloremoji::screenshot(&format!("{}\\emoji_texts.png", args.get(i + 1).map_or(".", |s| s.as_str())));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--quick-shot")) {
        // Pictures of the taskbar's panels (development).
        start_log("quick-shot", false);
        com_init();
        quick::screenshots(args.get(i + 1).map_or(".", |s| s.as_str()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--switcher-shot")) {
        switcher::screenshots(args.get(i + 1).map_or(".", |s| s.as_str()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--clip-shot")) {
        cliphist::screenshots(args.get(i + 1).map_or(".", |s| s.as_str()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--settings-shot")) {
        start_log("settings-shot", false);
        com_init();
        if let Ok(theme) = std::env::var("RE_SHOT_THEME") { gfx::refresh_theme(Some(theme.eq_ignore_ascii_case("dark"))); }
        cpanel::screenshots(args.get(i + 1).map_or(".", |s| s.as_str()), args.get(i + 2).map_or("all", |s| s.as_str()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--settings-names")) {
        start_log("settings-names", false);
        com_init();
        cpanel::collect_names(args.get(i + 1).map_or("names.txt", |s| s.as_str()));
        return;
    }
    if has("--mixer-test") {
        // The sound mixer on its own (development); see audio::mixer.
        start_log("mixer-test", true);
        create_ipc("Rusty Explorer MixerTest");
        audio::mixer::run_test();
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--audio-probe")) {
        // Read-only dump of devices and sessions.
        start_log("audio-probe", false);
        let out = args.get(i + 1).cloned().unwrap_or_else(|| format!("{}\\rusty-explorer-audio.txt", temp_dir()));
        audio::mixer::probe(&out);
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--live")) {
        // A live notification for the shell that is running (docs/live-notifications.md).
        std::process::exit(if args.get(i + 1).is_some_and(|a| live::from_command_line(a)) { 0 } else { 1 });
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--live-shot")) {
        start_log("live-shot", false);
        com_init();
        if let Some(dir) = args.get(i + 1) {
            live::screenshots(dir, args.get(i + 2).map(|s| s.as_str()));
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--panel-shot")) {
        // Pictures of what a plugin puts in a panel (development); see panelview.rs.
        start_log("panel-shot", false);
        com_init();
        if let (Some(dir), Some(file)) = (args.get(i + 1), args.get(i + 2)) {
            panelview::screenshots(dir, file);
        }
        return;
    }
    if has("--dialog-test") {
        // Only the Open / Save As takeover (development; the shell runs it, see dlgtake.rs).
        start_log("dialog-test", true);
        create_ipc("Rusty Explorer DialogTest");
        dlgtake::start();
        message_loop();
        return;
    }
    if has("--snip") {
        start_log("snip", true);
        capture::run_blocking();
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--snip-editor")) {
        // Rusty Snipping Tool, each window in its own process.
        start_log("snip-editor", true);
        create_ipc("Rusty Explorer Snips");
        capture::editor::run(args.get(i + 1).filter(|a| !a.is_empty()).cloned());
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--snip-shot")) {
        // Pictures of the snipping editor (development).
        start_log("snip-shot", false);
        capture::editor::screenshots(args.get(i + 1).map_or(".", |s| s.as_str()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a.eq_ignore_ascii_case("--record-test")) {
        start_log("record-test", false);
        let secs = args.get(i + 1).and_then(|s| s.parse::<f64>().ok()).unwrap_or(5.0);
        let out = args.get(i + 2).cloned().unwrap_or_else(|| format!("{}\\rusty-explorer-record-test.mp4", temp_dir()));
        std::process::exit(capture::record_test(secs, &out));
    }
    if has("--settings") {
        // Open in the running Rusty Explorer if there is one, else on our own.
        if !has("--standalone") && forward_to_running(&args, "Rusty Explorer Shell") {
            return;
        }
        start_log("settings", true);
        let ipc = create_ipc(if has("--standalone") { "Rusty Explorer Standalone" } else { "Rusty Explorer Files" });
        handle_args(&args);
        unsafe { SetTimer(ipc, 1, 1500, std::ptr::null()) };
        message_loop();
        return;
    }
    let fm_mode = has("--explorer") || has("--control-panel") || has("--calendar") || args.iter().any(|a| !a.starts_with("--"));
    if fm_mode {
        // Prefer an already running Rusty Explorer (shell or file manager process).
        // --standalone always opens its own process (testing next to a running shell).
        let standalone = has("--standalone");
        if !standalone && (forward_to_running(&args, "Rusty Explorer Shell") || forward_to_running(&args, "Rusty Explorer Files")) {
            return;
        }
        start_log("files", true);
        let ipc = create_ipc(if standalone { "Rusty Explorer Standalone" } else { "Rusty Explorer Files" });
        plugins::init("files");
        winimport::network_once();
        handle_args(&args);
        unsafe { SetTimer(ipc, 1, 1500, std::ptr::null()) };
        message_loop();
        plugins::stop_all();
        plugins::safe::mark_ok();
        return;
    }
    if has("--shell-test") {
        app::TEST_MODE.store(true, Ordering::SeqCst);
        start_log("shell-test", true);
        create_ipc("Rusty Explorer ShellTest");
        plugins::init("shell-test");
        calendar::start_sync();
        shell::run(false, false, false);
        plugins::stop_all();
        return;
    }
    // Shell mode: refuse to take over the session on an option we don't know.
    const SHELL_FLAGS: [&str; 4] = ["--session", "--replace", "--shell-test", "--after-crash"];
    if let Some(bad) = args.iter().find(|a| a.starts_with("--") && !SHELL_FLAGS.iter().any(|f| a.eq_ignore_ascii_case(f))) {
        util::message_box(0, &tf!("Unknown option: {0}", bad), "Rusty Explorer", MB_ICONWARNING);
        return;
    }
    // Shell mode.
    // A shell started by Windows at sign-in (or by our crash recovery, see plugins/safe.rs) while
    // one runs already just ends; started by hand, it opens a file manager window there.
    if (has("--session") || has("--after-crash")) && unsafe { FindWindowW(wz(notify::IPC_CLASS).as_ptr(), wz("Rusty Explorer Shell").as_ptr()) } != 0 {
        return;
    }
    // --replace (the installer after an update, Settings > Restart): the running shell, maybe
    // an older version, makes way instead of opening a window for us
    if has("--replace") {
        shell::stop_running_shell();
    }
    if forward_to_running(&["--explorer".to_string()], "Rusty Explorer Shell") {
        return;
    }
    if !has("--shell-test") {
        if !guard::claim_shell(if has("--replace") { 10_000 } else { 1000 }) {
            return;
        }
        guard::start();
    }
    start_log("shell", true);
    create_ipc("Rusty Explorer Shell");
    if has("--after-crash") {
        warn!("started again after a crash");
    }
    plugins::catalog::cleanup();
    plugins::init("shell");
    calendar::start_sync();
    plugins::start_background();
    std::thread::spawn(|| {
        // once signing in is over
        std::thread::sleep(std::time::Duration::from_secs(30));
        cpanel::warm();
    });
    shell::run(has("--session") || has("--after-crash"), has("--replace"), has("--after-crash"));
    guard::leaving();
    info!("shell exiting");
    plugins::stop_all();
    plugins::safe::mark_ok();
}
