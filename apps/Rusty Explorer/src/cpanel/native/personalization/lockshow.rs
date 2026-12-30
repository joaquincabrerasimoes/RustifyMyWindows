//! The lock screen's slideshow: the values Windows' own lock screen reads (SettingsHandlers_nt.dll
//! writes them, LockScreenContent.dll reads them). A folder is kept as its shell item list, in
//! text: its length (u32) and bytes, six bits a letter, the lowest bits first.
use super::*;

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn ILGetSize(pidl: *const c_void) -> u32;
}
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const MOST: usize = 10;
const SPI_SETSLIDESHOWLOCK: u32 = 0xA9;

fn to_text(b: &[u8]) -> String {
    let (mut out, mut bits, mut n) = (String::new(), 0u32, 0);
    for &x in b {
        bits |= (x as u32) << n;
        n += 8;
        while n >= 6 {
            out.push(LETTERS[(bits & 63) as usize] as char);
            bits >>= 6;
            n -= 6;
        }
    }
    if n > 0 {
        out.push(LETTERS[(bits & 63) as usize] as char);
    }
    out
}
fn from_text(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
    for c in s.trim().bytes() {
        bits |= (LETTERS.iter().position(|&l| l == c)? as u32) << n;
        n += 6;
        if n >= 8 {
            out.push(bits as u8);
            bits >>= 8;
            n -= 8;
        }
    }
    Some(out)
}
/// The item list in a value, if it is whole: every item inside it and the end mark last.
fn item_list(s: &str) -> Option<Vec<u8>> {
    let b = from_text(s)?;
    let len = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let p = b.get(4..4usize.checked_add(len)?)?;
    let mut i = 0;
    loop {
        let cb = u16::from_le_bytes([*p.get(i)?, *p.get(i + 1)?]) as usize;
        if cb == 0 {
            return Some(p.to_vec());
        }
        if cb < 2 {
            return None;
        }
        i += cb;
    }
}
fn folder_text(path: &str) -> Option<String> {
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(wz(path).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) != 0 || pidl.is_null() {
            return None;
        }
        let n = ILGetSize(pidl);
        let mut b = n.to_le_bytes().to_vec();
        b.extend_from_slice(std::slice::from_raw_parts(pidl as *const u8, n as usize));
        CoTaskMemFree(pidl);
        Some(to_text(&b))
    }
}
fn text_folder(s: &str) -> Option<String> {
    let p = item_list(s)?;
    let mut buf = [0u16; 1024];
    let ok = unsafe { SHGetPathFromIDListW(p.as_ptr() as *const c_void, buf.as_mut_ptr()) } != 0;
    ok.then(|| from_wz(&buf)).filter(|s| !s.is_empty())
}
/// The folders shown: Pictures until others are chosen.
pub fn folders() -> Vec<String> {
    if dword(LOCK, "SlideshowSourceDirectoriesSet", 0) == 0 {
        return known_folder(&folders::PICTURES).into_iter().collect();
    }
    (1..=MOST).filter_map(|i| reg_get_string(HKEY_CURRENT_USER, LOCK, &format!("SlideshowDirectoryPath{0}", i))).filter_map(|s| text_folder(&s)).collect()
}
fn set_folders(v: &[String]) -> bool {
    let texts: Vec<String> = v.iter().filter_map(|f| folder_text(f)).take(MOST).collect();
    if texts.is_empty() {
        return false;
    }
    for i in 1..=MOST {
        reg_delete_value(HKEY_CURRENT_USER, LOCK, &format!("SlideshowDirectoryPath{0}", i));
    }
    texts.iter().enumerate().all(|(i, t)| reg_set_string(HKEY_CURRENT_USER, LOCK, &format!("SlideshowDirectoryPath{0}", i + 1), t)) && set_dword(LOCK, "SlideshowSourceDirectoriesSet", 1)
}
pub fn on() -> bool {
    dword(LOCK, "SlideshowEnabled", 0) == 1
}
pub fn not_allowed() -> bool {
    reg_get_dword(HKEY_LOCAL_MACHINE, r"Software\Policies\Microsoft\Windows\Personalization", "NoLockScreenSlideshow") == Some(1)
}
fn auto_lock(on: bool) {
    unsafe { SystemParametersInfoW(SPI_SETSLIDESHOWLOCK, on as u32, std::ptr::null_mut(), 1) };
}
pub fn stop() {
    if on() {
        set_dword(LOCK, "SlideshowEnabled", 0);
        auto_lock(false);
    }
}
/// The lock screen shows the slideshow only without a screen saver, so that is asked first.
pub fn choose_it(hwnd: HWND) {
    if !screen_saver().is_empty() {
        if !dialogs::confirm(hwnd, tr!("Lock screen slideshow"), tr!("The slideshow can't be shown while there is a screen saver. Turn the screen saver off?")) {
            return;
        }
        reg_delete_value(HKEY_CURRENT_USER, DESKTOP, "SCRNSAVE.EXE");
        spi_set(hwnd, 0x11 /*SPI_SETSCREENSAVEACTIVE*/, 0);
    }
    let ok = (dword(LOCK, "SlideshowSourceDirectoriesSet", 0) != 0 || set_folders(&folders())) && set_dword(CDM, "RotatingLockScreenEnabled", 0) && set_dword(LOCK, "SlideshowEnabled", 1);
    save(hwnd, ok);
    if ok {
        let lock = dword(LOCK, "SlideshowAutoLock", 1) != 0;
        work(hwnd, move || auto_lock(lock));
    }
}

