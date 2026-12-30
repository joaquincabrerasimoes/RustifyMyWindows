//! Notifications, focus, multitasking, the developer options, clipboard, nearby
//! sharing and gaming. Most settings are registry values: `REGS` lists them, and the
//! pages only place their rows. What Rusty Explorer does itself (do not disturb,
//! snapping, file extensions...) is changed in its own configuration and in Windows'.
use super::super::catalog::indirect_string;
use super::super::sysdata::Key;
use super::*;
use crate::config;
use crate::quiet::{self, Rules};
use crate::quick::winrt::{factory, get_bool, iid};
use core::ffi::c_void;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

// ------------------------------------------------------------------ settings that are a registry value
const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const NOTIF: &str = crate::notify::SETTINGS;
const PUSH: &str = r"Software\Microsoft\Windows\CurrentVersion\PushNotifications";
const CONTENT: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const CDP: &str = r"Software\Microsoft\Windows\CurrentVersion\CDP";
const CLIP: &str = r"Software\Microsoft\Clipboard";
const GAMEBAR: &str = r"Software\Microsoft\GameBar";
const DVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
const GAMECFG: &str = r"Software\Microsoft\Windows\CurrentVersion\GamingConfiguration";
const SUDO: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Sudo";
const RUN_AS: &str = r"Software\Policies\Microsoft\Windows\Explorer";
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
const CONSOLE: &str = r"Console\%%Startup";
const PS_POLICY: &str = r"Software\Microsoft\PowerShell\1\ShellIds\Microsoft.PowerShell";
const HKEY_USERS: HKEY = 0x8000_0003u32 as i32 as isize;

#[derive(Clone, Copy)]
enum Kind {
    /// Values for on and off, and what a missing value means.
    Switch(u32, u32, bool),
    /// Choices (text, value), and what a missing value means if that is known.
    Pick(&'static [(&'static str, u32)], Option<u32>),
    /// Percent, kept as hundredths of it in a QWORD.
    Gain,
}
struct Reg {
    id: u32,
    name: &'static str,
    desc: &'static str,
    key: &'static str,
    value: &'static str,
    kind: Kind,
}
const fn sw(id: u32, name: &'static str, desc: &'static str, key: &'static str, value: &'static str, def: bool) -> Reg {
    Reg { id, name, desc, key, value, kind: Kind::Switch(1, 0, def) }
}
const fn pick(id: u32, name: &'static str, desc: &'static str, key: &'static str, value: &'static str, opts: &'static [(&'static str, u32)], def: Option<u32>) -> Reg {
    Reg { id, name, desc, key, value, kind: Kind::Pick(opts, def) }
}

// notifications
const TOASTS: u32 = 1;
const SOUNDS: u32 = 2;
const LOCK: u32 = 3;
const LOCK_CALLS: u32 = 4;
const BELL: u32 = 5;
const WELCOME: u32 = 6;
const SCOOBE: u32 = 7;
const TIPS: u32 = 8;
// multitasking
const SNAP_SUGGEST: u32 = 20;
const SNAP_FLYOUT: u32 = 21;
const SNAP_BAR: u32 = 22;
const SNAP_GROUPS: u32 = 23;
const SNAP_FILL: u32 = 24;
const SNAP_RESIZE: u32 = 25;
const TABS: u32 = 26;
const DESK_BAR: u32 = 27;
const DESK_TAB: u32 = 28;
const SHAKE: u32 = 29;
const TRAY: u32 = 30;
// developers
const END_TASK: u32 = 40;
const LONG_PATHS: u32 = 41;
const DEV_MODE: u32 = 42;
const SUDO_MODE: u32 = 43;
const EXT: u32 = 44;
const HIDDEN: u32 = 45;
const SYSTEM_FILES: u32 = 46;
const FULL_PATH: u32 = 47;
const EMPTY_DRIVES: u32 = 48;
// clipboard
const HISTORY: u32 = 60;
const CLOUD: u32 = 61;
const UPLOAD: u32 = 62;
const SUGGESTED: u32 = 63;
// nearby sharing
const NEAR: u32 = 70;
// gaming
const NEXUS: u32 = 80;
const CHORD: u32 = 81;
const GAME_MODE: u32 = 82;
const BACKGROUND: u32 = 83;
const LAST: u32 = 84;
const BATTERY: u32 = 85;
const WIRELESS: u32 = 86;
const MAX_LEN: u32 = 87;
const AUDIO: u32 = 88;
const QUALITY: u32 = 89;
const MIC: u32 = 90;
const MIC_GAIN: u32 = 91;
const SYS_GAIN: u32 = 92;
const FPS: u32 = 93;
const VIDEO: u32 = 94;
const CURSOR: u32 = 95;
const GAME_START: u32 = 96;

const DESKTOPS: &[(&str, u32)] = &[("On all desktops", 0), ("Only on the desktop I'm using", 1)];
/// MaximumRecordLength counts 100 ns; here in minutes.
const LENGTHS: &[(&str, u32)] = &[("30 minutes", 30), ("1 hour", 60), ("2 hours", 120), ("4 hours", 240)];

static REGS: &[Reg] = &[
    sw(TOASTS, "Notifications", "Get notifications from apps and other senders", PUSH, "ToastEnabled", true),
    sw(SOUNDS, "Allow notifications to play sounds", "", NOTIF, "NOC_GLOBAL_SETTING_ALLOW_NOTIFICATION_SOUND", true),
    sw(LOCK, "Show notifications on the lock screen", "", NOTIF, "NOC_GLOBAL_SETTING_ALLOW_TOASTS_ABOVE_LOCK", true),
    sw(LOCK_CALLS, "Show reminders and incoming VoIP calls on the lock screen", "", NOTIF, "NOC_GLOBAL_SETTING_ALLOW_CRITICAL_TOASTS_ABOVE_LOCK", true),
    sw(BELL, "Show notification bell icon", "", ADV, "ShowNotificationIcon", true),
    sw(WELCOME, "Show the Windows welcome experience after updates and when signed in to show what's new and suggested", "", CONTENT, "SubscribedContent-310093Enabled", true),
    sw(SCOOBE, "Suggest ways to get the most out of Windows and finish setting up this device", "", r"Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement", "ScoobeSystemSettingEnabled", true),
    sw(TIPS, "Get tips and suggestions when using Windows", "", CONTENT, "SubscribedContent-338389Enabled", true),
    sw(SNAP_SUGGEST, "When I snap a window, suggest what I can snap next to it", "", ADV, "SnapAssist", true),
    sw(SNAP_FLYOUT, "Show snap layouts when I hover over a window's maximize button", "", ADV, "EnableSnapAssistFlyout", true),
    sw(SNAP_BAR, "Show snap layouts when I drag a window to the top of my screen", "", ADV, "EnableSnapBar", true),
    sw(SNAP_GROUPS, "Show my snapped windows when I hover over taskbar apps, in Task View, and when I press Alt+Tab", "", ADV, "EnableTaskGroups", true),
    sw(SNAP_FILL, "When I snap a window, automatically size it to fill available space", "", ADV, "SnapFill", true),
    sw(SNAP_RESIZE, "When I resize a snapped window, simultaneously resize any adjacent snapped window", "", ADV, "JointResize", true),
    pick(TABS, "Show tabs from apps when snapping or pressing Alt+Tab", "", ADV, "MultiTaskingAltTabFilter", &[("20 most recent tabs", 0), ("5 most recent tabs", 1), ("3 most recent tabs", 2), ("Don't show tabs", 3)], None),
    pick(DESK_BAR, "On the taskbar, show all the open windows", "", ADV, "VirtualDesktopTaskbarFilter", DESKTOPS, Some(1)),
    pick(DESK_TAB, "Show all open windows when I press Alt+Tab", "", ADV, "VirtualDesktopAltTabFilter", DESKTOPS, Some(1)),
    Reg { id: SHAKE, name: "Title bar window shake", desc: "When I grab a window's title bar and shake it, minimize all other windows", key: ADV, value: "DisallowShaking", kind: Kind::Switch(0, 1, false) },
    sw(TRAY, "Drop tray", "Drag files to the top of the screen to share them or move them to a folder", CDP, "DragTrayEnabled", true),
    sw(END_TASK, "End Task", "Enable End Task in the taskbar by right click", r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings", "TaskbarEndTask", false),
    sw(LONG_PATHS, "Enable long paths", "Remove the 260 character limit on paths, for the apps that support it", r"SYSTEM\CurrentControlSet\Control\FileSystem", "LongPathsEnabled", false),
    sw(DEV_MODE, "Developer Mode", "Install apps from any source, including loose files, and create symbolic links without administrator rights", r"SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock", "AllowDevelopmentWithoutDevLicense", false),
    pick(SUDO_MODE, "Configure how sudo runs applications", "", SUDO, "Enabled", &[("In a new window", 1), ("With input disabled", 2), ("Inline", 3)], None),
    Reg { id: EXT, name: "Show file extensions", desc: "", key: ADV, value: "HideFileExt", kind: Kind::Switch(0, 1, false) },
    Reg { id: HIDDEN, name: "Show hidden files", desc: "", key: ADV, value: "Hidden", kind: Kind::Switch(1, 2, false) },
    sw(SYSTEM_FILES, "Show protected operating system files", "", ADV, "ShowSuperHidden", false),
    sw(FULL_PATH, "Show full path in title bar", "", r"Software\Microsoft\Windows\CurrentVersion\Explorer\CabinetState", "FullPath", false),
    Reg { id: EMPTY_DRIVES, name: "Show empty drives", desc: "", key: ADV, value: "HideDrivesWithNoMedia", kind: Kind::Switch(0, 1, false) },
    sw(HISTORY, "Clipboard history", "Save multiple items to the clipboard to use later. Press the Windows logo key + V to see them and paste from them", CLIP, "EnableClipboardHistory", false),
    sw(CLOUD, "Clipboard history across your devices", "Paste text on your other devices", CLIP, "EnableCloudClipboard", false),
    pick(UPLOAD, "Sync", "", CLIP, "CloudClipboardAutomaticUpload", &[("Automatically sync text that I copy", 1), ("Manually sync text that I copy", 0)], Some(1)),
    Reg { id: SUGGESTED, name: "Suggested actions", desc: "Get suggestions of things to do when you copy a phone number or a date", key: r"Software\Microsoft\Windows\CurrentVersion\SmartActionPlatform\SmartClipboard", value: "Disabled", kind: Kind::Switch(0, 1, true) },
    pick(NEAR, "Nearby sharing", "Share files, photos and links with nearby devices using Bluetooth and Wi-Fi", CDP, "NearShareChannelUserAuthzPolicy", &[("Off", 0), ("My devices only", 1), ("Everyone nearby", 2)], Some(0)),
    sw(NEXUS, "Allow your controller to open Game Bar", "Press the Xbox button on the controller", GAMEBAR, "UseNexusForGameBarEnabled", true),
    sw(CHORD, "Use View + Menu as the Guide button in apps", "", GAMEBAR, "GamepadNexusChordEnabled", false),
    sw(GAME_MODE, "Game Mode", "Optimize your PC for play by turning things off in the background", GAMEBAR, "AutoGameModeEnabled", true),
    sw(BACKGROUND, "Record what happened", "Record gameplay in the background so you can save clips of it. This may affect game quality", DVR, "HistoricalCaptureEnabled", false),
    pick(LAST, "Record the last", "", DVR, "HistoricalBufferLength", &[("15 seconds", 15), ("30 seconds", 30), ("1 minute", 60), ("2 minutes", 120), ("3 minutes", 180), ("5 minutes", 300), ("10 minutes", 600)], Some(30)),
    sw(BATTERY, "Record while the PC isn't plugged in", "", DVR, "HistoricalCaptureOnBatteryAllowed", true),
    sw(WIRELESS, "Record while projecting wirelessly", "", DVR, "HistoricalCaptureOnWirelessDisplayAllowed", true),
    pick(MAX_LEN, "Max recording length", "", DVR, "MaximumRecordLength", LENGTHS, Some(120)),
    sw(AUDIO, "Capture audio when recording a game", "", DVR, "AudioCaptureEnabled", true),
    pick(QUALITY, "Audio quality", "", DVR, "AudioEncodingBitrate", &[("96 kbps", 96_000), ("128 kbps", 128_000), ("160 kbps", 160_000), ("192 kbps", 192_000)], Some(128_000)),
    sw(MIC, "Turn on the microphone when recording", "", DVR, "MicrophoneCaptureEnabled", false),
    Reg { id: MIC_GAIN, name: "Microphone volume", desc: "", key: DVR, value: "MicrophoneGain", kind: Kind::Gain },
    Reg { id: SYS_GAIN, name: "System volume", desc: "", key: DVR, value: "SystemAudioGain", kind: Kind::Gain },
    pick(FPS, "Video frame rate", "", DVR, "VideoEncodingFrameRateMode", &[("30 fps", 0), ("60 fps", 1)], Some(0)),
    pick(VIDEO, "Video quality", "", DVR, "VideoEncodingBitrateMode", &[("Standard", 2), ("High", 1)], Some(2)),
    sw(CURSOR, "Capture mouse cursor when recording a game", "", DVR, "CursorCaptureEnabled", true),
    sw(GAME_START, "Enter the full screen experience on startup", "", GAMECFG, "StartupToGamingHome", false),
];
/// The switches that are also Rusty Explorer's own: what it does is what the page shows.
fn folder_option(id: u32) -> Option<bool> {
    let c = config::get();
    Some(match id {
        EXT => c.show_ext,
        HIDDEN => c.show_hidden,
        SYSTEM_FILES => c.show_system,
        FULL_PATH => c.title_full_path,
        EMPTY_DRIVES => !c.hide_empty_drives,
        _ => return None,
    })
}
fn reg(id: u32) -> Option<&'static Reg> {
    REGS.iter().find(|r| r.id == id)
}
impl Reg {
    /// For all users: written by an elevated run.
    fn admin(&self) -> bool {
        matches!(self.id, LONG_PATHS | DEV_MODE | SUDO_MODE)
    }
    fn root(&self) -> HKEY {
        if self.admin() { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER }
    }
    /// The value, in the units of `kind`.
    fn read(&self) -> Option<u32> {
        match self.id {
            MAX_LEN => reg_qword(self.root(), self.key, self.value).map(|v| (v / 600_000_000) as u32),
            _ if matches!(self.kind, Kind::Gain) => reg_qword(self.root(), self.key, self.value).map(|v| (v / 100).min(100) as u32),
            _ => reg_get_dword(self.root(), self.key, self.value),
        }
    }
    fn write(&self, v: u32) -> bool {
        match self.id {
            MAX_LEN => reg_put(self.root(), self.key, self.value, REG_QWORD, &(v as u64 * 600_000_000).to_le_bytes()),
            _ if matches!(self.kind, Kind::Gain) => reg_put(self.root(), self.key, self.value, REG_QWORD, &(v as u64 * 100).to_le_bytes()),
            _ => set_dword(self.root(), self.key, self.value, v),
        }
    }
    fn is_on(&self, v: Option<u32>) -> bool {
        match self.kind {
            Kind::Switch(on, _, def) => v.map_or(def, |v| v == on),
            _ => false,
        }
    }
}

