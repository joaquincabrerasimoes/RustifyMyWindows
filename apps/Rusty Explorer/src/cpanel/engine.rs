//! Windows' settings, for the Settings pages of the Control Panel (pages.rs):
//! which pages there are and what is on them (settings.txt, read from Windows'
//! own Settings app), their texts, and the values.
//!
//! The values come from the helper process of host.rs. A setting whose handler
//! crashes it is left out and the helper starts again.
use crate::json::Json;
use crate::sys::*;
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::os::windows::process::CommandExt;
use std::sync::{Mutex, OnceLock};

/// Posted to the Control Panel window when values or texts arrived.
pub const WM_ENGINE: u32 = WM_APP + 49;

// ------------------------------------------------------------------ catalogue
pub enum Node {
    Group { id: &'static str, tpl: &'static str, kids: Vec<Node> },
    Setting(Item),
}
#[derive(Clone, Copy)]
pub struct Item {
    pub id: &'static str,
    pub tpl: &'static str,
    /// Only a text: nothing in Windows answers for it.
    pub text_only: bool,
    /// The page (by key) with the rest of this setting.
    pub more: &'static str,
    /// A page id or a web address it links to.
    pub link: &'static str,
}
pub struct PageDef {
    pub key: &'static str,
    pub id: &'static str,
    pub nodes: Vec<Node>,
}
pub struct Cat {
    pub id: &'static str,
    pub glyph: char,
    /// (page id, page key, glyph)
    pub pages: Vec<(&'static str, &'static str, char)>,
}
pub struct Catalogue {
    pub cats: Vec<Cat>,
    pub pages: Vec<PageDef>,
    uris: HashMap<&'static str, &'static str>,
    /// Sub-page -> (the page that opens it, the setting there).
    parents: HashMap<&'static str, (&'static str, &'static str)>,
}

pub fn catalogue() -> &'static Catalogue {
    static C: OnceLock<Catalogue> = OnceLock::new();
    C.get_or_init(|| parse(include_str!("settings.txt")))
}

