//! Privacy and security. A page is a list of rows built on a thread (`build`); a control
//! names an operation (`Do`) that `apply` carries out, also on a thread, and the page is
//! built again. Operations that start with "m-" change the PC and run elevated (`machine`).
use super::super::engine;
use super::super::sysdata::Key;
use super::*;
use crate::quick::winrt::{factory, iid};
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::ptr::{null, null_mut};

const CV: &str = r"Software\Microsoft\Windows\CurrentVersion";
const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
const CAPS_DEF: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\Capabilities";
const APP_POLICY: &str = r"Software\Policies\Microsoft\Windows\AppPrivacy";
const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\SearchSettings";
const SYS_POLICY: &str = r"Software\Policies\Microsoft\Windows\System";
const AI_POLICY: &str = r"Software\Policies\Microsoft\Windows\WindowsAI";
const DATA: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\DataCollection";
const DATA_POLICY: &str = r"Software\Policies\Microsoft\Windows\DataCollection";
const TRANSCRIPT: &str = r"Software\Microsoft\Windows\CurrentVersion\Diagnostics\DiagTrack\EventTranscriptKey";
const VOICE_APPS: &str = r"Software\Microsoft\Speech_OneCore\Settings\VoiceActivation";
const VOICE: &str = r"Software\Microsoft\Speech_OneCore\Settings\VoiceActivation\UserPreferenceForAllApps";
const FIND: &str = r"Software\Microsoft\MdmCommon\SettingValues";
const BACKGROUND: &str = r"Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications";
const GUARD: &str = r"SYSTEM\CurrentControlSet\Control\DeviceGuard";
const HVCI: &str = r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity";
const LSA: &str = r"SYSTEM\CurrentControlSet\Control\Lsa";
const CI: &str = r"SYSTEM\CurrentControlSet\Control\CI\Config";
const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer";
const BY_POLICY: &str = "Set by your organization";

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn OpenSCManagerW(machine: *const u16, db: *const u16, access: u32) -> isize;
    fn OpenServiceW(scm: isize, name: *const u16, access: u32) -> isize;
    fn CloseServiceHandle(h: isize) -> BOOL;
    fn QueryServiceStatus(h: isize, st: *mut [u32; 7]) -> BOOL;
    fn ControlService(h: isize, control: u32, st: *mut [u32; 7]) -> BOOL;
    fn StartServiceW(h: isize, n: u32, args: *const *const u16) -> BOOL;
    fn ChangeServiceConfigW(h: isize, ty: u32, start: u32, err: u32, path: *const u16, group: *const u16, tag: *mut u32, deps: *const u16, user: *const u16, pw: *const u16, name: *const u16) -> BOOL;
}
#[link(name = "shlwapi")]
extern "system" {
    fn SHLoadIndirectString(src: *const u16, out: *mut u16, n: u32, reserved: *mut *mut c_void) -> HRESULT;
}
#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

// ------------------------------------------------------------------ app permissions
struct Cap {
    key: &'static str,
    /// Name in ConsentStore.
    cap: &'static str,
    /// Value of the AppPrivacy policy (1 = always allowed, 2 = never).
    policy: &'static str,
    title: &'static str,
    /// "Let apps access ..."
    noun: &'static str,
    about: &'static str,
    /// Windows keeps a choice for desktop apps too.
    desktop: bool,
}
const fn cap(key: &'static str, cap: &'static str, policy: &'static str, title: &'static str, noun: &'static str, about: &'static str, desktop: bool) -> Cap {
    Cap { key, cap, policy, title, noun, about, desktop }
}
const CAPS: &[Cap] = &[
    cap("PrivacyLocation2", "location", "LetAppsAccessLocation", "Location services", "your location", "Windows and apps can use this PC's location, worked out from Wi-Fi, IP address and GPS, for things like maps, weather and the time zone.", true),
    cap("PrivacyWebcam", "webcam", "LetAppsAccessCamera", "Camera access", "your camera", "", true),
    cap("PrivacyMicrophone2", "microphone", "LetAppsAccessMicrophone", "Microphone access", "your microphone", "", true),
    cap("PrivacyGaze2", "gazeInput", "LetAppsAccessGazeInput", "Eye tracker access", "your eye tracker", "", false),
    cap("PrivacyNotifications", "userNotificationListener", "LetAppsAccessNotifications", "Notification access", "your notifications", "Apps with this access can read the notifications of every app.", false),
    cap("PrivacyMotionData", "activity", "LetAppsAccessMotion", "Motion data access", "your motion data", "", false),
    cap("PrivacyAccountInfo", "userAccountInformation", "LetAppsAccessAccountInfo", "Account info access", "your account info", "Your name, picture and other account info.", false),
    cap("PrivacyContacts", "contacts", "LetAppsAccessContacts", "Contacts access", "your contacts", "", false),
    cap("PrivacyCalendar", "appointments", "LetAppsAccessCalendar", "Calendar access", "your calendar", "", false),
    cap("PrivacyPhoneCall2", "phoneCall", "LetAppsAccessPhone", "Phone call access", "phone calls", "Apps with this access can make phone calls.", false),
    cap("PrivacyCallHistory", "phoneCallHistory", "LetAppsAccessCallHistory", "Call history access", "your call history", "", false),
    cap("PrivacyEmail", "email", "LetAppsAccessEmail", "Email access", "your email", "", false),
    cap("PrivacyTasks", "userDataTasks", "LetAppsAccessTasks", "Tasks access", "your tasks", "", false),
    cap("PrivacyMessaging2", "chat", "LetAppsAccessMessaging", "Messaging access", "your messages", "Apps with this access can read and send text messages.", false),
    cap("PrivacyRadios2", "radios", "LetAppsAccessRadios", "Radio control access", "device radios", "Apps with this access can turn radios such as Bluetooth on and off.", false),
    cap("PrivacyOpenDevicesAdvanced", "bluetoothSync", "LetAppsSyncWithDevices", "Communicate with unpaired devices", "unpaired devices", "Apps can share and sync info with wireless devices that aren't paired with this PC.", false),
    cap("PrivacyAppDiagnostics", "appDiagnostics", "LetAppsGetDiagnosticInfo", "App diagnostic access", "diagnostic info about your other apps", "The names of running apps, the account that started them, and their memory and processor use.", false),
    cap("PrivacyAppDiagnostics2", "appDiagnostics", "LetAppsGetDiagnosticInfo", "App diagnostic access", "diagnostic info about your other apps", "The names of running apps, the account that started them, and their memory and processor use.", false),
    cap("PrivacyDocuments", "documentsLibrary", "", "Documents library access", "your documents library", "", false),
    cap("PrivacyDownloadsFolder", "downloadsFolder", "", "Downloads folder access", "your downloads folder", "", false),
    cap("PrivacyMusicLibrary", "musicLibrary", "", "Music library access", "your music library", "", false),
    cap("PrivacyPictures", "picturesLibrary", "", "Pictures library access", "your pictures library", "", false),
    cap("PrivacyVideos", "videosLibrary", "", "Videos library access", "your videos library", "", false),
    cap("PrivacyBroadFileSystemAccess", "broadFileSystemAccess", "", "File system access", "your file system", "Apps with this access can read and change all the files you can, including documents, pictures and OneDrive files.", false),
    cap("PrivacyGraphicsCaptureWithoutBorder", "graphicsCaptureWithoutBorder", "LetAppsAccessGraphicsCaptureWithoutBorder", "Screenshot borders access", "screenshot borders", "Apps with this access can turn off the border around the window or screen they capture.", true),
    cap("PrivacyGraphicsCaptureProgrammatic", "graphicsCaptureProgrammatic", "LetAppsAccessGraphicsCaptureProgrammatic", "Screenshots and screen recording access", "screenshots and screen recording", "Apps with this access can capture windows and screens without asking you to pick one.", true),
    cap("PrivacySystemAIModels", "systemAIModels", "LetAppsAccessSystemAIModels", "Text and image generation access", "the text and image generation models of Windows", "", false),
];
/// Devices apps talk to directly: a list for each on the Other devices page.
const DEVICES: &[(&str, &str)] = &[("bluetooth", "Bluetooth devices"), ("usb", "USB devices"), ("humanInterfaceDevice", "Human interface devices"), ("serialCommunication", "Serial ports"), ("wiFiDirect", "Wi-Fi Direct devices"), ("sensors.custom", "Custom sensors"), ("wifiData", "Wi-Fi info"), ("cellularData", "Cellular info")];

struct App {
    /// Key under the capability's.
    sub: String,
    name: String,
    path: String,
    value: String,
    start: u64,
    stop: u64,
}
impl App {
    fn last(&self) -> u64 {
        self.start.max(self.stop)
    }
    fn used(&self) -> String {
        match (self.start, self.stop) {
            (0, 0) => String::new(),
            (_, 0) => tr!("Currently in use").into(),
            _ => tf!("Last accessed {0}", fmt_time(self.last())),
        }
    }
}

/// Family names of the installed packages, with their display names' sources.
fn packages() -> HashMap<String, String> {
    let mut m = HashMap::new();
    let Some(k) = Key::open(HKEY_CURRENT_USER, r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages", 0) else { return m };
    for (full, _) in k.subkeys() {
        let (Some(a), Some(b)) = (full.split('_').next(), full.rsplit('_').next()) else { continue };
        let name = k.sub(&full).map(|s| s.string("DisplayName")).unwrap_or_default();
        if !name.is_empty() {
            m.insert(format!("{a}_{b}").to_lowercase(), name);
        }
    }
    m
}
fn package_name(pk: &HashMap<String, String>, family: &str) -> Option<String> {
    let src = pk.get(&family.to_lowercase())?;
    if !src.starts_with('@') {
        return Some(src.clone());
    }
    let mut b = [0u16; 512];
    let ok = unsafe { SHLoadIndirectString(wz(src).as_ptr(), b.as_mut_ptr(), b.len() as u32, null_mut()) } == 0;
    let s = from_wz(&b);
    Some(if ok && !s.is_empty() && !s.starts_with("ms-resource") { s } else { family.split('_').next().unwrap_or(family).to_string() })
}

/// The entries of a capability: packaged apps, or the desktop apps under NonPackaged.
fn apps_of(root: HKEY, cap: &str, desktop: bool, pk: &HashMap<String, String>, sites: bool) -> Vec<App> {
    let base = if desktop { format!(r"{STORE}\{cap}\NonPackaged") } else { format!(r"{STORE}\{cap}") };
    let Some(k) = Key::open(root, &base, 0) else { return vec![] };
    let mut v = vec![];
    for (id, _) in k.subkeys() {
        if !desktop && id == "NonPackaged" {
            continue;
        }
        let key = format!(r"{base}\{id}");
        let (name, path) = if desktop {
            let path = id.replace('#', "\\");
            let stem = split_ext(file_name(&path)).0.to_string();
            (crate::audio::core::file_description(&path).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or(stem), path)
        } else {
            match package_name(pk, &id) {
                Some(n) => (n, String::new()),
                None if sites && !id.contains('_') => (id.clone(), String::new()),
                None => continue, // no longer installed
            }
        };
        v.push(App {
            sub: if desktop { format!(r"NonPackaged\{id}") } else { id },
            name,
            path,
            value: reg_get_string(root, &key, "Value").unwrap_or_default(),
            start: num(root, &key, "LastUsedTimeStart").unwrap_or(0),
            stop: num(root, &key, "LastUsedTimeStop").unwrap_or(0),
        });
    }
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}
/// Allow / Deny of a level; where nothing is stored, what Windows starts with.
fn allowed(root: HKEY, cap: &str, sub: &str) -> bool {
    let key = if sub.is_empty() { format!(r"{STORE}\{cap}") } else { format!(r"{STORE}\{cap}\{sub}") };
    match reg_get_string(root, &key, "Value") {
        Some(v) => v != "Deny",
        None => {
            let init = if root == HKEY_LOCAL_MACHINE { "InitSystemGlobalConsentDenied" } else { "InitUserGlobalConsentDenied" };
            num(HKEY_LOCAL_MACHINE, &format!(r"{CAPS_DEF}\{cap}"), init) != Some(1)
        }
    }
}
fn consent(root: HKEY, cap: &str, sub: &str, allow: bool) -> bool {
    let key = if sub.is_empty() { format!(r"{STORE}\{cap}") } else { format!(r"{STORE}\{cap}\{sub}") };
    let ok = reg_set_string(root, &key, "Value", if allow { "Allow" } else { "Deny" });
    ok && set_q(root, &key, "LastSetTime", now_filetime())
}

fn cap_rows(b: &mut Rows, c: &Cap) {
    b.para(c.about);
    let policy = if c.policy.is_empty() { None } else { num(HKEY_LOCAL_MACHINE, APP_POLICY, c.policy).filter(|v| *v == 1 || *v == 2) };
    let blocked = c.cap == "location" && num(HKEY_LOCAL_MACHINE, r"Software\Policies\Microsoft\Windows\LocationAndSensors", "DisableLocation") == Some(1);
    let free = policy.is_none() && !blocked;
    let device = allowed(HKEY_LOCAL_MACHINE, c.cap, "") && !blocked;
    let user = match policy {
        Some(p) => p == 1,
        None => allowed(HKEY_CURRENT_USER, c.cap, ""),
    };
    if c.cap == "location" && service("lfsvc").is_some_and(|s| s.1 == 4) {
        b.warn(tr!("The Geolocation Service is turned off, so nothing can find this PC's location."));
        b.button(tr!("Geolocation Service"), tr!("Let Windows start it when an app needs it"), 0, tr!("Turn on"), "m-service", &["lfsvc", "3"]);
    }
    let by = if free { "" } else { BY_POLICY };
    b.switch(c.title, if free { tr!("Anyone using this device can choose if apps have access when this is on") } else { by }, 0, device, !blocked, "m-cap", &[c.cap]);
    let on = device && user;
    b.switch(&tf!("Let apps access {0}", c.noun), if free { tr!("Choose which apps have access. Turning this off blocks them all") } else { by }, 0, user, device && free, "cap", &[c.cap, ""]);
    let pk = packages();
    let apps = apps_of(HKEY_CURRENT_USER, c.cap, false, &pk, false);
    for a in &apps {
        app_row(b, c.cap, a, on && free);
    }
    if apps.is_empty() {
        b.text(tr!("No apps from the Store have asked for this access"), "", 1, "");
    }
    let (mut desk, mut win) = (vec![], vec![]);
    if c.desktop {
        desk = apps_of(HKEY_CURRENT_USER, c.cap, true, &pk, false);
        win = apps_of(HKEY_LOCAL_MACHINE, c.cap, true, &pk, false);
        let d = allowed(HKEY_CURRENT_USER, c.cap, "NonPackaged");
        b.switch(&tf!("Let desktop apps access {0}", c.noun), tr!("Apps that didn't come from the Microsoft Store. Some may still find a way without appearing here"), 0, d, on && free, "cap", &[c.cap, "NonPackaged"]);
        for a in &desk {
            app_row(b, c.cap, a, on && d && free);
        }
        if !win.is_empty() {
            b.section(tr!("Windows and services"));
            for a in &win {
                b.text(&a.name, &a.path, 0, &a.used());
            }
        }
    }
    recent(b, &[&apps, &desk, &win]);
}
fn app_row(b: &mut Rows, cap: &str, a: &App, on: bool) {
    let mut d: Vec<String> = vec![a.path.clone(), a.used()];
    if a.value == "Prompt" {
        d.push(tr!("Asks you first").into());
    }
    d.retain(|s| !s.is_empty());
    let d = d.join("  \u{2022}  ");
    if a.value.is_empty() {
        // part of Windows, or a desktop app that follows the switch of them all
        b.text(&a.name, &d, 1, "");
    } else {
        b.switch(&a.name, &d, 1, a.value == "Allow", on, "cap", &[cap, &a.sub]);
    }
}
fn recent(b: &mut Rows, lists: &[&Vec<App>]) {
    const WEEK: u64 = 7 * 24 * 3600 * 10_000_000;
    let since = now_filetime().saturating_sub(WEEK);
    let mut v: Vec<&App> = lists.iter().flat_map(|l| l.iter()).filter(|a| a.last() > since).collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.last()));
    b.section(tr!("Recent activity"));
    if v.is_empty() {
        b.text(tr!("No access in the last 7 days"), "", 0, "");
    }
    for a in v.iter().take(20) {
        let when = if a.stop == 0 { tr!("In use now").into() } else { fmt_time(a.last()) };
        b.text(&a.name, "", 0, &when);
    }
}

