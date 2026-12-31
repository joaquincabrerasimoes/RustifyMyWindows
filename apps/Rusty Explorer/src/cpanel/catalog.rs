//! The Control Panel catalog: every item of the real Control Panel namespace
//! (including third-party items), its categories and tasks, and how each one
//! opens without Explorer.
//!
//! Items come from the shell folder "All Control Panel Items"
//! (`::{21EC2020-...}`), enumerated in process with IShellFolder. Category
//! membership comes from the category folders (`::{26EE0668-...}\N`). Each item
//! is then classified:
//! - registered command (`HKCR\CLSID\{x}\Shell\Open\Command`): run it. These are
//!   rundll32 Control_RunDLL applets, mmc snap-ins and exes; none need Explorer.
//! - Explorer-hosted views (a ShellFolder without a command): our native page
//!   when we have one, the Settings page Windows moved it to, or a task page
//!   that opens the view's tasks directly.
//! - classic .cpl applets without a CLSID: ShellExecute on their item ID list,
//!   which runs the applet through Control_RunDLL.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

pub const CP_CATEGORY: &str = "{26EE0668-A00A-44D7-9371-BEB064C98683}";
pub const CP_ALL: &str = "{21EC2020-3AEA-1069-A2DD-08002B30309D}";
pub const CLSID_PROGRAMS: &str = "{7B81BE6A-CE2B-4676-A29E-EB907A5126C5}";
pub const CLSID_SYSTEM: &str = "{BB06C0E4-D293-4F75-8A90-CB05B6477EEE}";
pub const CLSID_NETWORK: &str = "{8E908FC9-BECC-40F6-915B-F4CA0E70D03D}";
pub const CLSID_DEVICES: &str = "{A8A91A66-3A7D-4424-8D24-04E180695C7A}";
pub const CLSID_POWER: &str = "{025A5937-A6BE-4686-A844-36FE4BEC8B6D}";
/// Network Connections (ncpa.cpl): an Explorer-hosted folder.
pub const CLSID_CONNECTIONS: &str = "{7007ACC7-3202-11D1-AAD2-00805FC1270E}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Category(u8),
    All,
    Programs,
    System,
    Network,
    Devices,
    Power,
    /// A page of Windows' Settings (key in settings.txt), and a group of them.
    Set(String),
    SetCat(usize),
    /// Rusty Explorer's own settings (own.rs): the list of pages, and one of them.
    OwnHome,
    /// The categories of the Settings app.
    SetHome,
    Own(usize),
    /// Task page for an Explorer-hosted item (by canonical name).
    Item(String),
}