const REG_QWORD: u32 = 11;
fn set_dword(root: HKEY, key: &str, value: &str, v: u32) -> bool {
    reg_put(root, key, value, REG_DWORD, &v.to_le_bytes())
}
fn reg_qword(root: HKEY, key: &str, value: &str) -> Option<u64> {
    let b = reg_get_binary(root, key, value)?;
    Some(u64::from_le_bytes(b.get(..8)?.try_into().ok()?))
}
fn subkeys(root: HKEY, key: &str) -> Vec<String> {
    Key::open(root, key, 0).map_or(vec![], |k| k.subkeys().into_iter().map(|s| s.0).collect())
}
fn done(ok: bool) -> Result<(), String> {
    if ok { Ok(()) } else { Err(tr!("The setting couldn't be changed.").into()) }
}
fn admin(args: &[&str]) -> Result<(), String> {
    if run_elevated("behavior", args) { Ok(()) } else { Err(tr!("The change wasn't made. It needs administrator rights.").into()) }
}
/// Whether Rusty Explorer is the shell of this session.
fn rusty_shell() -> bool {
    crate::app::is_shell() || unsafe { FindWindowW(wz(crate::notify::IPC_CLASS).as_ptr(), wz("Rusty Explorer Shell").as_ptr()) != 0 }
}

// ------------------------------------------------------------------ do not disturb
/// Do not disturb, in Rusty Explorer and in Windows.
fn set_dnd(on: bool) -> bool {
    config::update(|c| c.dnd = on);
    quiet::set_windows(on) || rusty_shell()
}

// ------------------------------------------------------------------ apps that sent notifications
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
const IID_ISHELLITEM: GUID = iid("43826d1e-e718-42ee-bc55-a1e261c37bfe");

#[derive(Clone)]
struct App {
    id: String,
    name: String,
    last: u64,
    on: bool,
    banner: bool,
    center: bool,
    private: bool,
    sound: bool,
    rank: u32,
}

/// The name of a sender; None when it isn't installed any more.
pub fn app_name(id: &str) -> Option<String> {
    static NAMES: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);
    if let Some(n) = NAMES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(id) {
        return n.clone();
    }
    let n = find_app_name(id);
    NAMES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id.to_string(), n.clone());
    n
}
fn find_app_name(id: &str) -> Option<String> {
    if let Some(n) = crate::notify::own_name(id) {
        return Some(n.into());
    }
    // a program known by its path
    if let Some(p) = crate::notify::path_of_id(id) {
        return path_exists(&p).then(|| crate::audio::core::file_description(&p).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| file_name(&p).to_string()));
    }
    // a site that notifies through its browser
    if let Some(site) = id.split_once("!https://").map(|x| x.1) {
        return site.split('/').next().filter(|s| !s.is_empty()).map(str::to_string);
    }
    unsafe {
        let mut p = std::ptr::null_mut();
        if SHCreateItemFromParsingName(wz(&format!("shell:AppsFolder\\{id}")).as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEM, &mut p) == 0 && !p.is_null() {
            let it = Com(p);
            let name: unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> HRESULT = it.f(5);
            let mut s: *mut u16 = std::ptr::null_mut();
            if name(it.0, 0, &mut s) == 0 && !s.is_null() {
                let n = from_ptr(s);
                CoTaskMemFree(s as *mut c_void);
                if !n.is_empty() {
                    return Some(n);
                }
            }
        }
    }
    let class = |i: &str, v: &str| reg_get_string(HKEY_CLASSES_ROOT, &format!("AppUserModelId\\{i}"), v).filter(|s| !s.is_empty());
    let named = class(id, "DisplayName").or_else(|| class(&class(id, "NotificationGUID")?, "DisplayName"));
    if let Some(n) = named {
        let n = indirect_string(&n);
        return (!n.is_empty() && !n.starts_with('@') && !n.starts_with("ms-resource")).then_some(n);
    }
    // a desktop program without a shortcut; what is left of removed packages stays out
    (!id.contains(['!', '{', '\\', '/']) && !id.starts_with("Windows.")).then(|| id.to_string())
}
/// Ids of the senders. One made from a path is a key for each folder, down to the program.
fn sender_ids() -> Vec<String> {
    fn programs(at: String, level: u32, v: &mut Vec<String>) {
        if at.to_lowercase().ends_with(".exe") {
            v.push(at);
        } else if level < 16 {
            for k in subkeys(HKEY_CURRENT_USER, &format!("{NOTIF}\\{at}")) {
                programs(format!("{at}\\{k}"), level + 1, v);
            }
        }
    }
    let mut v = vec![];
    for k in subkeys(HKEY_CURRENT_USER, NOTIF) {
        if k.starts_with('{') || k.len() == 2 && k.ends_with(':') {
            programs(k, 0, &mut v);
        } else {
            v.push(k);
        }
    }
    v
}
fn read_apps() -> Vec<App> {
    let mut v: Vec<App> = vec![];
    for id in sender_ids() {
        let Some(name) = app_name(&id) else { continue };
        let key = format!("{NOTIF}\\{id}");
        let on = |value: &str| reg_get_dword(HKEY_CURRENT_USER, &key, value) != Some(0);
        v.push(App {
            name,
            last: reg_qword(HKEY_CURRENT_USER, &key, "LastNotificationAddedTime").unwrap_or(0),
            on: on("Enabled"),
            banner: on("ShowBanner"),
            center: on("ShowInActionCenter"),
            private: !on("AllowContentAboveLock"),
            sound: reg_get_string(HKEY_CURRENT_USER, &key, "SoundFile").is_none_or(|s| !s.is_empty()),
            rank: reg_get_dword(HKEY_CURRENT_USER, &key, "Rank").unwrap_or(0),
            id,
        });
    }
    v
}
const RANKS: &[(&str, u32)] = &[("Top", 99), ("High", 1), ("Normal", 0)];