// ------------------------------------------------------------------ rows
#[derive(Clone)]
struct Do {
    op: &'static str,
    args: Vec<String>,
}
enum C {
    Text(String),
    Switch(bool),
    Button(String),
    Combo(Vec<String>, Option<usize>),
}
enum Row {
    Section(String),
    /// Text; true for a warning.
    Para(String, bool),
    Item { name: String, desc: String, level: i32, ctl: C, on: bool, id: u32, act: Do },
    Nav(String, String, Hot),
}
#[derive(Default)]
struct Rows(Vec<Row>);
impl Rows {
    fn section(&mut self, s: &str) {
        self.0.push(Row::Section(s.into()));
    }
    fn para(&mut self, s: &str) {
        if !s.is_empty() {
            self.0.push(Row::Para(s.into(), false));
        }
    }
    fn warn(&mut self, s: &str) {
        self.0.push(Row::Para(s.into(), true));
    }
    #[allow(clippy::too_many_arguments)]
    fn item(&mut self, name: &str, desc: &str, level: i32, ctl: C, on: bool, op: &'static str, args: &[&str]) {
        // the id follows what the control does, not its place: the list may change under the mouse
        let id = std::iter::once(op).chain(args.iter().copied()).flat_map(|s| s.bytes().chain(Some(0))).fold(0x811c_9dc5u32, |h, c| (h ^ c as u32).wrapping_mul(0x0100_0193));
        self.0.push(Row::Item { name: name.into(), desc: desc.into(), level, ctl, on, id, act: Do { op, args: args.iter().map(|s| s.to_string()).collect() } });
    }
    #[allow(clippy::too_many_arguments)]
    fn switch(&mut self, name: &str, desc: &str, level: i32, v: bool, on: bool, op: &'static str, args: &[&str]) {
        self.item(name, desc, level, C::Switch(v), on, op, args);
    }
    fn button(&mut self, name: &str, desc: &str, level: i32, label: &str, op: &'static str, args: &[&str]) {
        self.item(name, desc, level, C::Button(label.into()), true, op, args);
    }
    #[allow(clippy::too_many_arguments)]
    fn combo(&mut self, name: &str, desc: &str, opts: &[&str], cur: Option<usize>, on: bool, op: &'static str, args: &[&str]) {
        self.item(name, desc, 0, C::Combo(opts.iter().map(|s| s.to_string()).collect(), cur), on, op, args);
    }
    fn text(&mut self, name: &str, desc: &str, level: i32, value: &str) {
        self.item(name, desc, level, C::Text(value.into()), true, "", &[]);
    }
    fn nav(&mut self, name: &str, desc: &str, hot: Hot) {
        self.0.push(Row::Nav(name.into(), desc.into(), hot));
    }
    /// A link to the page with this id, if there is one.
    fn page(&mut self, name: &str, desc: &str, id: &str) {
        if let Some(k) = engine::page_by_id(id) {
            self.nav(name, desc, go(k));
        }
    }
    fn run(&mut self, name: &str, desc: &str, cmd: &str) {
        self.nav(name, desc, Hot::Act(Action::Run(cmd.into())));
    }
}

struct PrivacyPage {
    key: String,
    rows: Load<Vec<Row>>,
}

const OTHER: &[&str] = &[
    "Privacy", "PrivacySpeech", "PrivacyPersonalization2", "ViewUserDictionary", "SIUFSettings2", "PrivacyActivityHistory2", "SearchPermissionsAndHistory", "WindowsSearch2", "RationalizedSearchSetting", "FindMyDevice2", "DeviceEncryption2",
    "WindowsDefender", "SecurityDeviceProtection", "SecurityVirusThreatProtection", "PrivacyVoiceActivation", "PrivacyBackgroundApps", "PrivacyPasskeys", "PrivacyCustomPeripherals", "PrivacyA9", "AdvancedA9", "PrivacyC2D",
    "AIComponents", "PrivacyAgentTools", "AgentTools", "AgentTools2",
];

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    if !OTHER.contains(&key) && !CAPS.iter().any(|c| c.key == key) {
        return None;
    }
    let k = key.to_string();
    Some(Box::new(PrivacyPage { key: key.into(), rows: Load::new(hwnd, move || build(&k)) }))
}

