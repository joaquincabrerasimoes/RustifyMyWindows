//! Integration tests for the transfer engine and FTP client.
//! The FTP test needs a server: set BS_FTP_URL=ftp://user:pass@127.0.0.1:2121/
use crate::transfer::{self, Ep, Op, Policy};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("bs_test_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// Deterministic pseudo-random bytes.
fn data(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let mut v = Vec::with_capacity(len);
    while v.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.truncate(len);
    v
}

fn make_tree(root: &Path, big: usize) {
    std::fs::create_dir_all(root.join("sub/deeper")).unwrap();
    std::fs::create_dir_all(root.join("empty dir")).unwrap();
    for i in 0..150u64 {
        let dir = match i % 3 {
            0 => root.to_path_buf(),
            1 => root.join("sub"),
            _ => root.join("sub/deeper"),
        };
        std::fs::write(dir.join(format!("file {i}.bin")), data(i, (i as usize * 997) % 70_000)).unwrap();
    }
    if big > 0 {
        std::fs::write(root.join("big.bin"), data(999, big)).unwrap();
    }
}

fn compare_trees(a: &Path, b: &Path) -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(a).unwrap() {
        let e = e.unwrap();
        let other = b.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            assert!(other.is_dir(), "missing dir {other:?}");
            n += compare_trees(&e.path(), &other);
        } else {
            let x = std::fs::read(e.path()).unwrap();
            let y = std::fs::read(&other).unwrap_or_else(|_| panic!("missing file {other:?}"));
            assert!(x == y, "content differs: {other:?}");
            n += 1;
        }
    }
    n
}

