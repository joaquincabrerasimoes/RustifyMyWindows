//! Rusty Task Manager — a fast, dependency-free Windows Task Manager + Resource Monitor replacement.
//!
//! Command line (mostly for testing):
//!   --screenshot <file.png>   render the window off-screen after a few samples and exit
//!   --page <n>                start page (0 Processes, 1 Performance, 2 GPU .. 9 Settings)
//!   --gpu <n>                 selected adapter on the GPU page
//!   --preset <n>              apply a look preset (0 Win11, 1 Win10, 2 Win7, 3 Hybrid, 4 ResMon)
//!   --theme <name>            dark | light | classic | midnight | contrast
//!   --size <w>x<h>            window client size
//!   --perf <n>                selected item on the Performance page
//!   --rmtab <n>               Resource Monitor tab
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(dead_code)]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/crash.rs"]
mod crash;
mod ffi;
#[path = "../../../shared/gpu.rs"]
mod gpu;
mod sampler;
mod settings;
mod sys;
mod ui;
mod util;

use ffi::*;
use settings::*;
use std::ptr::null_mut;
use ui::app::*;
use ui::gfx::RectExt;
use ui::table::{hit_table, TableHit};
use util::*;

static mut APP: *mut App = null_mut();
const CLASS: &str = "RustyTaskManagerWindow";