impl Page {
    /// As text, for a window that comes back; `from_key` reads it, maybe in a newer version.
    pub fn key(&self) -> String {
        match self {
            Page::Home => "home".into(),
            Page::Category(c) => format!("category:{c}"),
            Page::All => "all".into(),
            Page::Programs => "programs".into(),
            Page::System => "system".into(),
            Page::Network => "network".into(),
            Page::Devices => "devices".into(),
            Page::Power => "power".into(),
            Page::Set(k) => format!("set:{k}"),
            Page::SetCat(i) => format!("group:{i}"),
            Page::OwnHome => "own".into(),
            Page::SetHome => "settings".into(),
            Page::Own(i) => format!("own:{}", super::own::areas().get(*i).map_or("", |a| a.name)),
            Page::Item(app) => format!("item:{app}"),
        }
    }
    /// The Control Panel's home when there is no such page.
    pub fn from_key(key: &str) -> Page {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "category" => rest.parse::<u8>().ok().filter(|c| CATEGORIES.iter().any(|x| x.id == *c)).map_or(Page::Home, Page::Category),
            "all" => Page::All,
            "programs" => Page::Programs,
            "system" => Page::System,
            "network" => Page::Network,
            "devices" => Page::Devices,
            "power" => Page::Power,
            "set" if super::engine::page(rest).is_some() || super::native::title(rest).is_some() => Page::Set(rest.to_string()),
            "group" => rest.parse::<usize>().ok().filter(|i| *i < super::engine::catalogue().cats.len()).map_or(Page::SetHome, Page::SetCat),
            "set" | "settings" => Page::SetHome,
            // (its home when there is no page with this name)
            "own" => super::own::page(rest),
            "item" => Page::Item(rest.to_string()),
            _ => Page::Home,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Page(Page),
    /// A command line (program + arguments).
    Run(String),
    /// A URI or a registered verb target (ms-settings:, windowsdefender:).
    Uri(String),
    /// An `ms-settings:` page in Windows' own Settings app.
    WindowsSettings(String),
    /// Windows' own Control Panel, in explorer.exe.
    WindowsControlPanel,
    /// A folder opened in the Rusty Explorer file manager.
    Folder(String),
    /// A view only Explorer can host (parsing name). Asks before starting Explorer.
    Explorer(String),
    /// A namespace item opened through its ID list (classic .cpl applets).
    Shell(String),
}

pub struct CategoryDef {
    pub id: u8,
    pub name: &'static str,
    pub glyph: char,
    /// Links shown under the category on the home page: (label, spec).
    pub links: &'static [(&'static str, &'static str)],
}

/// Windows' own icon of each category (system image list index).
static CATEGORY_ICONS: std::sync::Mutex<Vec<(u8, i32)>> = std::sync::Mutex::new(Vec::new());

/// None until loaded, or when this Windows has no icon for it.
pub fn category_icon(id: u8) -> Option<i32> {
    CATEGORY_ICONS.lock().unwrap().iter().find(|x| x.0 == id).map(|x| x.1)
}
pub fn load_category_icons() {
    if !CATEGORY_ICONS.lock().unwrap().is_empty() {
        return;
    }
    let mut v = vec![];
    for c in CATEGORIES.iter() {
        unsafe {
            let mut pidl: *mut c_void = std::ptr::null_mut();
            if SHParseDisplayName(wz(&format!("::{CP_CATEGORY}\\{}", c.id)).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) == 0 && !pidl.is_null() {
                let i = crate::icons::pidl_icon(pidl);
                CoTaskMemFree(pidl);
                if i >= 0 {
                    v.push((c.id, i));
                }
            }
        }
    }
    // The same icon for all of them is the generic one: ours say more.
    if v.len() > 1 && v.iter().all(|x| x.1 == v[0].1) {
        v.clear();
    }
    *CATEGORY_ICONS.lock().unwrap() = v;
}

/// Categories in the order Windows shows them.
pub const CATEGORIES: [CategoryDef; 8] = [
    CategoryDef { id: 5, name: "System and Security", glyph: '\u{EA18}', links: &[("Review your computer's status", "uri:windowsdefender:"), ("Save backup copies of your files with File History", "uri:ms-settings:backup"), ("Backup and Restore (Windows 7)", "page:item:Microsoft.BackupAndRestore")] },
    CategoryDef { id: 3, name: "Network and Internet", glyph: '\u{E968}', links: &[("View network status and tasks", "page:network")] },
    CategoryDef { id: 2, name: "Hardware and Sound", glyph: '\u{E767}', links: &[("View devices and printers", "page:devices"), ("Add a device", "uri:ms-settings:bluetooth")] },
    CategoryDef { id: 8, name: "Programs", glyph: '\u{E71D}', links: &[("Uninstall a program", "page:programs")] },
    CategoryDef { id: 9, name: "User Accounts", glyph: '\u{E77B}', links: &[("Change account type", "run:netplwiz.exe")] },
    CategoryDef { id: 1, name: "Appearance and Personalization", glyph: '\u{E790}', links: &[("Personalization", "uri:ms-settings:personalization")] },
    CategoryDef { id: 6, name: "Clock and Region", glyph: '\u{E823}', links: &[("Change date, time, or number formats", "cpl:intl.cpl")] },
    CategoryDef { id: 7, name: "Ease of Access", glyph: '\u{E776}', links: &[("Let Windows suggest settings", "uri:ms-settings:easeofaccess"), ("Optimize visual display", "uri:ms-settings:easeofaccess-display")] },
];

pub fn category_name(id: u8) -> &'static str {
    CATEGORIES.iter().find(|c| c.id == norm_category(id)).map_or("Control Panel", |c| c.name)
}
/// Windows has duplicate category numbers: 4 is Hardware and Sound (2), 10 is
/// System and Security (5); 0 and 11 are All items.
pub fn norm_category(id: u8) -> u8 {
    match id {
        4 => 2,
        10 => 5,
        x => x,
    }
}

