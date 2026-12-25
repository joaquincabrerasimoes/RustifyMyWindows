//! Drawing the window to a PNG without showing it:
//!   rusty-photos.exe --screenshot out.png [--size 1200x800] [--dpi 144] [--theme dark|light]
//!       [--edit] [--tab 0-3] [--info] [--click <x>,<y>]... [--key <code>]... [--wait <ms>] [file or folder]
//! It writes no settings.

use crate::gui::{App, DARK, HDC, HGDIOBJ, LIGHT};
use crate::pic::Pic;
use crate::ui::{Hit, Ui};
use crate::wic::{Format, Wic};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::time::{Duration, Instant};

#[repr(C)]
struct Header {
    size: u32,
    w: i32,
    h: i32,
    planes: u16,
    bits: u16,
    rest: [u32; 6],
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateCompatibleDC(dc: HDC) -> HDC;
    fn CreateDIBSection(dc: HDC, info: *const Header, usage: u32, bits: *mut *mut c_void, section: isize, offset: u32) -> HGDIOBJ;
    fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(o: HGDIOBJ) -> i32;
    fn DeleteDC(dc: HDC) -> i32;
    fn GdiFlush() -> i32;
}

/// Paint the window into a picture.
pub fn draw(ui: &mut Ui, w: i32, h: i32) -> Pic {
    unsafe {
        let info = Header { size: 40, w, h: -h, planes: 1, bits: 32, rest: [0; 6] };
        let mut bits = std::ptr::null_mut();
        let dc = CreateCompatibleDC(0);
        let bmp = CreateDIBSection(dc, &info, 0, &mut bits, 0, 0);
        let old = SelectObject(dc, bmp);
        ui.paint(dc, w, h);
        GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).iter().map(|p| p | 0xFF00_0000).collect();
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        Pic { w: w as u32, h: h as u32, px }
    }
}

/// Paint until the threads have nothing more to say for a while.
pub fn settle(ui: &mut Ui, w: i32, h: i32, quiet: u64) -> Pic {
    let (start, mut last) = (Instant::now(), Instant::now());
    let mut pic = draw(ui, w, h);
    while last.elapsed() < Duration::from_millis(quiet) && start.elapsed() < Duration::from_secs(20) {
        if ui.events() {
            last = Instant::now();
            pic = draw(ui, w, h);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    pic
}

pub fn save(pic: &Pic, path: &Path) -> Result<(), String> {
    let w = Wic::new().map_err(|e| e.0)?;
    let row = pic.w as usize;
    w.write(path, Format::Png, pic.w, pic.h, None, |y, out| out.copy_from_slice(&pic.px[y * row..][..out.len()])).map(|_| ()).map_err(|e| e.0)
}

pub fn run(args: &[String]) -> i32 {
    let Some(out) = args.first() else { return 2 };
    let (mut w, mut h, mut wait) = (1200, 800, 700);
    let mut ui = Ui::new(&HashMap::new());
    ui.quiet = true;
    let (mut open, mut edit, mut tab) = (None, false, 0);
    let mut acts: Vec<(bool, i32, i32)> = vec![];
    let mut it = args[1..].iter();
    while let Some(a) = it.next() {
        let mut next = || it.next().cloned().unwrap_or_default();
        let pair = |s: String, c: char| s.split_once(c).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
        match a.as_str() {
            "--size" => (w, h) = pair(next(), 'x').unwrap_or((w, h)),
            "--dpi" => ui.look.dpi = next().parse().unwrap_or(96),
            "--theme" => ui.look.t = if next() == "dark" { DARK } else { LIGHT },
            "--edit" => edit = true,
            "--tab" => tab = next().parse().unwrap_or(0),
            "--info" => ui.viewer.info = true,
            "--click" => acts.extend(pair(next(), ',').map(|(x, y)| (false, x, y))),
            "--key" => acts.push((true, next().parse().unwrap_or(0), 0)),
            "--wait" => wait = next().parse().unwrap_or(wait),
            _ => open = Some(a.into()),
        }
    }
    ui.begin(open);
    let mut pic = settle(&mut ui, w, h, wait);
    if edit {
        ui.open_editor();
        ui.click(Hit::Tab(tab));
        pic = settle(&mut ui, w, h, 200);
    }
    for (key, a, b) in acts {
        if key {
            ui.key(a as usize, false, false);
        } else if let Some(hit) = ui.at(a, b) {
            ui.click(hit);
        }
        pic = settle(&mut ui, w, h, wait);
    }
    match save(&pic, Path::new(out)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
