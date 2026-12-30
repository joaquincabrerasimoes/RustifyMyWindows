use super::make::{self, Kind};
use super::*;

fn scratch(name: &str) -> String {
    let d = format!("{}\\rusty-explorer-thumb-tests\\{name}", temp_dir());
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
/// A thread as in the helper process.
fn apart<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::spawn(|| {
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        f()
    })
    .join()
    .unwrap()
}
/// Left half red, right half blue.
fn halves(w: u32, h: u32) -> Vec<u8> {
    (0..w * h).flat_map(|i| if i % w < w / 2 { [0, 0, 255, 255] } else { [255, 0, 0, 255] }).collect()
}
fn near(p: u32, want: u32) -> bool {
    (0..3).all(|k| ((p >> (k * 8) & 255) as i32 - (want >> (k * 8) & 255) as i32).abs() < 24)
}

#[test]
fn pictures() {
    let d = scratch("pictures");
    apart(move || {
        for (name, w, h) in [("wide.jpg", 1200, 600), ("tall.png", 300, 900), ("small.png", 40, 20)] {
            let p = format!("{d}\\{name}");
            crate::capture::media::save_picture(&p, w, h, &halves(w, h)).unwrap();
            let t = make::make(&p, Kind::Picture, 256).unwrap();
            assert_eq!((t.w, t.h), fit(w as i32, h as i32, 256), "{name}");
            assert!(!t.alpha && near(t.px[2], 0xFF0000) && near(t.px[t.w as usize - 3], 0x0000FF), "{name}");
        }
        std::fs::write(format!("{d}\\bad.jpg"), b"\xFF\xD8\xFF\xE0 not a picture").unwrap();
        assert!(make::make(&format!("{d}\\bad.jpg"), Kind::Picture, 256).is_none());
        assert!(make::make(&format!("{d}\\none.jpg"), Kind::Picture, 256).is_none());
    });
}

#[test]
fn turned() {
    let px = vec![1, 2, 3, 4, 5, 6]; // 3 x 2
    let t = |n| make::oriented(3, 2, px.clone(), n);
    assert_eq!(t(1), (3, 2, px.clone()));
    assert_eq!(t(3), (3, 2, vec![6, 5, 4, 3, 2, 1]));
    assert_eq!(t(6), (2, 3, vec![4, 1, 5, 2, 6, 3])); // clockwise
    assert_eq!(t(8), (2, 3, vec![3, 6, 2, 5, 1, 4]));
    assert_eq!(t(2), (3, 2, vec![3, 2, 1, 6, 5, 4]));
}

/// A one-page PDF, 200 x 100 points, its left half red.
fn small_pdf() -> Vec<u8> {
    let draw = tr!("1 0 0 rg 0 0 100 100 re f");
    let parts = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Resources<<>>>>".to_string(),
        format!("<</Length {}>>stream\n{draw}\nendstream", draw.len()),
    ];
    let (mut s, mut at) = (String::from("%PDF-1.4\n"), vec![]);
    for (i, p) in parts.iter().enumerate() {
        at.push(s.len());
        s += &format!("{} 0 obj{p}endobj\n", i + 1);
    }
    let xref = s.len();
    s += "xref\n0 5\n0000000000 65535 f \n";
    at.iter().for_each(|a| s += &format!("{a:010} 00000 n \n"));
    s += &format!("trailer<</Size 5/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF");
    s.into_bytes()
}

#[test]
fn pdfs() {
    let d = scratch("pdfs");
    apart(move || {
        let p = format!("{d}\\page.pdf");
        std::fs::write(&p, small_pdf()).unwrap();
        match make::make(&p, Kind::Pdf, 256) {
            Some(t) => {
                assert_eq!((t.w, t.h, t.alpha), (256, 128, false));
                let row = 64 * 256;
                assert!(near(t.px[row + 60], 0xFF0000) && near(t.px[row + 200], 0xFFFFFF));
            }
            // a stripped-down Windows may lack the reader
            None => assert!(!path_exists(&expand_env(r"%WINDIR%\System32\Windows.Data.Pdf.dll"))),
        }
        std::fs::write(&p, b"%PDF-1.4 nothing").unwrap();
        assert!(make::make(&p, Kind::Pdf, 256).is_none());
    });
}

#[test]
fn kept_on_the_disk() {
    let d = scratch("kept");
    apart(move || {
        let key = Key::new("C:\\A.png", 5, 6, 256);
        let opaque = Thumb { w: 64, h: 32, px: vec![0xFF20_8040; 64 * 32], alpha: false };
        let clear = Thumb { w: 2, h: 1, px: vec![0x8040_2000, 0], alpha: true };
        assert!(host::load(&d, &key).is_none());
        host::store(&d, &key, &opaque);
        let t = host::load(&d, &key).unwrap();
        assert!((t.w, t.h, t.alpha) == (64, 32, false) && near(t.px[100], 0x208040));
        // another date is another picture; capitals are not another file
        assert!(host::load(&d, &Key::new("C:\\A.png", 7, 6, 256)).is_none());
        assert!(host::load(&d, &Key::new("c:\\a.PNG", 5, 6, 256)).is_some());
        let key = Key::new("b", 0, 0, 256);
        host::store(&d, &key, &clear);
        let t = host::load(&d, &key).unwrap();
        assert!(t.alpha && t.px[1] == 0 && t.px[0] >> 24 == 128 && near(t.px[0], 0x402000));
        host::tidy(&d, 1 << 20);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        host::tidy(&d, 1);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
    });
}

/// One at a time: BS_THUMBS=<folder>.
#[test]
#[ignore]
fn bench_thumbs() {
    let d = std::env::var("BS_THUMBS").unwrap();
    apart(move || {
        for gpu in [false, true] {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path().to_string_lossy().into_owned();
                let t0 = std::time::Instant::now();
                let t = match make::kind(&ext_of(file_name(&p))) {
                    Some(Kind::Video) => make::video(&p, 256, gpu),
                    Some(k) if !gpu => make::make(&p, k, 256),
                    _ => continue,
                };
                eprintln!("gpu {gpu:5} {:7.1} ms {} {}", t0.elapsed().as_secs_f64() * 1000.0, t.is_some(), file_name(&p));
            }
        }
    });
}