fn parse(text: &'static str) -> Catalogue {
    let mut c = Catalogue { cats: vec![], pages: vec![], uris: HashMap::new(), parents: HashMap::new() };
    let lines: Vec<(usize, Vec<&'static str>)> = text.lines().filter(|l| !l.trim().is_empty()).map(|l| (l.len() - l.trim_start().len(), l.trim().split('|').collect())).collect();
    let glyph = |s: &str| u32::from_str_radix(s, 16).ok().and_then(char::from_u32).unwrap_or('\u{E713}');
    fn nodes(lines: &[(usize, Vec<&'static str>)], i: &mut usize, depth: usize) -> Vec<Node> {
        let mut out = vec![];
        while *i < lines.len() && lines[*i].0 == depth {
            let f = &lines[*i].1;
            let g = |n: usize| f.get(n).copied().unwrap_or("");
            *i += 1;
            match g(0) {
                "G" => {
                    let kids = nodes(lines, i, depth + 1);
                    out.push(Node::Group { id: g(1), tpl: g(2), kids });
                }
                "S" => out.push(Node::Setting(Item { id: g(1), tpl: g(2), text_only: g(3).contains('n'), more: g(4), link: g(5) })),
                _ => {}
            }
        }
        out
    }
    let mut i = 0;
    while i < lines.len() {
        let f = &lines[i].1;
        let g = |n: usize| f.get(n).copied().unwrap_or("");
        i += 1;
        match g(0) {
            "C" => c.cats.push(Cat { id: g(1), glyph: glyph(g(2)), pages: vec![] }),
            "L" => {
                let cat = c.cats.last_mut().unwrap();
                if !cat.pages.iter().any(|p| p.1 == g(2)) {
                    cat.pages.push((g(1), g(2), glyph(g(3))));
                }
            }
            "P" => {
                let (key, id) = (g(1), g(2));
                let nodes = nodes(&lines, &mut i, 1);
                c.pages.push(PageDef { key, id, nodes });
            }
            "U" => {
                c.uris.insert(g(1), g(2));
            }
            _ => {}
        }
    }
    // Windows splits Privacy in two groups with the security pages between them.
    if let Some(p2) = c.cats.iter().position(|x| x.id == "SettingsPageGroupPrivacy2") {
        let extra = c.cats.remove(p2).pages;
        if let Some(p) = c.cats.iter_mut().find(|x| x.id == "SettingsPageGroupPrivacy") {
            for e in extra {
                if !p.pages.iter().any(|x| x.1 == e.1) {
                    p.pages.push(e);
                }
            }
        }
    }
    let mut parents = HashMap::new();
    for p in &c.pages {
        for s in settings_of(&p.nodes) {
            if !s.more.is_empty() {
                parents.entry(s.more).or_insert((p.key, s.id));
            }
        }
    }
    c.parents = parents;
    c
}

pub fn settings_of(nodes: &[Node]) -> Vec<Item> {
    let mut v = vec![];
    for n in nodes {
        match n {
            Node::Group { kids, .. } => v.extend(settings_of(kids)),
            Node::Setting(s) => v.push(*s),
        }
    }
    v
}

pub fn page(key: &str) -> Option<&'static PageDef> {
    catalogue().pages.iter().find(|p| p.key == key)
}
/// The key of the page with this id ("SettingsPageTaskbar").
pub fn page_by_id(id: &str) -> Option<&'static str> {
    catalogue().pages.iter().find(|p| p.id == id && !id.is_empty()).map(|p| p.key)
}
/// The page of an `ms-settings:` address: its key, or "" for the home page.
pub fn page_of_uri(uri: &str) -> Option<&'static str> {
    let l = uri.trim().to_ascii_lowercase();
    let rest = l.strip_prefix("ms-settings:")?;
    let name = rest.trim_start_matches('/').split(['?', '&', '#']).next().unwrap_or("");
    if name.is_empty() {
        return Some("");
    }
    // (addresses Windows still takes, for pages that have another now)
    let name = match name {
        "easeofaccess-hearing" => "easeofaccess-closedcaptioning",
        n => n,
    };
    super::native::page_of_uri(name).or_else(|| page_by_id(catalogue().uris.get(name)?))
}
/// The category of an `ms-settings:` address that names one, not a page (an index in `cats`).
pub fn cat_of_uri(uri: &str) -> Option<usize> {
    let l = uri.trim().to_ascii_lowercase();
    let id = match l.strip_prefix("ms-settings:")?.trim_start_matches('/').split(['?', '&', '#']).next()? {
        "" | "home" | "system" => "SettingsPageGroupPCSystem",
        "devices" => "SettingsPageGroupDevices",
        "network" | "network-status" | "network-internet" => "SettingsPageGroupNetwork",
        "personalization" => "SettingsPageGroupPersonalization",
        "apps" => "SettingsPageGroupApps",
        "accounts" => "SettingsPageGroupAccounts",
        "time" | "timeandlanguage" => "SettingsPageGroupTimeRegion",
        "gaming" => "SettingsPageGroupGaming",
        "easeofaccess" | "accessibility" => "SettingsPageGroupEaseOfAccess",
        "privacysecurity" => "SettingsPageGroupPrivacy",
        _ => return None,
    };
    catalogue().cats.iter().position(|c| c.id == id)
}
/// The `ms-settings:` address of a page (of its parent, for a sub-page).
pub fn uri_of(key: &str) -> Option<String> {
    let mut k = key;
    for _ in 0..6 {
        let id = page(k).map_or("", |p| p.id);
        if let Some(u) = catalogue().uris.iter().filter(|u| *u.1 == id && !id.is_empty()).map(|u| *u.0).min_by_key(|u| u.len()) {
            return Some(format!("ms-settings:{u}"));
        }
        k = parent(k)?.0;
    }
    None
}
pub fn parent(key: &str) -> Option<(&'static str, &'static str)> {
    catalogue().parents.get(key).copied().filter(|p| p.0 != key).or_else(|| super::native::parent(key).map(|p| (p, "")))
}
/// The category of a page (an index in `cats`).
pub fn cat_of(key: &str) -> Option<usize> {
    let mut k = key;
    for _ in 0..6 {
        if let Some(i) = catalogue().cats.iter().position(|c| c.pages.iter().any(|p| p.1 == k)) {
            return Some(i);
        }
        k = parent(k)?.0;
    }
    None
}

// ------------------------------------------------------------------ texts
#[link(name = "shlwapi")]
extern "system" {
    fn SHLoadIndirectString(src: *const u16, out: *mut u16, n: u32, r: *mut *mut core::ffi::c_void) -> HRESULT;
}