impl Native for PrivacyPage {
    fn draw(&self, p: &mut Pen) {
        let g = self.rows.get();
        let Some(rows) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        for r in rows {
            match r {
                Row::Section(s) => p.section(s),
                Row::Para(s, bad) => p.para(s, if *bad { p.t.danger } else { p.t.dim }),
                Row::Nav(n, d, hot) => p.nav_row(n, d, 0, hot.clone()),
                Row::Item { name, desc, level, ctl, on, id, .. } => {
                    let ctl = match ctl {
                        C::Text(s) if s.is_empty() => Ctl::None,
                        C::Text(s) => Ctl::Text(s.clone()),
                        C::Switch(v) => Ctl::Switch(*v),
                        C::Button(s) => Ctl::Button(s.clone()),
                        C::Combo(o, i) => Ctl::Combo(i.and_then(|i| o.get(i).cloned()).unwrap_or_else(|| tr!("Choose").into())),
                    };
                    p.native_row(name, desc, *level, ctl, *on, *id);
                }
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        // what was used; the list isn't locked while a menu or a question is open
        let (mut act, choices, mut v, button) = {
            let g = self.rows.get();
            let Some(f) = g.iter().flatten().find_map(|r| match r {
                Row::Item { id: i, act, ctl, .. } if *i == id => Some(match ctl {
                    C::Switch(v) => (act.clone(), None, !*v as usize, false),
                    C::Combo(o, c) => (act.clone(), Some((o.clone(), *c)), 0, false),
                    _ => (act.clone(), None, 1, true),
                }),
                _ => None,
            }) else { return };
            f
        };
        if let Some((opts, cur)) = &choices {
            match choose(hwnd, x, y, opts, *cur) {
                Some(i) if Some(i) != *cur => v = i,
                _ => return,
            }
        }
        if act.op.starts_with("ui-") {
            match ask_more(&act, hwnd) {
                Some(a) => act = a,
                None => return,
            }
        }
        if let Some(q) = question(&act, v) {
            if !crate::dialogs::confirm(hwnd, "Privacy & security", &q) {
                return;
            }
        }
        if let Some(rows) = self.rows.get().as_mut() {
            for r in rows.iter_mut() {
                match r {
                    Row::Item { id: i, ctl: C::Switch(s), .. } if *i == id => *s = v != 0,
                    Row::Item { id: i, ctl: C::Combo(_, c), .. } if *i == id => *c = Some(v),
                    _ => {}
                }
            }
            if button {
                for r in rows.iter_mut() {
                    if let Row::Item { id: i, on, .. } = r {
                        *on &= *i != id; // not twice
                    }
                }
                rows.insert(0, Row::Para(tr!("Working on it...").into(), false));
            }
        }
        let key = self.key.clone();
        self.rows.again(hwnd, move || {
            let r = apply(&act, v);
            let mut rows = build(&key);
            match r {
                Ok(s) if s.is_empty() => {}
                Ok(s) => rows.insert(0, Row::Para(s, false)),
                Err(s) => rows.insert(0, Row::Para(s, true)),
            }
            rows
        });
    }
    fn replaces(&self) -> bool {
        true
    }
}

/// What has to be typed or picked before the change.
fn ask_more(a: &Do, hwnd: HWND) -> Option<Do> {
    let mk = |op, args: Vec<String>| Some(Do { op, args });
    match a.op {
        "ui-word" => {
            let w = crate::dialogs::prompt(hwnd, tr!("Personal dictionary"), tr!("Word to add"), "")?;
            let w = w.trim().to_string();
            (!w.is_empty() && !w.starts_with('#')).then_some(())?;
            mk("word-add", vec!["neutral".into(), w])
        }
        "ui-folder" => {
            let f = pick_folder(hwnd)?;
            mk("index", vec![a.args.first()?.clone(), format!("file:///{}\\", f.trim_end_matches('\\'))])
        }
        "ui-leave" => {
            let sites = a.args.first()? == "sites";
            let (what, example) = if sites { (tr!("Websites that Recall leaves out"), tr!("Separate them with semicolons: https://www.example.com;https://bank.example.com")) } else { (tr!("Apps that Recall leaves out"), "Separate them with semicolons: notepad.exe;another.exe") };
            let v = crate::dialogs::form(hwnd, what, example, vec![crate::dialogs::Field::text(tr!("List"), a.args.get(1)?)], tr!("Save"))?;
            match clean_list(&v.first()?.text()) {
                Some(s) => mk("m-recall-leave", vec![a.args[0].clone(), s]),
                None => {
                    crate::dialogs::error(hwnd, tr!("The list can't have quotes or backslashes."));
                    None
                }
            }
        }
        "ui-place" => {
            use crate::dialogs::Field;
            let get = |i: usize| a.args.get(i).cloned().unwrap_or_default();
            let v = crate::dialogs::form(hwnd, tr!("Default location"), tr!("Windows and apps use this place when they can't find a more exact one. Type its coordinates in degrees, as maps show them."), vec![Field::text(tr!("Latitude (-90 to 90)"), &get(0)), Field::text(tr!("Longitude (-180 to 180)"), &get(1))], tr!("Set"))?;
            let n = |i: usize, max: f64| v.get(i)?.text().trim().replace(',', ".").parse::<f64>().ok().filter(|n| n.abs() <= max);
            match (n(0, 90.0), n(1, 180.0)) {
                (Some(a), Some(b)) => mk("place", vec![a.to_string(), b.to_string()]),
                _ => {
                    crate::dialogs::error(hwnd, tr!("These aren't valid coordinates. An example: 40.4168 and -3.7038."));
                    None
                }
            }
        }
        _ => None,
    }
}

/// Changes that lose something or lower the protection ask first.
fn question(a: &Do, v: usize) -> Option<String> {
    let arg = |i: usize| a.args.get(i).map_or("", |s| s.as_str());
    let q = match (a.op, v) {
        ("m-firewall", 0) => tf!("Turn off Microsoft Defender Firewall for {0}?\n\nOther devices on these networks could then reach programs on this PC, unless another firewall protects it.", net_name(arg(0))),
        ("m-fw-reset", _) => tr!("Restore the firewall's default settings?\n\nThis removes every rule you or your programs added. Some programs may stop working on the network until you allow them again.").into(),
        ("m-hvci", 0) => tr!("Turn off memory integrity?\n\nMalicious drivers and programs could then change the core of Windows. The change needs a restart.").into(),
        ("m-hvci", _) => tr!("Turn on memory integrity?\n\nOld drivers that don't support it won't load, and their devices may stop working. The change needs a restart.").into(),
        ("m-lsa", 0) => tr!("Turn off Local Security Authority protection?\n\nIt keeps malicious programs from stealing your sign-in details. The change needs a restart.").into(),
        ("m-blocklist", 0) => tr!("Turn off the Microsoft vulnerable driver blocklist?\n\nWindows would then load drivers with known security holes. The change needs a restart.").into(),
        ("m-smartscreen", 0) => tr!("Turn off the check of apps and files?\n\nWindows won't warn you any more before running unknown programs from the web.").into(),
        ("m-bde", _) if arg(0) == "off" => tf!("Turn off encryption of drive {0}?\n\nWindows decrypts the drive, which can take hours. Anyone with the drive could then read its files.", arg(1)),
        ("m-index-reset", _) => tr!("Delete the search index and build it again?\n\nThis can take hours; searches may miss files until it's done. Your files aren't touched.").into(),
        ("m-search-service", 0) => tr!("Turn off Windows Search indexing?\n\nSearches in the Start menu, Outlook and other programs become slower or incomplete.").into(),
        ("index", _) if arg(0) == "revert" => tr!("Go back to Windows' own list of indexed locations?\n\nThis removes the folders you added and your exclusions.").into(),
        ("m-ai", 0) if arg(0) == "recall" => tr!("Remove Recall from this PC?\n\nWindows uninstalls it and deletes every snapshot of everyone who uses this PC. That can't be undone. The change needs a restart.").into(),
        ("m-ai", 0) if arg(0) == "snapshots" => tr!("Stop saving snapshots on this PC?\n\nWindows also deletes the snapshots it has, of everyone who uses this PC. That can't be undone.").into(),
        ("m-ai-all", _) if arg(0) == "off" => tr!("Turn off all of these AI features for everyone who uses this PC?\n\nWindows removes Recall and deletes its snapshots, which can't be undone. The change needs a restart.").into(),
        ("m-recall-limit", v) if v > 0 => tr!("Set this limit?\n\nWindows deletes the oldest snapshots that don't fit in it.").into(),
        ("agent-remove", _) => tf!("Remove the connector {0}?\n\nAI agents on this PC can't use it any more.", arg(1)),
        ("m-clear-activity", _) => tr!("Clear the activity history of your account on this PC?").into(),
        ("word-clear", _) => tr!("Remove every word from your personal dictionary?\n\nThe spell checker will mark them as mistakes again.").into(),
        _ => return None,
    };
    Some(q)
}

// ------------------------------------------------------------------ changes
fn apply(a: &Do, v: usize) -> Result<String, String> {
    let arg = |i: usize| a.args.get(i).map_or("", |s| s.as_str());
    let on = v != 0;
    let hk = HKEY_CURRENT_USER;
    if a.op.starts_with("m-") {
        let n = v.to_string();
        let mut args = vec![a.op];
        args.extend(a.args.iter().map(|s| s.as_str()));
        args.push(&n);
        let ok = run_elevated("privacy", &args);
        return match (a.op, ok) {
            ("m-scan", true) => Ok(tr!("The scan found no threats.").into()),
            ("m-scan", false) => Err(tr!("The scan didn't finish, or it found something: see the protection history in Windows Security.").into()),
            ("m-definitions", true) => Ok(tr!("The definitions are up to date.").into()),
            ("m-hvci" | "m-lsa" | "m-blocklist", true) => Ok(tr!("Restart the PC to finish this change.").into()),
            ("m-ai-all", true) => Ok(tr!("Restart the PC to finish this change.").into()),
            ("m-ai", true) if arg(0) == "recall" => Ok(tr!("Restart the PC to finish this change.").into()),
            ("m-ai" | "m-recall-limit" | "m-recall-leave" | "m-export", true) => Ok(tr!("Saved. Windows may need you to sign in again to use it.").into()),
            ("m-clear-activity", true) => Ok(tr!("The activity history on this PC was cleared.").into()),
            (_, true) => Ok(String::new()),
            _ => Err(tr!("The change wasn't made. It needs administrator rights, and Windows must allow it.").into()),
        };
    }
    let ok = match a.op {
        "cap" => consent(hk, arg(0), arg(1), on),
        // a 0/1 value of the user: key, value, "inverted" when 1 means off
        "user" => set_d(hk, arg(0), arg(1), if arg(2) == "inverted" { !on } else { on } as u32),
        "lang" => {
            const K: &str = r"Control Panel\International\User Profile";
            if on {
                num(hk, K, "HttpAcceptLanguageOptOut").is_none() || reg_delete_value(hk, K, "HttpAcceptLanguageOptOut")
            } else {
                set_d(hk, K, "HttpAcceptLanguageOptOut", 1)
            }
        }
        "suggest" => ["SubscribedContent-338393Enabled", "SubscribedContent-353694Enabled", "SubscribedContent-353696Enabled"].iter().all(|n| set_d(hk, &format!(r"{CV}\ContentDeliveryManager"), n, on as u32)),
        "ads" => {
            let k = format!(r"{CV}\AdvertisingInfo");
            if !on {
                reg_delete_value(hk, &k, "Id");
            }
            set_d(hk, &k, "Enabled", on as u32) && mirror(hk, "AdvertisingInfo", on as u32)
        }
        "offers" => {
            let k = format!(r"{CV}\Privacy");
            if num(hk, &k, "PersonalizedOffersEnabled").is_some() {
                set_d(hk, &k, "PersonalizedOffersEnabled", on as u32);
            }
            mirror(hk, "PersonalizedOffersEnabled", on as u32);
            set_d(hk, &k, "TailoredExperiencesWithDiagnosticDataEnabled", on as u32) && mirror(hk, "TailoredExperiencesWithDiagnosticDataEnabled", on as u32)
        }
        "ink" => {
            const K: &str = r"Software\Microsoft\InputPersonalization";
            mirror(hk, "InkingAndTypingPersonalization", on as u32);
            set_d(hk, K, "RestrictImplicitInkCollection", !on as u32)
                && set_d(hk, K, "RestrictImplicitTextCollection", !on as u32)
                && set_d(hk, &format!(r"{K}\TrainedDataStore"), "HarvestContacts", on as u32)
                && set_d(hk, r"Software\Microsoft\Personalization\Settings", "AcceptedPrivacyPolicy", on as u32)
        }
        "tipc" => {
            mirror(hk, "ImproveInkingAndTyping", on as u32);
            set_d(hk, r"Software\Microsoft\Input\TIPC", "Enabled", on as u32)
        }
        "feedback" => {
            const K: &str = r"Software\Microsoft\Siuf\Rules";
            let del = |n: &str| num(hk, K, n).is_none() || reg_delete_value(hk, K, n);
            match v {
                0 => del("NumberOfSIUFInPeriod") && del("PeriodInNanoSeconds"),
                1 => del("NumberOfSIUFInPeriod") && set_d(hk, K, "PeriodInNanoSeconds", 100_000_000),
                2 => set_d(hk, K, "NumberOfSIUFInPeriod", 1) && set_q(hk, K, "PeriodInNanoSeconds", 864_000_000_000),
                3 => set_d(hk, K, "NumberOfSIUFInPeriod", 1) && set_q(hk, K, "PeriodInNanoSeconds", 6_048_000_000_000),
                _ => set_d(hk, K, "NumberOfSIUFInPeriod", 0) && del("PeriodInNanoSeconds"),
            }
        }
        "voice-default" => a.args.get(v).is_some_and(|id| reg_set_string(hk, VOICE, "AgentActivationDefaultApp", id)),
        "agent-remove" => odr(&["mcp", "remove", arg(0)]).is_some(),
        "safesearch" => set_d(hk, SEARCH, "SafeSearchMode", v as u32),
        "override" => set_d(hk, &format!(r"{CV}\CPSS\Store\UserLocationOverridePrivacySetting"), "Value", on as u32),
        "background" => {
            if arg(0).is_empty() {
                set_d(hk, BACKGROUND, "GlobalUserDisabled", !on as u32) && set_d(hk, &format!(r"{CV}\Search"), "BackgroundAppGlobalToggle", on as u32)
            } else {
                let k = format!(r"{BACKGROUND}\{}", arg(0));
                set_d(hk, &k, "Disabled", !on as u32) && set_d(hk, &k, "DisabledByUser", !on as u32)
            }
        }
        "place" => match (arg(0).parse(), arg(1).parse()) {
            (Ok(a), Ok(b)) => geo::set(Some([a, b, 0.0])),
            _ => false,
        },
        "place-clear" => geo::set(None),
        "index" => index_change(arg(0), arg(1)) || run_elevated("privacy", &["m-index", arg(0), &arg(1).replace('\\', "|")]),
        "index-all" => {
            let kind = if on { "all" } else { "not-all" };
            index_change(kind, "") || run_elevated("privacy", &["m-index", kind, ""])
        }
        "word-add" => edit_words(arg(0), |w| {
            if !w.iter().any(|x| x == arg(1)) {
                w.push(arg(1).to_string());
            }
        }),
        "word-del" => edit_words(arg(0), |w| w.retain(|x| x != arg(1))),
        "word-clear" => dictionaries().iter().all(|(lang, _)| edit_words(lang, |w| w.retain(|x| x.starts_with('#')))),
        "word-export" => return export_words(),
        "reload" => true,
        _ => false,
    };
    if ok {
        Ok(String::new())
    } else {
        Err(tr!("Windows didn't accept the change.").into())
    }
}

/// The elevated run: an "m-" operation, its arguments, and the new value last.
pub fn elevated(args: &[String]) -> i32 {
    com_init();
    !machine(args) as i32
}
fn machine(args: &[String]) -> bool {
    let arg = |i: usize| args.get(i).map_or("", |s| s.as_str());
    let v: u32 = args.last().and_then(|s| s.parse().ok()).unwrap_or(0);
    let hk = HKEY_LOCAL_MACHINE;
    let del = |key: &str, name: &str| num(hk, key, name).is_none() || reg_delete_value(hk, key, name);
    match arg(0) {
        "m-cap" => {
            let known = CAPS.iter().map(|c| c.cap).chain(DEVICES.iter().map(|d| d.0)).chain(["passkeys", "passkeysEnumeration"]).any(|c| c == arg(1));
            known && consent(hk, arg(1), "", v != 0)
        }
        "m-service" => matches!(arg(1), "lfsvc") && set_service(arg(1), 3, None),
        "m-search-service" => set_service("WSearch", if v != 0 { 2 } else { 4 }, Some(v != 0)),
        "m-telemetry" => {
            let level = if v != 0 { 3 } else { 1 };
            mirror(hk, "AllowTelemetry", level);
            set_d(hk, DATA, "MaxTelemetryAllowed", level) && set_d(hk, DATA, "AllowTelemetry", level)
        }
        "m-transcript" => set_d(hk, TRANSCRIPT, "EnableEventTranscript", v),
        "m-activity" if v != 0 => del(SYS_POLICY, "PublishUserActivities") && del(SYS_POLICY, "UploadUserActivities") && (num(hk, SYS_POLICY, "EnableActivityFeed") != Some(0) || del(SYS_POLICY, "EnableActivityFeed")),
        "m-activity" => set_d(hk, SYS_POLICY, "PublishUserActivities", 0) && set_d(hk, SYS_POLICY, "UploadUserActivities", 0),
        "m-clear-activity" => clear_activity(arg(1)),
        "m-ai" => AI.iter().find(|f| f.id == arg(1)).is_some_and(|f| ai_set(f, v != 0)),
        // all of them, also when one fails
        "m-ai-all" if matches!(arg(1), "on" | "off") => AI.iter().fold(true, |ok, f| ai_set(f, arg(1) == "on") && ok),
        "m-export" if v != 0 => set_d(hk, AI_POLICY, "AllowRecallExport", 1),
        "m-export" => del(AI_POLICY, "AllowRecallExport"),
        "m-recall-limit" => {
            let (name, list) = if arg(1) == "size" { ("SetMaximumStorageSpaceForRecallSnapshots", RECALL_MB) } else { ("SetMaximumStorageDurationForRecallSnapshots", RECALL_DAYS) };
            match list.get(v as usize) {
                Some(0) => del(AI_POLICY, name),
                Some(&n) => set_d(hk, AI_POLICY, name, n),
                None => false,
            }
        }
        "m-recall-leave" => {
            let name = if arg(1) == "apps" { "DenyAppListForRecall" } else { "DenyUriListForRecall" };
            match clean_list(arg(2)) {
                Some(s) if s.is_empty() => reg_get_string(hk, AI_POLICY, name).is_none() || reg_delete_value(hk, AI_POLICY, name),
                Some(s) => reg_set_string(hk, AI_POLICY, name, &s),
                None => false,
            }
        }
        "m-find" => set_d(hk, FIND, "LocationSyncEnabled", v),
        "m-firewall" | "m-fw-block" => match arg(1).parse::<i32>() {
            Ok(p @ (1 | 2 | 4)) => firewall().is_some_and(|f| fw_set(&f, if arg(0) == "m-firewall" { 9 } else { 13 }, p, v != 0)),
            _ => false,
        },
        "m-fw-reset" => firewall().is_some_and(|f| unsafe {
            let reset: unsafe extern "system" fn(*mut c_void) -> HRESULT = f.f(22); // RestoreLocalFirewallDefaults
            reset(f.0) == 0
        }),
        "m-hvci" => (v == 0 || set_d(hk, GUARD, "EnableVirtualizationBasedSecurity", 1)) && set_d(hk, HVCI, "Enabled", v),
        "m-lsa" => set_d(hk, LSA, "RunAsPPL", if v != 0 { 2 /*without a UEFI lock*/ } else { 0 }),
        "m-blocklist" => set_d(hk, CI, "VulnerableDriverBlocklistEnable", v),
        "m-smartscreen" => reg_set_string(hk, EXPLORER, "SmartScreenEnabled", if v != 0 { "Warn" } else { "Off" }),
        "m-scan" => mp_cmd().is_some_and(|e| hidden_run(&e, &["-Scan", "-ScanType", "1"]) == Some(0)),
        "m-definitions" => mp_cmd().is_some_and(|e| hidden_run(&e, &["-SignatureUpdate"]) == Some(0)),
        "m-bde" => {
            let d = arg(2);
            let drive = d.len() == 2 && d.ends_with(':') && d.as_bytes()[0].is_ascii_alphabetic();
            let exe = expand_env(r"%SystemRoot%\System32\manage-bde.exe");
            drive
                && match arg(1) {
                    "off" => hidden_run(&exe, &["-off", d]) == Some(0),
                    "resume" => hidden_run(&exe, &["-protectors", "-enable", d]) == Some(0),
                    _ => false,
                }
        }
        "m-index-reset" => catalog().is_some_and(|c| unsafe {
            let reset: unsafe extern "system" fn(*mut c_void) -> HRESULT = c.f(7); // ISearchCatalogManager::Reset
            reset(c.0) >= 0
        }),
        // a last \ would escape the closing quote of the command line
        "m-index" => index_change(arg(1), &arg(2).replace('|', "\\")),
        _ => false,
    }
}

// ------------------------------------------------------------------ the pages
fn build(key: &str) -> Vec<Row> {
    let mut b = Rows::default();
    if let Some(c) = CAPS.iter().find(|c| c.key == key) {
        cap_rows(&mut b, c);
        match key {
            "PrivacyLocation2" => {
                b.section(tr!("More location settings"));
                location(&mut b);
            }
            "PrivacyWebcam" => {
                b.section(tr!("Related settings"));
                b.page(tr!("Cameras"), tr!("Connected cameras, default image settings"), "SettingsPageDevicesCameras");
                b.page(tr!("Sign-in options"), tr!("Windows Hello, security key, password"), "SettingsPageSignInOptions");
            }
            "PrivacyMicrophone2" => {
                b.section(tr!("Related settings"));
                b.nav(tr!("Voice activation"), tr!("Apps that answer to a spoken keyword"), go("PrivacyVoiceActivation"));
                b.page(tr!("Sound"), tr!("Input devices and volume"), "SettingsPageAudio");
            }
            "PrivacyGaze2" => {
                b.section(tr!("Related settings"));
                b.page(tr!("Eye control"), "", "SettingsPageEaseOfAccessEyeGaze");
            }
            _ => {}
        }
        return b.0;
    }
    match key {
        "Privacy" => general(&mut b),
        "PrivacySpeech" => speech(&mut b),
        "PrivacyPersonalization2" => {
            b.para(tr!("Windows can learn the words you type and write by hand to give you better suggestions. This stays on this PC."));
            const K: &str = r"Software\Microsoft\InputPersonalization";
            let n = |v: &str| num(HKEY_CURRENT_USER, K, v);
            let off = num(HKEY_LOCAL_MACHINE, r"Software\Policies\Microsoft\InputPersonalization", "RestrictImplicitTextCollection") == Some(1);
            let on = !off && n("RestrictImplicitTextCollection") != Some(1) && n("RestrictImplicitInkCollection") != Some(1) && num(HKEY_CURRENT_USER, r"Software\Microsoft\Personalization\Settings", "AcceptedPrivacyPolicy") != Some(0);
            b.switch(tr!("Custom inking and typing dictionary"), if off { BY_POLICY } else { tr!("Off: word suggestions use only the standard dictionaries of Windows") }, 0, on, !off, "ink", &[]);
            b.nav(tr!("Personal dictionary"), tr!("Words you added to the spell checker"), go("ViewUserDictionary"));
        }
        "ViewUserDictionary" => dictionary(&mut b),
        "SIUFSettings2" => diagnostics(&mut b),
        "PrivacyActivityHistory2" => {
            b.para(tr!("Windows can keep a history of the apps, files and sites you use, so that you can go back to them."));
            let n = |v: &str| num(HKEY_LOCAL_MACHINE, SYS_POLICY, v);
            let on = n("PublishUserActivities") != Some(0) && n("EnableActivityFeed") != Some(0);
            b.switch(tr!("Store activity history on this device"), tr!("For everyone who uses this PC. Turning it off sets the policy \"Allow publishing of User Activities\", which Windows' Settings shows as managed"), 0, on, true, "m-activity", &[]);
            let dir = expand_env(r"%LOCALAPPDATA%\ConnectedDevicesPlatform");
            if activity_files(&dir).is_empty() {
                b.text(tr!("Clear activity history"), tr!("There is no activity history of your account on this PC"), 0, "");
            } else {
                b.button(tr!("Clear activity history"), tr!("Deletes the history of your account on this PC"), 0, tr!("Clear"), "m-clear-activity", &[&dir]);
            }
            b.nav(tr!("Microsoft privacy dashboard"), tr!("See and delete what your Microsoft account keeps online"), open("https://account.microsoft.com/privacy"));
        }
        "SearchPermissionsAndHistory" => search(&mut b),
        "WindowsSearch2" => indexing(&mut b),
        "RationalizedSearchSetting" => {
            search(&mut b);
            indexing(&mut b);
        }
        "FindMyDevice2" => {
            b.para(tr!("Find my device keeps track of where this PC is, in case you lose it. It needs a Microsoft account of an administrator and the location services."));
            let off = num(HKEY_LOCAL_MACHINE, r"Software\Policies\Microsoft\FindMyDevice", "AllowFindMyDevice") == Some(0);
            let on = !off && num(HKEY_LOCAL_MACHINE, FIND, "LocationSyncEnabled") == Some(1);
            if on && !allowed(HKEY_LOCAL_MACHINE, "location", "") {
                b.warn(tr!("Location services are off, so this PC can't report where it is."));
            }
            b.switch(tr!("Find my device"), if off { BY_POLICY } else { tr!("Save this device's location periodically to your Microsoft account") }, 0, on, !off, "m-find", &[]);
            b.nav(tr!("Location"), tr!("Location services of this PC"), go("PrivacyLocation2"));
            b.nav(tr!("See all your devices linked to your account"), "account.microsoft.com", open("https://account.microsoft.com/devices"));
        }
        "DeviceEncryption2" => encryption(&mut b),
        "WindowsDefender" => {
            b.para(tr!("The state of what protects this PC."));
            antivirus(&mut b);
            firewall_rows(&mut b);
            device_security(&mut b);
            app_control(&mut b);
        }
        "SecurityVirusThreatProtection" => {
            antivirus(&mut b);
            app_control(&mut b);
        }
        "SecurityDeviceProtection" => device_security(&mut b),
        "PrivacyVoiceActivation" => {
            b.para(tr!("Apps such as voice assistants can listen for a spoken keyword while they are closed."));
            let n = |v: &str| num(HKEY_CURRENT_USER, VOICE, v) != Some(0);
            let pol = |v: &str| num(HKEY_LOCAL_MACHINE, APP_POLICY, v).filter(|v| *v == 1 || *v == 2);
            let (p, pl) = (pol("LetAppsActivateWithVoice"), pol("LetAppsActivateWithVoiceAboveLock"));
            let on = p.map_or(n("AgentActivationEnabled"), |p| p == 1);
            let lock = pl.map_or(num(HKEY_CURRENT_USER, VOICE, "AgentActivationOnLockScreenEnabled") == Some(1), |p| p == 1);
            if !allowed(HKEY_LOCAL_MACHINE, "microphone", "") || !allowed(HKEY_CURRENT_USER, "microphone", "") {
                b.warn(tr!("Apps have no access to the microphone, so voice activation can't work."));
            }
            b.switch(tr!("Let apps access voice activation services"), if p.is_some() { BY_POLICY } else { tr!("Apps can listen and respond to voice keywords") }, 0, on, p.is_none(), "user", &[VOICE, "AgentActivationEnabled"]);
            b.switch(tr!("Let apps use voice activation when this device is locked"), if pl.is_some() { BY_POLICY } else { "" }, 1, on && lock, on && pl.is_none(), "user", &[VOICE, "AgentActivationOnLockScreenEnabled"]);
            voice_apps(&mut b, on && p.is_none(), lock && pl.is_none());
            b.nav(tr!("Microphone"), tr!("Choose which apps can use the microphone"), go("PrivacyMicrophone2"));
        }
        "PrivacyBackgroundApps" => {
            b.para(tr!("Apps from the Store can get info, send notifications and stay up to date while you aren't using them."));
            let pol = num(HKEY_LOCAL_MACHINE, APP_POLICY, "LetAppsRunInBackground").filter(|v| *v == 1 || *v == 2);
            let on = pol.map_or(num(HKEY_CURRENT_USER, BACKGROUND, "GlobalUserDisabled") != Some(1), |p| p == 1);
            b.switch(tr!("Let apps run in the background"), if pol.is_some() { BY_POLICY } else { "" }, 0, on, pol.is_none(), "background", &[""]);
            let pk = packages();
            let mut v: Vec<(String, String)> = Key::open(HKEY_CURRENT_USER, BACKGROUND, 0).map(|k| k.subkeys()).unwrap_or_default().into_iter().filter_map(|(id, _)| Some((package_name(&pk, &id)?, id))).collect();
            v.sort_by_key(|a| a.0.to_lowercase());
            for (name, id) in v {
                let k = format!(r"{BACKGROUND}\{id}");
                let off = num(HKEY_CURRENT_USER, &k, "Disabled") == Some(1) || num(HKEY_CURRENT_USER, &k, "DisabledByUser") == Some(1);
                b.switch(&name, "", 1, !off, on && pol.is_none(), "background", &[&id]);
            }
        }
        "PrivacyPasskeys" => {
            b.para(tr!("Which apps and sites can use the passkeys saved on this PC, and which can see the list of them."));
            let pk = packages();
            for (c, title, name) in [("passkeys", tr!("Passkey access"), tr!("Use your passkeys")), ("passkeysEnumeration", tr!("Passkeys autofill access"), tr!("See which passkeys you have"))] {
                b.section(title);
                let on = allowed(HKEY_LOCAL_MACHINE, c, "");
                b.switch(name, tr!("Anyone using this device can choose if apps have access when this is on"), 0, on, true, "m-cap", &[c]);
                let (mut a, d) = (apps_of(HKEY_CURRENT_USER, c, false, &pk, true), apps_of(HKEY_CURRENT_USER, c, true, &pk, false));
                a.extend(d);
                for x in &a {
                    app_row(&mut b, c, x, on);
                }
                if a.is_empty() {
                    b.text(tr!("No app or site has asked for this access"), "", 1, "");
                }
            }
        }
        "PrivacyCustomPeripherals" => {
            let on = allowed(HKEY_LOCAL_MACHINE, "bluetoothSync", "");
            b.switch(tr!("Communicate with unpaired devices"), tr!("Let apps share and sync info with wireless devices that aren't paired with this PC"), 0, on && allowed(HKEY_CURRENT_USER, "bluetoothSync", ""), on, "cap", &["bluetoothSync", ""]);
            b.nav(tr!("Choose which apps can communicate with unpaired devices"), "", go("PrivacyOpenDevicesAdvanced"));
            let pk = packages();
            let mut any = false;
            for (c, title) in DEVICES {
                let v = apps_of(HKEY_CURRENT_USER, c, false, &pk, false);
                if v.is_empty() {
                    continue;
                }
                any = true;
                b.section(title);
                let on = allowed(HKEY_LOCAL_MACHINE, c, "") && allowed(HKEY_CURRENT_USER, c, "");
                b.switch(tr!("Let apps use them"), "", 0, on, allowed(HKEY_LOCAL_MACHINE, c, ""), "cap", &[c, ""]);
                for a in &v {
                    app_row(&mut b, c, a, on);
                }
            }
            if !any {
                b.para(tr!("No app has asked for access to other devices."));
            }
        }
        "PrivacyA9" => recall(&mut b),
        "AdvancedA9" => recall_more(&mut b),
        "PrivacyC2D" => click_to_do(&mut b),
        "AIComponents" => ai_components(&mut b),
        "PrivacyAgentTools" | "AgentTools" | "AgentTools2" => agent_tools(&mut b),
        _ => {}
    }
    b.0
}

fn general(b: &mut Rows) {
    let hk = HKEY_CURRENT_USER;
    let n = |k: &str, v: &str| num(hk, k, v);
    let (privacy, ads, adv, cdm) = (format!(r"{CV}\Privacy"), format!(r"{CV}\AdvertisingInfo"), format!(r"{EXPLORER}\Advanced"), format!(r"{CV}\ContentDeliveryManager"));
    let off = n(r"Software\Policies\Microsoft\Windows\CloudContent", "DisableTailoredExperiencesWithDiagnosticData") == Some(1);
    b.switch(tr!("Personalized offers"), if off { BY_POLICY } else { tr!("Let Microsoft use your diagnostic data to show you personalized tips, ads and recommendations") }, 0, !off && n(&privacy, "TailoredExperiencesWithDiagnosticDataEnabled") == Some(1), !off, "offers", &[]);
    b.switch(tr!("Let websites show me locally relevant content by accessing my language list"), "", 0, n(r"Control Panel\International\User Profile", "HttpAcceptLanguageOptOut") != Some(1), true, "lang", &[]);
    b.switch(tr!("Let Windows improve Start and search results by tracking app launches"), "", 0, n(&adv, "Start_TrackProgs") != Some(0), true, "user", &[&adv, "Start_TrackProgs"]);
    let acc = format!(r"{CV}\SystemSettings\AccountNotifications");
    b.switch(tr!("Show me notifications in the Settings app"), tr!("Notifications about your Microsoft account in Windows' Settings"), 0, n(&acc, "EnableAccountNotifications") != Some(0), true, "user", &[&acc, "EnableAccountNotifications"]);
    let sug = ["SubscribedContent-338393Enabled", "SubscribedContent-353694Enabled", "SubscribedContent-353696Enabled"].iter().any(|v| n(&cdm, v) != Some(0));
    b.switch(tr!("Show me suggested content in the Settings app"), "", 0, sug, true, "suggest", &[]);
    let off = num(HKEY_LOCAL_MACHINE, r"Software\Policies\Microsoft\Windows\AdvertisingInfo", "DisabledByGroupPolicy") == Some(1);
    b.switch(tr!("Let apps show me personalized ads by using my advertising ID"), if off { BY_POLICY } else { tr!("Turning this off resets the ID. You see as many ads, but less relevant ones") }, 0, !off && n(&ads, "Enabled") == Some(1), !off, "ads", &[]);
    b.section(tr!("Related links"));
    b.nav(tr!("Microsoft privacy dashboard"), tr!("See and delete what your Microsoft account keeps online"), open("https://account.microsoft.com/privacy"));
    b.nav(tr!("Privacy statement"), "", open("https://go.microsoft.com/fwlink/?LinkId=521839"));
}

fn speech(b: &mut Rows) {
    const K: &str = r"Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy";
    let off = num(HKEY_LOCAL_MACHINE, r"Software\Policies\Microsoft\InputPersonalization", "AllowInputPersonalization") == Some(0);
    b.para(tr!("Voice typing and apps that use Microsoft's online speech recognition send your voice to Microsoft, which turns it into text. When this is off, speech features that work on the PC itself, such as voice access, still work."));
    b.switch(tr!("Online speech recognition"), if off { BY_POLICY } else { tr!("Use your voice for apps using Microsoft's online speech recognition technology") }, 0, !off && num(HKEY_CURRENT_USER, K, "HasAccepted") == Some(1), !off, "user", &[K, "HasAccepted"]);
    b.section(tr!("Related settings"));
    b.nav(tr!("Microphone"), tr!("Choose which apps can use the microphone"), go("PrivacyMicrophone2"));
    b.nav(tr!("Voice activation"), tr!("Apps that answer to a spoken keyword"), go("PrivacyVoiceActivation"));
}

fn diagnostics(b: &mut Rows) {
    let lm = HKEY_LOCAL_MACHINE;
    let pol = num(lm, DATA_POLICY, "AllowTelemetry");
    let level = pol.or(num(lm, DATA, "AllowTelemetry")).unwrap_or(1);
    b.section(tr!("Diagnostic data"));
    let what = match level {
        0 => tr!("Now: off (level 0). Only Enterprise, Education and Server editions really send nothing; the others send the required data"),
        1 => tr!("Now: required data only (level 1): info about the device, its settings and whether it works properly"),
        2 => tr!("Now: enhanced (level 2): required data, plus how Windows and its apps are used and how they perform"),
        _ => tr!("Now: optional data (level 3): also the sites you browse, how you use apps and features, and more on errors, which can include parts of a file you were using"),
    };
    let what = if pol.is_some() { format!("{what}  \u{2022}  {BY_POLICY}") } else { what.to_string() };
    b.switch(tr!("Send optional diagnostic data"), &what, 0, level >= 3, pol.is_none(), "m-telemetry", &[]);
    b.text(tr!("Connected User Experiences and Telemetry"), tr!("The service that sends the data"), 1, service_text("DiagTrack"));
    b.switch(tr!("Improve inking and typing"), if level >= 3 { tr!("Send what you type and write by hand to Microsoft, to improve recognition and suggestions") } else { tr!("Only with optional diagnostic data on") }, 0, level >= 3 && num(HKEY_CURRENT_USER, r"Software\Microsoft\Input\TIPC", "Enabled") == Some(1), level >= 3, "tipc", &[]);
    b.section(tr!("View and delete diagnostic data"));
    b.switch(tr!("Turn on the Diagnostic Data Viewer"), tr!("Keeps a copy of the data on this PC to look at; it can take up to 1 GB"), 0, num(lm, TRANSCRIPT, "EnableEventTranscript") == Some(1), true, "m-transcript", &[]);
    b.nav(tr!("Get the Diagnostic Data Viewer"), tr!("In the Microsoft Store"), open("ms-windows-store://pdp/?productid=9N8WTRRSQ8F7"));
    b.nav(tr!("Delete diagnostic data"), tr!("On Microsoft's privacy dashboard, for your account"), open("https://account.microsoft.com/privacy"));
    b.section(tr!("Feedback"));
    const K: &str = r"Software\Microsoft\Siuf\Rules";
    let off = num(lm, DATA_POLICY, "DoNotShowFeedbackNotifications") == Some(1);
    let cur = match (num(HKEY_CURRENT_USER, K, "NumberOfSIUFInPeriod"), num(HKEY_CURRENT_USER, K, "PeriodInNanoSeconds")) {
        (None, None) => Some(0),
        (None, Some(100_000_000)) => Some(1),
        (Some(1), Some(864_000_000_000)) => Some(2),
        (Some(1), Some(6_048_000_000_000)) => Some(3),
        (Some(0), _) => Some(4),
        _ => None,
    };
    b.combo(tr!("Feedback frequency"), if off { BY_POLICY } else { tr!("How often Windows may ask for your feedback") }, &[tr!("Automatically (Recommended)"), tr!("Always"), tr!("Once a day"), tr!("Once a week"), tr!("Never")], if off { Some(4) } else { cur }, !off, "feedback", &[]);
}

fn search(b: &mut Rows) {
    let n = |v: &str| num(HKEY_CURRENT_USER, SEARCH, v);
    b.section(tr!("Search history"));
    b.switch(tr!("Search history on this device"), tr!("Improve your search results by letting Windows Search store your search history on this device"), 0, n("IsDeviceSearchHistoryEnabled") != Some(0), true, "user", &[SEARCH, "IsDeviceSearchHistoryEnabled"]);
    b.nav(tr!("Web search history"), tr!("What Bing keeps for your Microsoft account"), open("https://www.bing.com/profile/history"));
    b.section(tr!("Results"));
    b.switch(tr!("Show search highlights"), tr!("Suggestions and pictures of the day in the search box and on the search home page"), 0, n("IsDynamicSearchBoxEnabled") != Some(0), true, "user", &[SEARCH, "IsDynamicSearchBoxEnabled"]);
    b.combo("SafeSearch", tr!("Whether Windows Search shows adult content in web previews"), &[tr!("Off"), tr!("Moderate"), tr!("Strict")], Some(n("SafeSearchMode").unwrap_or(1) as usize).filter(|i| *i < 3), true, "safesearch", &[]);
    b.section(tr!("Search the content of your accounts"));
    b.switch(tr!("Microsoft account"), tr!("Outlook, OneDrive and other services"), 0, n("IsMSACloudSearchEnabled") != Some(0), true, "user", &[SEARCH, "IsMSACloudSearchEnabled"]);
    b.switch(tr!("Work or school account"), tr!("OneDrive, SharePoint, Outlook and other services"), 0, n("IsAADCloudSearchEnabled") != Some(0), true, "user", &[SEARCH, "IsAADCloudSearchEnabled"]);
    b.section(tr!("Related settings"));
    b.nav(tr!("General privacy"), "", go("Privacy"));
    b.page(tr!("Taskbar"), tr!("The search box on the taskbar"), "SettingsPageTaskbar");
}

// ------------------------------------------------------------------ personal dictionary
/// The spell checker's word lists: (language folder, words). A line with # is a header.
fn dictionaries() -> Vec<(String, Vec<String>)> {
    let dir = expand_env(r"%APPDATA%\Microsoft\Spelling");
    let mut v: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let lang = e.file_name().to_string_lossy().to_string();
        let words = read_words(&lang)?;
        Some((lang, words.0))
    }).collect();
    v.sort();
    v
}
fn dic_path(lang: &str) -> String {
    expand_env(&format!(r"%APPDATA%\Microsoft\Spelling\{lang}\default.dic"))
}
/// Words, and whether the file is UTF-16. None when it can't be read.
fn read_words(lang: &str) -> Option<(Vec<String>, bool)> {
    let raw = std::fs::read(dic_path(lang)).ok()?;
    let (s, wide) = if raw.starts_with(&[0xff, 0xfe]) {
        let u: Vec<u16> = raw[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        (String::from_utf16(&u).ok()?, true)
    } else {
        (String::from_utf8(raw).ok()?, false)
    };
    Some((s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect(), wide))
}
fn edit_words(lang: &str, f: impl FnOnce(&mut Vec<String>)) -> bool {
    let path = dic_path(lang);
    let (mut words, wide) = match read_words(lang) {
        Some(x) => x,
        // never overwrite a file we couldn't read
        None if path_exists(&path) => return false,
        None => (vec![], true),
    };
    f(&mut words);
    let text: String = words.iter().map(|w| format!("{w}\r\n")).collect();
    let bytes = if wide { [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(|c| c.to_le_bytes())).collect() } else { text.into_bytes() };
    let _ = std::fs::create_dir_all(parent_path(&path).unwrap_or_default());
    // through a second file, so that a failure leaves the old list
    let tmp = format!("{path}.new");
    std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_ok()
}
fn export_words() -> Result<String, String> {
    let dir = known_folder(&folders::DOCUMENTS).ok_or(tr!("The Documents folder wasn't found."))?;
    let all: Vec<String> = dictionaries().into_iter().flat_map(|d| d.1).filter(|w| !w.starts_with('#')).collect();
    let path = (1..1000).map(|i| join_path(&dir, &if i == 1 { "Personal dictionary.txt".to_string() } else { format!("Personal dictionary ({0}).txt", i) })).find(|p| !path_exists(p)).ok_or(tr!("Too many exported lists."))?;
    std::fs::write(&path, all.join("\r\n")).map_err(|e| e.to_string())?;
    Ok(tf!("Saved as {0}", path))
}
fn dictionary(b: &mut Rows) {
    b.para(tr!("Words you added to the spell checker of Windows, which many apps use. They are no longer marked as mistakes."));
    let all = dictionaries();
    let n: usize = all.iter().map(|d| d.1.iter().filter(|w| !w.starts_with('#')).count()).sum();
    b.button(tr!("Add a word"), "", 0, tr!("Add"), "ui-word", &[]);
    if n == 0 {
        return b.para(tr!("Your personal dictionary is empty."));
    }
    b.button(tr!("Export the words"), tr!("To a text file in Documents"), 0, tr!("Export"), "word-export", &[]);
    b.button(tr!("Clear the dictionary"), &tn!(n, "{0} word", "{0} words", n), 0, tr!("Clear"), "word-clear", &[]);
    for (lang, words) in &all {
        let mut w: Vec<&String> = words.iter().filter(|w| !w.starts_with('#')).collect();
        if w.is_empty() {
            continue;
        }
        w.sort_by_key(|w| w.to_lowercase());
        b.section(if lang == "neutral" { tr!("All languages") } else { lang });
        for x in w.iter().take(500) {
            b.button(x, "", 0, tr!("Remove"), "word-del", &[lang, x]);
        }
        if w.len() > 500 {
            b.para(&tf!("And {0} more.", w.len() - 500));
        }
    }
}

// ------------------------------------------------------------------ activity history
/// The databases of the activity history under ConnectedDevicesPlatform.
fn activity_files(dir: &str) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
        .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
        .filter(|f| f.file_name().to_string_lossy().starts_with("ActivitiesCache.db") && f.file_type().is_ok_and(|t| t.is_file()))
        .map(|f| f.path()).collect()
}
fn clear_activity(dir: &str) -> bool {
    if !dir.to_lowercase().ends_with(r"\appdata\local\connecteddevicesplatform") {
        return false;
    }
    // the service that has the files open runs once per signed-in user ("CDPUserSvc_1a2b3")
    let svcs: Vec<String> = Key::open(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Services", 0).map(|k| k.subkeys()).unwrap_or_default().into_iter().map(|s| s.0).filter(|s| s.starts_with("CDPUserSvc_") && service(s).is_some_and(|x| x.0)).collect();
    for s in &svcs {
        stop_service(s);
    }
    let ok = activity_files(dir).iter().fold(true, |ok, f| std::fs::remove_file(f).is_ok() && ok);
    for s in &svcs {
        with_service(s, 0x10 /*SERVICE_START*/, |h| unsafe { StartServiceW(h, 0, null()) } != 0);
    }
    ok
}

// ------------------------------------------------------------------ location
fn location(b: &mut Rows) {
    let on = allowed(HKEY_LOCAL_MACHINE, "location", "") && allowed(HKEY_CURRENT_USER, "location", "");
    match geo::get() {
        Some(p) => {
            let (la, lo) = (format!("{:.4}", p[0]), format!("{:.4}", p[1]));
            b.button(tr!("Default location"), &tf!("{0}, {1}. Used when a more exact location can't be found", la, lo), 0, tr!("Change"), "ui-place", &[&la, &lo]);
            b.button(tr!("Remove the default location"), "", 1, tr!("Clear"), "place-clear", &[]);
        }
        None => b.button(tr!("Default location"), tr!("Windows, apps and services use it when a more exact location can't be found"), 0, tr!("Set default"), "ui-place", &[]),
    }
    b.switch(tr!("Allow location override"), tr!("Let programs such as Remote Desktop replace this PC's location with another"), 0, num(HKEY_CURRENT_USER, &format!(r"{CV}\CPSS\Store\UserLocationOverridePrivacySetting"), "Value") != Some(0), on, "override", &[]);
    let k = format!(r"{STORE}\location");
    b.switch(tr!("Notify when apps request location"), tr!("Windows asks before an app gets your location. When off, apps without permission are refused silently"), 0, num(HKEY_CURRENT_USER, &k, "ShowGlobalPrompts") != Some(0), true, "user", &[&k, "ShowGlobalPrompts"]);
}

/// The default location: Geolocator.DefaultGeoposition (WinRT).
mod geo {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    /// Latitude, longitude, altitude: BasicGeoposition.
    type Pos = [f64; 3];
    const STATICS2: GUID = iid("993011a2-fa1c-4631-a71d-0dbeb1250d9c");
    const REFERENCE: GUID = iid("e4d5dda6-f57c-57cc-b67f-2939a901dabe"); // IReference<BasicGeoposition>
    const UNKNOWN: GUID = iid("00000000-0000-0000-c000-000000000046");
    const INSPECTABLE: GUID = iid("af86e2e0-b12d-4c6a-9c5a-d7aa65101e90");
    const AGILE: GUID = iid("94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90");

    fn statics() -> Option<Com> {
        factory("Windows.Devices.Geolocation.Geolocator", &STATICS2)
    }
    pub fn get() -> Option<Pos> {
        let r = crate::quick::winrt::get_obj(&statics()?, 8)?;
        let mut p: Pos = [0.0; 3];
        let value: unsafe extern "system" fn(*mut c_void, *mut Pos) -> HRESULT = unsafe { r.f(6) };
        (unsafe { value(r.0, &mut p) } == 0).then_some(p)
    }
    pub fn set(p: Option<Pos>) -> bool {
        let Some(s) = statics() else { return false };
        let boxed = p.map(|p| Com(Box::into_raw(Box::new(Boxed { vt: &VT, refs: AtomicU32::new(1), p })) as *mut c_void));
        let put: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = unsafe { s.f(7) };
        unsafe { put(s.0, boxed.as_ref().map_or(null_mut(), |b| b.0)) >= 0 }
    }

    /// The IReference handed to Windows.
    #[repr(C)]
    struct Boxed {
        vt: &'static Vt,
        refs: AtomicU32,
        p: Pos,
    }
    #[repr(C)]
    struct Vt {
        qi: unsafe extern "system" fn(*mut Boxed, *const GUID, *mut *mut c_void) -> HRESULT,
        add: unsafe extern "system" fn(*mut Boxed) -> u32,
        release: unsafe extern "system" fn(*mut Boxed) -> u32,
        iids: unsafe extern "system" fn(*mut Boxed, *mut u32, *mut *mut GUID) -> HRESULT,
        class: unsafe extern "system" fn(*mut Boxed, *mut *mut c_void) -> HRESULT,
        trust: unsafe extern "system" fn(*mut Boxed, *mut i32) -> HRESULT,
        value: unsafe extern "system" fn(*mut Boxed, *mut Pos) -> HRESULT,
    }
    static VT: Vt = Vt { qi, add, release, iids, class, trust, value };
    unsafe extern "system" fn qi(this: *mut Boxed, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if [UNKNOWN, INSPECTABLE, AGILE, REFERENCE].contains(&*id) {
            add(this);
            *out = this as *mut c_void;
            return 0;
        }
        *out = null_mut();
        0x8000_4002u32 as i32 // E_NOINTERFACE
    }
    unsafe extern "system" fn add(this: *mut Boxed) -> u32 {
        (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn release(this: *mut Boxed) -> u32 {
        let n = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if n == 0 {
            drop(Box::from_raw(this));
        }
        n
    }
    unsafe extern "system" fn iids(_: *mut Boxed, n: *mut u32, out: *mut *mut GUID) -> HRESULT {
        *n = 0;
        *out = null_mut();
        0
    }
    unsafe extern "system" fn class(_: *mut Boxed, out: *mut *mut c_void) -> HRESULT {
        *out = null_mut(); // the empty string
        0
    }
    unsafe extern "system" fn trust(_: *mut Boxed, out: *mut i32) -> HRESULT {
        *out = 0;
        0
    }
    unsafe extern "system" fn value(this: *mut Boxed, out: *mut Pos) -> HRESULT {
        *out = (*this).p;
        0
    }
}

// ------------------------------------------------------------------ search index
/// The catalog of Windows Search (ISearchCatalogManager).
fn catalog() -> Option<Com> {
    let m = create(&iid("7d096c5f-ac08-4f1f-beb7-5c22c517ce39"), 4 /*CLSCTX_LOCAL_SERVER*/, &iid("ab310581-ac80-11d1-8df3-00c04fb6ef69"))?;
    let get: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT = unsafe { m.f(10) };
    let mut p = null_mut();
    (unsafe { get(m.0, wz("SystemIndex").as_ptr(), &mut p) } >= 0 && !p.is_null()).then(|| Com(p))
}
/// ISearchCrawlScopeManager: what is indexed.
fn scopes(cat: &Com) -> Option<Com> {
    crate::quick::winrt::get_obj(cat, 28)
}
struct Rule {
    url: String,
    include: bool,
    default: bool,
}
fn rules(s: &Com) -> Vec<Rule> {
    let mut v = vec![];
    let Some(e) = crate::quick::winrt::get_obj(s, 10) else { return v };
    let next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT = unsafe { e.f(3) };
    while v.len() < 2000 {
        let (mut p, mut n) = (null_mut(), 0u32);
        if unsafe { next(e.0, 1, &mut p, &mut n) } != 0 || p.is_null() {
            break;
        }
        let r = Com(p);
        let flag = |slot| crate::quick::winrt::get_i32(&r, slot).unwrap_or(0) != 0;
        let mut u: *mut u16 = null_mut();
        let url: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = unsafe { r.f(3) };
        if unsafe { url(r.0, &mut u) } == 0 && !u.is_null() {
            v.push(Rule { url: unsafe { take_cotask_str(u) }, include: flag(4), default: flag(5) });
        }
    }
    v
}
fn add_rule(s: &Com, url: &str, include: bool, over: bool) -> bool {
    // AddUserScopeRule(url, include, override children, follow flags)
    let add: unsafe extern "system" fn(*mut c_void, *const u16, BOOL, BOOL, u32) -> HRESULT = unsafe { s.f(8) };
    unsafe { add(s.0, wz(url).as_ptr(), include as BOOL, over as BOOL, 0) >= 0 }
}
fn remove_rule(s: &Com, url: &str) -> bool {
    let remove: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT = unsafe { s.f(9) };
    unsafe { remove(s.0, wz(url).as_ptr()) >= 0 }
}
fn in_scope(s: &Com, url: &str) -> bool {
    let mut b: BOOL = 0;
    let f: unsafe extern "system" fn(*mut c_void, *const u16, *mut BOOL) -> HRESULT = unsafe { s.f(13) };
    unsafe { f(s.0, wz(url).as_ptr(), &mut b) >= 0 && b != 0 }
}
fn index_change(kind: &str, url: &str) -> bool {
    let Some(s) = catalog().and_then(|c| scopes(&c)) else { return false };
    let roots = || fixed_drives().into_iter().map(|d| format!("file:///{d}\\"));
    let ok = match kind {
        "include" => add_rule(&s, url, true, false),
        "exclude" => add_rule(&s, url, false, true),
        "remove" => remove_rule(&s, url),
        "all" => roots().fold(true, |ok, r| add_rule(&s, &r, true, false) && ok),
        "not-all" => roots().filter(|r| in_scope(&s, r)).fold(true, |ok, r| remove_rule(&s, &r) && ok),
        "revert" => unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = s.f(15);
            f(s.0) >= 0
        },
        _ => false,
    };
    let save: unsafe extern "system" fn(*mut c_void) -> HRESULT = unsafe { s.f(16) };
    ok && unsafe { save(s.0) } >= 0
}
/// "file:///C:\[volume id]\Users\" -> "C:\Users".
fn url_path(url: &str) -> Option<String> {
    let p = url.strip_prefix("file:///")?;
    let p = match (p.find('['), p.find("]\\")) {
        (Some(a @ 3), Some(b)) if b == a + 37 => format!("{}{}", &p[..a], &p[b + 2..]),
        _ => p.to_string(),
    };
    Some(if p.len() > 3 { p.trim_end_matches('\\').to_string() } else { p })
}
fn indexing(b: &mut Rows) {
    b.section(tr!("Search indexing"));
    let Some((running, start)) = service("WSearch") else {
        return b.para(tr!("Windows Search isn't part of this Windows. Searches in Rusty Explorer look through the folders themselves."));
    };
    b.switch(tr!("Windows Search service"), if running { tr!("Keeps an index of your files, so that searches are fast") } else if start == 4 { tr!("Turned off: searches look through the folders themselves") } else { tr!("Not running") }, 0, running, true, "m-search-service", &[]);
    if !running {
        return;
    }
    let Some(cat) = catalog() else { return b.warn(tr!("Windows Search doesn't answer. Try again in a moment.")) };
    unsafe {
        let (mut st, mut why, mut n, mut q) = (0i32, 0i32, 0i32, [0i32; 3]);
        let status: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> HRESULT = cat.f(6);
        let items: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT = cat.f(15);
        let left: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32, *mut i32) -> HRESULT = cat.f(16);
        let ok = status(cat.0, &mut st, &mut why) >= 0;
        let text = match st {
            _ if !ok => tr!("Unknown"),
            0 => tr!("Indexing complete"),
            1 => tr!("Paused"),
            2 => tr!("Recovering"),
            3 | 4 | 5 => tr!("Indexing in progress"),
            _ => tr!("Shutting down"),
        };
        items(cat.0, &mut n);
        left(cat.0, &mut q[0], &mut q[1], &mut q[2]);
        let waiting: i64 = q.iter().map(|x| (*x).max(0) as i64).sum();
        b.button(text, &tf!("{0} items indexed  •  {1} waiting", fmt_count(n.max(0) as u64), fmt_count(waiting as u64)), 0, tr!("Refresh"), "reload", &[]);
    }
    let Some(s) = scopes(&cat) else { return };
    let drives = fixed_drives();
    let whole = !drives.is_empty() && drives.iter().all(|d| in_scope(&s, &format!("file:///{d}\\")));
    b.switch(tr!("Search the entire PC"), tr!("Like the Enhanced mode of Windows: indexes all the drives except the excluded folders. Off: your libraries, desktop and Start menu. The first time takes long and uses more battery"), 0, whole, true, "index-all", &[]);
    let v = rules(&s);
    let shown = |inc: bool| {
        let mut l: Vec<(String, &Rule)> = v.iter().filter(|r| r.include == inc && !r.url.contains('*')).filter_map(|r| Some((url_path(&r.url)?, r))).collect();
        l.sort_by_key(|x| x.0.to_lowercase());
        l
    };
    b.section(tr!("Indexed locations"));
    b.button(tr!("Add a folder"), "", 0, tr!("Add"), "ui-folder", &["include"]);
    for (p, r) in shown(true) {
        if r.default {
            b.button(&p, tr!("Set by Windows"), 1, tr!("Exclude"), "index", &["exclude", &r.url]);
        } else {
            b.button(&p, "", 1, tr!("Remove"), "index", &["remove", &r.url]);
        }
    }
    b.section(tr!("Excluded folders"));
    b.button(tr!("Add an excluded folder"), tr!("Searches won't find what is in it by the index"), 0, tr!("Add"), "ui-folder", &["exclude"]);
    for (p, r) in shown(false) {
        if r.default {
            b.text(&p, tr!("Set by Windows"), 1, "");
        } else {
            b.button(&p, "", 1, tr!("Remove"), "index", &["remove", &r.url]);
        }
    }
    b.section(tr!("More"));
    b.button(tr!("Default locations"), tr!("Remove the folders and exclusions you added"), 0, tr!("Restore"), "index", &["revert", ""]);
    b.button(tr!("Rebuild the index"), tr!("When searches miss files that are there"), 0, tr!("Rebuild"), "m-index-reset", &[]);
    b.run(tr!("Advanced indexing options"), tr!("File types, location of the index"), "rundll32.exe shell32.dll,Control_RunDLL srchadmin.dll");
}

// ------------------------------------------------------------------ encryption
/// BitLocker state of a drive ("C:"), as the shell shows it: no administrator rights needed.
fn bitlocker(drive: &str) -> Option<i32> {
    #[repr(C)]
    struct PropKey {
        fmtid: GUID,
        pid: u32,
    }
    unsafe {
        let by_name: unsafe extern "system" fn(*const u16, *mut PropKey) -> HRESULT = std::mem::transmute(dynproc("propsys.dll", b"PSGetPropertyKeyFromName\0")?);
        let mut k = PropKey { fmtid: GUID::default(), pid: 0 };
        if by_name(wz("System.Volume.BitLockerProtection").as_ptr(), &mut k) != 0 {
            return None;
        }
        let mut p = null_mut();
        // IShellItem2
        if SHCreateItemFromParsingName(wz(&format!("{drive}\\")).as_ptr(), null_mut(), &iid("7e9fb0d3-919f-4307-ab2e-9b1860310c93"), &mut p) != 0 || p.is_null() {
            return None;
        }
        let it = Com(p);
        let int: unsafe extern "system" fn(*mut c_void, *const PropKey, *mut i32) -> HRESULT = it.f(16);
        let mut v = 0;
        (int(it.0, &k, &mut v) == 0).then_some(v)
    }
}
fn bitlocker_text(v: Option<i32>) -> &'static str {
    match v {
        Some(1) => tr!("Encrypted"),
        Some(2) => tr!("Not encrypted"),
        Some(3) => tr!("Encrypting"),
        Some(4) => tr!("Decrypting"),
        Some(5) => tr!("Protection suspended"),
        Some(6) => tr!("Locked"),
        Some(8) => tr!("Waiting for activation"),
        _ => tr!("Not available"),
    }
}
fn encryption(b: &mut Rows) {
    b.para(tr!("Encryption keeps your files from being read by anyone who takes the drive out of this PC."));
    let has_tool = path_exists(&expand_env(r"%SystemRoot%\System32\manage-bde.exe"));
    for d in fixed_drives() {
        let st = bitlocker(&d);
        let desc = match st {
            Some(5) => tr!("The drive is encrypted, but its key isn't protected until you resume"),
            Some(8) => tr!("The drive is encrypted, but isn't protected until a recovery key is saved: sign in with a Microsoft account, or turn on BitLocker"),
            _ => "",
        };
        b.text(&tf!("Drive {0}", d), desc, 0, bitlocker_text(st));
        if has_tool && st == Some(5) {
            b.button(tr!("Resume protection"), "", 1, tr!("Resume"), "m-bde", &["resume", &d]);
        }
        if has_tool && matches!(st, Some(1 | 5 | 8)) {
            b.button(tr!("Turn off encryption"), tr!("Decrypts the drive; you can keep working meanwhile"), 1, tr!("Turn off"), "m-bde", &["off", &d]);
        }
    }
    b.section(tr!("Related links"));
    b.nav(tr!("BitLocker drive encryption"), tr!("Turn it on, back up the recovery key, passwords for drives. Not in the Home edition"), Hot::Act(Action::Explorer("::{D9EF8727-CAC2-4E60-809E-86F80A666C91}".into())));
    b.nav(tr!("Find your BitLocker recovery key"), tr!("The keys saved in your Microsoft account"), open("https://account.microsoft.com/devices/recoverykey"));
}