// ------------------------------------------------------------------ focus sessions
/// When the focus session ends (FILETIME); 0 = there is none.
pub fn focus_until() -> u64 {
    Focus::read().map_or(0, |f| f.until)
}
/// A focus session. Nothing in the shell runs it: a second process of this exe
/// (`focus-wait`) waits for its end, and RunOnce ends it after a restart.
#[derive(Clone)]
struct Focus {
    minutes: u32,
    dnd: bool,
    badges: bool,
    flashes: bool,
    /// When it ends (FILETIME); 0 = none.
    until: u64,
    /// What to go back to.
    old_dnd: bool,
    old_badges: u32,
    old_flashes: u32,
}
const FOCUS_ONCE: &str = "RustyExplorerFocus";
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const MINUTES: &[u32] = &[5, 10, 15, 20, 25, 30, 45, 60, 90, 120, 180, 240];

impl Focus {
    fn path() -> String {
        join_path(&config::config_dir(), "focus.ini")
    }
    /// None when there is no file or it can't be read right now.
    fn read() -> Option<Focus> {
        let text = std::fs::read_to_string(Self::path()).ok()?;
        let n = |k: &str, def: u64| text.lines().filter_map(|l| l.split_once('=')).find(|x| x.0 == k).and_then(|x| x.1.trim().parse().ok()).unwrap_or(def);
        Some(Focus {
            minutes: n("minutes", 30).clamp(1, 1440) as u32,
            dnd: n("dnd", 1) != 0,
            badges: n("hide_badges", 1) != 0,
            flashes: n("hide_flashes", 1) != 0,
            until: n("until", 0),
            old_dnd: n("old_dnd", 0) != 0,
            old_badges: n("old_badges", 1) as u32,
            old_flashes: n("old_flashes", 1) as u32,
        })
    }
    fn load() -> Focus {
        Self::read().unwrap_or(Focus { minutes: 30, dnd: true, badges: true, flashes: true, until: 0, old_dnd: false, old_badges: 1, old_flashes: 1 })
    }
    fn save(&self) -> bool {
        let _ = std::fs::create_dir_all(config::config_dir());
        let text = format!(
            "minutes={}\r\ndnd={}\r\nhide_badges={}\r\nhide_flashes={}\r\nuntil={}\r\nold_dnd={}\r\nold_badges={}\r\nold_flashes={}\r\n",
            self.minutes, self.dnd as u8, self.badges as u8, self.flashes as u8, self.until, self.old_dnd as u8, self.old_badges, self.old_flashes
        );
        let tmp = format!("{}.tmp", Self::path());
        std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, Self::path()).is_ok()
    }
    fn active(&self) -> bool {
        self.until > now_filetime()
    }
}
fn focus_start() -> Result<(), String> {
    let mut f = Focus::load();
    if f.until != 0 {
        focus_end(false);
    }
    f.old_dnd = if rusty_shell() { config::get().dnd } else { quiet::windows_on().unwrap_or(false) };
    f.old_badges = reg_get_dword(HKEY_CURRENT_USER, ADV, "TaskbarBadges").unwrap_or(1);
    f.old_flashes = reg_get_dword(HKEY_CURRENT_USER, ADV, "TaskbarFlashing").unwrap_or(1);
    f.until = now_filetime() + f.minutes as u64 * 600_000_000;
    done(f.save())?;
    let exe = exe_path();
    reg_set_string(HKEY_CURRENT_USER, RUN_ONCE, FOCUS_ONCE, &format!("\"{exe}\" --settings-do behavior focus-end"));
    if std::process::Command::new(&exe).args(["--settings-do", "behavior", "focus-wait"]).spawn().is_err() {
        focus_end(false);
        return Err(tr!("The focus session couldn't be started.").into());
    }
    if f.dnd {
        set_dnd(true);
    }
    if f.badges {
        set_dword(HKEY_CURRENT_USER, ADV, "TaskbarBadges", 0);
    }
    if f.flashes {
        set_dword(HKEY_CURRENT_USER, ADV, "TaskbarFlashing", 0);
    }
    announce("TraySettings");
    Ok(())
}
fn focus_end(tell: bool) {
    let mut f = Focus::load();
    if f.until == 0 {
        return;
    }
    f.until = 0;
    f.save();
    reg_delete_value(HKEY_CURRENT_USER, RUN_ONCE, FOCUS_ONCE);
    if f.dnd {
        set_dnd(f.old_dnd);
    }
    if f.badges {
        set_dword(HKEY_CURRENT_USER, ADV, "TaskbarBadges", f.old_badges);
    }
    if f.flashes {
        set_dword(HKEY_CURRENT_USER, ADV, "TaskbarFlashing", f.old_flashes);
    }
    announce("TraySettings");
    if tell {
        crate::notify::send(tr!("Focus session complete"), &tf!("You focused for {0}.", minutes(f.minutes)), "Focus", crate::notify::Action::None);
    }
}
/// The waiting process. It only reads the configuration once the time is up, so it
/// never writes back an old one.
fn focus_wait() -> i32 {
    let mine = Focus::load().until;
    loop {
        let left = mine.saturating_sub(now_filetime()) / 10_000;
        if left == 0 {
            focus_end(true);
            return 0;
        }
        std::thread::sleep(std::time::Duration::from_millis(left.min(2000)));
        // stopped, or another one started
        if Focus::read().is_some_and(|f| f.until != mine) {
            return 0;
        }
    }
}
fn minutes(m: u32) -> String {
    match (m / 60, m % 60) {
        (0, m) => tf!("{0} minutes", m),
        (1, 0) => "1 hour".into(),
        (h, 0) => tf!("{0} hours", h),
        (h, m) => tf!("{0} h {1} min", h, m),
    }
}

// ------------------------------------------------------------------ optional features (virtual workspaces)
/// (name for DISM, name, description)
const FEATURES: &[(&str, &str, &str)] = &[
    ("Containers", "Containers", "Services and tools to create and manage Windows Server containers"),
    ("HostGuardian", "Guarded Host", "Run shielded virtual machines on this PC"),
    ("VirtualMachinePlatform", "Virtual Machine Platform", "Platform support for virtual machines, used by the Windows Subsystem for Linux 2"),
    ("HypervisorPlatform", "Windows Hypervisor Platform", "Lets other virtualization software run on the Windows hypervisor"),
    ("Containers-DisposableClientVM", "Windows Sandbox", "Run programs in an isolated desktop that is thrown away when it closes"),
    ("Microsoft-Windows-Subsystem-Linux", "Windows Subsystem for Linux", "Run Linux tools and distributions"),
    ("Microsoft-Hyper-V-Management-Clients", "Hyper-V GUI Management Tools", "Hyper-V Manager and Virtual Machine Connection"),
    ("Microsoft-Hyper-V-Management-PowerShell", "Hyper-V Module for Windows PowerShell", "Commands to manage Hyper-V"),
    ("Microsoft-Hyper-V-Hypervisor", "Hyper-V Hypervisor", "The hypervisor itself"),
    ("Microsoft-Hyper-V-Services", "Hyper-V Services", "Services to create and run virtual machines"),
];

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoSetProxyBlanket(proxy: *mut c_void, authn: u32, authz: u32, server: *const u16, level: u32, imp: u32, auth: *mut c_void, caps: u32) -> HRESULT;
}
#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
    fn VariantClear(v: *mut std::ffi::c_void) -> HRESULT;
}
#[repr(C)]
struct Variant {
    vt: u16,
    reserved: [u16; 3],
    value: u64,
    more: u64,
}
struct Bstr(*mut u16);
impl Bstr {
    fn new(s: &str) -> Bstr {
        Bstr(unsafe { SysAllocString(wz(s).as_ptr()) })
    }
}
impl Drop for Bstr {
    fn drop(&mut self) {
        unsafe { SysFreeString(self.0) };
    }
}

/// Windows' optional features and whether each is on. DISM only lists them to
/// administrators; the management class (Win32_OptionalFeature) to everybody.
fn features() -> Option<HashMap<String, bool>> {
    const CLSID_LOCATOR: GUID = iid("4590f811-1d3a-11d0-891f-00aa004b2e24");
    const IID_LOCATOR: GUID = iid("dc12a687-737f-11cf-884d-00aa004b2e24");
    type Connect = unsafe extern "system" fn(*mut c_void, *const u16, *const u16, *const u16, *const u16, i32, *const u16, *mut c_void, *mut *mut c_void) -> HRESULT;
    type Query = unsafe extern "system" fn(*mut c_void, *const u16, *const u16, i32, *mut c_void, *mut *mut c_void) -> HRESULT;
    type Next = unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void, *mut u32) -> HRESULT;
    type Get = unsafe extern "system" fn(*mut c_void, *const u16, i32, *mut Variant, *mut i32, *mut i32) -> HRESULT;
    let (null, none) = (std::ptr::null_mut::<c_void>(), std::ptr::null::<u16>());
    unsafe {
        let mut o = null;
        if CoCreateInstance(&CLSID_LOCATOR, null, 1, &IID_LOCATOR, &mut o) != 0 || o.is_null() {
            return None;
        }
        let locator = Com(o);
        let mut o = null;
        let connect: Connect = locator.f(3);
        if connect(locator.0, Bstr::new(r"root\cimv2").0, none, none, none, 0, none, null, &mut o) != 0 || o.is_null() {
            return None;
        }
        let services = Com(o);
        // NTLM, call level, impersonate
        CoSetProxyBlanket(services.0, 10, 0, none, 3, 3, null, 0);
        let mut o = null;
        let query: Query = services.f(20);
        let (lang, text) = (Bstr::new("WQL"), Bstr::new("SELECT Name, InstallState FROM Win32_OptionalFeature"));
        if query(services.0, lang.0, text.0, 0x30 /*forward only, return at once*/, null, &mut o) != 0 || o.is_null() {
            return None;
        }
        let list = Com(o);
        CoSetProxyBlanket(list.0, 10, 0, none, 3, 3, null, 0);
        let next: Next = list.f(4);
        let mut out = HashMap::new();
        loop {
            let (mut o, mut n) = (null, 0u32);
            if next(list.0, 60_000, 1, &mut o, &mut n) != 0 || n == 0 || o.is_null() {
                break;
            }
            let row = Com(o);
            let get: Get = row.f(4);
            let read = |name: &str| {
                let mut v = Variant { vt: 0, reserved: [0; 3], value: 0, more: 0 };
                get(row.0, wz(name).as_ptr(), 0, &mut v, std::ptr::null_mut(), std::ptr::null_mut());
                v
            };
            let (mut name, state) = (read("Name"), read("InstallState"));
            // 1 on, 2 off, 3 not in this Windows
            if name.vt == 8 && name.value != 0 && state.vt == 3 && matches!(state.value as u32, 1 | 2) {
                out.insert(from_ptr(name.value as *const u16), state.value as u32 == 1);
            }
            VariantClear(&mut name as *mut _ as *mut std::ffi::c_void);
        }
        (!out.is_empty()).then_some(out)
    }
}
fn system32(file: &str) -> String {
    join_path(&expand_env("%SystemRoot%\\System32"), file)
}
/// In the elevated run.
fn set_feature(name: &str, on: bool) -> i32 {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(system32("dism.exe"));
    c.args(["/Online", if on { "/Enable-Feature" } else { "/Disable-Feature" }, &format!("/FeatureName:{name}"), "/NoRestart", "/Quiet"]);
    if on {
        c.arg("/All");
    }
    match c.creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).status().ok().and_then(|s| s.code()) {
        Some(0 | 3010) => 0,
        _ => 1,
    }
}

