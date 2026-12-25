//! Reading, writing and editing real files (made here, in a temporary folder), and the window
//! driven without showing it.

use crate::edit::Edit;
use crate::pic::Pic;
use crate::ui::{Hit, Screen, Ui};
use crate::wic::{Format, Wic, EDIT_PIXELS, VIEW_PIXELS};
use crate::{exif, files, shot};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Folder {
        let p = std::env::temp_dir().join(format!("rusty-photos-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Folder(p)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Red at the top left, green at the top right, blue at the bottom left, white.
fn quarters(w: u32, h: u32) -> Pic {
    let px = (0..w * h).map(|i| match (i % w < w / 2, i / w < h / 2) {
        (true, true) => 0xFFE0_2020,
        (false, true) => 0xFF20_C020,
        (true, false) => 0xFF20_20E0,
        _ => 0xFFFF_FFFF,
    });
    Pic { w, h, px: px.collect() }
}

fn write(p: &Pic, path: &Path) {
    let row = p.w as usize;
    let f = Format::of(path).unwrap();
    assert!(Wic::new().unwrap().write(path, f, p.w, p.h, None, |y, out| out.copy_from_slice(&p.px[y * row..][..out.len()])).unwrap());
}

fn read(path: &Path) -> Pic {
    Wic::new().unwrap().read(path, 0, false, VIEW_PIXELS).unwrap().pic
}

/// The colors in the middle of the four quarters, roughly.
fn corners(p: &Pic) -> String {
    let at = |x: u32, y: u32| {
        let c = p.px[(y * p.w + x) as usize];
        match (c >> 16 & 255 > 127, c >> 8 & 255 > 127, c & 255 > 127) {
            (true, false, false) => 'r',
            (false, true, false) => 'g',
            (false, false, true) => 'b',
            (true, true, true) => 'w',
            _ => '?',
        }
    };
    let (w, h) = (p.w, p.h);
    [at(w / 4, h / 4), at(w * 3 / 4, h / 4), at(w / 4, h * 3 / 4), at(w * 3 / 4, h * 3 / 4)].iter().collect()
}

/// A JPEG with a camera's EXIF part: maker, model, date, orientation and exposure.
fn camera_jpeg(path: &Path, orientation: u8) {
    write(&quarters(320, 200), path);
    let mut t = b"MM\0\x2A\0\0\0\x08".to_vec();
    let entry = |t: &mut Vec<u8>, tag: u16, ty: u16, n: u32, v: u32| {
        t.extend(tag.to_be_bytes());
        t.extend(ty.to_be_bytes());
        t.extend(n.to_be_bytes());
        t.extend(v.to_be_bytes());
    };
    // 4 entries end at 62, the second directory's 3 at 104
    t.extend(4u16.to_be_bytes());
    entry(&mut t, 0x010F, 2, 5, 104);
    entry(&mut t, 0x0110, 2, 8, 110);
    entry(&mut t, 0x0112, 3, 1, (orientation as u32) << 16);
    entry(&mut t, 0x8769, 4, 1, 62);
    t.extend([0; 4]);
    assert_eq!(t.len(), 62);
    t.extend(3u16.to_be_bytes());
    entry(&mut t, 0x829A, 5, 1, 118);
    entry(&mut t, 0x9003, 2, 20, 126);
    entry(&mut t, 0xA002, 4, 1, 320);
    t.extend([0; 4]);
    assert_eq!(t.len(), 104);
    t.extend(b"ACME\0\0Pixie 9\0");
    t.extend([0, 0, 0, 1, 0, 0, 0, 125]);
    t.extend(b"2024:06:12 14:33:05\0");
    let mut d = std::fs::read(path).unwrap();
    let mut part = vec![0xFF, 0xE1];
    part.extend(((t.len() + 8) as u16).to_be_bytes());
    part.extend(b"Exif\0\0");
    part.extend(t);
    d.splice(2..2, part);
    std::fs::write(path, d).unwrap();
}

/// A black PNG with three bytes a pixel, not compressed.
fn opaque_png(side: u32) -> Vec<u8> {
    let raw = vec![0u8; ((side * 3 + 1) * side) as usize];
    let crc = |d: &[u8]| !d.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ b as u32, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }));
    // zeros leave the first sum at 1, and the second counts them
    let sum = ((raw.len() as u32 % 65521) << 16) | 1;
    let mut z = vec![0x78, 1, 1];
    z.extend((raw.len() as u16).to_le_bytes());
    z.extend((!(raw.len() as u16)).to_le_bytes());
    z.extend(raw);
    z.extend(sum.to_be_bytes());
    let mut head = [side.to_be_bytes(), side.to_be_bytes()].concat();
    head.extend([8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1A\n".to_vec();
    for (name, data) in [(b"IHDR", head), (b"IDAT", z), (b"IEND", vec![])] {
        let part = [&name[..], &data].concat();
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(&part);
        out.extend(crc(&part).to_be_bytes());
    }
    out
}

#[test]
fn formats_round_trip() {
    let d = Folder::new("formats");
    let p = quarters(61, 40);
    for name in ["a.png", "a.bmp", "a.tif"] {
        write(&p, &d.file(name));
        assert_eq!(read(&d.file(name)), p, "{name}");
    }
    write(&p, &d.file("a.jpg"));
    let j = read(&d.file("a.jpg"));
    assert_eq!((j.w, j.h, corners(&j).as_str()), (61, 40, "rgbw"));
    // an icon with a PNG inside that has no transparency
    let png = opaque_png(48);
    let mut ico = vec![0, 0, 1, 0, 1, 0, 48, 48, 0, 0, 0, 0, 24, 0];
    ico.extend((png.len() as u32).to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    ico.extend(&png);
    std::fs::write(d.file("i.ico"), ico).unwrap();
    assert_eq!((read(&d.file("i.ico")).w, read(&d.file("i.ico")).px[0]), (48, 0xFF00_0000));
    // transparency
    let mut p = quarters(8, 8);
    p.px[0] = 0;
    p.px[1] = 0x8040_4040;
    write(&p, &d.file("t.png"));
    assert_eq!(read(&d.file("t.png")).px[..2], [0, 0x8040_4040]);
    write(&p, &d.file("t.jpg"));
    assert_eq!(read(&d.file("t.jpg")).px[0] >> 24, 255);
}

#[test]
fn reads_only_as_much_as_asked() {
    let d = Folder::new("sizes");
    write(&quarters(1000, 500), &d.file("a.jpg"));
    let w = Wic::new().unwrap();
    let r = w.read(&d.file("a.jpg"), 100, false, VIEW_PIXELS).unwrap();
    assert_eq!((r.pic.w, r.pic.h, r.full), (100, 50, (1000, 500)));
    let r = w.read(&d.file("a.jpg"), 100, true, VIEW_PIXELS).unwrap();
    assert_eq!((r.pic.w, r.pic.h), (200, 100));
    assert_eq!(corners(&r.pic), "rgbw");
    let r = w.read(&d.file("a.jpg"), 0, false, 5000).unwrap();
    assert_eq!((r.pic.w, r.pic.h, r.full), (100, 50, (1000, 500)));
}

#[test]
fn orientation_is_honoured() {
    let d = Folder::new("orientation");
    // what a viewer has to show for each orientation of the same pixels
    for (o, want) in [(1, "rgbw"), (2, "grwb"), (3, "wbgr"), (4, "bwrg"), (5, "rbgw"), (6, "brwg"), (7, "wgbr"), (8, "gwrb")] {
        let f = d.file(&format!("{o}.jpg"));
        camera_jpeg(&f, o);
        let p = read(&f);
        assert_eq!(corners(&p), want, "{o}");
        assert_eq!((p.w, p.h), if o < 5 { (320, 200) } else { (200, 320) });
    }
    // turned in the file without decoding it
    let f = d.file("1.jpg");
    let before = std::fs::read(&f).unwrap();
    let after = exif::turn_jpeg(before.clone(), 1).unwrap();
    assert_eq!(before.iter().zip(&after).filter(|(a, b)| a != b).count(), 1);
    std::fs::write(&f, after).unwrap();
    assert_eq!(corners(&read(&f)), "brwg");
    // and one that has no EXIF at all
    write(&quarters(320, 200), &f);
    std::fs::write(&f, exif::turn_jpeg(std::fs::read(&f).unwrap(), 3).unwrap()).unwrap();
    assert_eq!(corners(&read(&f)), "gwrb");
}

#[test]
fn camera_information() {
    let d = Folder::new("info");
    let f = d.file("a.jpg");
    camera_jpeg(&f, 6);
    let i = Wic::new().unwrap().info(&f).unwrap();
    assert_eq!((i.maker.as_deref(), i.model.as_deref(), i.size), (Some("ACME"), Some("Pixie 9"), (200, 320)));
    assert!((i.exposure.unwrap() - 1.0 / 125.0).abs() < 1e-6);
    assert_eq!(files::date_text(i.taken.unwrap()), "12 June 2024, 14:33");
    assert_eq!(crate::library::photo_date(&f).map(files::date_text).as_deref(), Some("12 June 2024, 14:33"));
}

#[test]
fn saving_keeps_the_information_and_is_upright() {
    let d = Folder::new("save");
    let f = d.file("a.jpg");
    camera_jpeg(&f, 6);
    let mut e = Edit::new((200, 320));
    e.rotate(true);
    let copy = d.file("copy.jpg");
    assert_eq!(crate::ui::save_edit(&f, &copy, Format::Jpeg, &e), Ok(true));
    let p = read(&copy);
    assert_eq!((p.w, p.h, corners(&p).as_str()), (320, 200, "wbgr"));
    let raw = std::fs::read(&copy).unwrap();
    assert_eq!(exif::read(&raw).unwrap().orientation, Some(1));
    let i = Wic::new().unwrap().info(&copy).unwrap();
    assert_eq!((i.maker.as_deref(), i.model.as_deref()), (Some("ACME"), Some("Pixie 9")));
    assert!(i.taken.is_some() && i.exposure.is_some());
    // over the original
    assert_eq!(crate::ui::save_edit(&f, &f, Format::Jpeg, &e), Ok(true));
    assert_eq!(corners(&read(&f)), "wbgr");
    // to another format
    assert_eq!(crate::ui::save_edit(&copy, &d.file("c.png"), Format::Png, &Edit::new((320, 200))), Ok(true));
    assert_eq!(corners(&read(&d.file("c.png"))), "wbgr");
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 3, "no temporary files left");
}

#[test]
fn a_failed_save_leaves_the_original() {
    let d = Folder::new("failed");
    let f = d.file("a.png");
    write(&quarters(40, 40), &f);
    let before = std::fs::read(&f).unwrap();
    // the edit was made of a picture with another size
    assert!(crate::ui::save_edit(&f, &f, Format::Png, &Edit::new((41, 40))).is_err());
    assert_eq!(std::fs::read(&f).unwrap(), before);
    // a file that can't be replaced
    let mut p = std::fs::metadata(&f).unwrap().permissions();
    p.set_readonly(true);
    std::fs::set_permissions(&f, p.clone()).unwrap();
    let r = crate::ui::save_edit(&f, &f, Format::Png, &Edit::new((40, 40)));
    assert!(r.is_err());
    assert_eq!(std::fs::read(&f).unwrap(), before);
    assert_eq!(std::fs::read_dir(&d.0).unwrap().count(), 1);
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(false);
    std::fs::set_permissions(&f, p).unwrap();
}

/// A GIF with 4 colors (black, red, green, blue); each frame is a filled rectangle.
fn gif(w: u8, h: u8, frames: &[([u8; 4], u8, u8)]) -> Vec<u8> {
    let mut d = b"GIF89a".to_vec();
    d.extend([w, 0, h, 0, 0x81, 0, 0]);
    d.extend([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
    for ([x, y, fw, fh], color, disposal) in frames {
        d.extend([0x21, 0xF9, 4, disposal << 2, 5, 0, 0, 0]);
        d.extend([0x2C, *x, 0, *y, 0, *fw, 0, *fh, 0, 0, 2]);
        // 3-bit codes: clear before every pixel keeps them at that length
        let (mut acc, mut bits, mut data) = (0u32, 0, vec![]);
        let mut put = |c: u32| {
            acc |= c << bits;
            bits += 3;
            while bits >= 8 {
                data.push(acc as u8);
                acc >>= 8;
                bits -= 8;
            }
        };
        for _ in 0..*fw as u32 * *fh as u32 {
            put(4);
            put(*color as u32);
        }
        put(5);
        put(0);
        put(0);
        assert!(data.len() < 256);
        d.push(data.len() as u8);
        d.extend(data);
        d.push(0);
    }
    d.push(0x3B);
    d
}

#[test]
fn animated_gif() {
    let d = Folder::new("gif");
    let f = d.file("a.gif");
    // red everywhere; a green corner that is then cleared; a blue one that goes back
    std::fs::write(&f, gif(8, 8, &[([0, 0, 8, 8], 1, 1), ([0, 0, 4, 4], 2, 2), ([4, 4, 4, 4], 3, 3), ([0, 4, 1, 1], 2, 1)])).unwrap();
    let mut seen = vec![];
    crate::work::play_once(&f, |p| seen.push([p.px[0], p.px[7], p.px[63], p.px[4 * 8]])).unwrap();
    let (r, g, b) = (0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF);
    assert_eq!(seen, [[r, r, r, r], [g, r, r, r], [0, r, b, r], [0, r, r, g]]);
}

#[test]
fn damaged_files() {
    let d = Folder::new("damaged");
    write(&quarters(300, 200), &d.file("a.jpg"));
    write(&quarters(300, 200), &d.file("a.png"));
    write(&quarters(30, 20), &d.file("a.tif"));
    write(&quarters(30, 20), &d.file("a.bmp"));
    std::fs::write(d.file("a.gif"), gif(8, 8, &[([0, 0, 8, 8], 1, 1), ([0, 0, 4, 4], 2, 2)])).unwrap();
    let w = Wic::new().unwrap();
    for name in ["a.jpg", "a.png", "a.tif", "a.bmp", "a.gif"] {
        let good = std::fs::read(d.file(name)).unwrap();
        let bad = d.file(&format!("bad-{name}"));
        let mut seed = 7u32;
        for round in 0..60 {
            let mut x = good.clone();
            if round % 3 == 0 {
                x.truncate(good.len() * round / 60);
            } else {
                for _ in 0..4 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let at = seed as usize % if round % 2 == 0 { x.len() } else { x.len().min(80) };
                    x[at] = (seed >> 24) as u8;
                }
            }
            std::fs::write(&bad, &x).unwrap();
            // an error or a picture, but no crash and no giant buffer
            if let Ok(r) = w.read(&bad, 0, false, VIEW_PIXELS) {
                assert!(r.pic.px.len() as u64 <= VIEW_PIXELS + 100_000);
            }
            let _ = w.info(&bad);
            let _ = crate::work::play_once(&bad, |_| {});
        }
    }
    std::fs::write(d.file("empty.jpg"), "").unwrap();
    assert!(w.read(&d.file("empty.jpg"), 0, false, VIEW_PIXELS).is_err());
    let e = w.read(&d.file("missing.jpg"), 0, false, VIEW_PIXELS).err().unwrap();
    assert_eq!(e.0, "The file isn't there any more.");
}

#[test]
fn missing_codecs_are_named() {
    let d = Folder::new("codec");
    for (name, want) in [("a.webp", "Webp Image Extensions"), ("a.heic", "HEIF Image Extensions"), ("a.cr2", "Raw Image Extension")] {
        std::fs::write(d.file(name), "this is not a picture at all, whatever it is called").unwrap();
        let e = Wic::new().unwrap().read(&d.file(name), 0, false, VIEW_PIXELS).err().unwrap();
        assert!(e.0.contains(want), "{}", e.0);
    }
}

// ---- the window ----

fn window(d: &Folder) -> Ui {
    let mut ui = Ui::new(&HashMap::new());
    ui.quiet = true;
    ui.look.dpi = 96;
    ui.favorites.clear();
    ui.begin(Some(d.0.clone()));
    shot::settle(&mut ui, 1200, 800, 300);
    ui
}

#[test]
fn from_gallery_to_saved_copy() {
    let d = Folder::new("window");
    for i in [1, 2, 10] {
        camera_jpeg(&d.file(&format!("p{i}.jpg")), 1);
    }
    std::fs::write(d.file("broken.png"), "x").unwrap();
    let mut ui = window(&d);
    assert_eq!(ui.gallery.list().len(), 4);
    // search
    ui.gallery.query = "P1".into();
    ui.gallery.arrange(&ui.favorites.clone());
    assert_eq!(ui.gallery.list().len(), 2);
    ui.click(Hit::ClearSearch);
    // selection
    ui.click(Hit::Check(0));
    ui.click(Hit::Cell(2));
    assert_eq!(ui.gallery.selected.len(), 2);
    ui.key(0x1B, false, false);
    assert!(ui.gallery.selected.is_empty());
    // open a file: its folder in Explorer's order
    ui.open_file(&d.file("p2.jpg"));
    shot::settle(&mut ui, 1200, 800, 300);
    assert_eq!(ui.screen, Screen::Viewer);
    let names: Vec<String> = ui.viewer.list.iter().map(|i| files::name(&i.path)).collect();
    assert_eq!(names, ["broken.png", "p1.jpg", "p2.jpg", "p10.jpg"]);
    assert_eq!(ui.viewer.at, 2);
    assert!(ui.viewer.picture().is_some());
    ui.key(0x27, false, false);
    assert_eq!(ui.viewer.at, 3);
    ui.key(0x27, false, false);
    // a broken file says so, and the next one still opens
    shot::settle(&mut ui, 1200, 800, 300);
    assert!(ui.viewer.picture().is_none());
    assert!(ui.at(600, 450).is_some());
    ui.key(0x27, false, false);
    shot::settle(&mut ui, 1200, 800, 300);
    assert!(ui.viewer.picture().is_some());
    // edit
    ui.key(0x45, true, false);
    assert_eq!(ui.screen, Screen::Editor);
    shot::draw(&mut ui, 1200, 800);
    ui.click(Hit::TurnRight);
    ui.click(Hit::Filter(4));
    let e = ui.editor.as_ref().unwrap();
    assert!(e.changed());
    assert_eq!(e.history.now.output(), (200, 320));
    ui.click(Hit::Undo);
    ui.click(Hit::Redo);
    ui.save_to(d.file("p1 (edited).jpg"));
    shot::settle(&mut ui, 1200, 800, 700);
    assert_eq!(ui.screen, Screen::Viewer);
    assert_eq!(files::name(&ui.viewer.item().unwrap().path), "p1 (edited).jpg");
    let p = read(&d.file("p1 (edited).jpg"));
    assert_eq!((p.w, p.h), (200, 320));
    assert!(p.px[0] >> 16 & 255 == p.px[0] & 255, "black and white");
}

#[test]
fn a_library_of_tens_of_thousands() {
    let d = Folder::new("large");
    camera_jpeg(&d.file("a.jpg"), 1);
    let mut ui = window(&d);
    let one = ui.gallery.list()[0].clone();
    let items: Vec<files::Item> = (0..60_000).map(|i| files::Item { path: d.file(&format!("x{i}.jpg")), date: i as i64 * 7000, ..one.clone() }).collect();
    let t = std::time::Instant::now();
    ui.gallery.replace_items(items, &ui.favorites.clone());
    let arranged = t.elapsed();
    let t = std::time::Instant::now();
    for i in 0..20 {
        ui.gallery.scroll = i * 90_000;
        shot::draw(&mut ui, 1200, 800);
    }
    let frame = t.elapsed() / 20;
    println!("60000 pictures: arranged in {arranged:?}, a screen drawn in {frame:?}");
    assert!(arranged.as_millis() < 3000 && frame.as_millis() < 300);
    assert_eq!(ui.gallery.list().len(), 60_000);
}

#[test]
fn sliders_and_lines_with_the_mouse() {
    let d = Folder::new("mouse");
    write(&quarters(800, 600), &d.file("a.png"));
    let mut ui = window(&d);
    ui.open_file(&d.file("a.png"));
    shot::settle(&mut ui, 1200, 800, 300);
    ui.open_editor();
    ui.click(Hit::Tab(3));
    shot::draw(&mut ui, 1200, 800);
    ui.drag_for_test((300, 300), (500, 400));
    let e = ui.editor.as_ref().unwrap();
    assert_eq!(e.history.now.strokes.len(), 1);
    assert!(e.history.now.strokes[0].points.len() >= 2);
    // the eraser takes it away, and undo brings it back
    ui.click(Hit::Tool(2));
    ui.drag_for_test((400, 350), (401, 350));
    assert!(ui.editor.as_ref().unwrap().history.now.strokes.is_empty());
    ui.key(0x5A, true, false);
    assert_eq!(ui.editor.as_ref().unwrap().history.now.strokes.len(), 1);
    // a corner of the frame
    ui.click(Hit::Tab(0));
    shot::draw(&mut ui, 1200, 800);
    let corner = ui.place_of(Hit::Handle(-1, -1)).unwrap();
    ui.drag_for_test(corner, (corner.0 + 100, corner.1 + 100));
    let (w, h) = ui.editor.as_ref().unwrap().history.now.output();
    assert!(w < 760 && h < 560, "{w} {h}");
    // the whole width of a slider
    ui.click(Hit::Tab(1));
    shot::draw(&mut ui, 1200, 800);
    let s = ui.place_of(Hit::Slider(1)).unwrap();
    ui.drag_for_test(s, (s.0 + 1000, s.1));
    assert_eq!(ui.editor.as_ref().unwrap().history.now.adjust[0], 100);
}

/// Reads every file of a folder: RP_FILES=<folder>
#[test]
#[ignore]
fn read_a_folder() {
    let Some(dir) = std::env::var_os("RP_FILES") else { return };
    let w = Wic::new().unwrap();
    for i in files::neighbours(Path::new(&dir)) {
        let t = std::time::Instant::now();
        match w.read(&i.path, 2560, false, EDIT_PIXELS) {
            Ok(r) => println!("{}: {:?} from {:?}, {} frames, {}, {:?}", files::name(&i.path), (r.pic.w, r.pic.h), r.full, r.frames, corners(&r.pic), t.elapsed()),
            Err(e) => println!("{}: {}", files::name(&i.path), e.0),
        }
        println!("    {:?}", w.info(&i.path));
    }
}

/// Plays a video without sound: RP_VIDEO=<file>
#[test]
#[ignore]
fn play_a_video() {
    use crate::video::{Command, Player};
    let Some(file) = std::env::var_os("RP_VIDEO") else { return };
    let (tx, rx) = std::sync::mpsc::channel();
    let p = Player::start(crate::work::Post { tx, hwnd: 0 }, file.into(), (640, 480), 0.0, true, true);
    let mut frames = 0;
    let t = std::time::Instant::now();
    while t.elapsed().as_secs() < 3 {
        if rx.recv_timeout(std::time::Duration::from_millis(100)).is_ok() {
            frames += p.shared.frame.lock().unwrap().is_some() as u32;
        }
    }
    println!("{frames} updates: {:?}", p.shared.state.lock().unwrap());
    p.send(Command::Pause);
    p.send(Command::Seek(1.0));
    std::thread::sleep(std::time::Duration::from_millis(700));
    println!("after a jump to 1 s: {:?}", p.shared.state.lock().unwrap());
    let frame = p.shared.frame.lock().unwrap().clone();
    if let (Some(f), Some(out)) = (frame, std::env::var_os("RP_OUT")) {
        println!("{}x{} {}", f.w, f.h, corners(&f));
        shot::save(&f, Path::new(&out)).unwrap();
    }
}