// ------------------------------------------------------------------ security
fn net_name(p: &str) -> &'static str {
    match p {
        "1" => tr!("domain networks"),
        "2" => tr!("private networks"),
        _ => tr!("public networks"),
    }
}
/// The security app of Windows, which a stripped-down Windows may not have.
fn security_app() -> bool {
    Key::open(HKEY_CLASSES_ROOT, "windowsdefender", 0).is_some() && packages().contains_key("microsoft.sechealthui_8wekyb3d8bbwe")
}
fn antivirus(b: &mut Rows) {
    b.section(tr!("Virus & threat protection"));
    let products = antivirus_products();
    for (name, state, fresh) in &products {
        let st = match state {
            0 => tr!("On"),
            1 => tr!("Off"),
            2 => tr!("Snoozed"),
            _ => tr!("Expired"),
        };
        b.text(name, if *fresh { tr!("Its definitions are up to date") } else { tr!("Its definitions are out of date") }, 0, st);
    }
    let def = service("WinDefend");
    match def {
        None => b.para(tr!("Microsoft Defender Antivirus isn't part of this Windows.")),
        Some((run, _)) if products.is_empty() => b.text(tr!("Microsoft Defender Antivirus"), "", 0, if run { tr!("Running") } else { tr!("Not running") }),
        _ => {}
    }
    if !products.iter().any(|p| p.1 == 0) && !def.is_some_and(|d| d.0) {
        b.warn(tr!("No antivirus seems to protect this PC."));
    }
    if def.is_some_and(|d| d.0) && mp_cmd().is_some() {
        b.button(tr!("Quick scan"), tr!("Looks for threats where they usually hide; takes some minutes"), 0, tr!("Scan now"), "m-scan", &[]);
        const K: &str = r"Software\Microsoft\Windows Defender\Signature Updates";
        let v = reg_get_string(HKEY_LOCAL_MACHINE, K, "AVSignatureVersion").unwrap_or_default();
        let when = num(HKEY_LOCAL_MACHINE, K, "AVSignatureApplied").map(|t| tf!(", from {0}", fmt_time(t))).unwrap_or_default();
        b.button(tr!("Security intelligence"), &if v.is_empty() { String::new() } else { tf!("Version {0}{1}", v, when) }, 0, tr!("Update"), "m-definitions", &[]);
    }
    if security_app() {
        b.nav(tr!("Windows Security"), tr!("Real-time protection, exclusions, ransomware protection"), open("windowsdefender://threatsettings"));
        b.nav(tr!("Protection history"), tr!("What was blocked and what waits for your decision"), open("windowsdefender://history"));
    }
}
/// (name, state, definitions up to date) of the registered antivirus programs.
fn antivirus_products() -> Vec<(String, i32, bool)> {
    let mut v = vec![];
    if !service("wscsvc").is_some_and(|s| s.0) {
        return v;
    }
    let Some(l) = create(&iid("17072f7b-9abe-4a74-a261-1eb76b55107a"), 1 /*CLSCTX_INPROC_SERVER*/, &iid("722a338c-6e8e-4e72-ac27-1417fb0c81c2")) else { return v };
    let init: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = unsafe { l.f(7) };
    if unsafe { init(l.0, 4 /*WSC_SECURITY_PROVIDER_ANTIVIRUS*/) } < 0 {
        return v;
    }
    let int = crate::quick::winrt::get_i32;
    let item: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { l.f(9) };
    for i in 0..int(&l, 8).unwrap_or(0).clamp(0, 32) as u32 {
        let mut p = null_mut();
        if unsafe { item(l.0, i, &mut p) } != 0 || p.is_null() {
            continue;
        }
        let x = Com(p);
        v.push((bstr(&x, 7), int(&x, 8).unwrap_or(1), int(&x, 9) == Some(1)));
    }
    v
}
/// A property that returns a BSTR.
fn bstr(o: &Com, slot: usize) -> String {
    #[link(name = "oleaut32")]
    extern "system" {
        fn SysFreeString(s: *mut u16);
    }
    let mut s: *mut u16 = null_mut();
    let get: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = unsafe { o.f(slot) };
    unsafe {
        if get(o.0, &mut s) != 0 || s.is_null() {
            return String::new();
        }
        let t = from_ptr(s);
        SysFreeString(s);
        t
    }
}
/// Defender's command line tool: the newest platform version, or the one of Windows.
fn mp_cmd() -> Option<String> {
    let ver = |s: &str| s.split(['.', '-']).map(|n| n.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let mut v: Vec<(Vec<u32>, String)> = std::fs::read_dir(expand_env(r"%ProgramData%\Microsoft\Windows Defender\Platform")).into_iter().flatten().flatten().map(|e| (ver(&e.file_name().to_string_lossy()), e.path().join("MpCmdRun.exe").display().to_string())).collect();
    v.sort();
    let own = expand_env(r"%ProgramFiles%\Windows Defender\MpCmdRun.exe");
    v.into_iter().rev().map(|x| x.1).chain([own]).find(|p| path_exists(p))
}

/// INetFwPolicy2.
fn firewall() -> Option<Com> {
    create(&iid("e2b3c97f-6ae1-41ac-817a-f6f92166d7dd"), 1, &iid("98325047-c671-4174-8d81-defcd3f03186"))
}
fn fw_get(f: &Com, slot: usize, profile: i32) -> Option<bool> {
    let mut v = 0i16; // VARIANT_BOOL
    let get: unsafe extern "system" fn(*mut c_void, i32, *mut i16) -> HRESULT = unsafe { f.f(slot) };
    (unsafe { get(f.0, profile, &mut v) } == 0).then_some(v != 0)
}
fn fw_set(f: &Com, slot: usize, profile: i32, on: bool) -> bool {
    let put: unsafe extern "system" fn(*mut c_void, i32, i16) -> HRESULT = unsafe { f.f(slot) };
    unsafe { put(f.0, profile, -(on as i16)) == 0 }
}
fn firewall_rows(b: &mut Rows) {
    b.section(tr!("Firewall & network protection"));
    let run = service("mpssvc").is_some_and(|s| s.0);
    let Some(f) = firewall().filter(|_| run) else { return b.warn(tr!("Windows' firewall isn't running on this PC.")) };
    let now = crate::quick::winrt::get_i32(&f, 7).unwrap_or(0);
    for (p, name, key) in [(1, tr!("Domain network"), "DomainProfile"), (2, tr!("Private network"), "StandardProfile"), (4, tr!("Public network"), "PublicProfile")] {
        let Some(on) = fw_get(&f, 8, p) else { continue };
        let pol = num(HKEY_LOCAL_MACHINE, &format!(r"Software\Policies\Microsoft\WindowsFirewall\{key}"), "EnableFirewall").is_some();
        let desc = [if now & p != 0 { tr!("Active: this PC is on such a network") } else { "" }, if pol { BY_POLICY } else { "" }].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  \u{2022}  ");
        let id = p.to_string();
        b.switch(name, &desc, 0, on, !pol, "m-firewall", &[&id]);
        b.switch(tr!("Block all incoming connections"), tr!("Also those of the programs you allowed"), 1, fw_get(&f, 12, p) == Some(true), on && !pol, "m-fw-block", &[&id]);
    }
    b.nav(tr!("Allow an app through the firewall"), tr!("Windows Defender Firewall in the classic Control Panel"), Hot::Act(Action::Explorer("::{4026492F-2F69-46B8-B9BF-5654FC07E423}".into())));
    b.run(tr!("Advanced settings"), tr!("Inbound and outbound rules"), "mmc.exe wf.msc");
    b.button(tr!("Restore the firewall's defaults"), "", 0, tr!("Restore"), "m-fw-reset", &[]);
}

/// Whether memory integrity runs now (SystemCodeIntegrityInformation).
fn hvci_running() -> bool {
    let Some(p) = dynproc("ntdll.dll", b"NtQuerySystemInformation\0") else { return false };
    let query: unsafe extern "system" fn(u32, *mut [u32; 2], u32, *mut u32) -> i32 = unsafe { std::mem::transmute(p) };
    let mut i = [8u32, 0];
    unsafe { query(103, &mut i, 8, null_mut()) >= 0 && i[1] & 0x400 /*CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED*/ != 0 }
}
fn tpm() -> Option<u32> {
    let f: unsafe extern "system" fn(u32, *mut [u32; 4]) -> u32 = unsafe { std::mem::transmute(dynproc("tbs.dll", b"Tbsi_GetDeviceInfo\0")?) };
    let mut i = [1u32, 0, 0, 0];
    (unsafe { f(16, &mut i) } == 0).then_some(i[1])
}
fn device_security(b: &mut Rows) {
    let lm = HKEY_LOCAL_MACHINE;
    b.section(tr!("Core isolation"));
    let run = hvci_running();
    let set = num(lm, HVCI, "Enabled").map_or(run, |v| v == 1);
    let locked = num(lm, HVCI, "Locked") == Some(1) || num(lm, r"Software\Policies\Microsoft\Windows\DeviceGuard", "HypervisorEnforcedCodeIntegrity").is_some_and(|v| v != 3);
    let desc = match (set, run) {
        _ if locked => BY_POLICY,
        (true, false) => tr!("On, but not running: restart the PC, and check that virtualization is on in its firmware"),
        (false, true) => tr!("Goes off when the PC restarts"),
        _ => tr!("Prevents attacks from putting malicious code into high-security processes"),
    };
    b.switch(tr!("Memory integrity"), desc, 0, set, !locked, "m-hvci", &[]);
    let v = num(lm, LSA, "RunAsPPL").or(num(lm, LSA, "RunAsPPLBoot")).unwrap_or(0);
    b.switch(tr!("Local Security Authority protection"), if v == 1 { tr!("Turned on with a lock in the PC's firmware, which this switch can't remove") } else { tr!("Keeps unsigned drivers and plugins out of the process that holds your sign-in details") }, 0, v != 0, v != 1, "m-lsa", &[]);
    let list = num(lm, CI, "VulnerableDriverBlocklistEnable");
    b.switch(tr!("Microsoft vulnerable driver blocklist"), if run { tr!("Always on with memory integrity") } else { tr!("Blocks drivers with known security holes") }, 0, run || list.unwrap_or(1) != 0, !run, "m-blocklist", &[]);
    b.section(tr!("Hardware"));
    let boot = match num(lm, r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled") {
        Some(1) => tr!("On"),
        Some(_) => tr!("Off"),
        None => tr!("Not supported"),
    };
    b.text(tr!("Secure Boot"), if boot == tr!("Off") { tr!("Turn it on in the PC's firmware settings (UEFI)") } else { tr!("Prevents malicious software from loading when the PC starts") }, 0, boot);
    let t = match tpm() {
        Some(2) => "Version 2.0",
        Some(1) => "Version 1.2",
        Some(_) => tr!("Present"),
        None => tr!("Not found"),
    };
    b.text(tr!("Security processor (TPM)"), tr!("Keeps the keys of encryption and Windows Hello"), 0, t);
    b.run(tr!("Security processor management"), tr!("Status and owner of the TPM"), "mmc.exe tpm.msc");
    b.nav(tr!("Device encryption"), bitlocker_text(bitlocker(&expand_env("%SystemDrive%"))), go("DeviceEncryption2"));
}
fn app_control(b: &mut Rows) {
    let lm = HKEY_LOCAL_MACHINE;
    b.section(tr!("App control"));
    let pol = num(lm, SYS_POLICY, "EnableSmartScreen");
    let on = pol.map_or(!reg_get_string(lm, EXPLORER, "SmartScreenEnabled").is_some_and(|s| s.eq_ignore_ascii_case("off")), |v| v != 0);
    b.switch(tr!("Check apps and files"), if pol.is_some() { BY_POLICY } else { tr!("SmartScreen warns before running unknown programs from the web") }, 0, on, pol.is_none(), "m-smartscreen", &[]);
    if let Some(v) = num(lm, r"SYSTEM\CurrentControlSet\Control\CI\Policy", "VerifiedAndReputablePolicyState") {
        let t = match v {
            1 => tr!("On"),
            2 => tr!("Evaluation"),
            _ => tr!("Off"),
        };
        b.text(tr!("Smart App Control"), tr!("Blocks apps that aren't trusted. Only the Windows Security app can change it"), 0, t);
    }
    const UAC: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\System";
    let n = |v: &str| num(lm, UAC, v);
    let level = match (n("EnableLUA"), n("ConsentPromptBehaviorAdmin"), n("PromptOnSecureDesktop")) {
        (Some(0), ..) => tr!("Off: programs get administrator rights without asking"),
        (_, Some(0), _) => tr!("Never notifies: programs get administrator rights without asking"),
        (_, Some(2), _) => tr!("Always notifies"),
        (_, _, Some(0)) => tr!("Notifies when apps make changes, without dimming the desktop"),
        _ => tr!("Notifies when apps make changes (default)"),
    };
    b.run(tr!("User Account Control"), level, "UserAccountControlSettings.exe");
}

// ------------------------------------------------------------------ helpers
/// A number of 32 or 64 bits (also a binary one, as a FILETIME).
fn num(root: HKEY, key: &str, value: &str) -> Option<u64> {
    let b = reg_get_binary(root, key, value)?;
    match b.len() {
        4 => Some(u32::from_le_bytes(b.try_into().ok()?) as u64),
        8 => Some(u64::from_le_bytes(b.try_into().ok()?)),
        _ => None,
    }
}
fn set_raw(root: HKEY, key: &str, value: &str, ty: u32, data: &[u8]) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, null(), 0, KEY_WRITE, null_mut(), &mut k, null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(value).as_ptr(), 0, ty, data.as_ptr(), data.len() as u32);
        RegCloseKey(k);
        r == 0
    }
}
fn set_d(root: HKEY, key: &str, value: &str, v: u32) -> bool {
    set_raw(root, key, value, REG_DWORD, &v.to_le_bytes())
}
fn set_q(root: HKEY, key: &str, value: &str, v: u64) -> bool {
    set_raw(root, key, value, 11 /*REG_QWORD*/, &v.to_le_bytes())
}
/// Newer versions keep some choices a second time (CPSS), and copy them from there.
fn mirror(root: HKEY, name: &str, v: u32) -> bool {
    let k = format!(r"{CV}\CPSS\Store\{name}");
    Key::open(root, &k, 0).is_none() || set_d(root, &k, "Value", v)
}
fn create(clsid: &GUID, ctx: u32, id: &GUID) -> Option<Com> {
    let mut p = null_mut();
    (unsafe { CoCreateInstance(clsid, null_mut(), ctx, id, &mut p) } >= 0 && !p.is_null()).then(|| Com(p))
}
fn fixed_drives() -> Vec<String> {
    let m = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| m & (1 << i) != 0).map(|i| format!("{}:", (b'A' + i) as char)).filter(|d| unsafe { GetDriveTypeW(wz(&format!("{d}\\")).as_ptr()) } == 3 /*DRIVE_FIXED*/).collect()
}
/// Run a command line tool without a window; its exit code.
fn hidden_run(exe: &str, args: &[&str]) -> Option<i32> {
    use std::process::Stdio;
    std::process::Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).status().ok()?.code()
}
pub fn pick_folder(hwnd: HWND) -> Option<String> {
    // CLSID_FileOpenDialog, IFileOpenDialog
    let d = create(&iid("dc1c5a9c-e88a-4dde-a5a1-60f82a20aef7"), 1, &iid("d57c7288-d4ad-4768-be02-9d969532d960"))?;
    unsafe {
        let mut o = 0u32;
        let get: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT = d.f(10);
        let set: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT = d.f(9);
        let show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT = d.f(3);
        get(d.0, &mut o);
        set(d.0, o | 0x20 /*FOS_PICKFOLDERS*/ | 0x40 /*FOS_FORCEFILESYSTEM*/);
        if show(d.0, hwnd) != 0 {
            return None;
        }
        let it = crate::quick::winrt::get_obj(&d, 20)?;
        let name: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> HRESULT = it.f(5);
        let mut s = null_mut();
        (name(it.0, 0x8005_8000 /*SIGDN_FILESYSPATH*/, &mut s) == 0 && !s.is_null()).then(|| take_cotask_str(s)).filter(|s| !s.is_empty())
    }
}