/// Tasks of the items, by canonical name: (app, label, spec).
/// Specs: "page:<name>", "page:item:<app>", "page:own:<name>", "uri:<uri>", "run:<command>",
/// "cpl:<applet args>" (rundll32 shell32.dll,Control_RunDLL), "folder:<path>",
/// "explorer:<parsing name>".
pub const TASKS: &[(&str, &str, &str)] = &[
    // System and Security
    ("Microsoft.ActionCenter", "Review your computer's status and resolve issues", "uri:windowsdefender:"),
    ("Microsoft.ActionCenter", "Change User Account Control settings", "run:UserAccountControlSettings.exe"),
    ("Microsoft.ActionCenter", "Troubleshoot common computer problems", "uri:ms-settings:troubleshoot"),
    ("Microsoft.ActionCenter", "View reliability history", "run:perfmon.exe /rel"),
    ("Microsoft.WindowsFirewall", "Check firewall status", "uri:windowsdefender://network"),
    ("Microsoft.WindowsFirewall", "Allow an app through Windows Firewall", "uri:windowsdefender://network"),
    ("Microsoft.WindowsFirewall", "Advanced settings", "run:mmc.exe wf.msc"),
    ("Microsoft.System", "View amount of RAM and processor speed", "page:system"),
    ("Microsoft.System", "Allow remote access", "run:SystemPropertiesRemote.exe"),
    ("Microsoft.System", "Launch Remote Assistance", "run:msra.exe"),
    ("Microsoft.System", "See the name of this computer", "page:system"),
    ("Microsoft.System", "Advanced system settings", "run:SystemPropertiesAdvanced.exe"),
    ("Microsoft.PowerOptions", "Choose a power plan", "page:power"),
    ("Microsoft.PowerOptions", "Change what the power buttons do", "uri:ms-settings:powersleep"),
    ("Microsoft.PowerOptions", "Change when the computer sleeps", "uri:ms-settings:powersleep"),
    ("Microsoft.FileHistory", "Save backup copies of your files with File History", "uri:ms-settings:backup"),
    ("Microsoft.FileHistory", "Restore your files with File History", "run:FileHistory.exe"),
    ("Microsoft.BackupAndRestore", "Create a system image", "run:sdclt.exe /BLBBACKUPWIZARD"),
    ("Microsoft.BackupAndRestore", "Create a system repair disc", "run:recdisc.exe"),
    ("Microsoft.BitLockerDriveEncryption", "Device encryption", "uri:ms-settings:deviceencryption"),
    ("Microsoft.StorageSpaces", "Storage settings", "uri:ms-settings:storagesense"),
    ("Microsoft.StorageSpaces", "Disk Management", "run:mmc.exe diskmgmt.msc"),
    ("Microsoft.WorkFolders", "Set up Work Folders", "run:WorkFolders.exe"),
    ("Microsoft.AdministrativeTools", "Free up disk space", "run:cleanmgr.exe"),
    ("Microsoft.AdministrativeTools", "Defragment and optimize your drives", "run:dfrgui.exe"),
    ("Microsoft.AdministrativeTools", "Create and format hard disk partitions", "run:mmc.exe diskmgmt.msc"),
    ("Microsoft.AdministrativeTools", "View event logs", "run:mmc.exe eventvwr.msc"),
    ("Microsoft.AdministrativeTools", "Schedule tasks", "run:mmc.exe taskschd.msc"),
    ("Microsoft.AdministrativeTools", "Services", "run:mmc.exe services.msc"),
    ("Microsoft.Recovery", "Create a recovery drive", "run:RecoveryDrive.exe"),
    ("Microsoft.Recovery", "Open System Restore", "run:rstrui.exe"),
    ("Microsoft.Recovery", "Configure System Restore", "run:SystemPropertiesProtection.exe"),
    ("Microsoft.Recovery", "Reset this PC or use advanced startup", "uri:ms-settings:recovery"),
    ("Microsoft.Troubleshooting", "Troubleshoot common computer problems", "uri:ms-settings:troubleshoot"),
    ("Microsoft.SyncCenter", "Manage offline files", "explorer:::{21EC2020-3AEA-1069-A2DD-08002B30309D}\\::{9C73F5E5-7AE7-4E32-A8E8-8D23B85255BF}"),
    ("Microsoft.RemoteAppAndDesktopConnections", "Remote Desktop Connection", "run:mstsc.exe"),
    // Network and Internet
    ("Microsoft.NetworkAndSharingCenter", "View network status and tasks", "page:network"),
    ("Microsoft.NetworkAndSharingCenter", "Change adapter settings", "uri:ms-settings:network-advancedsettings"),
    ("Microsoft.NetworkAndSharingCenter", "View network computers and devices", "folder:shell:network"),
    ("Microsoft.InternetOptions", "Change your homepage", "cpl:inetcpl.cpl"),
    ("Microsoft.InternetOptions", "Delete browsing history and cookies", "cpl:inetcpl.cpl"),
    // Hardware and Sound
    ("Microsoft.DevicesAndPrinters", "View devices and printers", "page:devices"),
    ("Microsoft.DevicesAndPrinters", "Add a device", "uri:ms-settings:bluetooth"),
    ("Microsoft.DevicesAndPrinters", "Printers & scanners", "uri:ms-settings:printers"),
    ("Microsoft.DevicesAndPrinters", "Mouse", "cpl:main.cpl"),
    ("Microsoft.DevicesAndPrinters", "Device Manager", "run:mmc.exe devmgmt.msc"),
    ("Microsoft.AutoPlay", "Change default settings for media or devices", "uri:ms-settings:autoplay"),
    ("Microsoft.Sound", "Adjust system volume", "run:sndvol.exe"),
    ("Microsoft.Sound", "Change system sounds", "cpl:mmsys.cpl,,2"),
    ("Microsoft.Sound", "Manage audio devices", "cpl:mmsys.cpl"),
    // Programs
    ("Microsoft.ProgramsAndFeatures", "Uninstall a program", "page:programs"),
    ("Microsoft.ProgramsAndFeatures", "Turn Windows features on or off", "run:optionalfeatures.exe"),
    ("Microsoft.ProgramsAndFeatures", "View installed updates", "uri:ms-settings:windowsupdate-history"),
    ("Microsoft.DefaultPrograms", "Change default settings for media or devices", "uri:ms-settings:autoplay"),
    ("Microsoft.DefaultPrograms", "Make a file type always open in a specific program", "uri:ms-settings:defaultapps"),
    ("Microsoft.DefaultPrograms", "Set your default programs", "uri:ms-settings:defaultapps"),
    // User Accounts
    ("Microsoft.UserAccounts", "Change account type", "run:netplwiz.exe"),
    ("Microsoft.UserAccounts", "Remove user accounts", "uri:ms-settings:otherusers"),
    ("Microsoft.UserAccounts", "Change your account settings", "uri:ms-settings:yourinfo"),
    ("Microsoft.UserAccounts", "Sign-in options", "uri:ms-settings:signinoptions"),
    ("Microsoft.CredentialManager", "Manage Windows Credentials", "run:rundll32.exe keymgr.dll,KRShowKeyMgr"),
    // Appearance and Personalization
    ("Microsoft.Personalization", "Change the theme", "uri:ms-settings:themes"),
    ("Microsoft.Personalization", "Change desktop background", "uri:ms-settings:personalization-background"),
    ("Microsoft.Taskbar", "Taskbar settings", "uri:ms-settings:taskbar"),
    ("Microsoft.FolderOptions", "Specify single- or double-click to open", "page:own:Folder Options"),
    ("Microsoft.FolderOptions", "Show hidden files and folders", "page:own:Folder Options"),
    ("Microsoft.Fonts", "Preview, delete, or show and hide fonts", "folder:%WINDIR%\\Fonts"),
    ("Microsoft.Fonts", "Change font settings", "uri:ms-settings:fonts"),
    // Clock and Region
    ("Microsoft.DateAndTime", "Set the time and date", "cpl:timedate.cpl"),
    ("Microsoft.DateAndTime", "Change the time zone", "uri:ms-settings:dateandtime"),
    ("Microsoft.DateAndTime", "Add clocks for different time zones", "cpl:timedate.cpl,,1"),
    ("Microsoft.RegionAndLanguage", "Change date, time, or number formats", "cpl:intl.cpl"),
    // Ease of Access
    ("Microsoft.EaseOfAccessCenter", "Accessibility settings", "uri:ms-settings:easeofaccess"),
    ("Microsoft.EaseOfAccessCenter", "Start Magnifier", "run:magnify.exe"),
    ("Microsoft.EaseOfAccessCenter", "Start On-Screen Keyboard", "run:osk.exe"),
    ("Microsoft.EaseOfAccessCenter", "Start Narrator", "run:narrator.exe"),
    ("Microsoft.EaseOfAccessCenter", "Contrast themes", "uri:ms-settings:easeofaccess-highcontrast"),
    ("Microsoft.SpeechRecognition", "Speech settings", "uri:ms-settings:speech"),
];