fn main() {
    i18n::init("rusty-taskmanager", lang_files!("lang"));
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let screenshot = arg("--screenshot");
    // elevated helper for Settings > Default task manager
    if args.iter().any(|a| a == "--install" || a == "--uninstall") {
        std::process::exit(sys::install::run_cli(args.iter().any(|a| a == "--uninstall")));
    }
    // panics and native crashes go to %APPDATA%\RustyTaskManager\crash.log, and how far it got to last-run.log
    let data = std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    crash::install(data.join("RustyTaskManager"), "Rusty Task Manager", env!("CARGO_PKG_VERSION"));

    unsafe {
        SetProcessDpiAwarenessContext(-4);
        // single instance, like Task Manager
        if screenshot.is_none() {
            // "Restart as administrator" starts this one while the old one is still closing
            if let Some(pid) = arg("--after").and_then(|p| p.parse().ok()) {
                let old = OpenProcess(0x0010_0000 /*SYNCHRONIZE*/, 0, pid);
                if old != 0 {
                    WaitForSingleObject(old, 5000);
                    CloseHandle(old);
                }
            }
            if let Some(existing) = other_window() {
                if IsIconic(existing) != 0 {
                    ShowWindow(existing, SW_RESTORE);
                }
                SetForegroundWindow(existing);
                return;
            }
            crash::begin();
        }
    }
    // SeDebugPrivilege lets an elevated instance inspect protected processes.
    enable_privilege("SeDebugPrivilege");

    crash::step("reading the settings");
    let mut s = Settings::load();
    if screenshot.is_some() {
        s = Settings::default();
        if let Some(p) = arg("--preset").and_then(|v| v.parse().ok()) {
            s.apply_preset(p);
        } else {
            s.theme = ThemeKind::Dark;
        }
        if let Some(t) = arg("--theme") {
            s.theme = match t.as_str() {
                "light" => ThemeKind::Light,
                "classic" => ThemeKind::Classic,
                "midnight" => ThemeKind::Midnight,
                "contrast" => ThemeKind::HighContrast,
                _ => ThemeKind::Dark,
            };
        }
        if let Some(g) = arg("--grouping") {
            s.grouping = match g.as_str() {
                "tree" => Grouping::Tree,
                "flat" => Grouping::Flat,
                _ => Grouping::ByType,
            };
        }
    }
    if let Some(p) = arg("--page").and_then(|v| v.parse().ok()) {
        s.start_page = p;
    }
    // Launched in place of Task Manager, Windows appends "C:\Windows\system32\taskmgr.exe" and
    // Task Manager's own switches; "/startup" (Settings > Apps > Startup) opens the startup page.
    if args.iter().skip(1).any(|a| a.eq_ignore_ascii_case("/startup")) {
        s.start_page = P_STARTUP;
    }

    if s.gpu && screenshot.is_none() {
        crash::step("turning on drawing with the graphics card");
        gpu::enable(true, settings::gpu_log);
    }
    let ctl = sampler::Ctl::new(if screenshot.is_some() { 500 } else { s.interval_ms });
    ctl.want_gpu.store(s.collect_gpu, std::sync::atomic::Ordering::Relaxed);
    ctl.want_etw.store(s.etw, std::sync::atomic::Ordering::Relaxed);
    let mut app = Box::new(App::new(s.clone(), ctl.clone()));
    if let Some(p) = arg("--perf").and_then(|v| v.parse().ok()) {
        app.perf_sel = p;
    }
    if let Some(p) = arg("--rmtab").and_then(|v| v.parse().ok()) {
        app.rm_tab = p;
    }
    if let Some(p) = arg("--gpu").and_then(|v| v.parse().ok()) {
        app.gpu_sel = p;
    }
    if args.iter().any(|a| a == "--hide-current") {
        app.hide_after = 2;
    }
    // testing aid: --sort <column id> sorts the start page's table by that column
    if let Some(id) = arg("--sort").and_then(|v| v.parse::<u16>().ok()) {
        let t = app.focus_table;
        if let Some(c) = app.tables.get(t).and_then(|tb| tb.col_index(id)) {
            app.tables[t].set_sort(c);
        }
    }
    if let Some(path) = &screenshot {
        app.screenshot = Some((path.clone(), arg("--wait").and_then(|v| v.parse().ok()).unwrap_or(4)));
    }

    unsafe {
        crash::step("making the window");
        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wz(CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: wndproc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: ui::app::app_icon(GetSystemMetrics(SM_CXICON)),
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: ui::app::app_icon(GetSystemMetrics(SM_CXSMICON)),
        };
        RegisterClassExW(&wc);
        APP = Box::into_raw(app);
        let title = wz(tr!("Task Manager - Rusty Task Manager"));
        let (mut x, mut y, mut w, mut h) = (CW_USEDEFAULT, CW_USEDEFAULT, 1180, 800);
        if s.win[2] > 300 && s.win[3] > 200 && screenshot.is_none() {
            x = s.win[0];
            y = s.win[1];
            w = s.win[2];
            h = s.win[3];
        }
        let hwnd = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, 0, 0, inst, null_mut());
        let app = &mut *APP;
        app.hwnd = hwnd;
        let dpi = GetDpiForWindow(hwnd).max(96);
        app.g.set_scale(dpi as f32 / 96.0);
        ctl.icon_size.store(app.g.s(16) as u32, std::sync::atomic::Ordering::Relaxed);
        ctl.hwnd.store(hwnd as u64, std::sync::atomic::Ordering::Relaxed);
        // Rusty Explorer runs without administrator rights: let its message in
        ChangeWindowMessageFilterEx(hwnd, ui::app::icons_message(), 1 /*MSGFLT_ALLOW*/, null_mut());
        ChangeWindowMessageFilterEx(hwnd, ui::app::settings_message(), 1, null_mut());
        crash::step("applying the settings");
        app.create_edits();
        app.apply_settings(true);
        if CW_USEDEFAULT == x {
            // scale default size for DPI
            SetWindowPos(hwnd, 0, 0, 0, app.g.s(1180), app.g.s(800), SWP_NOMOVE | SWP_NOZORDER);
        }
        if let Some(sz) = arg("--size") {
            if let Some((a, b)) = sz.split_once('x') {
                let (cw, ch): (i32, i32) = (a.parse().unwrap_or(1180), b.parse().unwrap_or(800));
                SetWindowPos(hwnd, 0, 0, 0, cw, ch, SWP_NOMOVE | SWP_NOZORDER);
            }
        }
        app.update_wants();
        if app.page == P_STARTUP {
            app.reload_startup();
        }
        crash::step("starting the readings");
        sampler::spawn(ctl.clone());
        ctl.intro.hwnd.store(hwnd as u64, std::sync::atomic::Ordering::Relaxed);
        sys::gpu::spawn_introspector(ctl.intro.clone());
        ctl.virt.hwnd.store(hwnd as u64, std::sync::atomic::Ordering::Relaxed);
        ctl.virt.logical.store(sys::system::cpu_static().logical, std::sync::atomic::Ordering::Relaxed);
        sys::virt::spawn_prober(ctl.virt.clone());
        if screenshot.is_none() {
            crash::step("showing the window");
            ShowWindow(hwnd, if s.maximized { SW_MAXIMIZE } else { SW_SHOW });
            UpdateWindow(hwnd);
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    ctl.quit.store(true, std::sync::atomic::Ordering::Relaxed);
    ctl.intro.quit.store(true, std::sync::atomic::Ordering::Relaxed);
    ctl.virt.quit.store(true, std::sync::atomic::Ordering::Relaxed);
    ctl.wake();
    sys::etw::stop();
    crash::end("the window was closed");
}

/// The window of a Task Manager that is already open and answers. One that hangs, or never got to show its
/// window, must not keep this one from opening.
unsafe fn other_window() -> Option<HWND> {
    let cls = wz(CLASS);
    for _ in 0..30 {
        let w = FindWindowW(cls.as_ptr(), std::ptr::null());
        if w == 0 || IsHungAppWindow(w) != 0 {
            return None;
        }
        if IsWindowVisible(w) != 0 {
            return Some(w);
        }
        // it is just starting, or closing
        Sleep(100);
    }
    None
}

fn lo(l: isize) -> i32 {
    (l & 0xffff) as i16 as i32
}
fn hi(l: isize) -> i32 {
    ((l >> 16) & 0xffff) as i16 as i32
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if APP.is_null() || (*APP).hwnd == 0 && m != WM_NCCALCSIZE {
        return DefWindowProcW(h, m, w, l);
    }
    let app = &mut *APP;
    // registered messages start at 0xC000
    if m >= 0xC000 && m == ui::app::icons_message() {
        if w == 0 {
            ui::app::icons_changed(h);
            app.invalidate();
        }
        return 0;
    }
    if m >= 0xC000 && m == ui::app::settings_message() {
        i18n::reload();
        app.reload_settings();
        return 0;
    }
    match m {
        WM_NCCALCSIZE if w != 0 && app.custom_frame() => {
            let p = &mut *(l as *mut NCCALCSIZE_PARAMS);
            let dpi = GetDpiForWindow(h).max(96);
            let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let r = &mut p.rgrc[0];
            r.left += fx;
            r.right -= fx;
            r.bottom -= fy;
            if IsZoomed(h) != 0 {
                r.top += fy;
            }
            0
        }
        WM_NCHITTEST if app.custom_frame() => {
            let def = DefWindowProcW(h, m, w, l);
            if def != HTCLIENT {
                return def;
            }
            let mut p = POINT { x: lo(l), y: hi(l) };
            ScreenToClient(h, &mut p);
            let dpi = GetDpiForWindow(h).max(96);
            let border = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            if p.y < border && IsZoomed(h) == 0 {
                return HTTOP;
            }
            match app.hit_at(p.x, p.y) {
                Hit::Caption => HTCAPTION,
                Hit::Max => HTMAXBUTTON,
                _ => HTCLIENT,
            }
        }
        WM_NCLBUTTONDOWN if w as isize == HTMAXBUTTON => {
            app.pressed = Hit::Max;
            0
        }
        WM_NCLBUTTONUP if w as isize == HTMAXBUTTON => {
            if app.pressed == Hit::Max {
                app.toggle_max();
            }
            app.pressed = Hit::None;
            0
        }
        WM_NCMOUSEMOVE => {
            let over = w as isize == HTMAXBUTTON;
            if over != app.nc_hover {
                app.nc_hover = over;
                app.invalidate();
                if over {
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 };
                    TrackMouseEvent(&mut tme);
                }
            }
            if app.hover != Hit::None {
                app.hover = Hit::None;
                app.invalidate();
            }
            DefWindowProcW(h, m, w, l)
        }
        WM_NCMOUSELEAVE => {
            if app.nc_hover {
                app.nc_hover = false;
                app.invalidate();
            }
            0
        }
        WM_ACTIVATE => {
            if app.custom_frame() {
                // keep the DWM shadow while drawing our own caption
                let margins = [0i32, 0, 1, 0];
                DwmExtendFrameIntoClientArea(h, &margins);
            }
            app.invalidate();
            DefWindowProcW(h, m, w, l)
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            crash::step("drawing the window");
            app.paint(dc);
            EndPaint(h, &ps);
            crash::step("the window is drawn");
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            app.invalidate();
            0
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(l as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: app.g.s(640), y: app.g.s(420) };
            0
        }
        WM_DPICHANGED => {
            let dpi = (w & 0xffff) as u32;
            app.g.set_scale(dpi as f32 / 96.0);
            let r = &*(l as *const RECT);
            SetWindowPos(h, 0, r.left, r.top, r.w(), r.h(), SWP_NOZORDER | SWP_NOACTIVATE);
            app.apply_settings(false);
            0
        }
        WM_SETCURSOR => {
            if (l & 0xffff) as isize == HTCLIENT {
                let (x, y) = app.mouse;
                let mut cursor = IDC_ARROW;
                if let Hit::Table(t) = app.hit_at(x, y) {
                    if let TableHit::Resize(_) = hit_table(&app.g, &app.tables[t], x, y) {
                        cursor = IDC_SIZEWE;
                    }
                }
                if app.tables.iter().any(|t| matches!(t.drag, ui::table::Drag::Resize { .. })) {
                    cursor = IDC_SIZEWE;
                }
                SetCursor(LoadCursorW(0, cursor));
                return 1;
            }
            DefWindowProcW(h, m, w, l)
        }
        WM_MOUSEMOVE => {
            app.on_mouse_move(lo(l), hi(l));
            0
        }
        WM_MOUSELEAVE => {
            app.on_mouse_leave();
            0
        }
        WM_LBUTTONDOWN => {
            app.on_lbutton_down(lo(l), hi(l), false);
            0
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = (lo(l), hi(l));
            if app.hit_at(x, y) == Hit::Caption {
                app.toggle_max();
            } else {
                app.on_lbutton_down(x, y, true);
            }
            0
        }
        WM_LBUTTONUP => {
            app.on_lbutton_up(lo(l), hi(l));
            0
        }
        WM_RBUTTONUP => {
            app.on_rbutton_up(lo(l), hi(l));
            0
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let mut p = POINT { x: lo(l), y: hi(l) };
            ScreenToClient(h, &mut p);
            let delta = ((w >> 16) & 0xffff) as i16 as i32;
            app.on_wheel(p.x, p.y, if m == WM_MOUSEHWHEEL { -delta } else { delta }, m == WM_MOUSEHWHEEL);
            0
        }
        WM_CHAR => {
            if app.on_char(w as u32) {
                0
            } else {
                DefWindowProcW(h, m, w, l)
            }
        }
        WM_KEYDOWN => {
            if app.on_key(w as u32) {
                0
            } else {
                DefWindowProcW(h, m, w, l)
            }
        }
        WM_SYSKEYDOWN => {
            // Alt+F/O/V/H opens the custom menu bar
            if app.s.menu_bar {
                let idx = match w as u8 {
                    b'F' => Some(0),
                    b'O' => Some(1),
                    b'V' => Some(2),
                    b'H' => Some(3),
                    _ => None,
                };
                if let Some(i) = idx {
                    app.show_menu(i, None);
                    return 0;
                }
            }
            DefWindowProcW(h, m, w, l)
        }
        WM_COMMAND => {
            let id = w & 0xffff;
            let code = (w >> 16) & 0xffff;
            if id == ID_EDIT && code == 0x0300 {
                app.on_search_changed();
            }
            0
        }
        0x004E /*WM_NOTIFY*/ => {
            // The Run dialog asks before it starts something (RFN_VALIDATE)
            #[repr(C)]
            struct RunFile {
                from: HWND,
                id: usize,
                code: i32,
                file: *const u16,
            }
            let n = &*(l as *const RunFile);
            if n.code == -510 && !n.file.is_null() {
                let len = (0..1024).take_while(|&i| *n.file.add(i) != 0).count();
                let typed = String::from_utf16_lossy(std::slice::from_raw_parts(n.file, len));
                if sys::shell::is_explorer(&typed) && sys::shell::run_explorer(&app.proc_names()) {
                    return 1; // RF_CANCEL: close the dialog, it is done
                }
            }
            0
        }
        WM_CTLCOLOREDIT => app.edit_colors(w as HDC),
        sampler::WM_APP_SNAPSHOT => {
            crash::step("taking the first readings");
            app.on_snapshot();
            app.screenshot_tick();
            0
        }
        0x0016 /*WM_ENDSESSION*/ => {
            if w != 0 {
                crash::end("Windows is closing the session");
            }
            0
        }
        x if x == WM_APP + 2 => {
            app.dirty[RM_HANDLES] = true;
            app.dirty[RM_MODULES] = true;
            app.invalidate();
            0
        }
        sys::gpu::WM_APP_INTRO => {
            app.on_intro();
            0
        }
        sys::virt::WM_APP_VIRT => {
            app.on_virt();
            0
        }
        sys::install::WM_APP_INSTALL => {
            app.on_install_done();
            0
        }
        x if x == WM_APP + 3 => {
            app.run_cmd(Cmd::HandleSearch);
            0
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            if app.s.theme == ThemeKind::System {
                app.apply_settings(false);
            }
            DefWindowProcW(h, m, w, l)
        }
        WM_CLOSE => {
            let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
            wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            if app.screenshot.is_none() && GetWindowPlacement(h, &mut wp) != 0 {
                let r = wp.rcNormalPosition;
                app.s.win = [r.left, r.top, r.w(), r.h()];
                app.s.maximized = wp.showCmd == SW_MAXIMIZE as u32;
                app.save_columns();
            }
            app.ctl.quit.store(true, std::sync::atomic::Ordering::Relaxed);
            app.ctl.wake();
            DestroyWindow(h);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