static TEXTS: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

/// A text of Windows' Settings app, in the user's language.
pub fn text(name: &str) -> Option<String> {
    if let Some(t) = TEXTS.lock().unwrap().get_or_insert_with(HashMap::new).get(name) {
        return t.clone();
    }
    let mut b = [0u16; 2048];
    let src = wz(&format!("@{{windows?ms-resource://Windows.UI.SettingsAppThreshold/SystemSettings/Resources/{name}}}"));
    let ok = unsafe { SHLoadIndirectString(src.as_ptr(), b.as_mut_ptr(), b.len() as u32, std::ptr::null_mut()) } == 0;
    let t = ok.then(|| from_w(&b).trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with("ms-resource"));
    TEXTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(name.to_string(), t.clone());
    t
}
fn from_w(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
}

/// (name, description) of a setting, as far as Windows has them.
pub fn label(id: &str) -> (Option<String>, Option<String>) {
    // names the Settings app keeps in its own code
    let known = match id {
        "SystemSettings_QuietMoments_On_Scheduled_Enabled" => tr!("During these times"),
        "SystemSettings_QuietMoments_On_Presentation_Enabled" => tr!("When duplicating your display"),
        "SystemSettings_QuietMoments_On_Game_Enabled" => tr!("When playing a game"),
        "SystemSettings_QuietMoments_On_FullScreen_Enabled" => tr!("When using an app in full-screen mode"),
        "SystemSettings_Personalize_TextInput_InputMethodEditor_Height" => tr!("Input method editor: window size"),
        "SystemSettings_Personalize_TextInput_InputMethodEditor_TextSize" => tr!("Input method editor: text size"),
        "SystemSettings_QuietMoments_On_OOBE_Enabled" => tr!("For the first hour after a Windows feature update"),
        _ => "",
    };
    if !known.is_empty() {
        return (Some(known.into()), None);
    }
    let name = text(&format!("{id}/DisplayName")).or_else(|| text(&format!("{id}/Text"))).or_else(|| text(&format!("{id}/Header")));
    let desc = text(&format!("{id}/Description")).or_else(|| text(&format!("{id}/AdditionalDescription")));
    match (name, desc) {
        (None, d) => (d, None),
        (n, d) => (n.clone(), d.filter(|d| Some(d) != n.as_ref())),
    }
}
/// A choice of a list: its text, or the text its resource name stands for.
pub fn choice(s: &str) -> String {
    if s.contains(' ') || !s.contains('_') {
        return s.to_string();
    }
    ["/DisplayName", "/Text", "/Content", "/Description", ""].iter().find_map(|x| text(&format!("{s}{x}"))).unwrap_or_else(|| words(s))
}
/// "SystemSettings_Display_IsStereoEnabled" -> "Is stereo enabled".
pub fn words(id: &str) -> String {
    let last = id.rsplit('_').next().unwrap_or(id);
    let mut o = String::new();
    let mut prev_low = false;
    for c in last.chars() {
        if c.is_uppercase() && prev_low {
            o.push(' ');
        }
        prev_low = c.is_lowercase() || c.is_ascii_digit();
        o.push(if o.is_empty() { c } else { c.to_ascii_lowercase() });
    }
    o
}
pub fn page_title(key: &str) -> String {
    if let Some(t) = super::native::title(key) {
        return t;
    }
    // sub-pages: the Settings app names these in its own code
    let known = match key {
        "StorageSenseSmartPoliciesAdvanced" => tr!("Storage Sense"),
        "MusUpdateHistory2" => tr!("Update history"),
        "MusUpdateAdvanced2" => tr!("Advanced options"),
        "MusOptionalUpdates2" => tr!("Optional updates"),
        "PCSystemDisplayAdvancedColor2" => "HDR",
        "PCSystemDisplayAdvancedDisplaySettings2" => tr!("Advanced display"),
        "PCSystemDisplayAdvancedScaling2" => tr!("Custom scaling"),
        "PCSystemDisplayBlueLight2" => tr!("Night light"),
        "PCSystemDisplayColorProfile" => tr!("Color profile"),
        "GpuPreference" => tr!("Graphics"),
        "GpuPreference2" => tr!("Graphics"),
        "GpuDefaultGraphics" => tr!("Default graphics settings"),
        "AudioDevices2" => tr!("All sound devices"),
        "AudioMixer2" => tr!("Volume mixer"),
        "AudioSoundscape" => tr!("Sound scheme"),
        "EnergySaving" => tr!("Energy recommendations"),
        "EmissionMonitor" => tr!("Carbon emissions"),
        "HumanPresence" => tr!("Presence sensing"),
        "RestoreRestorePointInTimeSettings" => tr!("Point-in-time restore"),
        "TroubleshootOtherProblems" => tr!("Other troubleshooters"),
        "TroubleshootRecommendedHistory" => tr!("Recommended troubleshooter history"),
        "AgentTools" => tr!("Agent tools"),
        "AgentTools2" => tr!("Agent tools"),
        "DevicesTouchpadAdvanced2" => tr!("Advanced gestures"),
        "SystemUsb4Domains" => tr!("USB4 hubs and devices"),
        "Network/WifiProfileProperties" => tr!("Wi-Fi properties"),
        "Network/WifiProfiles" => tr!("Manage known networks"),
        "Network/AdvancedSharing" => tr!("Advanced sharing settings"),
        "Network/DataUsage" => tr!("Data usage"),
        "Network/HardwareAndConnectionProperties" => tr!("Hardware and connection properties"),
        "Network/NetworkReset" => tr!("Network reset"),
        "StartPlaces2" => tr!("Folders"),
        "AppExecutionAlias2" => tr!("App execution aliases"),
        "FileAssociation2" => tr!("Defaults by file type"),
        "UriSchemeAssociation" => tr!("Defaults by link type"),
        "MapsDownloadsAdvanced" => tr!("Download maps"),
        "AccountsLockdownAtomicConfiguration2" => tr!("Kiosk"),
        "Provisioning" => tr!("Provisioning packages"),
        "SecureAssessment2" => tr!("Set up a test-taking account"),
        "TimeRegionRegionAdvanced" => tr!("Regional format"),
        "TimeRegionLanguageNumberFormat" => tr!("Number format"),
        "TimeRegionLanguageCurrencyFormat" => tr!("Currency format"),
        "TimeRegionKeyboardAdvanced" => tr!("Advanced keyboard settings"),
        "TimeRegionKeyboardInsights" => tr!("Typing insights"),
        "Magnifier2" => tr!("Magnifier"),
        "EaseOfAccessNarratorNS" => tr!("Narrator"),
        "EaseOfAccessSpeechRecognitionPageVA" => tr!("Speech"),
        "PCSystemDisplayRemote" => tr!("Display"),
        "PrivacyBackgroundAITasks" => tr!("Background AI tasks"),
        "AccountsEmailApp2" => "Email & accounts",
        "EaseOfAccessMousePointer2" => tr!("Mouse pointer and touch"),
        "EaseOfAccessNarratorBraille" => tr!("Braille"),
        "EaseOfAccessNarratorMathReading" => tr!("Math reading"),
        "EaseOfAccessKeyboardFilterKeys" => tr!("Filter keys"),
        "EaseOfAccessKeyboardStickyKeys" => tr!("Sticky keys"),
        "AdvancedA9" => tr!("Recall advanced settings"),
        "ViewUserDictionary" => tr!("Personal dictionary"),
        "PrivacyOpenDevicesAdvanced" => tr!("Choose devices"),
        "FlightSettingsConfigurationAdvanced" => tr!("Insider settings"),
        "FlightSettingsOptOutAdvanced" => tr!("Stop getting preview builds"),
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let id = page(key).map_or("", |p| p.id);
    label(id).0.or_else(|| label(key).0).or_else(|| parent(key).and_then(|p| label(p.1).0)).unwrap_or_else(|| match key {
        "AppsNotifications" => tr!("Notifications").into(),
        _ => words(key.trim_end_matches(|c: char| c.is_ascii_digit())),
    })
}

// ------------------------------------------------------------------ values
#[derive(Default)]
struct Engine {
    to: Option<std::process::ChildStdin>,
    gen: usize,
    hwnd: HWND,
    watch: Vec<String>,
    states: HashMap<String, Json>,
    running: HashSet<String>,
    bad: HashSet<String>,
    crashes: u32,
    invoking: Option<String>,
    note: Option<String>,
    posted: bool,
}
static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> R {
    let mut g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Engine::default))
}