fn wait(job: &transfer::Job, secs: u64) {
    let t = Instant::now();
    while !job.is_finished() {
        assert!(t.elapsed().as_secs() < secs, "transfer timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
    let errs = job.errors.lock().unwrap().clone();
    assert!(errs.is_empty(), "transfer errors: {errs:?}");
}

fn s(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

#[test]
fn local_copy_parallel_and_chunked() {
    crate::config::get().transfer_threads = 8;
    let root = scratch("copy");
    let src = root.join("src tree");
    let dst = root.join("dst");
    std::fs::create_dir_all(&dst).unwrap();
    make_tree(&src, 80 * 1024 * 1024 + 12345); // > 64 MB: copied in parallel 16 MB chunks
    let t = Instant::now();
    let job = transfer::start(Op::Copy, vec![Ep::Local(s(&src))], Some(Ep::Local(s(&dst))), Policy::Replace);
    wait(&job, 180);
    let n = compare_trees(&src, &dst.join("src tree"));
    assert_eq!(n, 151);
    assert!(dst.join("src tree/empty dir").is_dir());
    eprintln!("copied {n} files ({} MB) in {:?}", job.total_bytes.load(std::sync::atomic::Ordering::Relaxed) / 1_048_576, t.elapsed());
    // Copy again with KeepBoth: the existing folder gets merged, files get "(2)" names.
    let job = transfer::start(Op::Copy, vec![Ep::Local(s(&src.join("file 0.bin")))], Some(Ep::Local(s(&dst.join("src tree")))), Policy::KeepBoth);
    wait(&job, 60);
    let entries: Vec<String> = std::fs::read_dir(dst.join("src tree")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    assert!(entries.iter().any(|n| n.starts_with("file 0") && n != "file 0.bin"), "keep-both copy missing: {entries:?}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn local_move_and_delete() {
    let root = scratch("move");
    let src = root.join("a");
    make_tree(&src, 0);
    let dst = root.join("b");
    std::fs::create_dir_all(&dst).unwrap();
    let job = transfer::start(Op::Move, vec![Ep::Local(s(&src))], Some(Ep::Local(s(&dst))), Policy::Ask);
    wait(&job, 60);
    assert!(!src.exists(), "source should be gone after move");
    assert!(dst.join("a/sub/deeper").is_dir());
    let job = transfer::start(Op::Delete, vec![Ep::Local(s(&dst.join("a")))], None, Policy::Ask);
    wait(&job, 60);
    assert!(!dst.join("a").exists(), "deleted tree still exists");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn ftp_roundtrip() {
    let Ok(url) = std::env::var("BS_FTP_URL") else {
        eprintln!("BS_FTP_URL not set; skipping FTP test");
        return;
    };
    let (id, base) = crate::ftp::from_url(&url).expect("bad url");
    let root = scratch("ftp");
    let src = root.join("up");
    make_tree(&src, 3 * 1024 * 1024);
    let remote = crate::ftp::join(&base, &format!("bs_test_{}", std::process::id()));
    crate::ftp::with_conn(&id, |c| c.mkdir(&remote)).expect("mkdir");
    // upload (multithreaded, one connection per worker)
    let job = transfer::start(Op::Copy, vec![Ep::Local(s(&src))], Some(Ep::Ftp(id.clone(), remote.clone())), Policy::Replace);
    wait(&job, 180);
    // listing works and sees the folder
    let list = crate::ftp::with_conn(&id, |c| c.list(&crate::ftp::join(&remote, "up"))).expect("list");
    assert!(list.iter().any(|e| e.name == "sub"), "remote listing lacks 'sub'");
    // download back and compare
    let back = root.join("down");
    std::fs::create_dir_all(&back).unwrap();
    let job = transfer::start(Op::Copy, vec![Ep::Ftp(id.clone(), crate::ftp::join(&remote, "up"))], Some(Ep::Local(s(&back))), Policy::Replace);
    wait(&job, 180);
    let n = compare_trees(&src, &back.join("up"));
    assert_eq!(n, 151);
    // rename + delete on the server
    crate::ftp::with_conn(&id, |c| c.rename(&crate::ftp::join(&remote, "up/big.bin"), &crate::ftp::join(&remote, "up/big2.bin"))).expect("rename");
    let job = transfer::start(Op::Delete, vec![Ep::Ftp(id.clone(), remote.clone())], None, Policy::Ask);
    wait(&job, 120);
    let gone = crate::ftp::with_conn(&id, |c| c.list(&remote));
    assert!(gone.is_err() || gone.unwrap().is_empty(), "remote folder not deleted");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn vfs_loc_parsing() {
    use crate::vfs::Loc;
    assert_eq!(Loc::parse("C:\\Windows"), Some(Loc::Local("C:\\Windows".into())));
    assert_eq!(Loc::parse("shell:thispc"), Some(Loc::ThisPc));
    assert!(matches!(Loc::parse("\\\\server"), Some(Loc::Server(_))));
    assert!(matches!(Loc::parse("\\\\server\\share\\dir"), Some(Loc::Local(_))));
    assert!(matches!(Loc::parse("ftp://anonymous@example.com/pub"), Some(Loc::Ftp(_, _))));
    let l = Loc::Local("C:\\Windows\\System32".into());
    assert_eq!(l.parent(), Some(Loc::Local("C:\\Windows".into())));
}

// ------------------------------------------------------------------ benchmarks
// cargo test --release -- --ignored --nocapture bench_

fn list_count(path: &str) -> usize {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut n = 0;
    crate::vfs::list(&crate::vfs::Loc::Local(path.into()), &cancel, &mut |v| n += v.len()).unwrap();
    n
}

#[test]
#[ignore]
fn bench_listing() {
    for dir in [r"C:\Windows\System32", r"C:\Windows\WinSxS"] {
        list_count(dir); // warm the cache
        let t = Instant::now();
        let mut n = 0;
        for _ in 0..5 {
            n = list_count(dir);
        }
        eprintln!("BENCH list {dir}: {n} items in {:?} (avg of 5)", t.elapsed() / 5);
    }
}

/// Copies BS_BENCH_SRC into a fresh folder and prints the time.
#[test]
#[ignore]
fn bench_copy() {
    let Ok(src) = std::env::var("BS_BENCH_SRC") else { return };
    let dst = std::env::var("BS_BENCH_DST").unwrap();
    if let Ok(t) = std::env::var("BS_BENCH_THREADS") {
        crate::config::get().transfer_threads = t.parse().unwrap();
    }
    let _ = std::fs::remove_dir_all(&dst);
    std::fs::create_dir_all(&dst).unwrap();
    let t = Instant::now();
    let job = transfer::start(Op::Copy, vec![Ep::Local(src.clone())], Some(Ep::Local(dst.clone())), Policy::Replace);
    wait(&job, 600);
    let el = t.elapsed();
    let mb = job.total_bytes.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1_048_576.0;
    eprintln!("BENCH copy {mb:.0} MB, {} files in {el:?} = {:.0} MB/s", job.total_files.load(std::sync::atomic::Ordering::Relaxed), mb / el.as_secs_f64());
}

// ------------------------------------------------------------------ sidebar / config

/// Apply the same edits the sidebar menus make, then check they survive a save + reload.
fn customized_config() -> crate::config::Config {
    use crate::config::*;
    let mut c = Config::default();
    // New custom section with items (folder, FTP server, network location)
    c.sections.push(SidebarSection {
        title: "Projects".into(),
        kind: SectionKind::Custom,
        collapsed: false,
        visible: true,
        items: vec![
            SidebarItem { label: "Windows".into(), target: r"C:\Windows".into() },
            SidebarItem { label: "Test FTP".into(), target: "ftp://testftp/".into() },
            SidebarItem { label: "Program files".into(), target: r"C:\Program Files".into() },
        ],
    });
    let last = c.sections.len() - 1;
    // Move section up to the top (Move section up, repeatedly)
    for i in (1..=last).rev() {
        c.sections.swap(i, i - 1);
    }
    c.sections[0].items.swap(1, 2); // Move item down
    c.sections[0].items[0].label = "Win dir".into(); // Rename item
    c.sections[1].title = "Favourites".into(); // Rename "Quick access"
    c.sections[1].collapsed = true; // Collapse
    if let Some(p) = c.sections.iter_mut().find(|s| s.title == "Places") {
        p.visible = false; // Hide section
    }
    c.ftp.push(FtpServerCfg { id: "testftp".into(), name: "Test FTP".into(), host: "127.0.0.1".into(), port: 2121, user: "tester".into(), pass: "s3cret".into(), path: "/".into() });
    c.netlocs.push(NetLocation { name: "Admin share".into(), path: r"\\localhost\C$".into() });
    c.sidebar_width = 260;
    c
}

#[test]
fn sidebar_config_roundtrip() {
    use crate::config::*;
    let c = customized_config();
    let text = serialize(&c);
    assert!(!text.contains("s3cret"), "FTP password must not be stored in clear text");
    let r = parse(&text);
    let titles: Vec<_> = r.sections.iter().map(|s| (s.title.as_str(), s.visible, s.collapsed)).collect();
    assert_eq!(titles, vec![("Projects", true, false), ("Favourites", true, true), ("Places", false, false), ("Cloud", true, false), ("Drives", true, false), ("Network", true, false)]);
    let items: Vec<_> = r.sections[0].items.iter().map(|i| (i.label.as_str(), i.target.as_str())).collect();
    assert_eq!(items, vec![("Win dir", r"C:\Windows"), ("Program files", r"C:\Program Files"), ("Test FTP", "ftp://testftp/")]);
    assert_eq!(r.sections[3].kind, SectionKind::Cloud);
    assert_eq!(r.sections[4].kind, SectionKind::Drives);
    assert_eq!(r.ftp[0].pass, "s3cret", "password decrypts back");
    assert_eq!(r.ftp[0].port, 2121);
    assert_eq!(r.netlocs[0].path, r"\\localhost\C$");
    assert_eq!(r.sidebar_width, 260);
}

/// Writes the customized config into BS_CONFIG_DIR (used by the UI check).
#[test]
#[ignore]
fn write_ui_config() {
    let dir = std::env::var("BS_CONFIG_DIR").expect("set BS_CONFIG_DIR");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(format!(r"{dir}\config.ini"), crate::config::serialize(&customized_config())).unwrap();
}

/// Map a drive letter through the same code as the "Map network drive" dialog,
/// check it is listed, browse it, then disconnect. Not persistent.
#[test]
#[ignore]
fn map_drive_roundtrip() {
    let share = std::env::var("BS_SHARE").unwrap_or(r"\\localhost\C$".into());
    let letter = *crate::vfs::free_drive_letters().last().expect("no free letter");
    crate::vfs::map_drive(Some(letter), &share, "", "", false, 0).expect("map");
    let listed = crate::vfs::mapped_drives();
    let ok = listed.iter().any(|m| m.local.eq_ignore_ascii_case(&format!("{letter}:")) && m.remote.eq_ignore_ascii_case(&share));
    let n = list_count(&format!("{letter}:\\"));
    let in_drives = crate::vfs::drives(false).iter().any(|d| d.root.starts_with(letter));
    crate::vfs::disconnect_drive(&format!("{letter}:"), true).expect("disconnect");
    let after = crate::vfs::mapped_drives().iter().any(|m| m.local.eq_ignore_ascii_case(&format!("{letter}:")));
    eprintln!("mapped {letter}: -> {share}: listed={ok} items={n} in_drives={in_drives} still_mapped_after_disconnect={after}");
    assert!(ok && n > 0 && in_drives && !after);
}

#[test]
#[ignore]
fn list_mapped_drives() {
    for m in crate::vfs::mapped_drives() {
        eprintln!("MAPPED {} -> {} connected={}", m.local, m.remote, m.connected);
    }
    for d in crate::vfs::drives(true) {
        eprintln!("DRIVE {} type={} label={:?} free={}GB total={}GB", d.root, d.dtype, d.label, d.free >> 30, d.total >> 30);
    }
}

#[test]
fn start_search_finds_programs_on_path() {
    use crate::startmenu::find_on_path;
    let np = find_on_path("notepad").expect("notepad.exe on PATH");
    assert!(np.to_lowercase().ends_with(r"\notepad.exe"), "{np}");
    assert!(find_on_path("cmd").is_some());
    assert!(find_on_path("definitely-not-a-program-xyz").is_none());
    assert!(find_on_path(r"c:\windows").is_none(), "paths are not program names");
    eprintln!("notepad -> {np}");
}

// ------------------------------------------------------------------ taskbar geometry

#[test]
fn popup_placement_on_every_edge() {
    use crate::config::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP};
    use crate::taskbar::place_popup;
    // 1920x1080 work area with the bar already excluded.
    let wa = crate::gfx::rc(0, 0, 1920, 1032);
    // Bottom bar: above the bar, centred on the button, clamped to the screen.
    assert_eq!(place_popup(&wa, EDGE_BOTTOM, 960, 1050, 400, 300, 10), (760, 1032 - 300 - 10));
    assert_eq!(place_popup(&wa, EDGE_BOTTOM, 20, 1050, 400, 300, 10), (10, 722));
    assert_eq!(place_popup(&wa, EDGE_BOTTOM, 1910, 1050, 400, 300, 10), (1920 - 400 - 10, 722));
    // Top bar: below it.
    let wa_top = crate::gfx::rc(0, 48, 1920, 1080);
    assert_eq!(place_popup(&wa_top, EDGE_TOP, 960, 20, 400, 300, 10), (760, 58));
    // Left bar: to its right, centred vertically on the button.
    let wa_left = crate::gfx::rc(52, 0, 1920, 1080);
    assert_eq!(place_popup(&wa_left, EDGE_LEFT, 26, 540, 400, 300, 10), (62, 390));
    assert_eq!(place_popup(&wa_left, EDGE_LEFT, 26, 5, 400, 300, 10), (62, 10));
    // Right bar: to its left.
    let wa_right = crate::gfx::rc(0, 0, 1868, 1080);
    assert_eq!(place_popup(&wa_right, EDGE_RIGHT, 1894, 1075, 400, 300, 10), (1868 - 400 - 10, 1080 - 300 - 10));
}

#[test]
fn preview_thumbnail_fit_and_scaling() {
    use crate::preview::{fit, scale_to_fit};
    let boxr = crate::gfx::rc(0, 0, 200, 100);
    // wide source: full width, centred vertically
    assert_eq!(fit(&boxr, 1920, 480), crate::gfx::rc(0, 25, 200, 75));
    // tall source: full height, centred horizontally
    assert_eq!(fit(&boxr, 500, 1000), crate::gfx::rc(75, 0, 125, 100));
    // never upscale a tiny source
    assert_eq!(fit(&boxr, 50, 20), crate::gfx::rc(75, 40, 125, 60));
    // cards fit -> no scaling; too many -> shrink, never below 35 %
    assert_eq!(scale_to_fit(3, 240, 4, 1000), 1.0);
    let k = scale_to_fit(6, 240, 4, 1000);
    assert!((6.0 * 240.0 * k + 20.0 - 1000.0).abs() < 1.0, "k={k}");
    assert_eq!(scale_to_fit(40, 240, 4, 1000), 0.35);
}

#[test]
fn short_date_without_year() {
    use crate::util::strip_year;
    assert_eq!(strip_year("dd/MM/yyyy"), "dd/MM");
    assert_eq!(strip_year("M/d/yyyy"), "M/d");
    assert_eq!(strip_year("yyyy-MM-dd"), "MM-dd");
    assert_eq!(strip_year("dd.MM.yy"), "dd.MM");
    assert_eq!(strip_year("d/yyyy/M"), "d/M");
}

#[test]
fn recording_bitrate_and_config() {
    use crate::capture::media::video_bitrate;
    // automatic: ~4 bits per pixel, clamped to 1..24 Mbit/s
    assert_eq!(video_bitrate(1920, 1080, 0), 1920 * 1080 * 4);
    assert_eq!(video_bitrate(320, 200, 0), 1_000_000);
    assert_eq!(video_bitrate(3440, 1440, 0), 19_814_400);
    assert_eq!(video_bitrate(7680, 4320, 0), 24_000_000);
    // explicit choice wins, whatever the size
    assert_eq!(video_bitrate(640, 360, 12), 12_000_000);
    assert_eq!(video_bitrate(640, 360, 500), 100_000_000);
    // defaults and round trip
    let d = crate::config::Config::default();
    assert!(d.rec_sys_audio && !d.rec_mic && d.rec_bitrate_mbps == 0);
    let mut c = d.clone();
    c.rec_sys_audio = false;
    c.rec_mic = true;
    c.rec_bitrate_mbps = 16;
    let back = crate::config::parse(&crate::config::serialize(&c));
    assert!(!back.rec_sys_audio && back.rec_mic && back.rec_bitrate_mbps == 16);
}

// ------------------------------------------------------------------ notification area arrangement

#[test]
fn tray_arrangement() {
    use crate::traydrag::{arrange, grid_index, insertion_index, move_key};
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<String>>();
    // arrival order a b c d e; user put c, a on the bar, d hidden
    let keys = ["a", "b", "c", "d", "e"];
    let (bar, hid) = arrange(&keys, &s(&["c", "a"]), &s(&["d"]), false);
    assert_eq!(bar, vec![2, 0, 1, 4], "saved order first, then new icons on the bar");
    assert_eq!(hid, vec![3]);
    let (bar, hid) = arrange(&keys, &s(&["c", "a"]), &s(&["d"]), true);
    assert_eq!(bar, vec![2, 0]);
    assert_eq!(hid, vec![3, 1, 4], "new icons hidden when asked");
    // saved keys of apps that are not running are simply skipped
    let (bar, _) = arrange(&["x"], &s(&["gone", "x"]), &[], false);
    assert_eq!(bar, vec![0]);

    // Drag b (shown by default, not saved) to the hidden flyout, first place.
    let (mut shown, mut hidden) = (s(&["c", "a"]), s(&["d"]));
    move_key(&mut shown, &mut hidden, "b", true, 0, &s(&["d"]));
    assert_eq!(hidden, s(&["b", "d"]));
    assert_eq!(shown, s(&["c", "a"]));
    // Reorder on the bar: e (unsaved, displayed last) moves between c and a.
    move_key(&mut shown, &mut hidden, "e", false, 1, &s(&["c", "a", "e"]));
    assert_eq!(shown, s(&["c", "e", "a"]));
    // Drop at the end of the bar.
    move_key(&mut shown, &mut hidden, "d", false, 99, &s(&["c", "e", "a"]));
    assert_eq!(shown, s(&["c", "e", "a", "d"]));
    assert_eq!(hidden, s(&["b"]));
    // Moving within the same list keeps the others' order.
    move_key(&mut shown, &mut hidden, "a", false, 0, &s(&["c", "e", "a", "d"]));
    assert_eq!(shown, s(&["a", "c", "e", "d"]));
    // Unsaved icons displayed in the target are saved around the drop.
    let (mut shown, mut hidden) = (vec![], vec![]);
    move_key(&mut shown, &mut hidden, "z", false, 1, &s(&["p", "q"]));
    assert_eq!(shown, s(&["p", "z", "q"]));

    // Drop positions.
    let row: Vec<crate::sys::RECT> = (0..3).map(|k| crate::gfx::rcw(100 + k * 28, 0, 28, 40)).collect();
    assert_eq!(insertion_index(&row, 90, 20, false), 0);
    assert_eq!(insertion_index(&row, 120, 20, false), 1);
    assert_eq!(insertion_index(&row, 500, 20, false), 3);
    let col: Vec<crate::sys::RECT> = (0..3).map(|k| crate::gfx::rcw(0, 100 + k * 28, 40, 28)).collect();
    assert_eq!(insertion_index(&col, 20, 130, true), 1);
    let grid: Vec<crate::sys::RECT> = (0..7).map(|k| crate::gfx::rcw(8 + (k % 5) * 40, 8 + (k / 5) * 40, 40, 40)).collect();
    assert_eq!(grid_index(&grid, 10, 20), 0);
    assert_eq!(grid_index(&grid, 40, 20), 1, "right half of the first cell");
    assert_eq!(grid_index(&grid, 50, 60), 6, "second row, second cell, right half");
    assert_eq!(grid_index(&grid, 190, 60), 7, "after the last icon");
    assert_eq!(grid_index(&grid, 10, 200), 7);
}

#[test]
fn tray_lists_in_config() {
    let mut c = crate::config::Config::default();
    c.tray_shown = vec![r"c:\program files\app\app.exe*1".into(), "{6f9a8c1e-0000-4000-8000-00000000000a}".into()];
    c.tray_hidden = vec![r"c:\x\y.exe*100".into()];
    c.tray_new_hidden = true;
    let back = crate::config::parse(&crate::config::serialize(&c));
    assert_eq!(back.tray_shown, c.tray_shown);
    assert_eq!(back.tray_hidden, c.tray_hidden);
    assert!(back.tray_new_hidden);
}

#[test]
fn packaged_app_links() {
    use crate::util::packaged_app_id;
    assert_eq!(packaged_app_id(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
    assert_eq!(packaged_app_id(r" SHELL:APPSFOLDER\A_b!C "), Some("A_b!C"));
    // desktop apps and other shell: links go through ShellExecute
    assert_eq!(packaged_app_id(r"shell:AppsFolder\Microsoft.Windows.Explorer"), None);
    assert_eq!(packaged_app_id(r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\x\app.exe"), None);
    assert_eq!(packaged_app_id(r"C:\Windows\notepad.exe"), None);
    assert_eq!(packaged_app_id("shell:AppsFolder\\"), None);
}


#[test]
fn control_panel_targets() {
    use crate::taskbar::opens_control_panel as cp;
    assert!(cp(r"shell:AppsFolder\Microsoft.Windows.ControlPanel"));
    assert!(cp(r"shell:AppsFolder\{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\control.exe"));
    assert!(cp("control"));
    assert!(cp(r"C:\Windows\System32\control.exe"));
    assert!(cp("control /name Microsoft.NetworkAndSharingCenter"));
    assert!(cp("shell:::{26EE0668-A00A-44D7-9371-BEB064C98683}"));
    assert!(!cp(r"C:\Windows\System32\notepad.exe"));
    assert!(!cp(r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
    assert!(!cp("controller.exe"));
}
