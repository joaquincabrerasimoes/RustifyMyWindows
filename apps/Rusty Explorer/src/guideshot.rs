//! Off-screen guide scenes. Image sources are the app's and plugin's own sample renderings.
use crate::gfx;
use crate::sys::*;
use crate::thumbs;
use std::ffi::c_void;

const IDS: &[(&str, char, &str)] = &[
    ("voicemeeter", '\u{E9E9}', "docs/images/voicemeeter.png"),
    ("spotify", '\u{E8D6}', ""),
    ("battery-monitor", '\u{E83F}', ""),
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
    let spotify = if std::path::Path::new("target-dev/release/spotify.exe").exists() {
        "target-dev/release/spotify.exe"
    } else {
        "plugins/spotify/target-dev/release/spotify.exe"
    };
    let battery = if std::path::Path::new("target-dev/release/battery-monitor.exe").exists() {
        "target-dev/release/battery-monitor.exe"
    } else {
        "plugins/battery-monitor/target-dev/release/battery-monitor.exe"
    };
    if std::path::Path::new(battery).exists() {
        let _ = std::process::Command::new(battery).args(["--shot", folder]).status();
    }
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
        let source = if id == "battery-monitor" {
            format!("{folder}\\devices-dark.bmp")
        } else {
            source.to_string()
        };
        let Ok(data) = std::fs::read(&source) else {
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
            "battery-monitor" => (0, 180, pw, 480),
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
            crate::taskbar::guide_draw(dc, 668, if id == "voicemeeter" { None } else { Some((id, glyph)) }, None);
            let first = if id == "voicemeeter" { 1104 } else { 1029 };
            mark(dc, first, 673, 42, 42, "1");
            if id == "voicemeeter" {
                mark(dc, x + 8, y + 5, 53, 37, "2");
            } else {
                mark(dc, x + 3, y + 3, panel_w - 6, panel_h - 6, "2");
            }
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