pub fn rows() -> Vec<Row<'static>> {
    let v = folders();
    let mut out = vec![];
    if !screen_saver().is_empty() {
        out.push(Row::para(tr!("The slideshow isn't shown while there is a screen saver (below).")));
    }
    let only = v.len() < 2;
    for f in &v {
        let (all, f1) = (v.clone(), f.clone());
        let label = if only { tr!("Change") } else { tr!("Remove") };
        out.push(Row::button(f, if only { tr!("Album of the slideshow") } else { "" }, label, move |h| {
            if only {
                if let Some(f) = pick_files(h, tr!("Choose an album for the lock screen"), None, false).pop() {
                    save(h, set_folders(&[f]));
                }
            } else {
                save(h, set_folders(&all.iter().filter(|x| **x != f1).cloned().collect::<Vec<_>>()));
            }
        }).sub());
    }
    if v.len() < MOST {
        out.push(Row::button(tr!("Add an album for your slideshow"), tr!("A folder with pictures"), tr!("Browse"), move |h| {
            if let Some(f) = pick_files(h, tr!("Choose an album for the lock screen"), None, false).pop() {
                let mut v = v.clone();
                if !v.iter().any(|x| same_path(x, &f)) {
                    v.push(f);
                    save(h, set_folders(&v));
                }
            }
        }).sub());
    }
    out.push(Row::reg(tr!("Include camera roll folders from this PC and OneDrive"), "", LOCK, "SlideshowIncludeCameraRoll", 0, "").sub());
    out.push(Row::reg(tr!("Only use pictures that fit my screen"), "", LOCK, "SlideshowOptimizePhotoSelection", 1, "").sub());
    out.push(Row::reg(tr!("Play a slideshow when using battery power"), "", LOCK, "SlideshowEnabledOnBattery", 0, "").sub());
    out.push(Row::switch(tr!("When my PC is inactive, show lock screen instead of turning off the screen"), "", || dword(LOCK, "SlideshowAutoLock", 1) != 0, |on, h| {
        save(h, set_dword(LOCK, "SlideshowAutoLock", on as u32));
        work(h, move || auto_lock(on));
    }).sub());
    out.push(Row::reg_pick(tr!("Turn off screen after slideshow has played for"), "", LOCK, "SlideshowDuration", 0, &[(1_800_000, "30 minutes"), (3_600_000, "1 hour"), (10_800_000, "3 hours"), (0, "Don't turn off")], "").sub());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_folder_text() {
        // lowest bits first: 0x01 0x00 0x00 is B, A, A, A
        assert_eq!(to_text(&[1, 0, 0]), "BAAA");
        assert_eq!(to_text(&[0xff]), "/D");
        for n in 0..40u8 {
            let b: Vec<u8> = (0..n).map(|i| i.wrapping_mul(57) ^ 0xa5).collect();
            assert_eq!(from_text(&to_text(&b)).unwrap(), b);
        }
        let list = |p: &[u8]| to_text(&[&(p.len() as u32).to_le_bytes()[..], p].concat());
        let good = [5, 0, 1, 2, 3, 0, 0];
        assert_eq!(item_list(&list(&good)).unwrap(), good);
        // cut short, an item longer than the list, one that never moves on, other letters
        assert!(item_list(&list(&good[..5])).is_none());
        assert!(item_list(&list(&[200, 0, 1, 0, 0])).is_none());
        assert!(item_list(&list(&[1, 0, 0, 0])).is_none());
        assert!(item_list("BA*").is_none() && item_list("").is_none());
    }
}