/// Explorer-hosted items with a direct replacement (app, spec). Items that are
/// Explorer-hosted, not listed here and have tasks get a task page.
const OVERRIDES: &[(&str, &str)] = &[
    ("Microsoft.PowerOptions", "page:power"),
    ("Microsoft.ProgramsAndFeatures", "page:programs"),
    ("Microsoft.System", "page:system"),
    ("Microsoft.NetworkAndSharingCenter", "page:network"),
    ("Microsoft.DevicesAndPrinters", "page:devices"),
    ("Microsoft.CredentialManager", "run:rundll32.exe keymgr.dll,KRShowKeyMgr"),
    ("Microsoft.DefaultPrograms", "uri:ms-settings:defaultapps"),
    ("Microsoft.AutoPlay", "uri:ms-settings:autoplay"),
    ("Microsoft.Troubleshooting", "uri:ms-settings:troubleshoot"),
    ("Microsoft.WindowsFirewall", "uri:windowsdefender://network"),
    ("Microsoft.UserAccounts", "uri:ms-settings:accounts"),
    ("Microsoft.EaseOfAccessCenter", "uri:ms-settings:easeofaccess"),
    ("Microsoft.Personalization", "uri:ms-settings:personalization"),
    ("Microsoft.AdministrativeTools", "folder:%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs\\Administrative Tools"),
    ("Microsoft.Fonts", "folder:%WINDIR%\\Fonts"),
    ("Microsoft.FolderOptions", "page:own:Folder Options"),
];