// ------------------------------------------------------------------ other values
const ZERO: &str = "{00000000-0000-0000-0000-000000000000}";
/// Terminal applications: name, DelegationConsole, DelegationTerminal.
const TERMINALS: &[(&str, &str, &str)] = &[
    ("Let Windows decide", ZERO, ZERO),
    ("Windows Console Host", "{B23D10C0-E52E-411E-9D5B-C09FDF709C7D}", "{B23D10C0-E52E-411E-9D5B-C09FDF709C7D}"),
    ("Windows Terminal", "{2EACA947-7F5F-4CFA-BA87-8F7FBEEFBE69}", "{E12CFF52-A866-4C77-9A90-F570A7AA2C6B}"),
    ("Windows Terminal Preview", "{06EC847C-C0A5-46B8-92CB-7C92F6E35CD5}", "{86633F1F-6454-40EC-89CE-DA4EBA977EE2}"),
];
fn terminals() -> Vec<usize> {
    let there = |i: usize| i < 2 || Key::open(HKEY_CLASSES_ROOT, &format!("PackagedCom\\ClassIndex\\{}", TERMINALS[i].1), 0).is_some();
    (0..TERMINALS.len()).filter(|&i| there(i)).collect()
}
/// Whether local scripts run unsigned in Windows PowerShell.
fn scripts_run() -> bool {
    let of = |root| reg_get_string(root, PS_POLICY, "ExecutionPolicy").filter(|s| !s.eq_ignore_ascii_case("Undefined"));
    of(HKEY_CURRENT_USER).or_else(|| of(HKEY_LOCAL_MACHINE)).is_some_and(|p| ["RemoteSigned", "Unrestricted", "Bypass"].iter().any(|x| p.eq_ignore_ascii_case(x)))
}
fn package(name: &str) -> Option<String> {
    let start = format!("{}_", name.to_lowercase());
    subkeys(HKEY_CURRENT_USER, PACKAGES).into_iter().find(|p| p.to_lowercase().starts_with(&start))
}
/// Empties the history (pinned items stay).
fn clear_clipboard() -> Result<(), String> {
    const IID_CLIPBOARD2: GUID = iid("d2ac1b6a-d29f-554b-b303-f0452345fe02");
    let c = factory("Windows.ApplicationModel.DataTransfer.Clipboard", &IID_CLIPBOARD2);
    match c.and_then(|c| get_bool(&c, 7)) {
        Some(true) => Ok(()),
        _ => Err(tr!("The clipboard history couldn't be cleared.").into()),
    }
}
fn build() -> u32 {
    reg_get_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|s| s.parse().ok()).unwrap_or(0)
}
fn win_arranging() -> bool {
    let mut v: BOOL = 1;
    unsafe { SystemParametersInfoW(0x0082 /*SPI_GETWINARRANGING*/, 0, &mut v as *mut BOOL as *mut c_void, 0) };
    v != 0
}
fn set_win_arranging(on: bool) -> bool {
    // the value goes in uiParam, whatever Microsoft's page says: with it in pvParam this only ever turned it off
    unsafe { SystemParametersInfoW(0x0083 /*SPI_SETWINARRANGING*/, on as u32, std::ptr::null_mut(), 3 /*save and tell*/) };
    win_arranging() == on
}

// ------------------------------------------------------------------ the pages
// ids of controls that aren't in REGS
const DND: u32 = 200;
const SORT: u32 = 201;
const RULE_HOURS: u32 = 203;
const RULE_FROM: u32 = 204;
const RULE_TO: u32 = 205;
const RULE_REPEAT: u32 = 206;
const RULE_DUPLICATE: u32 = 207;
const RULE_GAME: u32 = 208;
const RULE_FULL: u32 = 209;
/// By `Rules::repeat`.
const REPEATS: [&str; 3] = ["Daily", "Weekends", "Weekdays"];
const MORE_APPS: u32 = 202;
const FOCUS_GO: u32 = 210;
const FOCUS_TIME: u32 = 211;
const FOCUS_DND: u32 = 212;
const FOCUS_BADGES: u32 = 213;
const FOCUS_FLASHES: u32 = 214;
const SNAP: u32 = 220;
const TERMINAL: u32 = 230;
const SCRIPTS: u32 = 231;
const SUDO_ON: u32 = 232;
const RUN_AS_USER: u32 = 233;
const RESTART: u32 = 234;
const CLEAR: u32 = 240;
const NEAR_FOLDER: u32 = 250;
const HOME_APP: u32 = 260;
const RE_AUDIO: u32 = 261;
const RE_MIC: u32 = 262;
const RE_BITRATE: u32 = 263;
const FEATURE: u32 = 300;
/// Ten ids for each app shown.
const APP: u32 = 1000;
const APP_ON: u32 = 0;
const APP_OPEN: u32 = 1;
const APP_BANNER: u32 = 2;
const APP_CENTER: u32 = 3;
const APP_PRIVATE: u32 = 4;
const APP_SOUND: u32 = 5;
const APP_DND: u32 = 6;
const APP_RANK: u32 = 7;

const FEW: usize = 8;
const BITRATES: &[u32] = &[0, 2, 4, 6, 8, 12, 16, 24, 32, 50];
const ONLY_EXPLORER: &str = "Used when explorer.exe is the shell";
const RESTARTING: &str = "Restart now";

#[derive(Default)]
struct Data {
    regs: HashMap<u32, u32>,
    rusty: bool,
    arranging: bool,
    apps: Vec<App>,
    focus: Option<Focus>,
    /// Indexes into TERMINALS, and the one in use.
    terminals: Vec<usize>,
    terminal: Option<usize>,
    scripts: bool,
    sudo: bool,
    run_as: bool,
    account: bool,
    no_history: bool,
    no_sync: bool,
    suggested: bool,
    folder: String,
    pc: String,
    /// The Xbox app's id, if it is installed, and the home app chosen.
    xbox: Option<String>,
    home: String,
    game_bar: bool,
    captures: Option<String>,
    features: Option<HashMap<String, bool>>,
    error: String,
}
fn read(key: &str) -> Data {
    let mut d = Data { regs: REGS.iter().filter_map(|r| Some((r.id, r.read()?))).collect(), rusty: rusty_shell(), ..Default::default() };
    match key {
        "AppsNotifications" => d.apps = read_apps(),
        "Focus" => {
            let mut f = Focus::load();
            // its waiting process is gone (it was ended, or the PC was turned off)
            if f.until != 0 && f.until + 100_000_000 < now_filetime() {
                focus_end(false);
                f = Focus::load();
            }
            d.focus = Some(f);
        }
        "MultiTasking" => d.arranging = win_arranging(),
        "AdvancedSystemSettings" => {
            d.terminals = terminals();
            let now = reg_get_string(HKEY_CURRENT_USER, CONSOLE, "DelegationTerminal").unwrap_or_else(|| ZERO.into());
            d.terminal = TERMINALS.iter().position(|t| t.2.eq_ignore_ascii_case(&now));
            d.scripts = scripts_run();
            d.sudo = path_exists(&system32("sudo.exe"));
        }
        "AdvancedFileExplorer" => d.run_as = reg_get_dword(HKEY_CURRENT_USER, RUN_AS, "ShowRunAsDifferentUserInStart") == Some(1),
        "AdvancedVirtualWorkspaces" => d.features = features(),
        "Clipboard" => {
            const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows\System";
            d.account = !subkeys(HKEY_CURRENT_USER, r"Software\Microsoft\IdentityCRL\UserExtendedProperties").is_empty();
            d.no_history = reg_get_dword(HKEY_LOCAL_MACHINE, POLICY, "AllowClipboardHistory") == Some(0);
            d.no_sync = reg_get_dword(HKEY_LOCAL_MACHINE, POLICY, "AllowCrossDeviceClipboard") == Some(0);
            // Windows 11 22H2 and 23H2 had them
            d.suggested = (22621..26100).contains(&build());
        }
        "SharedExperiences2" => {
            d.folder = reg_get_string(HKEY_CURRENT_USER, CDP, "NearShareFileSaveLocation").filter(|s| !s.is_empty()).or_else(|| known_folder(&folders::DOWNLOADS)).unwrap_or_default();
            d.pc = expand_env("%COMPUTERNAME%");
        }
        "GamingPosture" => {
            let app = package("Microsoft.GamingApp").filter(|p| subkeys(HKEY_CURRENT_USER, &format!("{PACKAGES}\\{p}")).iter().any(|a| a == "Microsoft.Xbox.App"));
            d.xbox = app.map(|_| "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App".to_string());
            d.home = reg_get_string(HKEY_CURRENT_USER, GAMECFG, "GamingHomeApp").unwrap_or_default();
        }
        "GameBar2" | "GameDVR2" => {
            const CAPTURES: GUID = iid("edc0fe71-98d8-4f4a-b920-c8dc133cb165");
            d.game_bar = package("Microsoft.XboxGamingOverlay").is_some();
            d.captures = known_folder(&CAPTURES).filter(|p| is_dir(p));
        }
        _ => {}
    }
    d
}

/// Windows' do not disturb (on, apps that may notify, rules), loaded apart: its service may take a while.
type Quiet = (Option<bool>, Option<Vec<String>>, Rules);
fn read_quiet() -> Quiet {
    (quiet::windows_on(), quiet::allowed_apps(), Rules::load())
}