/// Follow the settings of a page; its values arrive with WM_ENGINE.
pub fn watch(hwnd: HWND, ids: Vec<String>) {
    with(|e| {
        e.hwnd = hwnd;
        e.watch = ids;
        e.states.clear();
        e.crashes = 0;
        e.note = None;
        if e.to.is_none() && !e.watch.is_empty() {
            start(e, false);
        }
        send_watch(e);
    });
}
fn send_watch(e: &mut Engine) {
    let ids: Vec<Json> = e.watch.iter().filter(|i| !e.bad.contains(*i)).map(|s| s.as_str().into()).collect();
    send(e, Json::obj(vec![("op", "watch".into()), ("s", Json::Arr(ids))]));
}
fn send(e: &mut Engine, j: Json) {
    let mut l = j.to_string();
    l.push('\n');
    if let Some(p) = &mut e.to {
        let _ = p.write_all(l.as_bytes()).and_then(|_| p.flush());
    }
}
/// The window closed: the helper ends when its input does.
pub fn stop() {
    with(|e| {
        e.gen += 1;
        e.to = None;
        e.hwnd = 0;
        e.watch.clear();
    });
}

fn start(e: &mut Engine, one_by_one: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = std::process::Command::new(exe);
    c.arg("--settings-host").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).creation_flags(0x0800_0000);
    if one_by_one {
        c.arg("--one-by-one");
    }
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(x) => {
            error!("settings host: {x}");
            return;
        }
    };
    e.gen += 1;
    e.to = child.stdin.take();
    e.running.clear();
    let gen = e.gen;
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(out).lines() {
            let Ok(l) = l else { break };
            let Ok(j) = crate::json::parse(&l) else { continue };
            if !on_line(gen, j) {
                break;
            }
        }
        let _ = child.wait();
        on_exit(gen);
    });
}