/// Items Windows shows in categories that the All items folder does not list:
/// (app, name, category, spec).
const VIRTUAL: &[(&str, &str, u8, &str)] = &[("Microsoft.Personalization", "Personalization", 1, "uri:ms-settings:personalization"), ("Microsoft.SpeechRecognition", "Speech Recognition", 7, "uri:ms-settings:speech")];

pub fn parse_spec(spec: &str) -> Action {
    let (kind, rest) = spec.split_once(':').unwrap_or(("run", spec));
    match kind {
        "page" => Action::Page(match rest {
            "home" => Page::Home,
            "all" => Page::All,
            "programs" => Page::Programs,
            "system" => Page::System,
            "network" => Page::Network,
            "devices" => Page::Devices,
            "power" => Page::Power,
            r => match r.strip_prefix("item:") {
                Some(app) => Page::Item(app.to_string()),
                None => match r.strip_prefix("own:") {
                    Some(name) => super::own::page(name),
                    None => Page::Category(r.strip_prefix("category:").and_then(|n| n.parse().ok()).unwrap_or(0)),
                },
            },
        }),
        "uri" => Action::Uri(rest.to_string()),
        "cpl" => Action::Run(format!("rundll32.exe shell32.dll,Control_RunDLL {rest}")),
        "folder" => Action::Folder(rest.to_string()),
        "explorer" => Action::Explorer(rest.to_string()),
        _ => Action::Run(rest.to_string()),
    }
}

