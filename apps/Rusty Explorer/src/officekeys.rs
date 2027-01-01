//! The Office key of Microsoft's keyboards, which is Ctrl, Alt, Shift and Win together: alone it opens Microsoft 365,
//! with a letter one of its apps. Windows Explorer has these shortcuts, so they are ours to answer. Each one can open
//! another app (Control Panel > Rustify My Windows > Office shortcuts). The keyboard hook asks `key` and `find`, which
//! never wait for the config.
use crate::config::Config;
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub struct Shortcut {
    /// Its key in the config.
    pub id: &'static str,
    /// Its letter; 0 = the four keys alone.
    vk: u32,
    pub name: &'static str,
    /// Microsoft's program, as it is called in App Paths.
    exe: &'static str,
    /// What it is called among the installed apps.
    apps: &'static [&'static str],
    /// Apps of others that do the same: parts of their names.
    others: &'static [&'static str],
    /// When there is none of them.
    web: &'static str,
}
const fn s(id: &'static str, vk: u8, name: &'static str, exe: &'static str, apps: &'static [&'static str], others: &'static [&'static str], web: &'static str) -> Shortcut {
    Shortcut { id, vk: vk as u32, name, exe, apps, others, web }
}
pub const ALL: [Shortcut; 10] = [
    s("office", 0, "Microsoft 365", "", &["Microsoft 365 Copilot", "Microsoft 365 (Office)", "Microsoft 365", "Office"], &["LibreOffice", "OpenOffice", "ONLYOFFICE", "WPS Office"], "https://www.office.com"),
    s("w", b'W', "Word", "winword.exe", &["Word"], &["LibreOffice Writer", "OpenOffice Writer", "WPS Writer", "ONLYOFFICE"], "https://www.office.com/launch/word"),
    s("x", b'X', "Excel", "excel.exe", &["Excel"], &["LibreOffice Calc", "OpenOffice Calc", "WPS Spreadsheets", "ONLYOFFICE"], "https://www.office.com/launch/excel"),
    s("p", b'P', "PowerPoint", "powerpnt.exe", &["PowerPoint"], &["LibreOffice Impress", "OpenOffice Impress", "WPS Presentation", "ONLYOFFICE"], "https://www.office.com/launch/powerpoint"),
    s("o", b'O', "Outlook", "outlook.exe", &["Outlook", "Outlook (new)", "Outlook (classic)"], &["Thunderbird", "eM Client", "Mailspring"], "https://outlook.office.com"),
    s("t", b'T', "Teams", "", &["Microsoft Teams", "Teams"], &["Slack", "Zoom", "Discord"], "https://teams.microsoft.com"),
    s("d", b'D', "OneDrive", "", &["OneDrive"], &["Google Drive", "Dropbox", "Nextcloud"], "https://onedrive.live.com"),
    s("n", b'N', "OneNote", "onenote.exe", &["OneNote"], &["Obsidian", "Joplin", "Notion", "Evernote"], "https://www.onenote.com"),
    s("l", b'L', "LinkedIn", "", &["LinkedIn"], &[], "https://www.linkedin.com"),
    s("y", b'Y', "Viva Engage (Yammer)", "", &["Viva Engage", "Yammer"], &[], "https://engage.cloud.microsoft"),
];

/// Commands of the taskbar: this and the number in `ALL`.
pub const FIRST: usize = 130;
/// What a shortcut does is "<name>\t<target>" in the config; not there: automatic.
pub const NOTHING: &str = "none";

/// The ones that do something, a bit for each of `ALL`.
static ON: AtomicU32 = AtomicU32::new(0);
/// The four keys are down, and nothing else was pressed since.
static ARMED: AtomicBool = AtomicBool::new(false);

/// The config was read or changed.
pub fn set(c: &Config) {
    let mut on = 0;
    if c.office_keys {
        for i in 0..ALL.len() {
            if chosen(c, i).is_none_or(|(_, t)| t != NOTHING) {
                on |= 1 << i;
            }
        }
    }
    ON.store(on, Ordering::Relaxed);
}
/// The name and target the user chose.
pub fn chosen(c: &Config, i: usize) -> Option<(&str, &str)> {
    c.office_apps.iter().find(|x| x.0 == ALL[i].id).and_then(|x| x.1.split_once('\t'))
}
fn on(i: usize) -> bool {
    ON.load(Ordering::Relaxed) & (1 << i) != 0
}

fn held(k: i32) -> bool {
    unsafe { GetAsyncKeyState(k) < 0 }
}
/// Every key, from the keyboard hook. True when it was the last of the four.
pub fn key(vk: u32, down: bool) -> bool {
    let (ctrl, alt, shift, win) = (matches!(vk, 0x11 | 0xA2 | 0xA3), matches!(vk, 0x12 | 0xA4 | 0xA5), matches!(vk, 0x10 | 0xA0 | 0xA1), vk == VK_LWIN as u32 || vk == VK_RWIN as u32);
    if !(ctrl || alt || shift || win) {
        if down {
            ARMED.store(false, Ordering::SeqCst);
        }
        return false;
    }
    if !down {
        if ARMED.swap(false, Ordering::SeqCst) {
            unsafe { PostMessageW(crate::taskbar::primary(), crate::taskbar::WM_SHELL_CMD, FIRST, 0) };
        }
        return false;
    }
    // (a key that is held comes again and again: only its first time counts)
    let last = on(0)
        && !held(vk as i32)
        && (ctrl || held(VK_CONTROL))
        && (alt || held(VK_MENU))
        && (shift || held(VK_SHIFT))
        && (win || held(VK_LWIN as i32) || held(VK_RWIN as i32));
    if last {
        ARMED.store(true, Ordering::SeqCst);
    }
    last
}
/// The command of a key pressed with the four.
pub fn find(vk: u32) -> Option<usize> {
    ALL.iter().position(|x| x.vk != 0 && x.vk == vk).filter(|&i| on(i)).map(|i| FIRST + i)
}

/// On the taskbar's thread.
pub fn run(i: usize) {
    if i >= ALL.len() {
        return;
    }
    let c = crate::config::snapshot();
    match chosen(&c, i) {
        Some((_, NOTHING)) => {}
        Some((_, target)) => crate::taskbar::launch(target),
        None => automatic(i),
    }
}
/// Microsoft's app if it is here, else one that does the same, else its page in the browser.
fn automatic(i: usize) {
    let x = &ALL[i];
    if x.id == "d" {
        if let Ok(d) = std::env::var("OneDrive") {
            if is_dir(&d) {
                return crate::fm::open_window(crate::vfs::Loc::Local(d), None);
            }
        }
    }
    if !x.exe.is_empty() {
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let found = reg_get_string(root, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{}", x.exe), "");
            if let Some(p) = found.map(|p| expand_env(p.trim().trim_matches('"'))).filter(|p| path_exists(p)) {
                return crate::taskbar::launch(&p);
            }
        }
    }
    let apps = crate::startmenu::known();
    let own = x.apps.iter().find_map(|n| apps.iter().find(|a| a.name.eq_ignore_ascii_case(n)));
    match own.or_else(|| others(i, &apps).into_iter().next()) {
        Some(a) => crate::taskbar::launch(&a.parsing),
        None => crate::taskbar::launch(x.web),
    }
}
/// The installed apps that can take the place of Microsoft's.
pub fn others(i: usize, apps: &[crate::startmenu::App]) -> Vec<&crate::startmenu::App> {
    let mut out: Vec<&crate::startmenu::App> = vec![];
    for part in ALL[i].others {
        let part = part.to_lowercase();
        // (the shortest name: "LibreOffice" and not "LibreOffice Draw")
        let best = apps.iter().filter(|a| a.name.to_lowercase().contains(&part) && !a.name.to_lowercase().contains("uninstall")).min_by_key(|a| a.name.len());
        if let Some(a) = best.filter(|a| !out.iter().any(|o| o.parsing == a.parsing)) {
            out.push(a);
        }
    }
    out
}
/// The keys, as they are written.
pub fn keys(i: usize) -> String {
    match ALL[i].vk {
        0 => "Ctrl + Alt + Shift + Win".into(),
        k => format!("Ctrl + Alt + Shift + Win + {}", char::from_u32(k).unwrap_or('?')),
    }
}
/// What the button of a shortcut says.
pub fn label(c: &Config, i: usize) -> String {
    match chosen(c, i) {
        None => tr!("Automatic").into(),
        Some((_, NOTHING)) => tr!("Nothing").into(),
        Some((name, _)) => name.into(),
    }
}
pub fn choose(i: usize, what: Option<(String, String)>) {
    crate::config::update(|c| {
        c.office_apps.retain(|x| x.0 != ALL[i].id);
        if let Some((name, target)) = what {
            c.office_apps.push((ALL[i].id.into(), format!("{}\t{target}", name.replace('\t', " "))));
        }
    });
}
