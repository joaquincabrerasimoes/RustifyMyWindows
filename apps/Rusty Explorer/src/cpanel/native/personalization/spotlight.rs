//! A new desktop picture every day, with its title and credit. The pictures are Bing's of the day
//! (its public list says which may be a wallpaper, and only those are used). Without a connection
//! it uses the ones Windows brings for its own Spotlight. Off until chosen; nothing is sent but the
//! request for the list and the picture. `<config>\spotlight` keeps the last ones.
use super::*;
use crate::json::{self, Json};

const LIST: &str = "https://www.bing.com/HPImageArchive.aspx?format=js&idx=0&n=8&mkt=en-US";
const SITE: &str = "https://www.bing.com";
/// Minutes between looks for a new picture.
pub const EVERY_MIN: u32 = 180;
const KEEP: usize = 8;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Pic {
    /// Its day (20260131), or the name of one of Windows' files.
    pub id: String,
    pub title: String,
    pub credit: String,
    /// Where to read more ("" = nowhere).
    pub link: String,
    /// Path on the site, or a local file.
    src: String,
}
fn dir() -> String {
    join_path(&config::config_dir(), "spotlight")
}
/// The picture shown now, and the newest one the timer has shown.
fn load() -> (Pic, String) {
    let (mut p, mut newest) = (Pic::default(), String::new());
    for l in std::fs::read_to_string(join_path(&dir(), "now.ini")).unwrap_or_default().lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        match k {
            "id" => p.id = v.into(),
            "title" => p.title = v.into(),
            "credit" => p.credit = v.into(),
            "link" => p.link = v.into(),
            "newest" => newest = v.into(),
            _ => {}
        }
    }
    (p, newest)
}
pub fn now() -> Pic {
    load().0
}
fn store(p: &Pic, newest: &str) {
    let line = |s: &str| s.replace(['\r', '\n'], " ");
    let _ = std::fs::write(join_path(&dir(), "now.ini"), format!("id={}\ntitle={}\ncredit={}\nlink={}\nnewest={newest}\n", p.id, line(&p.title), line(&p.credit), line(&p.link)));
}
/// The pictures of Bing's list that may be a wallpaper, newest first.
fn parse(text: &str) -> Vec<Pic> {
    let Ok(j) = json::parse(text) else { return vec![] };
    let one = |i: &Json| {
        let s = |k| i.str(k).unwrap_or_default().trim().to_string();
        let (id, base, link) = (s("startdate"), s("urlbase"), s("copyrightlink"));
        // both end up in a file name and an address
        let ok = i.bool("wp") && id.len() == 8 && id.bytes().all(|b| b.is_ascii_digit()) && base.starts_with("/th?id=") && !base.contains(char::is_whitespace);
        ok.then(|| Pic { id, title: s("title"), credit: s("copyright"), link: if link.starts_with("https://www.bing.com/") { link } else { String::new() }, src: base })
    };
    j.at("images").arr().iter().filter_map(one).collect()
}
/// The pictures Windows has for its own Spotlight, with what it says of them.
fn local() -> Vec<Pic> {
    let info = reg_get_string(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\DesktopSpotlight", "DefaultCreatives").and_then(|s| json::parse(&s).ok());
    let base = expand_env(r"%WINDIR%\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\DesktopSpotlight\Assets\Images");
    pictures_in(&base).into_iter().map(|f| {
        let name = file_name(&f).to_lowercase();
        // the entry that names this file
        let it = info.iter().flat_map(|j| j.arr()).find(|i| i.to_string().to_lowercase().contains(&name));
        let s = |k: &str| it.and_then(|i| i.at("ad").str(k)).unwrap_or_default().to_string();
        // "place\r\nowner\r\nwhat a right click does"
        let credit = s("iconHoverText").lines().take(2).map(str::trim).collect::<Vec<_>>().join(", ");
        Pic { id: name, title: s("title"), credit, link: String::new(), src: f }
    }).collect()
}
/// The one after `shown` in `list` (newest first), going back in time and around.
fn after<'a>(list: &'a [Pic], shown: &str) -> Option<&'a Pic> {
    let i = list.iter().position(|p| p.id == shown).map_or(0, |i| (i + 1) % list.len());
    list.get(i)
}
/// The picture's file, downloaded when it isn't there yet.
fn file(p: &Pic) -> Option<String> {
    if !p.src.starts_with("/th?id=") {
        return Some(p.src.clone());
    }
    let to = join_path(&dir(), &format!("{}.jpg", p.id));
    if path_exists(&to) {
        return Some(to);
    }
    // as large as there is, else full HD
    let data = ["_UHD.jpg", "_1920x1080.jpg"].iter().find_map(|s| crate::http::get(&format!("{SITE}{}{s}", p.src), &[]).ok().filter(|b| b.starts_with(&[0xff, 0xd8])))?;
    let part = format!("{to}.part");
    std::fs::write(&part, data).ok()?;
    std::fs::rename(&part, &to).ok()?;
    // only the last days stay
    let mut old: Vec<String> = std::fs::read_dir(dir()).into_iter().flatten().flatten().map(|e| e.path().display().to_string()).filter(|f| ext_of(f) == "jpg").collect();
    old.sort();
    let shown = wallpaper();
    for f in old.iter().rev().skip(KEEP).filter(|f| !same_path(f, &to) && !same_path(f, &shown)) {
        let _ = std::fs::remove_file(f);
    }
    Some(to)
}
/// Show today's picture if it hasn't been, or with `by_hand` another one. The caller has WALL.
pub fn next(by_hand: bool) -> bool {
    let _ = std::fs::create_dir_all(dir());
    let (shown, newest) = load();
    let online = crate::http::get(LIST, &[]).map(|b| parse(&String::from_utf8_lossy(&b))).unwrap_or_else(|e| {
        warn!("daily picture: {e}");
        vec![]
    });
    let today = online.first().map(|p| p.id.clone());
    if !by_hand && today.as_ref().is_some_and(|t| *t == newest) {
        return true;
    }
    if !by_hand && today.is_none() && !shown.id.is_empty() {
        // no connection: what is there stays
        return true;
    }
    let show = |p: &Pic, newest: &str| {
        let Some(f) = file(p) else { return false };
        let ok = show_picture(&f, fit_index());
        if ok {
            store(p, newest);
        }
        ok
    };
    let newest = today.unwrap_or(newest);
    let pick = if by_hand { after(&online, &shown.id) } else { online.first() };
    if pick.is_some_and(|p| show(p, &newest)) {
        return true;
    }
    after(&local(), &shown.id).is_some_and(|p| show(p, &newest))
}