fn with_service<T>(name: &str, access: u32, f: impl FnOnce(isize) -> T) -> Option<T> {
    unsafe {
        let m = OpenSCManagerW(null(), null(), 1 /*SC_MANAGER_CONNECT*/);
        if m == 0 {
            return None;
        }
        let h = OpenServiceW(m, wz(name).as_ptr(), access);
        let r = (h != 0).then(|| f(h));
        if h != 0 {
            CloseServiceHandle(h);
        }
        CloseServiceHandle(m);
        r
    }
}
fn state_of(h: isize) -> u32 {
    let mut st = [0u32; 7];
    unsafe { QueryServiceStatus(h, &mut st) };
    st[1]
}
/// (running, start type) of a service; None when it isn't installed.
pub(super) fn service(name: &str) -> Option<(bool, u32)> {
    let start = num(HKEY_LOCAL_MACHINE, &format!(r"SYSTEM\CurrentControlSet\Services\{name}"), "Start")? as u32;
    Some((with_service(name, 4 /*SERVICE_QUERY_STATUS*/, state_of) == Some(4), start))
}
fn service_text(name: &str) -> &'static str {
    match service(name) {
        None => tr!("Not installed"),
        Some((true, _)) => tr!("Running"),
        Some((_, 4)) => tr!("Turned off"),
        _ => tr!("Stopped"),
    }
}
fn stop_service(name: &str) -> bool {
    with_service(name, 0x24 /*SERVICE_STOP | SERVICE_QUERY_STATUS*/, |h| {
        let mut st = [0u32; 7];
        unsafe { ControlService(h, 1 /*SERVICE_CONTROL_STOP*/, &mut st) };
        for _ in 0..100 {
            if state_of(h) == 1 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        false
    }) == Some(true)
}
/// Set how a service starts, and start or stop it now.
fn set_service(name: &str, start: u32, run: Option<bool>) -> bool {
    const SAME: u32 = u32::MAX; // SERVICE_NO_CHANGE
    let ok = with_service(name, 0x2 /*SERVICE_CHANGE_CONFIG*/, |h| unsafe { ChangeServiceConfigW(h, SAME, start, SAME, null(), null(), null_mut(), null(), null(), null(), null()) } != 0) == Some(true);
    ok && match run {
        None => true,
        Some(false) => stop_service(name),
        Some(true) => with_service(name, 0x14 /*SERVICE_START | SERVICE_QUERY_STATUS*/, |h| {
            if state_of(h) != 4 {
                unsafe { StartServiceW(h, 0, null()) };
            }
            for _ in 0..50 {
                if state_of(h) == 4 {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            false
        }) == Some(true),
    }
}

// ------------------------------------------------------------------ voice activation
/// The apps that registered a keyword. Each has a key with its own two switches.
fn voice_apps(b: &mut Rows, on: bool, lock: bool) {
    let pk = packages();
    let mut v: Vec<(String, String)> = Key::open(HKEY_CURRENT_USER, VOICE_APPS, 0)
        .map(|k| k.subkeys())
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _)| voice_app(id))
        .map(|(id, _)| (package_name(&pk, id.split('!').next().unwrap_or(&id)).unwrap_or_else(|| id.split(['_', '!']).next().unwrap_or(&id).to_string()), id))
        .collect();
    v.sort_by_key(|a| a.0.to_lowercase());
    b.section(tr!("Choose which apps can use voice activation"));
    if v.is_empty() {
        return b.para(tr!("No app on this PC has set up a voice keyword."));
    }
    for (name, id) in &v {
        let k = format!(r"{VOICE_APPS}\{id}");
        let n = |x: &str| num(HKEY_CURRENT_USER, &k, x);
        let own = n("AgentActivationEnabled") != Some(0);
        b.switch(name, tr!("Respond to its voice keyword"), 0, on && own, on, "user", &[&k, "AgentActivationEnabled"]);
        b.switch(tr!("Use it when this device is locked"), "", 1, on && own && lock && n("AgentActivationOnLockScreenEnabled") == Some(1), on && own && lock, "user", &[&k, "AgentActivationOnLockScreenEnabled"]);
    }
    let now = reg_get_string(HKEY_CURRENT_USER, VOICE, "AgentActivationDefaultApp").unwrap_or_default();
    let (names, ids): (Vec<&str>, Vec<&str>) = v.iter().map(|(n, i)| (n.as_str(), i.as_str())).unzip();
    b.combo(tr!("Default app"), tr!("The app that a headset's voice button starts"), &names, ids.iter().position(|i| i.eq_ignore_ascii_case(&now)), on, "voice-default", &ids);
}
/// Not one of the keys Windows keeps for itself there.
fn voice_app(id: &str) -> bool {
    !["UserPreferenceForAllApps", "SignalDetectionConfigurations", "SignalDetectionConfigurationModelData", "Events", "MvaTestMode"].iter().any(|x| x.eq_ignore_ascii_case(id)) && (id.contains('!') || id.contains('_'))
}

// ------------------------------------------------------------------ AI features
/// A feature that a documented policy turns off for everyone (HKLM).
struct Ai {
    id: &'static str,
    key: &'static str,
    values: &'static [&'static str],
    off: u32,
}
const PAINT: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Paint";
const AI: &[Ai] = &[
    Ai { id: "snapshots", key: AI_POLICY, values: &["DisableAIDataAnalysis"], off: 1 },
    Ai { id: "recall", key: AI_POLICY, values: &["AllowRecallEnablement"], off: 0 },
    Ai { id: "c2d", key: AI_POLICY, values: &["DisableClickToDo"], off: 1 },
    Ai { id: "settings", key: AI_POLICY, values: &["DisableSettingsAgent"], off: 1 },
    Ai { id: "connectors", key: AI_POLICY, values: &["ConfigureAgentConnectors"], off: 2 },
    Ai { id: "paint", key: PAINT, values: &["DisableImageCreator", "DisableCocreator", "DisableGenerativeFill"], off: 1 },
];
/// The choices of the limits of Recall; 0 leaves it to Windows.
const RECALL_MB: &[u32] = &[0, 10240, 25600, 51200, 76800, 102400, 153600];
const RECALL_DAYS: &[u32] = &[0, 30, 60, 90, 180];