struct Behavior {
    key: String,
    data: Load<Data>,
    quiet: Option<Load<Quiet>>,
    /// Changes that take a while: their control waits.
    busy: Arc<Mutex<HashSet<u32>>>,
    /// Features changed since the page opened.
    changed: Arc<Mutex<bool>>,
    /// The apps on screen, in order: what the ids stand for.
    shown: RefCell<Vec<String>>,
    open: HashSet<String>,
    all_apps: bool,
    by_name: bool,
    /// Rusty Explorer is the shell: it runs the do not disturb rules, and has their rows.
    rules: bool,
    /// Device Portal and device discovery.
    portal: Option<super::developer::Portal>,
}

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    if !matches!(key, "AppsNotifications" | "Focus" | "MultiTasking" | "AdvancedSystemSettings" | "AdvancedFileExplorer" | "AdvancedVirtualWorkspaces" | "Clipboard" | "SharedExperiences2" | "GamingPosture" | "GameBar2" | "GameDVR2" | "GameMode2") {
        return None;
    }
    let k = key.to_string();
    Some(Box::new(Behavior {
        key: key.into(),
        data: Load::new(hwnd, move || read(&k)),
        quiet: (key == "AppsNotifications").then(|| Load::new(hwnd, read_quiet)),
        busy: Default::default(),
        changed: Default::default(),
        shown: Default::default(),
        open: Default::default(),
        all_apps: false,
        by_name: false,
        rules: key == "AppsNotifications" && rusty_shell(),
        portal: (key == "AdvancedSystemSettings").then(|| super::developer::Portal::new(hwnd)),
    }))
}

/// The part of a change for all users, in an elevated run. Only what is listed here can be changed.
pub fn elevated(args: &[String]) -> i32 {
    let a = |i: usize| args.get(i).map_or("", |s| s.as_str());
    let ok = match a(0) {
        "reg" => {
            let r = a(1).parse().ok().and_then(reg).filter(|r| r.admin());
            let (Some(r), Ok(v)) = (r, a(2).parse::<u32>()) else { return 2 };
            v <= 3 && r.write(v)
        }
        // the policy key of the user who asked: this run may be another account's
        "run-as" => {
            let sid = a(1);
            if !sid.starts_with("S-1-") || !sid.chars().all(|c| c.is_ascii_digit() || c == '-' || c == 'S') {
                return 2;
            }
            let key = format!("{sid}\\{RUN_AS}");
            if a(2) == "1" {
                set_dword(HKEY_USERS, &key, "ShowRunAsDifferentUserInStart", 1)
            } else {
                reg_delete_value(HKEY_USERS, &key, "ShowRunAsDifferentUserInStart")
            }
        }
        "feature" => {
            let Some(f) = FEATURES.iter().find(|f| f.0 == a(1)) else { return 2 };
            return set_feature(f.0, a(2) == "1");
        }
        "focus-wait" => return focus_wait(),
        "focus-end" => {
            focus_end(false);
            true
        }
        _ => return 2,
    };
    if ok { 0 } else { 1 }
}

impl Pen<'_> {
    /// A row that opens to show more under it, with its own control.
    fn fold_row(&mut self, name: &str, desc: &str, ctl: Ctl, id: u32, open_id: u32, open: bool) {
        let n = self.hots.len();
        self.set_row(name, desc, 0, ctl, true, &|op| Hot::Native(id, op == Op::Slide), Some(("", open)));
        // the row's own area comes first
        if let Some(h) = self.hots.get_mut(n).filter(|h| matches!(h.1, Hot::Set(..))) {
            h.1 = Hot::Native(open_id, false);
        }
    }
}

