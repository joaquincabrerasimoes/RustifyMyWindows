//! Draws the window into a PNG, without opening one: `--screenshot <out.png> [options] [file]`.

use crate::gui::{Look, DARK, LIGHT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};
use crate::gui::App;
use crate::pix::*;
use crate::ui::*;
use crate::win::Surface;
use crate::{files, wic};
use std::path::PathBuf;

/// The window without a window, for screenshots and tests.
pub struct Stage {
    pub ui: Ui,
    size: (i32, i32),
}

impl Stage {
    pub fn new(w: i32, h: i32) -> Stage {
        let mut s = Stage { ui: Ui::new(None), size: (w, h) };
        s.ui.look.t = LIGHT;
        s
    }
    pub fn paint(&mut self) -> Option<Bitmap> {
        let mut s = Surface::new(self.size.0, self.size.1)?;
        self.ui.paint(s.dc, self.size.0, self.size.1);
        let (w, px) = (s.w, s.pixels().to_vec());
        Some(Bitmap::build(w, self.size.1, |x, y| {
            let p = px[(y * w + x) as usize];
            [p[0], p[1], p[2], 255]
        }))
    }
    pub fn mouse(&mut self, msg: u32, x: i32, y: i32) {
        self.ui.message(0, msg, 0, (x as u16 as isize) | (y as u16 as isize) << 16);
    }
    /// Press at the first point, go through the others and let go at the last.
    pub fn drag(&mut self, pts: &[(i32, i32)]) {
        self.paint();
        self.mouse(WM_MOUSEMOVE, pts[0].0, pts[0].1);
        self.mouse(WM_LBUTTONDOWN, pts[0].0, pts[0].1);
        for p in &pts[1..] {
            self.mouse(WM_MOUSEMOVE, p.0, p.1);
        }
        let l = pts[pts.len() - 1];
        self.mouse(WM_LBUTTONUP, l.0, l.1);
    }
    /// Click a part of the window.
    pub fn click(&mut self, h: Hit) -> bool {
        self.paint();
        let r = self.ui.rect_of(h);
        if r.w() == 0 {
            return false;
        }
        self.drag(&[((r.left + r.right) / 2, (r.top + r.bottom) / 2)]);
        true
    }
    /// Picture coordinates to the window's.
    pub fn at(&self, x: i32, y: i32) -> (i32, i32) {
        let r = self.ui.view.window_rect(&self.ui.ed.cur, Rect::new(x, y, 1, 1));
        (r.x + r.w / 2, r.y + r.h / 2)
    }
}

pub fn run(args: &[std::ffi::OsString]) -> i32 {
    let mut it = args.iter();
    let Some(out) = it.next().map(PathBuf::from) else { return 2 };
    let (mut size, mut dpi, mut dark, mut file) = ((1240, 820), 96, false, None);
    let mut steps: Vec<(String, String)> = Vec::new();
    while let Some(a) = it.next() {
        let a = a.to_string_lossy().into_owned();
        let mut val = || it.next().map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
        match a.as_str() {
            "--size" => {
                let v = val();
                size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))).unwrap_or(size);
            }
            "--dpi" => dpi = val().parse().unwrap_or(96),
            "--theme" => dark = val() == "dark",
            // --tool <number>, --menu <number>, --command <name>, --drag x,y,x,y (picture coordinates), --type <text>
            "--tool" | "--menu" | "--command" | "--drag" | "--type" | "--color" => steps.push((a[2..].into(), val())),
            _ => file = Some(PathBuf::from(a)),
        }
    }
    let mut s = Stage::new(size.0, size.1);
    s.ui.look = Look::new();
    s.ui.look.dpi = dpi;
    s.ui.look.t = if dark { DARK } else { LIGHT };
    if let Some(f) = file {
        match files::open(&f) {
            Ok(l) => s.ui.loaded(f, l),
            Err(e) => s.ui.say(&format!("Can't open {}", file_name(&f)), &e),
        }
    }
    s.paint();
    for (k, v) in steps {
        match k.as_str() {
            "tool" => s.ui.set_tool(TOOLS[v.parse::<usize>().unwrap_or(0).min(TOOLS.len() - 1)].0),
            "color" => s.ui.colors[0] = PALETTE[v.parse::<usize>().unwrap_or(0).min(19)],
            "menu" => {
                s.click(Hit::Menu(v.parse().unwrap_or(0)));
            }
            "command" if v == "EditColor" => {
                s.click(Hit::EditColor);
            }
            "command" => {
                if let Some(c) = MENUS.iter().flat_map(|m| m.1.iter().flatten()).find(|r| format!("{:?}", r.0) == v) {
                    s.ui.command(c.0);
                }
            }
            "drag" => {
                let n: Vec<i32> = v.split(',').filter_map(|v| v.parse().ok()).collect();
                let p: Vec<(i32, i32)> = n.chunks_exact(2).map(|p| s.at(p[0], p[1])).collect();
                if !p.is_empty() {
                    s.drag(&p);
                }
            }
            _ => v.encode_utf16().for_each(|c| s.ui.typed(c)),
        }
    }
    let ok = s.paint().is_some_and(|b| wic::encode(&b, (96.0, 96.0), &wic::PNG, 1.0, false, Some(&out)).is_ok());
    if ok { 0 } else { 1 }
}