#[derive(Clone, Debug)]
pub struct CpItem {
    pub name: String,
    pub tip: String,
    /// System image list index (-1: none).
    pub icon: i32,
    /// Canonical name (System.ApplicationName), e.g. Microsoft.Sound.
    pub app: String,
    /// Full parsing name in the namespace.
    pub parsing: String,
    /// "{CLSID}" upper case, or empty for non CLSID items.
    pub clsid: String,
    pub cats: Vec<u8>,
    pub action: Action,
    /// Opened with Explorer's own view in Windows (we replace it or ask).
    pub hosted: bool,
}

pub fn tasks_of(app: &str) -> Vec<(&'static str, Action)> {
    TASKS.iter().filter(|t| !app.is_empty() && t.0.eq_ignore_ascii_case(app)).map(|t| (t.1, parse_spec(t.2))).collect()
}

/// Decide how an item opens. `cmd` is its registered open command, `shell_folder`
/// whether Windows hosts it as an Explorer view.
pub fn classify(app: &str, clsid: &str, parsing: &str, cmd: &str, shell_folder: bool) -> Action {
    if let Some(o) = OVERRIDES.iter().find(|o| o.0.eq_ignore_ascii_case(app)) {
        return parse_spec(o.1);
    }
    if !cmd.trim().is_empty() {
        return Action::Run(cmd.trim().to_string());
    }
    if clsid.is_empty() {
        return Action::Shell(parsing.to_string());
    }
    if !tasks_of(app).is_empty() {
        return Action::Page(Page::Item(app.to_string()));
    }
    if shell_folder {
        Action::Explorer(parsing.to_string())
    } else {
        Action::Shell(parsing.to_string())
    }
}

// ------------------------------------------------------------------ namespace enumeration
#[link(name = "shlwapi")]
extern "system" {
    fn SHLoadIndirectString(src: *const u16, out: *mut u16, n: u32, reserved: *mut *mut c_void) -> HRESULT;
}

pub fn indirect_string(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let mut buf = [0u16; 1024];
    let r = unsafe { SHLoadIndirectString(wz(s).as_ptr(), buf.as_mut_ptr(), 1024, std::ptr::null_mut()) };
    if r == 0 {
        from_wz(&buf)
    } else {
        String::new()
    }
}

unsafe fn display_name(sf: &Com, child: *const c_void, flags: u32) -> String {
    let mut sr: STRRET = zeroed();
    type GetName = unsafe extern "system" fn(*mut c_void, *const c_void, u32, *mut STRRET) -> HRESULT;
    if sf.f::<GetName>(11)(sf.0, child, flags, &mut sr) != 0 {
        return String::new();
    }
    let mut out: *mut u16 = std::ptr::null_mut();
    if StrRetToStrW(&mut sr, child, &mut out) != 0 {
        return String::new();
    }
    take_cotask_str(out)
}