fn ai_on(id: &str) -> bool {
    AI.iter().find(|f| f.id == id).is_none_or(|f| f.values.iter().any(|v| num(HKEY_LOCAL_MACHINE, f.key, v) != Some(f.off as u64)))
}
/// Elevated: write the policy that turns it off, or take it away.
fn ai_set(f: &Ai, on: bool) -> bool {
    let hk = HKEY_LOCAL_MACHINE;
    f.values.iter().all(|n| if on { num(hk, f.key, n).is_none() || reg_delete_value(hk, f.key, n) } else { set_d(hk, f.key, n, f.off) })
}
fn ai_switch(b: &mut Rows, name: &str, desc: &str, level: i32, on: bool, id: &str) {
    b.switch(name, desc, level, ai_on(id), on, "m-ai", &[id]);
}
/// A neural processor: the ComputeAccelerator device class has a device.
fn npu() -> bool {
    Key::open(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Class\{f01a9d53-3ff6-48d2-9f97-c8a7004be10c}", 0).is_some_and(|k| k.subkeys().iter().any(|(n, _)| n.len() == 4 && n.bytes().all(|c| c.is_ascii_digit())))
}
fn recall_here() -> bool {
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].iter().any(|r| Key::open(*r, r"Software\Classes\ms-recall", 0).is_some())
}
/// A list for a policy: entries separated by semicolons. None when it can't be passed on safely.
fn clean_list(s: &str) -> Option<String> {
    if s.len() > 4000 || s.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
        return None;
    }
    Some(s.split(';').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(";"))
}
const FOR_ALL: &str = "For everyone who uses this PC";