fn on_line(gen: usize, j: Json) -> bool {
    let mut elevate = None;
    let live = with(|e| {
        if e.gen != gen {
            return false;
        }
        if let Some(b) = j.str("b") {
            e.running.insert(b.to_string());
            return true;
        } else if let Some(x) = j.str("e") {
            e.running.remove(x);
            return true;
        } else if let Some(r) = j.str("r") {
            let hr = j.at("hr").as_i64().unwrap_or(0) as i32;
            if hr < 0 {
                warn!("setting {r}: {hr:#x}");
                // Access denied, or "needs elevation".
                if hr == 0x80070005u32 as i32 || hr == 0x800702E4u32 as i32 {
                    elevate = Some(r.to_string());
                } else {
                    e.note = Some(tf!("Windows didn't accept the change ({0}).", win_error(hr)));
                }
            } else {
                e.note = None;
            }
            e.invoking = None;
        } else if let Some(s) = j.str("s") {
            let s = s.to_string();
            e.states.insert(s, j);
        }
        notify(e);
        true
    });
    if let Some(id) = elevate {
        LAST_SET.lock().unwrap().take().filter(|l| l.0 == id).inspect(|l| apply_elevated(l));
    }
    live
}
fn notify(e: &mut Engine) {
    if e.hwnd != 0 && !e.posted {
        e.posted = true;
        unsafe { PostMessageW(e.hwnd, WM_ENGINE, 0, 0) };
    }
}
pub fn seen() {
    with(|e| e.posted = false);
}

fn on_exit(gen: usize) {
    with(|e| {
        if e.gen != gen {
            return;
        }
        e.to = None;
        e.crashes += 1;
        let running: Vec<String> = e.running.drain().collect();
        warn!("settings host ended (running: {running:?})");
        if let Some(i) = e.invoking.take() {
            e.note = Some(tr!("This one only works inside Windows' own Settings app. Use the link at the end of the page.").into());
            e.bad.insert(i);
        } else if running.len() == 1 {
            e.bad.insert(running[0].clone());
        }
        if e.crashes < 15 && !e.watch.is_empty() {
            // several were running: one at a time tells which one it is
            start(e, true);
            send_watch(e);
        }
        notify(e);
    });
}

fn win_error(hr: i32) -> String {
    std::io::Error::from_raw_os_error(if (hr as u32) >> 16 == 0x8007 { hr & 0xffff } else { hr }).to_string().split(" (os error").next().unwrap_or("").to_string()
}