/// (display name, parsing name, icon) of the items of a namespace folder.
pub fn list_folder(path: &str, icons_too: bool) -> Vec<(String, String, i32)> {
    let mut v = Vec::new();
    unsafe {
        let mut pidl: *mut c_void = std::ptr::null_mut();
        if SHParseDisplayName(wz(path).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) != 0 || pidl.is_null() {
            return v;
        }
        let mut psf: *mut c_void = std::ptr::null_mut();
        if SHBindToObject(std::ptr::null_mut(), pidl, std::ptr::null_mut(), &crate::fileops::IID_ISHELLFOLDER, &mut psf) != 0 || psf.is_null() {
            CoTaskMemFree(pidl);
            return v;
        }
        let sf = Com(psf);
        type EnumObjects = unsafe extern "system" fn(*mut c_void, HWND, u32, *mut *mut c_void) -> HRESULT;
        let mut pe: *mut c_void = std::ptr::null_mut();
        if sf.f::<EnumObjects>(4)(sf.0, 0, 0x20 | 0x40, &mut pe) == 0 && !pe.is_null() {
            let en = Com(pe);
            type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
            loop {
                let mut child: *mut c_void = std::ptr::null_mut();
                let mut got = 0u32;
                if en.f::<Next>(3)(en.0, 1, &mut child, &mut got) != 0 || got == 0 || child.is_null() {
                    break;
                }
                let name = display_name(&sf, child, 0);
                let parsing = display_name(&sf, child, 0x8000);
                let mut icon = -1;
                if icons_too {
                    let abs = ILCombine(pidl, child);
                    if !abs.is_null() {
                        icon = crate::icons::pidl_icon(abs);
                        ILFree(abs);
                    }
                }
                CoTaskMemFree(child);
                v.push((name, parsing, icon));
            }
        }
        CoTaskMemFree(pidl);
    }
    v
}

/// The "{CLSID}" of the last segment of a parsing name, upper case.
pub fn last_clsid(parsing: &str) -> String {
    let last = parsing.rsplit('\\').next().unwrap_or("");
    match last.strip_prefix("::") {
        Some(c) if c.starts_with('{') && c.ends_with('}') => c.to_ascii_uppercase(),
        _ => String::new(),
    }
}

/// Every Control Panel item with categories and launch actions. Runs on a worker
/// thread (COM initialised). Takes a few hundred milliseconds.
pub fn enumerate() -> Vec<CpItem> {
    let mut items: Vec<CpItem> = Vec::new();
    for (name, parsing, icon) in list_folder(&format!("::{CP_ALL}"), true) {
        if name.trim().is_empty() {
            continue;
        }
        let clsid = last_clsid(&parsing);
        let (mut app, mut cmd, mut tip, mut sf) = (String::new(), String::new(), String::new(), false);
        if !clsid.is_empty() {
            let key = format!("CLSID\\{clsid}");
            app = reg_get_string(HKEY_CLASSES_ROOT, &key, "System.ApplicationName").unwrap_or_default();
            cmd = reg_get_string(HKEY_CLASSES_ROOT, &format!("{key}\\Shell\\Open\\Command"), "").unwrap_or_default();
            tip = indirect_string(&reg_get_string(HKEY_CLASSES_ROOT, &key, "InfoTip").unwrap_or_default());
            sf = reg_key_exists(HKEY_CLASSES_ROOT, &format!("{key}\\ShellFolder"));
        } else if parsing.to_ascii_lowercase().ends_with("\\fonts") {
            app = "Microsoft.Fonts".into();
        }
        let action = classify(&app, &clsid, &parsing, &cmd, sf);
        let hosted = sf && cmd.trim().is_empty();
        items.push(CpItem { name, tip, icon, app, parsing, clsid, cats: Vec::new(), action, hosted });
    }
    // Category membership (4 and 10 duplicate 2 and 5).
    for cat in [1u8, 2, 3, 5, 6, 7, 8, 9] {
        for (name, parsing, _) in list_folder(&format!("::{CP_CATEGORY}\\{cat}"), false) {
            let c = last_clsid(&parsing);
            let last = parsing.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
            if let Some(it) = items.iter_mut().find(|i| {
                if !c.is_empty() {
                    i.clsid == c
                } else {
                    i.parsing.rsplit('\\').next().unwrap_or("").eq_ignore_ascii_case(&last) || i.name == name
                }
            }) {
                if !it.cats.contains(&cat) {
                    it.cats.push(cat);
                }
            }
        }
    }
    for (app, name, cat, spec) in VIRTUAL {
        if !items.iter().any(|i| i.app.eq_ignore_ascii_case(app)) {
            items.push(CpItem { name: name.to_string(), tip: String::new(), icon: -1, app: app.to_string(), parsing: String::new(), clsid: String::new(), cats: vec![*cat], action: parse_spec(spec), hosted: false });
        }
    }
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

pub fn reg_key_exists(root: HKEY, key: &str) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) == 0 {
            RegCloseKey(k);
            true
        } else {
            false
        }
    }
}