fn recall(b: &mut Rows) {
    b.para(tr!("Recall saves snapshots of your screen so that you can search what you saw. It stays off until you turn it on in the Recall app."));
    let (here, npu) = (recall_here(), npu());
    let state = match (here, npu) {
        (true, _) => tr!("Installed"),
        (_, true) => tr!("Not installed"),
        _ => tr!("Not available"),
    };
    b.text(tr!("Recall"), if here || npu { "" } else { tr!("It only works on Copilot+ PCs, and this PC has no neural processor (NPU)") }, 0, state);
    if here {
        b.nav(tr!("Open Recall"), tr!("Turn snapshots on or off for your account, and choose what it saves"), open("ms-recall://default/"));
    }
    b.section(tr!("Turn it off for good"));
    let allowed = ai_on("recall");
    ai_switch(b, tr!("Allow Recall on this PC"), tr!("For everyone. When off, Windows removes Recall and its snapshots, and doesn't install it again"), 0, true, "recall");
    ai_switch(b, tr!("Allow Windows to save snapshots"), tr!("For everyone. When off, Windows also deletes the snapshots it has"), 0, allowed, "snapshots");
    if !here {
        return;
    }
    let on = allowed && ai_on("snapshots");
    let n = |v: &str| num(HKEY_LOCAL_MACHINE, AI_POLICY, v).unwrap_or(0) as u32;
    b.section(tr!("Limits for everyone on this PC"));
    let mb: Vec<String> = RECALL_MB.iter().map(|&m| if m == 0 { tr!("Windows decides").into() } else { format!("{} GB", m >> 10) }).collect();
    let days: Vec<String> = RECALL_DAYS.iter().map(|&d| if d == 0 { tr!("Windows decides").into() } else { tf!("{0} days", d) }).collect();
    let at = |list: &[u32], v: u32| list.iter().position(|&x| x == v);
    b.combo(tr!("Maximum storage for snapshots"), tr!("The oldest ones are deleted when it is full"), &mb.iter().map(|s| s.as_str()).collect::<Vec<_>>(), at(RECALL_MB, n("SetMaximumStorageSpaceForRecallSnapshots")), on, "m-recall-limit", &["size"]);
    b.combo(tr!("Keep snapshots for"), "", &days.iter().map(|s| s.as_str()).collect::<Vec<_>>(), at(RECALL_DAYS, n("SetMaximumStorageDurationForRecallSnapshots")), on, "m-recall-limit", &["days"]);
    for (kind, name, title) in [("apps", "DenyAppListForRecall", tr!("Apps to leave out")), ("sites", "DenyUriListForRecall", tr!("Websites to leave out"))] {
        let now = reg_get_string(HKEY_LOCAL_MACHINE, AI_POLICY, name).unwrap_or_default();
        b.button(title, if now.is_empty() { tr!("Never saved in snapshots") } else { &now }, 0, tr!("Change"), "ui-leave", &[kind, &now]);
    }
    b.section(tr!("More"));
    b.nav(tr!("Recall advanced settings"), tr!("Export and reset"), go("AdvancedA9"));
}
fn recall_more(b: &mut Rows) {
    if !recall_here() {
        b.para(tr!("Recall isn't installed on this PC, so there is nothing to export or reset."));
        return b.nav(tr!("Recall"), "", go("PrivacyA9"));
    }
    b.switch(tr!("Allow exporting snapshots"), tr!("For everyone. Lets people give their Recall snapshots to other apps and websites"), 0, num(HKEY_LOCAL_MACHINE, AI_POLICY, "AllowRecallExport") == Some(1), true, "m-export", &[]);
    b.nav(tr!("Reset Recall"), tr!("Opens Recall, which asks before it deletes your snapshots and goes back to its default settings"), open("ms-recall://recall/?reset"));
}
fn click_to_do(b: &mut Rows) {
    b.para(tr!("Click to Do suggests actions for the text and images on your screen."));
    if !packages().contains_key("microsoftwindows.client.coreai_cw5n1h2txyewy") {
        b.para(if npu() { tr!("Click to Do isn't installed on this PC.") } else { tr!("It only works on Copilot+ PCs, and this PC has no neural processor (NPU). The switches keep it off if Windows ever installs it.") });
    }
    const K: &str = r"Software\Microsoft\Windows\Shell\ClickToDo";
    let user_off = num(HKEY_CURRENT_USER, AI_POLICY, "DisableClickToDo") == Some(1);
    let all = ai_on("c2d");
    b.switch(tr!("Click to Do"), if user_off { BY_POLICY } else { tr!("For your account") }, 0, all && !user_off && num(HKEY_CURRENT_USER, K, "DisableClickToDo") != Some(1), all && !user_off, "user", &[K, "DisableClickToDo", "inverted"]);
    ai_switch(b, tr!("Allow Click to Do on this PC"), FOR_ALL, 0, true, "c2d");
}
fn ai_components(b: &mut Rows) {
    b.para(tr!("AI models and components that Windows installed. Windows Update keeps them up to date."));
    let parts = super::system::ai_parts();
    for (name, about) in &parts {
        b.text(name, about, 0, "");
    }
    if parts.is_empty() {
        b.para(tr!("There are no AI components on this PC."));
    }
    if !npu() {
        b.para(tr!("This PC has no neural processor (NPU), so Windows doesn't offer it the features of Copilot+ PCs."));
    }
    b.section(tr!("AI features"));
    b.nav(tr!("Recall"), tr!("Snapshots of your screen"), go("PrivacyA9"));
    b.nav(tr!("Click to Do"), tr!("Actions for what is on your screen"), go("PrivacyC2D"));
    b.nav(tr!("Agent tools"), tr!("What AI agents can use on this PC"), go("PrivacyAgentTools"));
    ai_switch(b, tr!("AI agent in Windows' Settings"), FOR_ALL, 0, true, "settings");
    ai_switch(b, tr!("AI tools in Paint"), tr!("For everyone. Image creator, Cocreator and generative fill"), 0, true, "paint");
    b.section(tr!("All at once"));
    b.para(tr!("These switches set documented policies of Windows, which its own Settings shows as managed."));
    b.item(tr!("Turn all of them off"), tr!("Recall, snapshots, Click to Do, agent connectors, and AI in Settings and Paint"), 0, C::Button(tr!("Turn off").into()), AI.iter().any(|f| ai_on(f.id)), "m-ai-all", &["off"]);
    b.item(tr!("Allow all of them again"), tr!("Removes these policies. Each feature goes back to its own setting"), 0, C::Button(tr!("Allow").into()), AI.iter().any(|f| !ai_on(f.id)), "m-ai-all", &["on"]);
    b.section(tr!("Related"));
    b.nav(tr!("System components"), "", go("SystemComponents"));
    b.nav(tr!("Installed apps"), "", go("InstalledApps"));
}