pub fn state(id: &str) -> Option<Json> {
    with(|e| e.states.get(id).cloned())
}
pub fn note() -> Option<String> {
    with(|e| e.note.clone())
}
/// Every setting asked for answered (or was given up on).
pub fn loaded() -> bool {
    with(|e| e.watch.iter().all(|i| e.states.contains_key(i) || e.bad.contains(i)) || (e.to.is_none() && e.crashes > 0))
}

type Change = (String, i64, Json);
static LAST_SET: Mutex<Option<Change>> = Mutex::new(None);

/// Change a setting. `t` is the type its value had; the new value shows at once.
pub fn set(id: &str, t: i64, v: Json) {
    *LAST_SET.lock().unwrap() = Some((id.to_string(), t, v.clone()));
    with(|e| {
        // an item of a list is inside the list's state
        let root = id.split('>').next().unwrap_or(id).to_string();
        if let Some(s) = e.states.get_mut(&root) {
            put(s, id, &v);
        }
        send(e, Json::obj(vec![("op", "set".into()), ("s", id.into()), ("t", t.into()), ("v", v)]));
    });
}
fn put(s: &mut Json, id: &str, v: &Json) {
    if s.str("s") == Some(id) {
        s.set("v", v.clone());
        return;
    }
    if let Json::Obj(m) = s {
        if let Some((_, Json::Arr(items))) = m.iter_mut().find(|x| x.0 == "items") {
            items.iter_mut().for_each(|i| put(i, id, v));
        }
    }
}
/// Press a setting's button.
pub fn invoke(id: &str) {
    *LAST_SET.lock().unwrap() = Some((id.to_string(), 0, Json::Null));
    unsafe { AllowSetForegroundWindow(u32::MAX) };
    with(|e| {
        e.invoking = Some(id.to_string());
        send(e, Json::obj(vec![("op", "invoke".into()), ("s", id.into())]));
    });
}
/// Windows refused without administrator rights: ask for them for this change.
fn apply_elevated(c: &Change) {
    let v = match &c.2 {
        Json::Str(s) => s.clone(),
        Json::Null => "-".into(),
        o => o.to_string(),
    };
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let q = |s: &str| format!("\"{}\"", s.replace('"', "\\\""));
    shell_exec(0, &exe, &format!("--settings-apply {} {} {}", q(&c.0), c.1, q(&v)), Some("runas"), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_whole() {
        let c = catalogue();
        assert!(c.cats.len() >= 11 && c.pages.len() > 200);
        for cat in &c.cats {
            for p in &cat.pages {
                assert!(page(p.1).is_some(), "{} has no page", p.1);
            }
        }
        assert_eq!(page_of_uri("ms-settings:taskbar"), Some("Taskbar2"));
        assert_eq!(page_of_uri("ms-settings:"), Some(""));
        assert_eq!(page_of_uri("ms-settings:no-such-page"), None);
        assert_eq!(cat_of_uri("ms-settings:personalization").map(|i| catalogue().cats[i].id), Some("SettingsPageGroupPersonalization"));
        let t = settings_of(&page("Taskbar2").unwrap().nodes);
        assert!(t.iter().any(|s| s.id == "SystemSettings_DesktopTaskbar_Al"));
        assert_eq!(words("SystemSettings_Display_IsStereoEnabled"), "Is stereo enabled");
    }

    /// Every Settings address written in our source opens a page of ours, not Windows' Settings.
    #[test]
    fn our_addresses_are_ours() {
        fn walk(dir: &std::path::Path, found: &mut std::collections::BTreeSet<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, found);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let s = std::fs::read_to_string(&p).unwrap();
                    for part in s.split("ms-settings:").skip(1) {
                        found.insert(part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect());
                    }
                }
            }
        }
        let mut found = Default::default();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        found.remove("no-such-page");
        found.remove("workplace-provisioning"); // (only in Windows' Settings, and says so)
        assert!(found.len() > 30);
        let lost: Vec<_> = found.iter().map(|n| format!("ms-settings:{n}")).filter(|u| page_of_uri(u).is_none() && cat_of_uri(u).is_none()).collect();
        assert!(lost.is_empty(), "{lost:?}");
    }
}