// ------------------------------------------------------------------ explorer detection
#[repr(C)]
struct PROCESSENTRY32W {
    dw_size: u32,
    cnt_usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    pri: i32,
    flags: u32,
    exe: [u16; 260],
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    fn Process32FirstW(h: HANDLE, e: *mut PROCESSENTRY32W) -> BOOL;
    fn Process32NextW(h: HANDLE, e: *mut PROCESSENTRY32W) -> BOOL;
}

/// Is any explorer.exe running in this session?
pub fn explorer_running() -> bool {
    unsafe {
        let snap = Handle(CreateToolhelp32Snapshot(2, 0));
        if snap.0 == INVALID_HANDLE_VALUE || snap.0 == 0 {
            return false;
        }
        let mut e: PROCESSENTRY32W = zeroed();
        e.dw_size = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap.0, &mut e);
        while ok != 0 {
            if from_wz(&e.exe).eq_ignore_ascii_case("explorer.exe") {
                return true;
            }
            ok = Process32NextW(snap.0, &mut e);
        }
    }
    false
}

/// Run a non-page action. Returns false (after telling the user) on failure.
pub fn run(hwnd: HWND, a: &Action) -> bool {
    let ok = match a {
        Action::Page(_) => return false,
        Action::Run(cmd) => {
            let (f, args) = split_command(&expand_env(cmd));
            shell_exec(hwnd, &f, &args, None, None)
        }
        Action::Uri(u) => shell_exec(hwnd, u, "", None, None),
        Action::WindowsSettings(u) => shell_exec_windows(hwnd, u, "", None, None),
        Action::WindowsControlPanel => {
            // by its full name: explorer.exe then opens only this window, and Rusty Explorer stays the shell
            let exe = expand_env("%WINDIR%\\explorer.exe");
            shell_exec_windows(hwnd, &exe, &format!("shell:::{CP_CATEGORY}"), None, None)
        }
        Action::Folder(p) => {
            let loc = crate::vfs::Loc::parse(&expand_env(p)).unwrap_or(crate::vfs::Loc::ThisPc);
            crate::fm::open_window(loc, None);
            true
        }
        Action::Explorer(parsing) => {
            if !explorer_running() {
                let msg = "Windows only shows this page inside Windows Explorer, and Rusty Explorer has no replacement for it.\n\nOpen it anyway? This starts explorer.exe as a window; Rusty Explorer stays your taskbar and desktop.";
                if !crate::dialogs::confirm(hwnd, "Control Panel", msg) {
                    return true;
                }
            }
            let exe = expand_env("%WINDIR%\\explorer.exe");
            shell_exec(hwnd, &exe, &format!("shell:{parsing}"), None, None)
        }
        Action::Shell(parsing) => open_parsing(hwnd, parsing),
    };
    if !ok {
        crate::dialogs::error(hwnd, &tf!("Couldn't open this item.\n{0}", last_error()));
    }
    ok
}

fn open_parsing(hwnd: HWND, parsing: &str) -> bool {
    unsafe {
        let mut pidl: *mut c_void = std::ptr::null_mut();
        if SHParseDisplayName(wz(parsing).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) != 0 || pidl.is_null() {
            return false;
        }
        let mut sei: SHELLEXECUTEINFOW = zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
        sei.hwnd = hwnd;
        sei.lpIDList = pidl;
        sei.nShow = SW_SHOWNORMAL;
        let ok = ShellExecuteExW(&mut sei) != 0;
        CoTaskMemFree(pidl);
        ok
    }
}