pub fn rows() -> Vec<Row<'static>> {
    let p = now();
    let title = if p.title.is_empty() { tr!("Picture of the day").to_string() } else { p.title.clone() };
    let mut v = vec![Row::button(&title, if p.credit.is_empty() { tr!("Its name and credit aren't known") } else { &p.credit }, tr!("Show another"), |h| {
        work(h, move || {
            if !slideshow_next(true) {
                note(h, tr!("No picture could be downloaded. Check the internet connection."));
            }
        })
    }).sub()];
    if !p.link.is_empty() {
        v.push(Row { name: tr!("Learn more about this picture").into(), desc: String::new(), level: 1, kind: Kind::Nav(open(&p.link)) });
    }
    v.push(Row::para(tr!("A new picture every day, downloaded from Bing. The pictures may only be used as wallpaper.")));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spotlight_list() {
        let v = parse(r#"{"images":[
            {"startdate":"20260102","urlbase":"/th?id=OHR.A_EN-US1","copyright":"Place (\u00a9 Someone)","copyrightlink":"https://www.bing.com/search?q=a","title":"A","wp":true},
            {"startdate":"20260101","urlbase":"/th?id=OHR.B_EN-US1","copyright":"B","copyrightlink":"javascript:void(0)","title":"B","wp":false},
            {"startdate":"..\\..\\x1","urlbase":"/th?id=OHR.C","copyright":"","copyrightlink":"","title":"","wp":true},
            {"startdate":"20251231","urlbase":"/th?id=OHR.D_EN-US1","copyright":"D","copyrightlink":"javascript:void(0)","title":"D","wp":true}]}"#);
        assert_eq!(v.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["A", "D"]);
        assert_eq!(v[0].credit, "Place (\u{a9} Someone)");
        assert_eq!(v[1].link, "");
        assert_eq!(after(&v, "20260102").unwrap().title, "D");
        assert_eq!(after(&v, "20251231").unwrap().title, "A");
        assert_eq!(after(&v, "").unwrap().title, "A");
        assert!(after(&[], "x").is_none() && parse("<html>").is_empty());
    }
}
