//! Off-screen guide scenes. Image sources are the app's and plugin's own sample renderings.
use crate::gfx;
use crate::sys::*;
use crate::thumbs;
use std::ffi::c_void;

const IDS: &[(&str, char, &str)] = &[
    ("spotify", '\u{E8D6}', ""),
    ("phone-link", '\u{E8EA}', "docs/images/spotify-phone-live.png"),
    ("logitech", '\u{E962}', "docs/images/logitech.png"),
    ("aula", '\u{E765}', "docs/images/aula.png"),
    ("steelseries", '\u{E962}', "docs/images/steelseries.png"),
    ("focusrite", '\u{E767}', "docs/guide/images/focusrite-sample.jpg"),
    ("widgets", '\u{ECA5}', "docs/images/widgets.png"),
];

fn pixels(dc: HDC, x: i32, y: i32, w: i32, h: i32, sw: i32, sh: i32, px: &[u8]) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: 40,
            biWidth: sw,
            biHeight: -sh,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        bmiColors: [0],
    };
    unsafe {
        // smaller, the default keeps only the dark pixels
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            x,
            y,
            w,
            h,
            0,
            0,
            sw,
            sh,
            px.as_ptr() as *const c_void,
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

fn crop(dc: HDC, x: i32, y: i32, w: i32, h: i32, sw: i32, sh: i32, sx: i32, sy: i32, cw: i32, ch: i32, px: &[u8]) {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: 40,
            biWidth: sw,
            biHeight: -sh,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        bmiColors: [0],
    };
    unsafe {
        // smaller, the default keeps only the dark pixels
        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            x,
            y,
            w,
            h,
            sx,
            sy,
            cw,
            ch,
            px.as_ptr() as *const c_void,
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

fn mark(dc: HDC, x: i32, y: i32, w: i32, h: i32, n: &str) {
    let orange = gfx::rgb(0xEA, 0x77, 0x32);
    gfx::round_frame(dc, &gfx::rc(x, y, x + w, y + h), 18, orange);
    gfx::round_fill(dc, &gfx::rc(x - 13, y - 13, x + 16, y + 16), 14, orange);
    let f = gfx::Fonts::new(96);
    gfx::text(
        dc,
        n,
        &gfx::rc(x - 13, y - 13, x + 16, y + 16),
        gfx::rgb(255, 255, 255),
        f.ui,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

/// The newest built exe of a plugin: of a trial build, or of `build.ps1`.
pub fn plugin_exe(id: &str) -> String {
    let places = [format!("target-dev/release/{id}.exe"), format!("plugins/{id}/target-dev/release/{id}.exe"), format!("plugins/{id}/target/release/{id}.exe")];
    let when = |p: &String| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    places.iter().filter(|p| when(p).is_some()).max_by_key(|p| when(p)).unwrap_or(&places[2]).clone()
}

/// Draws a window of `w` x `h` at a place of the picture, with round corners and an edge.
fn window(dc: HDC, x: i32, y: i32, w: i32, h: i32, draw: &mut dyn FnMut()) {
    #[link(name = "gdi32")]
    extern "system" {
        fn SetViewportOrgEx(dc: HDC, x: i32, y: i32, old: *mut POINT) -> BOOL;
    }
    unsafe {
        SaveDC(dc);
        let round = CreateRoundRectRgn(x, y, x + w + 1, y + h + 1, 16, 16);
        SelectClipRgn(dc, round);
        DeleteObject(round);
        SetViewportOrgEx(dc, x, y, std::ptr::null_mut());
        draw();
        gfx::round_frame(dc, &gfx::rc(0, 0, w, h), 8, gfx::theme().border);
        RestoreDC(dc, -1);
    }
}

/// The cloud folders in the file manager: what each plugin adds to the sidebar (1) and its Status column (2).
fn cloud_folders(folder: &str, wall: &[u8]) {
    use crate::fm::guide;
    for id in guide::IDS {
        let (x, y, w, h) = (75, 34, 1130, 600);
        gfx::draw_to_png(&format!("{folder}\\{id}.png"), 1280, 720, |dc, _| {
            pixels(dc, 0, 0, 1280, 720, 1280, 720, wall);
            crate::taskbar::guide_draw(dc, 668, None, None);
            let mut places = None;
            window(dc, x, y, w, h, &mut || places = guide::draw(dc, id, w, h));
            if let Some((side, column)) = places {
                for (r, n) in [(side, "1"), (column, "2")] {
                    mark(dc, x + r.left, y + r.top, r.right - r.left, r.bottom - r.top, n);
                }
            }
        });
        // in small: the part with both
        gfx::draw_to_png(&format!("{folder}\\{id}-thumb.png"), 320, 180, |dc, _| {
            window(dc, 0, -124, 900, 600, &mut || _ = guide::draw(dc, id, 900, 600));
        });
    }
}

/// Voicemeeter in both of its places: the tab in the volume panel, and the panel its own icon opens.
fn voicemeeter(folder: &str, wall: &[u8]) {
    use crate::audio::apps::AppList;
    use crate::plugins::panels::{self, Def, Key, Picture, Place};
    let exe = plugin_exe("voicemeeter");
    let content = || {
        let out = std::process::Command::new(&exe).args(["--sample", "3"]).output().ok().filter(|o| o.status.success())?;
        Some(panels::parse(&crate::json::parse(&String::from_utf8_lossy(&out.stdout)).ok()?))
    };
    let Some(content) = content() else {
        eprintln!("guide-shot: no content from {exe}");
        return;
    };
    let apps = || {
        let devices: Vec<&str> = content.sections.iter().flat_map(|s| &s.items).filter_map(|i| i.apps.first()).map(|a| a.as_str()).collect();
        let all = [("Rusty Explorer", r"%WINDIR%\explorer.exe", 0), ("Notepad", r"%WINDIR%\System32\notepad.exe", 1)];
        AppList::sample(&devices, &all.into_iter().filter(|a| a.2 < devices.len()).collect::<Vec<_>>())
    };
    let def = |place| Def {
        key: Key { plugin: "guide".into(), id: "mixer".into() },
        title: "Voicemeeter".into(),
        glyph: '\u{E9E9}',
        icon: Some(Picture { file: exe.clone(), index: 0, version: "guide".into(), tint: false }),
        gauge: None,
        strip: None,
        tip: String::new(),
        place,
        pinnable: place == Place::Taskbar,
        resizable: false,
        before: None,
        displays: vec![],
    };
    // the height is known once it is drawn
    let (w, most) = (360, 644);
    let mut h = most;
    let mut tab = RECT::default();
    gfx::draw_to_png(&format!("{folder}\\measure.png"), w, most, |dc, _| (h, tab) = crate::audio::mixer::guide_draw(dc, w, most, def(Place::Volume), content.clone(), apps()));
    let _ = std::fs::remove_file(format!("{folder}\\measure.png"));
    gfx::draw_to_png(&format!("{folder}\\voicemeeter.png"), 1280, 720, |dc, _| {
        pixels(dc, 0, 0, 1280, 720, 1280, 720, wall);
        crate::taskbar::guide_draw(dc, 668, None, None);
        let (x, y) = (1280 - 12 - w, 668 - 12 - h);
        window(dc, x, y, w, h, &mut || _ = crate::audio::mixer::guide_draw(dc, w, most, def(Place::Volume), content.clone(), apps()));
        mark(dc, 1099, 673, 42, 42, "1");
        mark(dc, x + tab.left, y + tab.top, tab.right - tab.left, tab.bottom - tab.top, "2");
    });
    for (name, section) in [("voicemeeter-panel", 0), ("voicemeeter-buses", 1)] {
        let (mut pw, mut ph) = (0, 0);
        gfx::draw_to_png(&format!("{folder}\\measure.png"), 1256, 720, |dc, _| crate::plugpanel::guide_draw(dc, 1256, def(Place::Taskbar), content.clone(), apps(), section, &mut |w, h| (pw, ph) = (w, h)));
        let _ = std::fs::remove_file(format!("{folder}\\measure.png"));
        let draw = |dc: HDC| crate::plugpanel::guide_draw(dc, 1256, def(Place::Taskbar), content.clone(), apps(), section, &mut |_, _| ());
        gfx::draw_to_png(&format!("{folder}\\{name}.png"), 1280, 720, |dc, _| {
            pixels(dc, 0, 0, 1280, 720, 1280, 720, wall);
            crate::taskbar::guide_draw(dc, 668, Some(("voicemeeter", '\u{E9E9}')), None);
            // in the middle over its icon, as far as the screen lets it
            let (x, y) = ((1049 - pw / 2).min(1280 - 12 - pw), 668 - 12 - ph);
            window(dc, x, y, pw, ph, &mut || draw(dc));
            mark(dc, 1029, 673, 42, 42, "1");
            mark(dc, x + 3, y + 3, pw - 6, ph - 6, "2");
        });
    }
}

/// A headset with its spare battery, a controller and a mouse, as Battery Monitor shows them.
const BATTERIES: [&str; 3] = [
    r##"{"style":"inside","value":0.42,"text":"42%","glyph":"E7F6","color":"#F59E0B","second":{"style":"inside","value":1,"text":"100%","color":"#22C55E"}}"##,
    r##"{"style":"inside","upright":true,"value":0.9,"text":"90%","glyph":"E7FC","color":"#22C55E"}"##,
    r##"{"style":"inside","upright":true,"value":0.75,"text":"75%","glyph":"E962","color":"#22C55E"}"##,
];
/// Its other styles: bar, battery, outline, ring and text.
const STYLES: [&str; 5] = [
    r##"{"style":"bar","value":0.75,"text":"75%","glyph":"E962","color":"#22C55E"}"##,
    r##"{"style":"battery","value":0.42,"text":"42%","glyph":"E7F6","color":"#F59E0B"}"##,
    r##"{"style":"outline","value":0.9,"text":"90%","glyph":"E7FC","color":"#22C55E"}"##,
    r##"{"style":"ring","value":0.15,"text":"15%","glyph":"E765","color":"#EF4444"}"##,
    r##"{"style":"text","value":0.75,"text":"75%","glyph":"E962","color":"#22C55E"}"##,
];
const HEADSET: &str = r##"{"title":"Headset","hero":{"title":"Headset","sub":"Read just now","glyph":"E7F6","signs":[{"text":"42%","tip":""},{"text":"2.4 GHz receiver","tip":""}]},
"sections":[{"title":"","items":[{"id":"spare","title":"Spare battery","sub":"2.4 GHz receiver","detail":"Fully charged","glyph":"E7F6","gauge":{"style":"battery","value":1,"text":"100%","color":"#22C55E"}}]}],
"links":[{"id":"refresh","label":"Read again"},{"id":"settings","label":"Settings"}]}"##;
fn gauges(list: &[&str]) -> Vec<crate::gauge::Gauge> {
    list.iter().filter_map(|j| crate::gauge::read(&crate::json::parse(j).ok()?)).collect()
}
pub fn battery_icons() -> Vec<crate::gauge::Gauge> {
    gauges(&BATTERIES)
}

/// Icons in a row around the middle of `r`.
fn gauge_row(dc: HDC, r: &RECT, dpi: u32, list: &[crate::gauge::Gauge]) {
    let (f, t) = (gfx::Fonts::new(dpi), gfx::theme());
    let rooms: Vec<i32> = list.iter().map(|g| g.room(dc, &f, false)).collect();
    let mut x = (r.left + r.right - rooms.iter().sum::<i32>()) / 2;
    for (g, w) in list.iter().zip(rooms) {
        g.draw(dc, &gfx::rc(x, r.top, x + w, r.bottom), &f, &t);
        x += w;
    }
}

/// Battery Monitor: its icons on the taskbar with the panel one opens, the same icons from near, and its settings.
fn batteries(folder: &str, wall: &[u8]) {
    use crate::audio::apps::AppList;
    use crate::plugins::panels::{self, Def, Key, Place};
    let icons = battery_icons();
    let Some(content) = crate::json::parse(HEADSET).ok().map(|j| panels::parse(&j)) else { return };
    let def = || Def {
        key: Key { plugin: "guide".into(), id: "headset".into() },
        title: "Headset".into(),
        glyph: '\u{E7F6}',
        icon: None,
        gauge: None,
        strip: None,
        tip: String::new(),
        place: Place::Taskbar,
        pinnable: true,
        resizable: false,
        before: None,
        displays: vec![],
    };
    let panel = |dc: HDC, size: &mut dyn FnMut(i32, i32)| crate::plugpanel::guide_draw(dc, 1256, def(), content.clone(), AppList::sample(&[], &[]), 0, size);
    let (mut pw, mut ph) = (0, 0);
    gfx::draw_to_png(&format!("{folder}\\measure.png"), 1256, 720, |dc, _| panel(dc, &mut |w, h| (pw, ph) = (w, h)));
    let _ = std::fs::remove_file(format!("{folder}\\measure.png"));
    gfx::draw_to_png(&format!("{folder}\\battery-monitor.png"), 1280, 720, |dc, _| {
        pixels(dc, 0, 0, 1280, 720, 1280, 720, wall);
        crate::taskbar::guide_draw(dc, 668, Some(("battery-monitor", '\u{E83F}')), None);
        let f = gfx::Fonts::new(96);
        let rooms: Vec<i32> = icons.iter().map(|g| g.room(dc, &f, false)).collect();
        let all: i32 = rooms.iter().sum();
        // over the first icon, the one of the headset
        let middle = 1070 - all + rooms.first().copied().unwrap_or(0) / 2;
        let (x, y) = ((middle - pw / 2).min(1280 - 12 - pw), 668 - 12 - ph);
        window(dc, x, y, pw, ph, &mut || panel(dc, &mut |_, _| ()));
        mark(dc, 1070 - all, 673, all, 42, "1");
        mark(dc, x + 3, y + 3, pw - 6, ph - 6, "2");
    });
    gfx::draw_to_png(&format!("{folder}\\battery-monitor-icons.png"), 1280, 400, |dc, r| {
        gfx::fill(dc, &r, gfx::rgb(29, 28, 30));
        gauge_row(dc, &gfx::rc(0, 20, 1280, 220), 384, &icons);
        gauge_row(dc, &gfx::rc(0, 240, 1280, 380), 288, &gauges(&STYLES));
    });
    gfx::draw_to_png(&format!("{folder}\\battery-monitor-thumb.png"), 320, 180, |dc, r| {
        gfx::fill(dc, &r, gfx::rgb(29, 28, 30));
        gauge_row(dc, &r, 144, &icons);
    });
    let Some(picture) = std::fs::read(format!("{folder}\\devices-dark.bmp")).ok().and_then(|d| thumbs::from_memory(&d, 1600)) else {
        eprintln!("guide-shot: no window of Battery Monitor");
        return;
    };
    let (sw, sh) = (picture.w, picture.h);
    let px: &[u8] = unsafe { std::slice::from_raw_parts(picture.pixels().as_ptr() as *const u8, (sw * sh * 4) as usize) };
    gfx::draw_to_png(&format!("{folder}\\battery-monitor-settings.png"), 1280, 720, |dc, _| {
        pixels(dc, 0, 0, 1280, 720, 1280, 720, wall);
        crop(dc, (1280 - sw) / 2, 94, sw, 480, sw, sh, 0, sh - 480, sw, 480, px);
        crate::taskbar::guide_draw(dc, 668, Some(("battery-monitor", '\u{E83F}')), None);
    });
}

pub fn run(folder: &str) {
    let _ = std::fs::create_dir_all(folder);
    gfx::refresh_theme(Some(true));
    let wall = crate::cpanel::guide_wallpaper(1280, 720);
    let cover = std::fs::canonicalize(folder)
        .unwrap_or_else(|_| std::path::PathBuf::from(folder))
        .join("spotify-cover.png");
    let cover_text = cover.to_string_lossy().into_owned();
    let cover_px = crate::cpanel::guide_wallpaper(256, 256);
    let _ = crate::capture::save_png(&cover_text, 256, 256, &cover_px);
    cloud_folders(folder, &wall);
    voicemeeter(folder, &wall);
    let (spotify, battery) = (&plugin_exe("spotify"), &plugin_exe("battery-monitor"));
    if std::path::Path::new(battery).exists() {
        let _ = std::process::Command::new(battery).args(["--shot", folder]).status();
    }
    batteries(folder, &wall);
    let sample = |kind| {
        std::process::Command::new(spotify)
            .args(["--sample", kind, &cover_text])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout)
    };
    let strip = sample("strip")
        .and_then(|b| crate::json::parse(&String::from_utf8_lossy(&b)).ok())
        .and_then(|j| crate::plugins::panels::parse(&j).canvas);
    let canvas = |kind| {
        sample(kind)
            .and_then(|b| crate::json::parse(&String::from_utf8_lossy(&b)).ok())
            .and_then(|j| crate::plugins::panels::parse(&j).canvas)
    };
    if let (Some(strip), Some(panel), Some(player)) = (strip.as_ref(), canvas("panel"), canvas("player")) {
        gfx::draw_to_png(&format!("{folder}\\spotify.png"), 1280, 720, |dc, _| {
            pixels(dc, 0, 0, 1280, 720, 1280, 720, &wall);
            let t = gfx::theme();
            let (pw, ph) = panel.size(168.0);
            let (ww, wh) = player.size(168.0);
            let (px, py) = (1280 - pw - 75, 668 - ph - 22);
            let (wx, wy) = (120, 220);
            gfx::round_fill(
                dc,
                &gfx::rc(px - 8, py - 8, px + pw + 8, py + ph + 8),
                9,
                crate::panelview::bg_color(&t),
            );
            panel.draw(dc, px, py, 168.0, &t, "");
            player.draw(dc, wx, wy, 168.0, &t, "");
            crate::taskbar::guide_draw(dc, 668, Some(("spotify", '\u{E8D6}')), Some(strip.clone()));
            mark(dc, 780, 673, 260, 42, "1");
            mark(dc, px + 2, py + 2, pw - 4, ph - 4, "2");
            mark(dc, wx + 2, wy + 2, ww - 4, wh - 4, "3");
        });
        gfx::draw_to_png(&format!("{folder}\\spotify-thumb.png"), 320, 180, |dc, _| {
            gfx::fill(dc, &gfx::rc(0, 0, 320, 180), gfx::rgb(29, 28, 30));
            panel.draw(dc, 10, 57, 84.0, &gfx::theme(), "");
        });
    }
    for &(id, glyph, source) in IDS {
        if id == "spotify" {
            continue;
        }
        let Ok(data) = std::fs::read(source) else {
            eprintln!("guide-shot: missing {source}");
            continue;
        };
        let Some(picture) = thumbs::from_memory(&data, 1600) else {
            eprintln!("guide-shot: cannot decode {source}");
            continue;
        };
        let pw = picture.w;
        let ph = picture.h;
        let px: &[u8] = unsafe { std::slice::from_raw_parts(picture.pixels().as_ptr() as *const u8, (pw * ph * 4) as usize) };
        if id == "widgets" {
            gfx::draw_to_png(&format!("{folder}\\widgets.png"), 1280, 832, |dc, r| {
                gfx::fill(dc, &r, gfx::rgb(38, 30, 32));
                pixels(dc, 20, 0, pw, ph, pw, ph, px);
                crate::taskbar::guide_draw(dc, 780, Some((id, glyph)), None);
                mark(dc, 1029, 785, 42, 42, "1");
                mark(dc, 90, 60, 270, 305, "2");
            });
            for (kind, sx, top, cw, ch) in [
                ("clock", 70, 60, 270, 305),
                ("cpu", 400, 60, 355, 285),
                ("gpu", 815, 60, 355, 275),
                ("weather", 70, 428, 375, 280),
                ("puzzle", 470, 367, 348, 395),
            ] {
                gfx::draw_to_png(&format!("{folder}\\widgets-{kind}.png"), 1280, 720, |dc, _| {
                    pixels(dc, 0, 0, 1280, 720, 1280, 720, &wall);
                    let (x, y) = ((1280 - cw) / 2, (668 - ch) / 2);
                    crop(dc, x, y, cw, ch, pw, ph, sx, ph - top - ch, cw, ch, px);
                    crate::taskbar::guide_draw(dc, 668, Some((id, glyph)), None);
                    mark(dc, 1029, 673, 42, 42, "1");
                    mark(dc, x + 3, y + 3, cw - 6, ch - 6, "2");
                });
            }
            gfx::draw_to_png(&format!("{folder}\\widgets-thumb.png"), 320, 180, |dc, _| {
                crop(dc, 0, 0, 320, 180, pw, ph, 70, 80, 1100, 640, px);
            });
            continue;
        }
        let (sx, sy, cw, ch) = match id {
            "phone-link" => (70, 80, 540, 615),
            "aula" => (490, 40, 710, 445),
            "logitech" => (92, 122, 1056, 535),
            "steelseries" => (92, 74, 1056, 632),
            _ => (0, 0, pw, ph),
        };
        let panel_w = cw.min(1150).min(cw * 632 / ch);
        let panel_h = ch * panel_w / cw;
        gfx::draw_to_png(&format!("{folder}\\{id}.png"), 1280, 720, |dc, _| {
            pixels(dc, 0, 0, 1280, 720, 1280, 720, &wall);
            let x = if panel_w > 600 { (1280 - panel_w) / 2 } else { 1280 - panel_w - 95 };
            let y = 652 - panel_h;
            gfx::round_fill(
                dc,
                &gfx::rc(x - 9, y - 9, x + panel_w + 9, y + panel_h + 9),
                11,
                gfx::rgb(38, 38, 42),
            );
            crop(dc, x, y, panel_w, panel_h, pw, ph, sx, sy, cw, ch, px);
            crate::taskbar::guide_draw(dc, 668, Some((id, glyph)), None);
            mark(dc, 1029, 673, 42, 42, "1");
            mark(dc, x + 3, y + 3, panel_w - 6, panel_h - 6, "2");
        });
        gfx::draw_to_png(&format!("{folder}\\{id}-thumb.png"), 320, 180, |dc, _| {
            gfx::fill(dc, &gfx::rc(0, 0, 320, 180), gfx::rgb(29, 28, 30));
            let tw = cw.min(320).min(cw * 180 / ch);
            let th = ch * tw / cw;
            crop(dc, (320 - tw) / 2, (180 - th) / 2, tw, th, pw, ph, sx, sy, cw, ch, px);
        });
        if id == "aula" {
            gfx::draw_to_png(&format!("{folder}\\aula-keys.png"), 1280, 720, |dc, _| {
                pixels(dc, 0, 0, 1280, 720, 1280, 720, &wall);
                let (x, y, w, h) = (275, 205, 710, 255);
                crop(dc, x, y, w, h, pw, ph, 40, 485, w, h, px);
                crate::taskbar::guide_draw(dc, 668, Some((id, glyph)), None);
                mark(dc, 1029, 673, 42, 42, "1");
                mark(dc, x + 3, y + 3, w - 6, h - 6, "2");
            });
        }
    }
    let _ = std::fs::remove_file(cover);
    if let Ok(files) = std::fs::read_dir(folder) {
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if (name.ends_with(".bmp") && ["devices-", "icons-", "general-"].iter().any(|p| name.starts_with(p)))
                || (name.starts_with("panel-") && name.ends_with(".json"))
            {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}