impl Behavior {
    /// A row of REGS. `on`: whether it can be changed.
    fn reg_row(&self, p: &mut Pen, d: &Data, id: u32, level: i32, on: bool, desc: &str) {
        let Some(r) = reg(id) else { return };
        let v = d.regs.get(&id).copied();
        let ctl = match r.kind {
            _ if self.busy(id) => Ctl::Text(tr!("Working...").into()),
            Kind::Switch(..) => Ctl::Switch(r.is_on(v)),
            Kind::Pick(opts, def) => Ctl::Combo(match v.or(def) {
                Some(v) => opts.iter().find(|o| o.1 == v).map_or(tr!("Custom"), |o| o.0).into(),
                None => tr!("Windows default").into(),
            }),
            Kind::Gain => Ctl::Slider(v.unwrap_or(100) as f64, 0.0, 100.0),
        };
        p.native_row(r.name, if desc.is_empty() { r.desc } else { desc }, level, ctl, on, id);
    }
    fn busy(&self, id: u32) -> bool {
        self.busy.lock().unwrap_or_else(|e| e.into_inner()).contains(&id)
    }
    /// Do `job` on a thread, then read the page again.
    fn change(&self, id: u32, hwnd: HWND, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let (key, busy) = (self.key.clone(), self.busy.clone());
        if !busy.lock().unwrap_or_else(|e| e.into_inner()).insert(id) {
            return;
        }
        self.data.again(hwnd, move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).unwrap_or_else(|_| done(false));
            let mut d = read(&key);
            d.error = r.err().unwrap_or_default();
            busy.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            d
        });
    }
    fn dnd(&self, d: &Data) -> Option<bool> {
        if d.rusty {
            return Some(config::get().dnd);
        }
        self.quiet.as_ref()?.get().as_ref().map(|q| q.0.unwrap_or(false))
    }

    // -------------------------------------------------------------- drawing
    fn draw_notifications(&self, p: &mut Pen, d: &Data) {
        let on = reg(TOASTS).is_some_and(|r| r.is_on(d.regs.get(&TOASTS).copied()));
        self.reg_row(p, d, TOASTS, 0, true, "");
        for id in [SOUNDS, LOCK, LOCK_CALLS] {
            self.reg_row(p, d, id, 1, on, "");
        }
        self.reg_row(p, d, BELL, 1, on, if d.rusty { ONLY_EXPLORER } else { "" });
        match self.dnd(d) {
            Some(v) => p.native_row(tr!("Do not disturb"), tr!("Notifications will be sent directly to the notification center"), 0, Ctl::Switch(v), !self.busy(DND), DND),
            None => p.native_row(tr!("Do not disturb"), tr!("Notifications will be sent directly to the notification center"), 0, Ctl::Text(tr!("Loading...").into()), false, DND),
        }
        p.nav_row(tr!("Focus"), tr!("Set session duration and Do Not Disturb preferences"), 0, go("Focus"));

        p.section(tr!("Notifications from apps and other senders"));
        let mut apps: Vec<&App> = d.apps.iter().collect();
        if apps.is_empty() {
            p.para(tr!("No app has sent notifications yet."), p.t.dim);
        } else {
            p.native_row(tr!("Sort by"), "", 0, Ctl::Combo(if self.by_name { tr!("Name") } else { tr!("Most recent") }.into()), true, SORT);
        }
        if self.by_name {
            apps.sort_by_key(|a| a.name.to_lowercase());
        } else {
            apps.sort_by_key(|a| std::cmp::Reverse(a.last));
        }
        let total = apps.len();
        if !self.all_apps {
            apps.truncate(FEW);
        }
        let quiet = self.quiet.as_ref().map(|q| q.get());
        let allowed = quiet.as_ref().and_then(|q| q.as_ref()).and_then(|q| q.1.as_ref());
        for (i, a) in apps.iter().enumerate() {
            let id = APP + i as u32 * 10;
            let open = self.open.contains(&a.id);
            let what = match (a.on, a.banner, a.center, a.sound) {
                (false, ..) => tr!("Off").to_string(),
                (_, false, false, _) => tr!("On, but shown nowhere").into(),
                (_, b, c, s) => [(b, tr!("Banners")), (c, tr!("Notification center")), (s, tr!("Sounds"))].iter().filter(|x| x.0).map(|x| x.1).collect::<Vec<_>>().join(", "),
            };
            p.fold_row(&a.name, &what, Ctl::Switch(a.on), id + APP_ON, id + APP_OPEN, open);
            if !open {
                continue;
            }
            p.native_row(tr!("Show notification banners"), "", 1, Ctl::Switch(a.banner), a.on, id + APP_BANNER);
            p.native_row(tr!("Show notifications in notification center"), "", 1, Ctl::Switch(a.center), a.on, id + APP_CENTER);
            p.native_row(tr!("Hide content when notifications are on the lock screen"), "", 1, Ctl::Switch(a.private), a.on, id + APP_PRIVATE);
            p.native_row(tr!("Play a sound when a notification arrives"), "", 1, Ctl::Switch(a.sound), a.on, id + APP_SOUND);
            if let Some(list) = allowed {
                p.native_row(tr!("Notify me during do not disturb"), "", 1, Ctl::Switch(list.iter().any(|x| x.eq_ignore_ascii_case(&a.id))), a.on && !self.busy(id + APP_DND), id + APP_DND);
            }
            let rank = RANKS.iter().find(|r| r.1 == a.rank).map_or(tr!("Normal"), |r| r.0);
            p.native_row(tr!("Priority of notifications in notification center"), "", 1, Ctl::Combo(rank.into()), a.on, id + APP_RANK);
        }
        *self.shown.borrow_mut() = apps.iter().map(|a| a.id.clone()).collect();
        if total > FEW {
            p.native_row(&tf!("{0} apps and other senders", total), "", 0, Ctl::Button(if self.all_apps { tr!("Show fewer") } else { tr!("Show all") }.into()), true, MORE_APPS);
        }

        p.section(tr!("Additional settings"));
        for id in [WELCOME, SCOOBE, TIPS] {
            self.reg_row(p, d, id, 0, true, "");
        }
        if self.rules {
            p.section(tr!("Turn on do not disturb automatically"));
            let Some(r) = quiet.as_ref().and_then(|q| q.as_ref()).map(|q| q.2) else { return p.para(tr!("Loading..."), p.t.dim) };
            p.native_row(tr!("During these times"), "", 0, Ctl::Switch(r.hours), true, RULE_HOURS);
            if r.hours {
                p.native_row(tr!("Turn on"), "", 1, Ctl::Combo(clock(r.from)), true, RULE_FROM);
                p.native_row(tr!("Turn off"), "", 1, Ctl::Combo(clock(r.to)), true, RULE_TO);
                p.native_row(tr!("Repeats"), "", 1, Ctl::Combo(REPEATS[r.repeat.min(2) as usize].into()), true, RULE_REPEAT);
            }
            p.native_row(tr!("When duplicating your display"), tr!("Only what always gets through is shown"), 0, Ctl::Switch(r.duplicate), true, RULE_DUPLICATE);
            p.native_row(tr!("When playing a game"), tr!("Games that Windows' Game Bar knows, or 3D programs in full screen"), 0, Ctl::Switch(r.game), true, RULE_GAME);
            p.native_row(tr!("When using an app in full-screen mode"), tr!("Only what always gets through is shown"), 0, Ctl::Switch(r.full_screen), true, RULE_FULL);
            return;
        }
        // the rows under this one are Windows' (see `hides`)
        if super::super::engine::state("SystemSettings_QuietMoments_On_FullScreen_Enabled").is_some_and(|s| s.bool("ok")) {
            p.section(tr!("Turn on do not disturb automatically"));
        }
    }
    fn draw_focus(&self, p: &mut Pen, f: &Focus, d: &Data) {
        p.para(tr!("Minimize distractions by keeping things quiet for a while. When the session ends, everything goes back to how it was."), p.t.dim);
        let active = f.active();
        if active {
            let end = fmt_clock_st(&filetime_to_local(f.until), false);
            p.native_row(tr!("Focus session"), &tf!("On until {0}", end), 0, Ctl::Button(tr!("Stop focus session").into()), !self.busy(FOCUS_GO), FOCUS_GO);
        } else {
            p.native_row(tr!("Focus session"), "", 0, Ctl::Button(tr!("Start focus session").into()), !self.busy(FOCUS_GO), FOCUS_GO);
        }
        p.native_row(tr!("Session duration"), "", 1, Ctl::Combo(minutes(f.minutes)), !active, FOCUS_TIME);
        let note = if d.rusty { ONLY_EXPLORER } else { "" };
        p.native_row(tr!("Hide badges on taskbar apps"), note, 1, Ctl::Switch(f.badges), !active, FOCUS_BADGES);
        p.native_row(tr!("Hide flashing on taskbar apps"), "", 1, Ctl::Switch(f.flashes), !active, FOCUS_FLASHES);
        p.native_row(tr!("Turn on do not disturb"), "", 1, Ctl::Switch(f.dnd), !active, FOCUS_DND);
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Notifications"), tr!("Alerts from apps and system, do not disturb"), 0, go("AppsNotifications"));
    }
    fn draw_multitasking(&self, p: &mut Pen, d: &Data) {
        let note = if d.rusty { ONLY_EXPLORER } else { "" };
        let (snap, assist) = if d.rusty {
            let c = config::get();
            (c.snap_enabled, c.snap_assist)
        } else {
            (d.arranging, reg(SNAP_SUGGEST).is_some_and(|r| r.is_on(d.regs.get(&SNAP_SUGGEST).copied())))
        };
        p.native_row(tr!("Snap windows"), tr!("Snap windows to automatically resize and arrange them on the screen"), 0, Ctl::Switch(snap), true, SNAP);
        p.native_row(reg(SNAP_SUGGEST).map_or("", |r| r.name), "", 1, Ctl::Switch(assist), snap, SNAP_SUGGEST);
        // (the bar at the top is ours; Windows' snapping is off during a drag: snap::press)
        for id in [SNAP_FLYOUT, SNAP_BAR, SNAP_GROUPS].into_iter().filter(|&id| id != SNAP_BAR || !d.rusty) {
            self.reg_row(p, d, id, 1, snap, note);
        }
        // options of older versions of Windows: only where they were ever set
        for id in [SNAP_FILL, SNAP_RESIZE] {
            if d.regs.contains_key(&id) {
                self.reg_row(p, d, id, 1, snap, note);
            }
        }
        self.reg_row(p, d, TABS, 0, true, note);
        p.section(tr!("Desktops"));
        self.reg_row(p, d, DESK_BAR, 0, true, note);
        self.reg_row(p, d, DESK_TAB, 0, true, note);
        p.section(tr!("More"));
        for id in [SHAKE, TRAY] {
            let r = reg(id).map_or("", |r| r.desc);
            self.reg_row(p, d, id, 0, true, &if d.rusty { format!("{r}. {ONLY_EXPLORER}") } else { r.into() });
        }
    }
    fn draw_advanced(&self, p: &mut Pen, d: &Data) {
        self.reg_row(p, d, END_TASK, 0, true, if d.rusty { ONLY_EXPLORER } else { "" });
        p.nav_row(tr!("File Explorer"), tr!("Adjust these settings for a more developer friendly experience"), 0, go("AdvancedFileExplorer"));
        self.reg_row(p, d, LONG_PATHS, 0, true, "");
        p.nav_row(tr!("Virtual workspaces"), tr!("Turn virtual environments on or off"), 0, go("AdvancedVirtualWorkspaces"));
        p.nav_row(tr!("Remote Desktop"), tr!("Turn on Remote Desktop and choose who can connect"), 0, go("SystemRemoteDesktop2"));
        p.section(tr!("Terminal"));
        let term = d.terminal.map_or(tr!("Custom"), |i| TERMINALS[i].0);
        p.native_row(tr!("Terminal"), tr!("Choose the default terminal app to host command-line apps"), 0, Ctl::Combo(term.into()), true, TERMINAL);
        p.native_row("PowerShell", tr!("Allow local PowerShell scripts to run without signing. Require signing for remote scripts"), 0, Ctl::Switch(d.scripts), true, SCRIPTS);
        if d.sudo {
            let on = d.regs.get(&SUDO_MODE).is_some_and(|&v| v != 0);
            let ctl = if self.busy(SUDO_ON) { Ctl::Text(tr!("Working...").into()) } else { Ctl::Switch(on) };
            p.native_row(tr!("Enable sudo"), tr!("Run elevated apps directly from an unelevated terminal"), 0, ctl, true, SUDO_ON);
            if on {
                self.reg_row(p, d, SUDO_MODE, 1, true, "");
            }
        }
        p.section(tr!("For developers"));
        self.reg_row(p, d, DEV_MODE, 0, true, "");
        p.nav_row("Disks & volumes", tr!("Manage volumes and Dev Drives"), 0, go("DisksAndVolumes2"));
        if let Some(x) = &self.portal {
            x.draw(p);
        }
    }
    fn draw_file_explorer(&self, p: &mut Pen, d: &Data) {
        // the file manager on this page is Rusty Explorer's: show what it does
        for id in [EXT, HIDDEN, SYSTEM_FILES, FULL_PATH, EMPTY_DRIVES] {
            p.native_row(reg(id).map_or("", |r| r.name), "", 0, Ctl::Switch(folder_option(id).unwrap_or(false)), true, id);
        }
        p.nav_row(tr!("Folder Options"), tr!("Everything else about opening, showing and searching files and folders"), 0, Hot::Act(Action::Page(crate::cpanel::own::page(crate::cpanel::own::FOLDER_OPTIONS))));
        let ctl = if self.busy(RUN_AS_USER) { Ctl::Text(tr!("Working...").into()) } else { Ctl::Switch(d.run_as) };
        p.native_row(tr!("Show option to run as different user in Start"), tr!("In Windows' own Start menu"), 0, ctl, true, RUN_AS_USER);
    }
    fn draw_workspaces(&self, p: &mut Pen, d: &Data) {
        if *self.changed.lock().unwrap_or_else(|e| e.into_inner()) {
            p.native_row(tr!("Restart required"), tr!("Your changes take effect after this PC restarts"), 0, Ctl::Button(RESTARTING.into()), true, RESTART);
            p.gap(6);
        }
        let Some(have) = &d.features else {
            return p.para(tr!("Windows didn't give the list of its optional features."), p.t.dim);
        };
        let working = (0..FEATURES.len()).any(|i| self.busy(FEATURE + i as u32));
        for (i, f) in FEATURES.iter().enumerate() {
            // this edition may not have it
            let Some(&on) = have.get(f.0) else { continue };
            let id = FEATURE + i as u32;
            let ctl = if self.busy(id) { Ctl::Text(if on { tr!("Turning off...") } else { tr!("Turning on...") }.into()) } else { Ctl::Switch(on) };
            p.native_row(f.1, f.2, 0, ctl, !working, id);
        }
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Optional features"), tr!("Extra functionality for your device"), 0, go("OptionalFeatures2"));
    }
    fn draw_clipboard(&self, p: &mut Pen, d: &Data) {
        const POLICY: &str = "Turned off by your organization";
        self.reg_row(p, d, HISTORY, 0, !d.no_history, if d.no_history { POLICY } else { "" });
        let on = reg(CLOUD).is_some_and(|r| r.is_on(d.regs.get(&CLOUD).copied()));
        let desc = match (d.no_sync, d.account) {
            (true, _) => POLICY,
            (_, false) => tr!("Paste text on your other devices. You need to sign in with a Microsoft account or a work or school account"),
            _ => "",
        };
        self.reg_row(p, d, CLOUD, 0, !d.no_sync, desc);
        if on && !d.no_sync {
            self.reg_row(p, d, UPLOAD, 1, true, "");
        }
        if !d.account && !d.no_sync {
            p.nav_row(tr!("Your account"), tr!("Sign in to sync your clipboard"), 1, go("AccountsPicture2"));
        }
        let ctl = Ctl::Button(if self.busy(CLEAR) { tr!("Clearing...") } else { tr!("Clear") }.into());
        p.native_row(tr!("Clear clipboard data"), tr!("Clear everything in the clipboard history except pinned items"), 0, ctl, !self.busy(CLEAR), CLEAR);
        if d.suggested {
            self.reg_row(p, d, SUGGESTED, 0, true, "");
        }
    }
    fn draw_nearby(&self, p: &mut Pen, d: &Data) {
        self.reg_row(p, d, NEAR, 0, true, "");
        p.native_row(tr!("Save files I receive to"), &d.folder, 1, Ctl::Button(tr!("Change").into()), true, NEAR_FOLDER);
        p.nav_row(tr!("This PC's name"), &tf!("Others see it as {0}", d.pc), 1, go("PCSystemAboutPageControlPanelSystem2"));
        self.reg_row(p, d, TRAY, 0, true, if d.rusty { ONLY_EXPLORER } else { "" });
        p.section(tr!("Related settings"));
        p.nav_row("Bluetooth", tr!("Nearby sharing needs Bluetooth turned on"), 0, go("PCSystemBluetooth"));
    }
    fn draw_gaming(&self, p: &mut Pen, d: &Data) {
        match self.key.as_str() {
            "GamingPosture" => {
                p.para(tr!("Start a gaming home app in full screen instead of the desktop. It needs Windows 11 24H2 or later, and Windows offers it only on some devices and in some markets."), p.t.dim);
                if d.rusty {
                    p.para(tr!("It belongs to explorer.exe: it doesn't start while Rusty Explorer is the shell."), p.t.dim);
                }
                let name = match &d.xbox {
                    _ if d.home.is_empty() => tr!("None"),
                    Some(x) if x.eq_ignore_ascii_case(&d.home) => "Xbox",
                    _ => tr!("Another app"),
                };
                p.native_row(tr!("Choose home app"), if d.xbox.is_none() { tr!("The Xbox app isn't installed") } else { "" }, 0, Ctl::Combo(name.into()), d.xbox.is_some() || !d.home.is_empty(), HOME_APP);
                self.reg_row(p, d, GAME_START, 0, !d.home.is_empty(), "");
                p.section(tr!("Related settings"));
                p.nav_row(tr!("Game Bar"), tr!("Controller and keyboard shortcuts"), 0, go("GameBar2"));
                p.nav_row(tr!("Startup apps"), tr!("Apps that start when you sign in"), 0, go("AppsStartup2"));
            }
            "GameMode2" => {
                self.reg_row(p, d, GAME_MODE, 0, true, "");
                p.section(tr!("Related settings"));
                p.nav_row(tr!("Graphics"), tr!("Choose the graphics performance of each app"), 0, go("GpuPreference2"));
            }
            "GameBar2" => {
                if !d.game_bar {
                    p.para(tr!("Xbox Game Bar isn't installed. These settings apply once it is."), p.t.dim);
                }
                self.reg_row(p, d, NEXUS, 0, true, "");
                self.reg_row(p, d, CHORD, 0, true, "");
                p.section(tr!("Keyboard shortcuts"));
                for (k, v) in [(tr!("Open Game Bar"), "Windows + G"), (tr!("Record that"), "Windows + Alt + G"), (tr!("Start or stop recording"), "Windows + Alt + R"), (tr!("Take a screenshot"), tr!("Windows + Alt + Print Screen")), (tr!("Microphone on or off"), "Windows + Alt + M")] {
                    p.kv(k, v);
                }
                p.section(tr!("Related settings"));
                p.nav_row(tr!("Captures"), tr!("Recording preferences"), 0, go("GameDVR2"));
                p.nav_row(tr!("Graphics"), tr!("Choose the graphics performance of each app"), 0, go("GpuPreference2"));
            }
            _ => self.draw_captures(p, d),
        }
    }
    fn draw_captures(&self, p: &mut Pen, d: &Data) {
        let on = |id: u32| reg(id).is_some_and(|r| r.is_on(d.regs.get(&id).copied()));
        if !d.game_bar {
            p.para(tr!("Xbox Game Bar isn't installed. Its recording settings apply once it is."), p.t.dim);
        }
        match &d.captures {
            Some(f) => p.nav_row(tr!("Captures location"), f, 0, Hot::Act(Action::Folder(f.clone()))),
            None => p.native_row(tr!("Captures location"), "", 0, Ctl::Text(tr!("Made with the first recording").into()), true, 0),
        }
        self.reg_row(p, d, BACKGROUND, 0, true, "");
        for id in [LAST, BATTERY, WIRELESS] {
            self.reg_row(p, d, id, 1, on(BACKGROUND), "");
        }
        self.reg_row(p, d, MAX_LEN, 0, true, "");
        self.reg_row(p, d, AUDIO, 0, true, "");
        self.reg_row(p, d, QUALITY, 1, on(AUDIO), "");
        self.reg_row(p, d, MIC, 1, on(AUDIO), "");
        self.reg_row(p, d, MIC_GAIN, 1, on(AUDIO), "");
        self.reg_row(p, d, SYS_GAIN, 1, on(AUDIO), "");
        for id in [FPS, VIDEO, CURSOR] {
            self.reg_row(p, d, id, 0, true, "");
        }
        p.section("Rusty Explorer's screen recorder");
        let (audio, mic, rate) = {
            let c = config::get();
            (c.rec_sys_audio, c.rec_mic, c.rec_bitrate_mbps)
        };
        p.native_row(tr!("Record desktop audio by default"), "", 0, Ctl::Switch(audio), true, RE_AUDIO);
        p.native_row(tr!("Record microphone by default"), "", 0, Ctl::Switch(mic), true, RE_MIC);
        p.native_row(tr!("Video bitrate"), tr!("Higher looks sharper and makes bigger files"), 0, Ctl::Combo(bitrate(rate)), true, RE_BITRATE);
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Graphics"), tr!("Choose the graphics performance of each app"), 0, go("GpuPreference2"));
    }

    // -------------------------------------------------------------- input
    fn act_app(&mut self, n: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(id) = self.shown.borrow().get((n / 10) as usize).cloned() else { return };
        let Some(a) = self.data.get().as_ref().and_then(|d| d.apps.iter().find(|a| a.id == id).cloned()) else { return };
        let key = format!("{NOTIF}\\{id}");
        let ctl = APP + n;
        let flip = |s: &Self, value: &'static str, on: bool| s.change(ctl, hwnd, move || done(set_dword(HKEY_CURRENT_USER, &key, value, on as u32)));
        match n % 10 {
            APP_ON => flip(self, "Enabled", !a.on),
            APP_BANNER => flip(self, "ShowBanner", !a.banner),
            APP_CENTER => flip(self, "ShowInActionCenter", !a.center),
            APP_PRIVATE => flip(self, "AllowContentAboveLock", a.private),
            // an empty sound file is silence; without the value the app's own sound plays
            APP_SOUND => self.change(ctl, hwnd, move || {
                let key = format!("{NOTIF}\\{id}");
                done(if a.sound { reg_set_string(HKEY_CURRENT_USER, &key, "SoundFile", "") } else { reg_delete_value(HKEY_CURRENT_USER, &key, "SoundFile") })
            }),
            APP_OPEN => {
                if !self.open.remove(&id) {
                    self.open.insert(id);
                }
            }
            APP_RANK => {
                let names: Vec<String> = RANKS.iter().map(|r| r.0.to_string()).collect();
                if let Some(i) = choose(hwnd, x, y, &names, RANKS.iter().position(|r| r.1 == a.rank)) {
                    self.change(ctl, hwnd, move || done(set_dword(HKEY_CURRENT_USER, &format!("{NOTIF}\\{id}"), "Rank", RANKS[i].1)));
                }
            }
            APP_DND => {
                let Some(q) = &self.quiet else { return };
                let on = !q.get().as_ref().and_then(|q| q.1.as_ref()).is_some_and(|l| l.iter().any(|x| x.eq_ignore_ascii_case(&id)));
                q.again(hwnd, move || {
                    quiet::allow_app(&id, on);
                    read_quiet()
                });
            }
            _ => {}
        }
    }
    /// A row of REGS was used.
    fn act_reg(&mut self, r: &'static Reg, hwnd: HWND, x: i32, y: i32) {
        let now = self.data.get().as_ref().and_then(|d| d.regs.get(&r.id).copied());
        let v = match r.kind {
            // the file manager's own setting is the one on screen
            Kind::Switch(on, off, _) if folder_option(r.id).is_some() => {
                if folder_option(r.id) == Some(true) { off } else { on }
            }
            Kind::Switch(on, off, _) if r.id == SNAP_SUGGEST => {
                let rusty = self.data.get().as_ref().is_some_and(|d| d.rusty);
                let was = if rusty { config::get().snap_assist } else { r.is_on(now) };
                if was { off } else { on }
            }
            Kind::Switch(on, off, _) => if r.is_on(now) { off } else { on },
            Kind::Pick(opts, def) => {
                let names: Vec<String> = opts.iter().map(|o| o.0.to_string()).collect();
                let Some(i) = choose(hwnd, x, y, &names, now.or(def).and_then(|v| opts.iter().position(|o| o.1 == v))) else { return };
                opts[i].1
            }
            Kind::Gain => return,
        };
        let on = r.is_on(Some(v));
        if r.id == SYSTEM_FILES && on && !crate::dialogs::confirm(hwnd, tr!("Protected operating system files"), tr!("These files are needed to start and run Windows. Deleting or changing them can make this PC inoperable.\n\nShow them?")) {
            return;
        }
        if r.id == DEV_MODE && on && !crate::dialogs::confirm(hwnd, tr!("Use developer features"), tr!("Turning on Developer Mode, including installing and running apps from outside the Microsoft Store, could expose your device and personal data to security risk or harm your device.\n\nTurn on Developer Mode?")) {
            return;
        }
        self.change(r.id, hwnd, move || {
            if r.admin() {
                return admin(&["reg", &r.id.to_string(), &v.to_string()]);
            }
            done(r.write(v))?;
            match r.id {
                EXT => config::update(|c| c.show_ext = on),
                HIDDEN => config::update(|c| c.show_hidden = on),
                SYSTEM_FILES => config::update(|c| c.show_system = on),
                FULL_PATH => config::update(|c| c.title_full_path = on),
                EMPTY_DRIVES => config::update(|c| c.hide_empty_drives = !on),
                SNAP_SUGGEST => config::update(|c| c.snap_assist = on),
                TIPS => {
                    set_dword(HKEY_CURRENT_USER, CONTENT, "SoftLandingEnabled", v);
                }
                NEAR if v != 0 => {
                    // what may connect follows who may share
                    set_dword(HKEY_CURRENT_USER, CDP, "CdpSessionUserAuthzPolicy", v);
                    set_dword(HKEY_CURRENT_USER, &format!("{CDP}\\SettingsPage"), "NearShareChannelUserAuthzPolicy", v);
                }
                LAST => {
                    set_dword(HKEY_CURRENT_USER, DVR, "HistoricalBufferLengthUnit", 1 /*seconds*/);
                }
                BACKGROUND if on => {
                    // nothing is recorded with captures turned off
                    set_dword(HKEY_CURRENT_USER, DVR, "AppCaptureEnabled", 1);
                    set_dword(HKEY_CURRENT_USER, r"System\GameConfigStore", "GameDVR_Enabled", 1);
                }
                _ => {}
            }
            if r.key.starts_with(ADV) {
                announce("TraySettings");
            }
            Ok(())
        });
    }
    fn focus_pref(&self, id: u32, hwnd: HWND, f: impl FnOnce(&mut Focus) + Send + 'static) {
        self.change(id, hwnd, move || {
            let mut x = Focus::load();
            f(&mut x);
            done(x.save())
        });
    }
}
/// A time of the day, from its minutes.
fn clock(m: u16) -> String {
    fmt_clock_st(&SYSTEMTIME { wYear: 2000, wMonth: 1, wDay: 1, wHour: m / 60, wMinute: m % 60, ..Default::default() }, false)
}
fn bitrate(v: u32) -> String {
    if v == 0 { tr!("Automatic").into() } else { tf!("{0} Mbps", v) }
}