const MCP: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Mcp";
/// Run Windows' registry of agent tools (odr.exe) and return what it wrote. None when it isn't there or fails.
fn odr(args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let exe = reg_get_string(HKEY_LOCAL_MACHINE, MCP, "Command").map(|s| expand_env(&s)).filter(|s| !s.is_empty())?;
    let mut child = Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut v = vec![];
        let _ = out.read_to_end(&mut v);
        let _ = tx.send(v);
    });
    let text = rx.recv_timeout(std::time::Duration::from_secs(20)).ok();
    if text.is_none() {
        let _ = child.kill();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    text.filter(|_| ok).map(|v| String::from_utf8_lossy(&v).trim_start_matches('\u{feff}').to_string())
}
/// The connectors of `odr management listall`: id, name, description.
fn connectors(json: &str) -> Option<Vec<(String, String, String)>> {
    let j = crate::json::parse(json).ok()?;
    let crate::json::Json::Arr(list) = &j else { return None };
    Some(
        list.iter()
            .filter_map(|c| {
                let id = c.str("id").filter(|s| !s.is_empty())?;
                let m = c.at("manifest");
                let name = m.str("display_name").or_else(|| m.str("name")).filter(|s| !s.is_empty()).unwrap_or(id);
                Some((id.to_string(), name.to_string(), m.str("description").unwrap_or("").to_string()))
            })
            .collect(),
    )
}
/// The agents of `odr management listclients`.
fn agents(json: &str) -> Vec<String> {
    let Ok(crate::json::Json::Arr(list)) = crate::json::parse(json) else { return vec![] };
    list.iter().filter_map(|c| c.str("display_name").or_else(|| c.str("id")).map(str::to_string)).collect()
}
fn agent_tools(b: &mut Rows) {
    b.para(tr!("AI agents can use connectors to reach your files, Windows' settings and apps on this PC."));
    let edition = reg_get_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "EditionID").unwrap_or_default();
    match odr(&["management", "listall"]).map(|s| connectors(&s)) {
        None if reg_get_string(HKEY_LOCAL_MACHINE, MCP, "Command").is_none() => b.para(tr!("This version of Windows has no agent connectors.")),
        None => b.para(tr!("The connectors of Windows aren't installed on this PC, so agents have none to use.")),
        Some(None) => b.warn(tr!("Windows gave its list of connectors in a form that Rusty Explorer doesn't know.")),
        Some(Some(list)) => {
            b.section(tr!("Connectors"));
            if list.is_empty() {
                b.para(tr!("There are no connectors."));
            }
            for (id, name, about) in &list {
                b.button(name, about, 0, tr!("Remove"), "agent-remove", &[id, name]);
            }
            let who = odr(&["management", "listclients"]).map(|s| agents(&s)).unwrap_or_default();
            if !who.is_empty() {
                b.section(tr!("Agents that use them"));
                for a in &who {
                    b.text(a, "", 0, "");
                }
                b.para(tr!("Windows only lets its own Settings change what each agent may use."));
            }
        }
    }
    b.section(tr!("Turn it off for good"));
    // Windows documents this policy for these editions only
    let works = edition.contains("Enterprise") || edition.contains("Education");
    ai_switch(b, tr!("Allow agent connectors on this PC"), if works { FOR_ALL } else { tr!("For everyone. Microsoft documents this policy for Windows Enterprise and Education only: other editions may ignore it") }, 0, true, "connectors");
    b.nav(tr!("AI components"), "", go("AIComponents"));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_keys_that_are_apps() {
        assert!(voice_app("Microsoft.549981C3F5F10_8wekyb3d8bbwe!App"));
        assert!(!voice_app("UserPreferenceForAllApps"));
        assert!(!voice_app("SignalDetectionConfigurations"));
    }
    #[test]
    fn lists_for_recall() {
        assert_eq!(clean_list(" a.exe ; ;b.exe;").as_deref(), Some("a.exe;b.exe"));
        assert_eq!(clean_list("").as_deref(), Some(""));
        assert_eq!(clean_list("a\\b"), None);
        assert_eq!(clean_list("a\"b"), None);
    }
    #[test]
    fn connector_list() {
        let v = connectors(r#"[{"id":"a","manifest":{"name":"files","display_name":"Files","description":"Your files"}},{"manifest":{}},{"id":"b"}]"#).unwrap();
        assert_eq!(v, [("a".into(), "Files".into(), "Your files".into()), ("b".into(), "b".into(), String::new())]);
        assert!(connectors("{}").is_none());
        assert_eq!(agents(r#"[{"id":"x","display_name":"Copilot"},{"id":"y"}]"#), ["Copilot", "y"]);
    }
}