impl Native for Behavior {
    fn draw(&self, p: &mut Pen) {
        let g = self.data.get();
        let Some(d) = g.as_ref() else {
            return p.para(tr!("Loading..."), p.t.dim);
        };
        if !d.error.is_empty() {
            p.para(&d.error, p.t.danger);
        }
        match self.key.as_str() {
            "AppsNotifications" => self.draw_notifications(p, d),
            "Focus" => {
                if let Some(f) = &d.focus {
                    self.draw_focus(p, f, d);
                }
            }
            "MultiTasking" => self.draw_multitasking(p, d),
            "AdvancedSystemSettings" => self.draw_advanced(p, d),
            "AdvancedFileExplorer" => self.draw_file_explorer(p, d),
            "AdvancedVirtualWorkspaces" => self.draw_workspaces(p, d),
            "Clipboard" => self.draw_clipboard(p, d),
            "SharedExperiences2" => self.draw_nearby(p, d),
            _ => self.draw_gaming(p, d),
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if let (super::developer::FIRST..super::developer::END, Some(p)) = (id, &self.portal) {
            return p.act(id, hwnd);
        }
        if id >= APP {
            return self.act_app(id - APP, hwnd, x, y);
        }
        if let Some(r) = reg(id) {
            return self.act_reg(r, hwnd, x, y);
        }
        match id {
            DND => {
                let on = {
                    let g = self.data.get();
                    let Some(now) = g.as_ref().and_then(|d| self.dnd(d)) else { return };
                    !now
                };
                let Some(q) = &self.quiet else { return };
                q.again(hwnd, move || {
                    set_dnd(on);
                    read_quiet()
                });
            }
            RULE_HOURS..=RULE_FULL => {
                let Some(q) = &self.quiet else { return };
                let Some(mut r) = q.get().as_ref().map(|q| q.2) else { return };
                match id {
                    RULE_HOURS => r.hours = !r.hours,
                    RULE_FROM | RULE_TO => {
                        let now = if id == RULE_FROM { r.from } else { r.to };
                        let names: Vec<String> = (0..48).map(|i| clock(i * 30)).collect();
                        let Some(i) = choose(hwnd, x, y, &names, (now % 30 == 0).then_some(now as usize / 30)) else { return };
                        *(if id == RULE_FROM { &mut r.from } else { &mut r.to }) = i as u16 * 30;
                    }
                    RULE_REPEAT => {
                        let Some(i) = choose(hwnd, x, y, &REPEATS.map(String::from), Some(r.repeat as usize)) else { return };
                        r.repeat = i as u8;
                    }
                    RULE_DUPLICATE => r.duplicate = !r.duplicate,
                    RULE_GAME => r.game = !r.game,
                    _ => r.full_screen = !r.full_screen,
                }
                q.again(hwnd, move || {
                    r.save();
                    read_quiet()
                });
            }
            SORT => {
                if let Some(i) = choose(hwnd, x, y, &[tr!("Most recent").into(), tr!("Name").into()], Some(self.by_name as usize)) {
                    self.by_name = i == 1;
                }
            }
            MORE_APPS => self.all_apps = !self.all_apps,
            FOCUS_GO => {
                let active = self.data.get().as_ref().and_then(|d| d.focus.as_ref()).is_some_and(|f| f.active());
                self.change(id, hwnd, move || {
                    if active {
                        focus_end(false);
                        Ok(())
                    } else {
                        focus_start()
                    }
                });
            }
            FOCUS_TIME => {
                let now = self.data.get().as_ref().and_then(|d| d.focus.as_ref()).map(|f| f.minutes);
                let names: Vec<String> = MINUTES.iter().map(|&m| minutes(m)).collect();
                if let Some(i) = choose(hwnd, x, y, &names, MINUTES.iter().position(|&m| Some(m) == now)) {
                    self.focus_pref(id, hwnd, move |f| f.minutes = MINUTES[i]);
                }
            }
            FOCUS_DND => self.focus_pref(id, hwnd, |f| f.dnd = !f.dnd),
            FOCUS_BADGES => self.focus_pref(id, hwnd, |f| f.badges = !f.badges),
            FOCUS_FLASHES => self.focus_pref(id, hwnd, |f| f.flashes = !f.flashes),
            SNAP => {
                let (rusty, arranging) = self.data.get().as_ref().map_or((false, true), |d| (d.rusty, d.arranging));
                let on = if rusty { !config::get().snap_enabled } else { !arranging };
                self.change(id, hwnd, move || {
                    config::update(|c| c.snap_enabled = on);
                    done(set_win_arranging(on))
                });
            }
            TERMINAL => {
                let (list, now) = self.data.get().as_ref().map_or((vec![], None), |d| (d.terminals.clone(), d.terminal));
                let names: Vec<String> = list.iter().map(|&i| TERMINALS[i].0.to_string()).collect();
                let Some(i) = choose(hwnd, x, y, &names, list.iter().position(|&i| Some(i) == now)) else { return };
                let t = TERMINALS[list[i]];
                self.change(id, hwnd, move || done(reg_set_string(HKEY_CURRENT_USER, CONSOLE, "DelegationConsole", t.1) && reg_set_string(HKEY_CURRENT_USER, CONSOLE, "DelegationTerminal", t.2)));
            }
            SCRIPTS => {
                let on = !self.data.get().as_ref().is_some_and(|d| d.scripts);
                self.change(id, hwnd, move || done(reg_set_string(HKEY_CURRENT_USER, PS_POLICY, "ExecutionPolicy", if on { "RemoteSigned" } else { "Restricted" })));
            }
            SUDO_ON => {
                let on = !self.data.get().as_ref().and_then(|d| d.regs.get(&SUDO_MODE).copied()).is_some_and(|v| v != 0);
                self.change(id, hwnd, move || admin(&["reg", &SUDO_MODE.to_string(), if on { "1" } else { "0" }]));
            }
            RUN_AS_USER => {
                let on = !self.data.get().as_ref().is_some_and(|d| d.run_as);
                self.change(id, hwnd, move || admin(&["run-as", &crate::vfs::user_sid(), if on { "1" } else { "0" }]));
            }
            RESTART => {
                if crate::dialogs::confirm(hwnd, tr!("Restart"), tr!("Save your work first: all apps will be closed.\n\nRestart this PC now?")) {
                    let _ = std::process::Command::new(system32("shutdown.exe")).args(["/r", "/t", "0"]).spawn();
                }
            }
            CLEAR => {
                if crate::dialogs::confirm(hwnd, tr!("Clear clipboard data"), tr!("Delete everything in the clipboard history except pinned items?")) {
                    self.change(id, hwnd, clear_clipboard);
                }
            }
            NEAR_FOLDER => {
                let now = self.data.get().as_ref().map(|d| d.folder.clone()).unwrap_or_default();
                let field = crate::dialogs::Field::path(tr!("Folder"), &now);
                let Some(v) = crate::dialogs::form(hwnd, tr!("Nearby sharing"), tr!("Files you receive are saved in this folder."), vec![field], tr!("Save")) else { return };
                let path = expand_env(v.first().map(|v| v.text()).unwrap_or_default().trim().trim_matches('"'));
                if path.is_empty() || path == now {
                    return;
                }
                self.change(id, hwnd, move || {
                    if !is_dir(&path) {
                        return Err(tf!("The folder {0} doesn't exist.", path));
                    }
                    done(reg_set_string(HKEY_CURRENT_USER, CDP, "NearShareFileSaveLocation", &path))
                });
            }
            HOME_APP => {
                let (xbox, home) = self.data.get().as_ref().map_or((None, String::new()), |d| (d.xbox.clone(), d.home.clone()));
                let mut names = vec![tr!("None").to_string()];
                if xbox.is_some() {
                    names.push("Xbox".into());
                }
                let now = if home.is_empty() { Some(0) } else { xbox.as_ref().filter(|x| x.eq_ignore_ascii_case(&home)).map(|_| 1) };
                let Some(i) = choose(hwnd, x, y, &names, now) else { return };
                self.change(id, hwnd, move || match xbox.filter(|_| i == 1) {
                    Some(app) => done(reg_set_string(HKEY_CURRENT_USER, GAMECFG, "GamingHomeApp", &app)),
                    None => {
                        reg_delete_value(HKEY_CURRENT_USER, GAMECFG, "GamingHomeApp");
                        done(set_dword(HKEY_CURRENT_USER, GAMECFG, "StartupToGamingHome", 0))
                    }
                });
            }
            RE_AUDIO => self.change(id, hwnd, || {
                config::update(|c| c.rec_sys_audio = !c.rec_sys_audio);
                Ok(())
            }),
            RE_MIC => self.change(id, hwnd, || {
                config::update(|c| c.rec_mic = !c.rec_mic);
                Ok(())
            }),
            RE_BITRATE => {
                let now = config::get().rec_bitrate_mbps;
                let names: Vec<String> = BITRATES.iter().map(|&b| bitrate(b)).collect();
                if let Some(i) = choose(hwnd, x, y, &names, BITRATES.iter().position(|&b| b == now)) {
                    self.change(id, hwnd, move || {
                        config::update(|c| c.rec_bitrate_mbps = BITRATES[i]);
                        Ok(())
                    });
                }
            }
            _ => {
                let Some(f) = id.checked_sub(FEATURE).and_then(|i| FEATURES.get(i as usize)) else { return };
                let on = !self.data.get().as_ref().and_then(|d| d.features.as_ref()?.get(f.0).copied()).unwrap_or(false);
                let text = tf!("Turn off {0}? What depends on it stops working until you turn it on again.", f.1);
                if !on && !crate::dialogs::confirm(hwnd, f.1, &text) {
                    return;
                }
                let changed = self.changed.clone();
                self.change(id, hwnd, move || {
                    if !run_elevated("behavior", &["feature", f.0, if on { "1" } else { "0" }]) {
                        return Err(if on { tf!("Windows couldn't turn on {0}.", f.1) } else { tf!("Windows couldn't turn off {0}.", f.1) });
                    }
                    *changed.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    Ok(())
                });
            }
        }
    }
    fn slide(&mut self, id: u32, v: f64, hwnd: HWND) {
        if let Some(r) = reg(id).filter(|r| matches!(r.kind, Kind::Gain)) {
            self.change(id, hwnd, move || done(r.write((v * 100.0).round() as u32)));
        }
    }
    /// With explorer.exe as the shell, the rows of the do not disturb rules come from Windows'
    /// setting DLLs, under ours.
    fn hides(&self, id: &str) -> bool {
        !(id.starts_with("SystemSettings_QuietMoments_On_") && id != "SystemSettings_QuietMoments_On_ContextAwareNotifications_Enabled")
    }
    fn replaces(&self) -> bool {
        self.key != "AppsNotifications" || self.rules
    }
}
