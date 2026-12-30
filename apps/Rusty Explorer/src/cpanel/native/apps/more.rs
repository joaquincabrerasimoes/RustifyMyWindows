//! More of Settings > Apps: app actions, apps for websites, offline maps, startup impact,
//! what an app's advanced options show, and the picture of the video page.
use super::*;
use std::collections::HashSet;

// ------------------------------------------------------------------ package manifests
/// The manifest of a package, without comments.
pub fn manifest(p: &Package) -> String {
    let Ok(b) = std::fs::read(join_path(&p.path, "AppxManifest.xml")) else { return String::new() };
    without_comments(&text_of(&b))
}
/// A text file as Windows writes them: UTF-16 with a mark, or UTF-8.
fn text_of(b: &[u8]) -> String {
    if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
        return String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
    }
    String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)).into_owned()
}
fn without_comments(s: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        rest = rest[i..].find("-->").map_or("", |e| &rest[i + e + 3..]);
    }
    out + rest
}
/// The elements called `name`, whatever their namespace prefix: (attributes, content).
/// Enough for manifests, where these elements don't contain themselves.
fn elements<'a>(xml: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
    let mut v = vec![];
    let mut at = 0;
    while let Some(i) = xml[at..].find('<') {
        let start = at + i + 1;
        let full = xml[start..].split(|c: char| c.is_whitespace() || c == '>' || c == '/').next().unwrap_or("");
        at = start;
        if full.is_empty() || full.rsplit(':').next() != Some(name) {
            continue;
        }
        let attrs = start + full.len();
        // a '>' can be part of a value
        let mut quote = None;
        let Some(end) = xml[attrs..].find(|c: char| match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                false
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                false
            }
            None => c == '>',
        }) else {
            break;
        };
        let end = attrs + end;
        at = end + 1;
        let a = &xml[attrs..end];
        if a.ends_with('/') {
            v.push((a, ""));
        } else if let Some(n) = xml[at..].find(&format!("</{full}")) {
            v.push((a, &xml[at..at + n]));
        }
    }
    v
}
fn attr(attrs: &str, name: &str) -> String {
    let mut rest = attrs;
    while let Some(i) = rest.find('=') {
        let key = rest[..i].trim();
        let val = rest[i + 1..].trim_start();
        let Some(q) = val.chars().next().filter(|c| *c == '"' || *c == '\'') else { break };
        let Some(e) = val[1..].find(q) else { break };
        if key == name {
            return unescape(&val[1..1 + e]);
        }
        rest = &val[e + 2..];
    }
    String::new()
}
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}
/// A text of a package, which may be a reference to its resources.
fn package_text(p: &Package, s: &str) -> Option<String> {
    let Some(r) = s.strip_prefix("ms-resource://") else { return Some(s.trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with("ms-resource:")) };
    // "ms-resource://Resources/X" leaves the package out, which only the longer form allows
    [s.to_string(), format!("ms-resource:///{}", r.trim_start_matches('/'))].iter().map(|u| indirect_string(&format!("@{{{}?{u}}}", p.full))).find(|t| !t.trim().is_empty() && !t.starts_with("ms-resource"))
}
/// "Paint.Action.RemoveBackground" -> "Remove background"
fn spoken(id: &str) -> String {
    let mut out = String::new();
    for c in id.rsplit('.').next().unwrap_or(id).chars() {
        if c.is_uppercase() && out.chars().last().is_some_and(|l| l.is_lowercase()) {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}
pub fn package_icon(p: &Package) -> i32 {
    if p.aumid.is_empty() {
        return -1;
    }
    app_icon(&App { key: String::new(), name: String::new(), publisher: String::new(), version: String::new(), date: 0, drive: None, src: Source::Package(p.clone()) })
}

// ------------------------------------------------------------------ app actions
// Which apps are off is kept where Windows' own page keeps it: the "DisabledApps" container in the local
// settings of the package that runs the actions, with one value for each family that is off.
const ACTIONS_HOST: &str = "MicrosoftWindows.Client.CBS_cw5n1h2txyewy";
const IID_MAP: GUID = iid("1b0d3570-0877-5ec2-8a2c-3b9539506aca");
const IID_VALUE: GUID = iid("4bd682dd-7554-40e9-9a9b-82654ede7e62");
const IID_VALUE_STATICS: GUID = iid("629bdbc8-d932-4ff4-96b9-8d96c5c1e858");

#[derive(Clone)]
struct ActionApp {
    name: String,
    family: String,
    icon: i32,
    actions: Vec<String>,
    on: bool,
}
pub struct Actions {
    /// The apps, and whether Windows' list of the ones that are off can be used.
    list: Load<(Vec<ActionApp>, bool)>,
    open: HashSet<String>,
    note: Note,
}
/// The values of the container. `Err(true)`: nothing was ever turned off.
fn disabled_apps(create: bool) -> Result<Com, bool> {
    let family = HStr::new(ACTIONS_HOST);
    let settings = winrt::factory("Windows.Management.Core.ApplicationDataManager", &IID_APPDATA_STATICS).and_then(|s| winrt::get_obj_with(&s, 6, family.0)).and_then(|d| winrt::get_obj(&d, 10)).ok_or(false)?;
    let name = HStr::new("DisabledApps");
    let mut out: *mut c_void = std::ptr::null_mut();
    // 0: make it when it isn't there, 1: only an existing one
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut *mut c_void) -> HRESULT = unsafe { settings.f(10) };
    if unsafe { f(settings.0, name.0, if create { 0 } else { 1 }, &mut out) } != 0 || out.is_null() {
        return Err(true);
    }
    winrt::get_obj(&Com(out), 8).and_then(|v| unsafe { v.query(&IID_MAP) }).ok_or(false)
}
fn is_disabled(map: &Com, family: &str) -> bool {
    let key = HStr::new(family);
    winrt::get_obj_with(map, 6, key.0).and_then(|v| unsafe { v.query(&IID_VALUE) }).and_then(|v| winrt::get_bool(&v, 18)) == Some(true)
}
fn set_actions(family: &str, on: bool) -> bool {
    let Ok(map) = disabled_apps(true) else { return false };
    let key = HStr::new(family);
    let ok = unsafe {
        if on {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = map.f(11);
            f(map.0, key.0);
            !is_disabled(&map, family)
        } else {
            let Some(s) = winrt::factory("Windows.Foundation.PropertyValue", &IID_VALUE_STATICS) else { return false };
            let mut v: *mut c_void = std::ptr::null_mut();
            let make: unsafe extern "system" fn(*mut c_void, u8, *mut *mut c_void) -> HRESULT = s.f(17);
            if make(s.0, 1, &mut v) != 0 || v.is_null() {
                return false;
            }
            let v = Com(v);
            let mut replaced = 0u8;
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut u8) -> HRESULT = map.f(10);
            f(map.0, key.0, v.0, &mut replaced) == 0
        }
    };
    // tells the running part of Windows to read the list again
    unsafe {
        let e = OpenEventW(0x10_0002 /*SYNCHRONIZE | EVENT_MODIFY_STATE*/, 0, wz("ActionFrameworkAppActionsSettingChanged").as_ptr());
        if e != 0 {
            SetEvent(e);
            CloseHandle(e);
        }
    }
    ok
}
/// The names of the actions in a registration file.
fn registered(p: &Package, json: &str) -> Vec<String> {
    let Ok(j) = crate::json::parse(json) else { return vec![] };
    let mut v: Vec<String> = vec![];
    for a in j.at("actions").arr() {
        let id = a.str("id").or(a.str("name")).unwrap_or("");
        let t = a.str("description").and_then(|d| package_text(p, d)).unwrap_or_else(|| spoken(id));
        if !t.is_empty() && !v.contains(&t) {
            v.push(t);
        }
    }
    v
}
fn actions() -> (Vec<ActionApp>, bool) {
    let mut v: Vec<ActionApp> = vec![];
    for p in packages() {
        let m = manifest(&p);
        let mut found = false;
        let mut names = vec![];
        for (a, inner) in elements(&m, "AppExtension") {
            if attr(a, "Name") != "com.microsoft.windows.ai.actions" {
                continue;
            }
            found = true;
            for (_, file) in elements(inner, "Registration") {
                let path = join_path(&join_path(&p.path, &attr(a, "PublicFolder")), &unescape(file.trim()));
                if let Ok(b) = std::fs::read(path) {
                    names.extend(registered(&p, &text_of(&b)));
                }
            }
        }
        if found && !v.iter().any(|a| a.family == p.family) {
            v.push(ActionApp { icon: package_icon(&p), name: p.name, family: p.family, actions: names, on: true });
        }
    }
    v.sort_by_cached_key(|a| a.name.to_lowercase());
    let families: Vec<String> = v.iter().map(|a| a.family.clone()).collect();
    let (off, ok) = mta(move || match disabled_apps(false) {
        Ok(m) => (families.into_iter().filter(|f| is_disabled(&m, f)).collect::<Vec<_>>(), true),
        Err(ok) => (vec![], ok),
    })
    .unwrap_or_default();
    for a in &mut v {
        a.on = !off.contains(&a.family);
    }
    (v, ok)
}
impl Actions {
    pub fn new(hwnd: HWND) -> Actions {
        Actions { list: Load::new(hwnd, actions), open: HashSet::new(), note: Note::default() }
    }
}
/// First id of the switches of a list whose rows start at ROWS.
const SWITCHES: u32 = 200_000;
impl Native for Actions {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Actions let Windows and other apps offer things an app can do, like removing the background of a picture. Turn off an app to hide its actions."), p.t.dim);
        self.note.draw(p);
        let g = self.list.get();
        let Some((v, ok)) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if !ok {
            p.para(tr!("This Windows doesn't have the part that runs app actions, so they can't be turned on or off."), p.t.dim);
        }
        if v.is_empty() {
            p.para(tr!("No installed app has actions."), p.t.dim);
        }
        for (i, a) in v.iter().enumerate() {
            let i = i as u32;
            let n = a.actions.len();
            let desc = match n {
                0 => String::new(),
                1 => a.actions[0].clone(),
                _ => tf!("{0} actions", n),
            };
            list_row(p, Some(a.icon), &a.name, &desc, Ctl::None, true, ROWS + i, n > 1, 0);
            if *ok {
                // the switch has its own id: the rest of the row opens it
                let h = p.s(56);
                let right = p.x + p.w - p.s(if n > 1 { 46 } else { 16 });
                let y = p.y - h;
                p.control(&Ctl::Switch(a.on), gfx::rc(right - p.switch_w(), y, right, y + h), true, &|_| Hot::Native(SWITCHES + i, false));
            }
            if n > 1 && self.open.contains(&a.family) {
                for t in &a.actions {
                    p.native_row(t, "", 1, Ctl::None, a.on, 0);
                }
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let i = if id >= SWITCHES { id - SWITCHES } else { id.wrapping_sub(ROWS) };
        let Some(a) = self.list.get().as_ref().and_then(|v| v.0.get(i as usize).cloned()) else { return };
        if id < SWITCHES {
            if !self.open.remove(&a.family) {
                self.open.insert(a.family);
            }
            return;
        }
        let note = self.note.clone();
        self.list.again(hwnd, move || {
            if mta(move || set_actions(&a.family, !a.on)) == Some(true) {
                note.say(hwnd, "");
            } else {
                note.fail(hwnd, &tf!("The actions of {0} couldn't be changed.", a.name));
            }
            actions()
        });
    }
}

// ------------------------------------------------------------------ apps for websites
// The choice is in HKCU, in a UserChoice key with a hash only Windows' own Settings makes, as for default apps.
// So it is shown here, and changed there.
const SITES: &str = "Software\\Microsoft\\Windows\\Shell\\Associations\\AppUrlAssociations";
struct Site {
    host: String,
    app: String,
    icon: i32,
    on: bool,
}
pub struct Sites(Load<(Vec<Site>, bool)>);
/// The families turned off for a website.
fn sites_off(host: &str) -> Vec<String> {
    let base = format!("{SITES}\\{host}");
    let Some(k) = sysdata::Key::open(HKEY_CURRENT_USER, &base, 0) else { return vec![] };
    let mut v = vec![];
    for (id, _) in k.subkeys() {
        let off = [format!("{base}\\{id}\\UserChoice"), format!("{base}\\{id}")].iter().find_map(|k| reg_get_dword(HKEY_CURRENT_USER, k, "Enabled")) == Some(0);
        if off {
            let app = reg_get_string(HKEY_CURRENT_USER, &format!("Software\\Classes\\{id}\\Application"), "AppUserModelID").unwrap_or_default();
            v.push(app.split('!').next().unwrap_or("").to_lowercase());
        }
    }
    v
}
fn sites() -> (Vec<Site>, bool) {
    let mut v: Vec<Site> = vec![];
    for p in packages() {
        let m = manifest(&p);
        let mut hosts: Vec<String> = elements(&m, "AppUriHandler").iter().flat_map(|e| elements(e.1, "Host")).map(|h| attr(h.0, "Name").to_lowercase()).filter(|h| !h.is_empty()).collect();
        if hosts.is_empty() {
            continue;
        }
        hosts.sort();
        hosts.dedup();
        let icon = package_icon(&p);
        for host in hosts {
            let on = !sites_off(&host).contains(&p.family.to_lowercase());
            v.push(Site { on, host, app: p.name.clone(), icon });
        }
    }
    v.sort_by(|a, b| (&a.host, &a.app).cmp(&(&b.host, &b.app)));
    (v, reg_get_dword(HKEY_LOCAL_MACHINE, "Software\\Policies\\Microsoft\\Windows\\System", "EnableAppUriHandlers") == Some(0))
}
impl Sites {
    pub fn new(hwnd: HWND) -> Sites {
        Sites(Load::new(hwnd, sites))
    }
}
impl Native for Sites {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Some websites can open in an app instead of the browser. These apps ask to open links to these websites."), p.t.dim);
        p.nav_row(tr!("Change in Windows Settings"), tr!("Windows signs this choice, as it does for default apps, so only its own Settings app can change it"), 0, Hot::Act(Action::WindowsSettings("ms-settings:appsforwebsites".into())));
        p.gap(8);
        let g = self.0.get();
        let Some((v, policy)) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if *policy {
            p.para(tr!("Your organization turned this off: links always open in the browser."), p.t.dim);
        }
        if v.is_empty() {
            p.para(tr!("No installed app opens websites."), p.t.dim);
        } else {
            p.links_flow(&[(tr!("Refresh").into(), Hot::Native(RELOAD, false))], p.f.ui);
        }
        for s in v {
            list_row(p, Some(s.icon), &s.host, &s.app, Ctl::Text(if s.on && !policy { tr!("On") } else { tr!("Off") }.into()), true, 0, false, 0);
        }
    }
    fn act(&mut self, _id: u32, hwnd: HWND, _x: i32, _y: i32) {
        self.0.again(hwnd, sites);
    }
}

// ------------------------------------------------------------------ offline maps (Windows.Services.Maps.OfflineMaps)
const IID_MAP_STATICS: GUID = iid("185e7922-a831-4ab0-941f-6998fa929285");
const IID_BOX_FACTORY: GUID = iid("4dfba589-0411-4abc-b3b5-5bbccb57d98c");
#[repr(C)]
#[derive(Clone, Copy)]
struct Geoposition {
    latitude: f64,
    longitude: f64,
    altitude: f64,
}
#[derive(Clone)]
struct MapPack {
    name: String,
    region: String,
    size: u64,
    /// 0 not downloaded, 1 downloading, 2 downloaded, 3 deleting
    status: i32,
}
/// What the page knows of the maps there are.
#[derive(Default)]
struct Found {
    packs: Vec<MapPack>,
    note: String,
    busy: bool,
    /// Indexes the user asked to download.
    wanted: Vec<usize>,
}
struct MapState {
    auto: bool,
    wifi: bool,
    /// Windows still has the offline maps.
    api: bool,
    /// The service that downloads them is turned off.
    stopped: bool,
}
pub struct Maps {
    state: Load<MapState>,
    found: Arc<Mutex<Found>>,
    open: HashSet<String>,
}
const FIND_MAPS: u32 = 3;
fn map_state() -> MapState {
    let on = |v| reg_get_dword(HKEY_LOCAL_MACHINE, MAPS, v) != Some(0);
    MapState {
        auto: on("AutoUpdateEnabled"),
        wifi: on("UpdateOnlyOnWifi"),
        api: mta(|| winrt::factory("Windows.Services.Maps.OfflineMaps.OfflineMapPackage", &IID_MAP_STATICS).is_some()) == Some(true),
        stopped: reg_get_dword(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Services\\MapsBroker", "Start").map_or(true, |s| s == 4),
    }
}
/// Every map package, asked for with a box around the world.
fn map_packages() -> Result<Vec<Com>, &'static str> {
    const GONE: &str = "Windows' map service didn't answer.";
    let boxes = winrt::factory("Windows.Devices.Geolocation.GeoboundingBox", &IID_BOX_FACTORY).ok_or(GONE)?;
    let mut b: *mut c_void = std::ptr::null_mut();
    let make: unsafe extern "system" fn(*mut c_void, Geoposition, Geoposition, *mut *mut c_void) -> HRESULT = unsafe { boxes.f(6) };
    let corner = |latitude, longitude| Geoposition { latitude, longitude, altitude: 0.0 };
    if unsafe { make(boxes.0, corner(85.0, -179.9), corner(-85.0, 179.9), &mut b) } != 0 || b.is_null() {
        return Err(GONE);
    }
    let b = Com(b);
    let statics = winrt::factory("Windows.Services.Maps.OfflineMaps.OfflineMapPackage", &IID_MAP_STATICS).ok_or(GONE)?;
    let r = winrt::await_obj(winrt::get_obj_with(&statics, 7, b.0), 90_000).ok_or(GONE)?;
    match winrt::get_i32(&r, 6) {
        Some(0) => {}
        Some(2) => return Err(tr!("Windows' map service refused the request.")),
        Some(3) => return Err(tr!("The list of maps couldn't be downloaded. Check your internet connection.")),
        _ => return Err(GONE),
    }
    let list = winrt::get_obj(&r, 7).ok_or(GONE)?;
    let n = winrt::get_i32(&list, 7).unwrap_or(0).clamp(0, 5000) as u32;
    let at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = unsafe { list.f(6) };
    Ok((0..n)
        .filter_map(|i| {
            let mut o: *mut c_void = std::ptr::null_mut();
            (unsafe { at(list.0, i, &mut o) } == 0 && !o.is_null()).then(|| Com(o))
        })
        .collect())
}
fn map_pack(m: &Com) -> MapPack {
    let mut size = 0u64;
    let f: unsafe extern "system" fn(*mut c_void, *mut u64) -> HRESULT = unsafe { m.f(9) };
    unsafe { f(m.0, &mut size) };
    MapPack { name: winrt::get_string(m, 7), region: winrt::get_string(m, 8), size, status: winrt::get_i32(m, 6).unwrap_or(0) }
}
/// Finds the maps, then starts the downloads the page asks for and follows them until the page is gone.
fn follow_maps(out: Weak<Mutex<Found>>, hwnd: HWND) {
    unsafe { CoInitializeEx(std::ptr::null_mut(), 0 /*COINIT_MULTITHREADED*/) };
    let found = map_packages();
    let mut maps: Vec<(Com, MapPack)> = vec![];
    let Some(l) = out.upgrade() else { return };
    {
        let mut f = l.lock().unwrap();
        f.busy = false;
        match found {
            Ok(v) => {
                maps = v.into_iter().map(|m| (map_pack(&m), m)).map(|(p, m)| (m, p)).collect();
                maps.sort_by_cached_key(|m| (m.1.region.to_lowercase(), m.1.name.to_lowercase()));
                f.note = if maps.is_empty() { tr!("Windows' map service has no maps to download.").into() } else { String::new() };
                f.packs = maps.iter().map(|m| m.1.clone()).collect();
            }
            Err(e) => f.note = e.into(),
        }
    }
    drop(l);
    invalidate(hwnd);
    while !maps.is_empty() {
        nap(1000);
        let Some(l) = out.upgrade() else { return };
        let wanted = std::mem::take(&mut l.lock().unwrap().wanted);
        let mut note = None;
        for (m, p) in wanted.iter().filter_map(|i| maps.get(*i)) {
            // OfflineMapPackageStartDownloadStatus
            note = Some(match winrt::await_obj(winrt::get_obj(m, 12), 60_000).and_then(|r| winrt::get_i32(&r, 6)) {
                Some(0) => String::new(),
                Some(3) => tf!("Windows only lets its own apps download {0}. Use Windows Settings.", p.name),
                _ => tf!("The download of {0} couldn't start.", p.name),
            });
        }
        let mut f = l.lock().unwrap();
        let mut changed = note.is_some();
        if let Some(n) = note {
            f.note = n;
        }
        for (i, (m, _)) in maps.iter().enumerate() {
            let s = winrt::get_i32(m, 6).unwrap_or(0);
            if let Some(p) = f.packs.get_mut(i).filter(|p| p.status != s) {
                p.status = s;
                changed = true;
            }
        }
        drop(f);
        if changed {
            invalidate(hwnd);
        }
    }
}
impl Maps {
    pub fn new(hwnd: HWND) -> Maps {
        Maps { state: Load::new(hwnd, map_state), found: Arc::default(), open: HashSet::new() }
    }
}
/// Names of the regions, in the order of the maps.
fn regions(v: &[MapPack]) -> Vec<String> {
    let mut r: Vec<String> = vec![];
    for p in v {
        if r.last() != Some(&p.region) {
            r.push(p.region.clone());
        }
    }
    r
}
impl Native for Maps {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let g = self.state.get();
        let Some(s) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        if !s.api {
            return p.para(tr!("This version of Windows no longer has offline maps."), p.t.dim);
        }
        p.para(tr!("Apps use offline maps to search for places and get directions without an internet connection. Microsoft no longer updates this part of Windows."), p.t.dim);
        if s.stopped {
            p.para(tr!("The Downloaded Maps Manager service is turned off or missing, so maps can't be downloaded."), p.t.danger);
        }
        let f = self.found.lock().unwrap();
        p.section(tr!("Maps"));
        p.para(&f.note, p.t.dim);
        if f.packs.is_empty() {
            let c = if f.busy { Ctl::Text(tr!("Looking for maps...").into()) } else { Ctl::Button(tr!("Show maps").into()) };
            p.native_row(tr!("Download maps"), tr!("Gets the list of maps from Microsoft"), 0, c, !s.stopped, FIND_MAPS);
        }
        let mine: Vec<usize> = (0..f.packs.len()).filter(|&i| f.packs[i].status != 0).collect();
        for &i in &mine {
            let m = &f.packs[i];
            let t = ["", tr!("Downloading"), tr!("Downloaded"), tr!("Deleting")].get(m.status as usize).copied().unwrap_or("");
            p.native_row(&m.name, &m.region, 0, Ctl::Text(t.into()), true, 0);
        }
        if !f.packs.is_empty() {
            p.section(tr!("Available maps"));
        }
        for (n, r) in regions(&f.packs).iter().enumerate() {
            let list: Vec<usize> = (0..f.packs.len()).filter(|&i| f.packs[i].region == *r).collect();
            let title = if r.is_empty() { tr!("Other") } else { r };
            list_row(p, None, title, &format!("{} {}", list.len(), if list.len() == 1 { "map" } else { "maps" }), Ctl::None, true, ROWS + n as u32, true, 0);
            if !self.open.contains(r) {
                continue;
            }
            for i in list.into_iter().filter(|&i| f.packs[i].status == 0) {
                let m = &f.packs[i];
                let waiting = f.wanted.contains(&i);
                p.native_row(&m.name, &if m.size > 0 { fmt_size(m.size) } else { String::new() }, 1, if waiting { Ctl::Text(tr!("Starting...").into()) } else { Ctl::Button(tr!("Download").into()) }, true, SWITCHES + i as u32);
            }
        }
        drop(f);
        p.nav_row(tr!("Delete maps"), tr!("Only Windows Settings can delete downloaded maps"), 0, Hot::Act(Action::WindowsSettings("ms-settings:maps".into())));
        page_row(p, tr!("Storage location"), tr!("Choose the drive where new offline maps are stored"), "StorageSenseSaveLocationsAdvanced");
        p.section(tr!("Map updates"));
        p.native_row(tr!("Metered connection"), tr!("Download maps only on Wi-Fi or free networks"), 0, Ctl::Switch(s.wifi), true, 1);
        p.native_row(tr!("Map updates"), tr!("Update offline maps automatically when plugged in and on Wi-Fi"), 0, Ctl::Switch(s.auto), true, 2);
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        match id {
            1 | 2 => {
                let Some((auto, wifi)) = self.state.get().as_ref().map(|s| (s.auto, s.wifi)) else { return };
                let (name, v) = if id == 1 { ("UpdateOnlyOnWifi", !wifi) } else { ("AutoUpdateEnabled", !auto) };
                self.state.again(hwnd, move || {
                    run_elevated("apps", &["maps", name, if v { "1" } else { "0" }]);
                    map_state()
                });
            }
            FIND_MAPS => {
                let mut f = self.found.lock().unwrap();
                if !std::mem::replace(&mut f.busy, true) {
                    f.note.clear();
                    let out = Arc::downgrade(&self.found);
                    std::thread::spawn(move || follow_maps(out, hwnd));
                }
            }
            _ if id >= SWITCHES => {
                let (i, mut f) = ((id - SWITCHES) as usize, self.found.lock().unwrap());
                if i < f.packs.len() && !f.wanted.contains(&i) {
                    f.wanted.push(i);
                }
            }
            _ if id >= ROWS => {
                let r = regions(&self.found.lock().unwrap().packs).get((id - ROWS) as usize).cloned();
                if let Some(r) = r {
                    if !self.open.remove(&r) {
                        self.open.insert(r);
                    }
                }
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ startup impact
// Windows measures the first minute and a half after signing in, and keeps the last five times as XML.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Impact {
    High,
    Medium,
    Low,
    Unknown,
}
impl Impact {
    pub fn text(self) -> &'static str {
        match self {
            Impact::High => tr!("High impact"),
            Impact::Medium => tr!("Medium impact"),
            Impact::Low => tr!("Low impact"),
            Impact::Unknown => tr!("Not measured"),
        }
    }
}
/// The limits of Task Manager and Settings.
fn impact(cpu_us: u64, disk: u64) -> Impact {
    let (ms, mb) = (cpu_us as f64 / 1000.0, disk as f64 / 1_048_576.0);
    if ms > 1000.0 || mb > 3.0 {
        Impact::High
    } else if ms < 300.0 && mb < 0.292 {
        Impact::Low
    } else {
        Impact::Medium
    }
}
struct Started {
    path: String,
    /// Process and parent: ID and start time.
    me: (String, String),
    parent: (String, String),
    cpu: u64,
    disk: u64,
}
fn started(xml: &str) -> Vec<Started> {
    let text = |x: &str, n: &str| elements(x, n).first().map(|e| e.1.trim().to_string()).unwrap_or_default();
    elements(xml, "Process")
        .into_iter()
        .map(|(a, x)| Started {
            path: attr(a, "Name").to_lowercase(),
            me: (attr(a, "PID"), text(x, "StartTime")),
            parent: (text(x, "ParentPID"), text(x, "ParentStartTime")),
            cpu: text(x, "CpuUsage").parse().unwrap_or(0),
            disk: text(x, "DiskUsage").parse().unwrap_or(0),
        })
        .collect()
}
/// The processes of the last measured sign-in.
pub struct Measured(Vec<Started>);
impl Measured {
    pub fn load() -> Measured {
        let dir = expand_env("%WINDIR%\\System32\\WDI\\LogFiles\\StartupInfo");
        let sid = crate::vfs::user_sid();
        let last = (1..=5).map(|i| join_path(&dir, &format!("{sid}_StartupInfo{i}.xml"))).filter_map(|f| Some((std::fs::metadata(&f).ok()?.modified().ok()?, f))).max();
        Measured(last.and_then(|f| std::fs::read(f.1).ok()).map(|b| started(&text_of(&b))).unwrap_or_default())
    }
    /// The impact of a program, or of all in a folder (ends with a backslash), with what it started.
    pub fn of(&self, path: &str) -> Impact {
        let path = path.to_lowercase();
        if path.is_empty() {
            return Impact::Unknown;
        }
        let mut todo: Vec<usize> = (0..self.0.len()).filter(|&i| if path.ends_with('\\') { self.0[i].path.starts_with(&path) } else { self.0[i].path == path }).collect();
        if todo.is_empty() {
            return Impact::Unknown;
        }
        let mut seen: HashSet<usize> = todo.iter().copied().collect();
        let (mut cpu, mut disk) = (0u64, 0u64);
        while let Some(i) = todo.pop() {
            let s = &self.0[i];
            cpu = cpu.saturating_add(s.cpu);
            disk = disk.saturating_add(s.disk);
            for (n, c) in self.0.iter().enumerate() {
                if c.parent == s.me && seen.insert(n) {
                    todo.push(n);
                }
            }
        }
        impact(cpu, disk)
    }
}

// ------------------------------------------------------------------ advanced options of an app
const STORE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore";
/// (name in ConsentStore, text)
const CAPS: [(&str, &str); 24] = [
    ("location", "Location"),
    ("webcam", "Camera"),
    ("microphone", "Microphone"),
    ("userNotificationListener", "Notifications"),
    ("userAccountInformation", "Account info"),
    ("contacts", "Contacts"),
    ("appointments", "Calendar"),
    ("phoneCall", "Phone calls"),
    ("phoneCallHistory", "Call history"),
    ("email", "Email"),
    ("userDataTasks", "Tasks"),
    ("chat", "Messaging"),
    ("radios", "Radios"),
    ("bluetoothSync", "Unpaired devices"),
    ("appDiagnostics", "App diagnostics"),
    ("documentsLibrary", "Documents"),
    ("downloadsFolder", "Downloads folder"),
    ("musicLibrary", "Music library"),
    ("picturesLibrary", "Pictures"),
    ("videosLibrary", "Videos"),
    ("broadFileSystemAccess", "File system"),
    ("graphicsCaptureWithoutBorder", "Screenshot borders"),
    ("graphicsCaptureProgrammatic", "Screenshots and screen recording"),
    ("systemAIModels", "Text and image generation"),
];
#[derive(Clone)]
pub struct Permission {
    pub cap: &'static str,
    pub title: &'static str,
    pub on: bool,
    /// Off for every app, on its Privacy page.
    pub blocked: bool,
}
/// What the advanced options of a packaged app show, read when the app is opened.
#[derive(Clone, Default)]
pub struct Details {
    pub permissions: Vec<Permission>,
    /// Optional packages of the app: (name, full name).
    pub addons: Vec<(String, String)>,
    /// Drives it can move to.
    pub drives: Vec<char>,
}
pub fn details(k: &Package) -> Details {
    let value = |root, key: &str| reg_get_string(root, key, "Value");
    let permissions = CAPS
        .iter()
        .filter_map(|&(cap, title)| {
            let v = value(HKEY_CURRENT_USER, &format!("{STORE}\\{cap}\\{}", k.family))?;
            let blocked = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].iter().any(|r| value(*r, &format!("{STORE}\\{cap}")).as_deref() == Some("Deny"));
            Some(Permission { cap, title, on: v == "Allow", blocked })
        })
        .collect();
    let identity = k.family.split('_').next().unwrap_or("");
    let addons = packages().into_iter().filter(|p| p.optional && elements(&manifest(p), "MainPackageDependency").iter().any(|d| attr(d.0, "Name").eq_ignore_ascii_case(identity))).map(|p| (p.name, p.full)).collect();
    let here = drive_letter(&k.path);
    let drives = drives_for_apps().into_iter().filter(|d| Some(*d) != here).collect();
    Details { permissions, addons, drives }
}
pub fn set_permission(cap: &str, family: &str, on: bool) -> bool {
    let key = format!("{STORE}\\{cap}\\{family}");
    reg_set_string(HKEY_CURRENT_USER, &key, "Value", if on { "Allow" } else { "Deny" }) && set_value(HKEY_CURRENT_USER, &key, "LastSetTime", 11 /*REG_QWORD*/, &now_filetime().to_le_bytes())
}
/// "C:\..." -> 'C'
pub fn drive_letter(path: &str) -> Option<char> {
    let p = path.trim_start_matches(['"', ' ']);
    let p = p.strip_prefix("\\\\?\\").unwrap_or(p);
    let mut c = p.chars();
    let d = c.next().filter(|d| d.is_ascii_alphabetic())?;
    (c.next() == Some(':')).then(|| d.to_ascii_uppercase())
}
/// The fixed drives with NTFS, the only ones apps can be on.
fn drives_for_apps() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask >> i & 1 == 1).map(|i| (b'A' + i) as char).filter(|d| app_drive(*d)).collect()
}
fn app_drive(d: char) -> bool {
    let root = wz(&format!("{d}:\\"));
    let mut fs = [0u16; 32];
    unsafe {
        GetDriveTypeW(root.as_ptr()) == 3 /*DRIVE_FIXED*/
            && GetVolumeInformationW(root.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), fs.len() as u32) != 0
            && from_wz(&fs).eq_ignore_ascii_case("NTFS")
    }
}

const IID_PM3: GUID = iid("daad9948-36f1-41a7-9188-bc263e0dcb72");
/// The place for apps on a drive, when it has one.
fn app_volume(pm: &Com, drive: char) -> Option<Com> {
    let it = winrt::get_obj(&winrt::get_obj(pm, 11)?, 6)?;
    while winrt::get_bool(&it, 7) == Some(true) {
        if let Some(v) = winrt::get_obj(&it, 6) {
            if drive_letter(&winrt::get_string(&v, 10)) == Some(drive) && winrt::get_bool(&v, 6) != Some(true) {
                return Some(v);
            }
        }
        if winrt::get_bool(&it, 8) != Some(true) {
            break;
        }
    }
    None
}
fn manager3() -> Option<Com> {
    package_manager().and_then(|m| unsafe { m.query(&IID_PM3) })
}
/// Elevated: let a drive hold apps.
pub fn add_app_volume(drive: &str) -> bool {
    let Some(d) = drive.chars().next().filter(|d| drive.len() == 1 && d.is_ascii_uppercase() && app_drive(*d)) else { return false };
    mta(move || {
        let path = HStr::new(&format!("{d}:\\"));
        manager3().is_some_and(|pm| app_volume(&pm, d).is_some() || winrt::await_obj(winrt::get_obj_with(&pm, 6, path.0), 120_000).is_some())
    }) == Some(true)
}
/// Move a package to another drive.
pub fn move_package(full: &str, drive: char) -> Result<(), String> {
    let pm = manager3().ok_or(tr!("Windows' app installer isn't available."))?;
    let v = match app_volume(&pm, drive) {
        Some(v) => v,
        None => {
            run_elevated("apps", &["volume", &drive.to_string()]);
            app_volume(&pm, drive).ok_or(tr!("That drive couldn't be set up for apps."))?
        }
    };
    let full = HStr::new(full);
    let mut op: *mut c_void = std::ptr::null_mut();
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut c_void, *mut *mut c_void) -> HRESULT = unsafe { pm.f(13) };
    let hr = unsafe { f(pm.0, full.0, 0x40 /*ForceTargetApplicationShutdown*/, v.0, &mut op) };
    deployed((hr == 0 && !op.is_null()).then(|| Com(op)))
}

const CLSID_DEBUG_SETTINGS: GUID = iid("b1aec16f-2383-4852-b0e9-8f0b1dc66b4d");
const IID_DEBUG_SETTINGS: GUID = iid("f27c3930-8029-4ad1-94e3-3dba417810c1");
/// End every process of a package.
pub fn terminate(full: &str) -> Result<(), String> {
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_DEBUG_SETTINGS, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_DEBUG_SETTINGS, &mut p) != 0 || p.is_null() {
            return Err(tr!("Windows couldn't do it.").into());
        }
        let s = Com(p);
        // IPackageDebugSettings::TerminateAllProcesses
        let f: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT = s.f(7);
        if f(s.0, wz(full).as_ptr()) >= 0 {
            Ok(())
        } else {
            Err(tr!("It couldn't be closed.").into())
        }
    }
}

// ------------------------------------------------------------------ the picture of the video page
const VIEW: (usize, usize) = (640, 360);
/// Hills at sunset: dull or processed, whole or at a quarter of the resolution.
fn scene(enhanced: bool, low: bool) -> Vec<u32> {
    let (w, h) = VIEW;
    let mut v = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = if low { (x / 8 * 8 + 4, y / 8 * 8 + 4) } else { (x, y) };
            let c = scene_at(px as f32 / w as f32, py as f32 / h as f32).map(|c| {
                let c = if enhanced { (c - 0.5) * 1.12 + 0.53 } else { 0.18 + c * 0.6 };
                (c.clamp(0.0, 1.0) * 255.0) as u32
            });
            v[y * w + x] = c[0] << 16 | c[1] << 8 | c[2];
        }
    }
    v
}
fn scene_at(x: f32, y: f32) -> [f32; 3] {
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
    let mut c = mix([0.16, 0.30, 0.62], [0.98, 0.66, 0.38], y / 0.62);
    let d = ((x - 0.68).powi(2) * 3.16 + (y - 0.42).powi(2)).sqrt();
    c = mix([1.0, 0.94, 0.72], c, if d < 0.075 { 0.0 } else { 0.55 + (d - 0.075) * 2.2 });
    for (base, amp, freq, shift, col) in [(0.56, 0.07, 7.0, 0.4, [0.42, 0.36, 0.55]), (0.66, 0.06, 10.0, 2.1, [0.20, 0.34, 0.40]), (0.79, 0.05, 6.0, 4.0, [0.10, 0.27, 0.17])] {
        let top = base + amp * ((x * freq + shift).sin() * 0.7 + (x * freq * 2.7 + shift).sin() * 0.3);
        if y > top {
            c = mix(col, [0.04, 0.08, 0.08], (y - top) * 1.6);
        }
    }
    c
}
/// Which picture is drawn, and it.
#[derive(Default)]
pub struct Preview(std::cell::RefCell<Option<((bool, bool), Vec<u32>)>>);
impl Preview {
    pub fn draw(&self, p: &mut Pen, enhanced: bool, low: bool) {
        let w = p.w.min(p.s(480));
        let r = gfx::rcw(p.x, p.y, w, w * VIEW.1 as i32 / VIEW.0 as i32);
        p.y = r.bottom + p.s(6);
        if r.bottom >= p.clip.top && r.top <= p.clip.bottom {
            let mut c = self.0.borrow_mut();
            if c.as_ref().map(|c| c.0) != Some((enhanced, low)) {
                *c = Some(((enhanced, low), scene(enhanced, low)));
            }
            if let Some((_, bits)) = c.as_ref() {
                unsafe {
                    let mut bi: BITMAPINFO = std::mem::zeroed();
                    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                    bi.bmiHeader.biWidth = VIEW.0 as i32;
                    bi.bmiHeader.biHeight = -(VIEW.1 as i32);
                    bi.bmiHeader.biPlanes = 1;
                    bi.bmiHeader.biBitCount = 32;
                    let old = SetStretchBltMode(p.dc, 4 /*HALFTONE*/);
                    StretchDIBits(p.dc, r.left, r.top, gfx::width(&r), gfx::height(&r), 0, 0, VIEW.0 as i32, VIEW.1 as i32, bits.as_ptr() as *const c_void, &bi, 0, 0x00CC_0020 /*SRCCOPY*/);
                    SetStretchBltMode(p.dc, old);
                }
            }
        }
        let t = match (enhanced, low) {
            (true, false) => tr!("Example: processed to enhance it"),
            (false, false) => tr!("Example: as it comes"),
            (true, true) => tr!("Example: at a lower resolution, processed to enhance it"),
            (false, true) => tr!("Example: at a lower resolution"),
        };
        p.para(t, p.t.dim);
    }
}

// ------------------------------------------------------------------ aliases that stay off
// An app's update makes its aliases again. The ones turned off here are remembered with the program they
// started: its path has the version, so the same path means the user turned it on again elsewhere.
static KEEP: Mutex<()> = Mutex::new(());
struct Off {
    family: String,
    file: String,
    exe: String,
}
fn off_file() -> String {
    join_path(&crate::config::config_dir(), "aliases-off.txt")
}
fn off_list(text: &str) -> Vec<Off> {
    // names only: never a path out of the folder of the aliases
    let plain = |s: &str| !s.is_empty() && !s.contains(['\\', '/', ':']);
    text.lines()
        .filter_map(|l| {
            let mut p = l.splitn(3, '|').map(String::from);
            Some(Off { family: p.next()?, file: p.next()?, exe: p.next()? })
        })
        .filter(|o| plain(&o.family) && plain(&o.file))
        .collect()
}
fn save_off(v: &[Off]) {
    let _ = std::fs::create_dir_all(crate::config::config_dir());
    let _ = std::fs::write(off_file(), v.iter().map(|o| format!("{}|{}|{}\n", o.family, o.file, o.exe)).collect::<String>());
}
/// Remember that an alias is off, with the program it started, or forget it (None).
pub fn remember_alias(family: &str, file: &str, off: Option<String>) {
    let _g = KEEP.lock().unwrap_or_else(|e| e.into_inner());
    let mut v = off_list(&std::fs::read_to_string(off_file()).unwrap_or_default());
    v.retain(|o| !(o.family.eq_ignore_ascii_case(family) && o.file.eq_ignore_ascii_case(file)));
    if let Some(exe) = off {
        v.push(Off { family: family.into(), file: file.into(), exe });
    }
    save_off(&v);
}
/// Turn off again the aliases that an update brought back.
pub fn restore_aliases_off() {
    let _g = KEEP.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(text) = std::fs::read_to_string(off_file()) else { return };
    let mut v = off_list(&text);
    let mut changed = false;
    v.retain_mut(|o| {
        let Some(l) = read_alias(&join_path(&alias_dir(), &o.file)).filter(|l| l.family.eq_ignore_ascii_case(&o.family)) else { return true };
        if l.exe.eq_ignore_ascii_case(&o.exe) {
            changed = true;
            return false;
        }
        if set_alias(&Alias { file: o.file.clone(), family: o.family.clone(), app: String::new(), on: true }).is_ok() {
            o.exe = l.exe;
            changed = true;
        }
        true
    });
    if changed {
        save_off(&v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_elements() {
        let x = without_comments("<a><uap3:AppUriHandler x=\"a>b\"><uap3:Host Name=\"t.me\" /><!-- <uap3:Host Name=\"no\"/> --><uap3:Host\n Name='a&amp;b'/></uap3:AppUriHandler><Hosted Name=\"x\"/></a>");
        let e = elements(&x, "AppUriHandler");
        assert_eq!(e.len(), 1);
        assert_eq!(elements(e[0].1, "Host").iter().map(|h| attr(h.0, "Name")).collect::<Vec<_>>(), ["t.me", "a&b"]);
        assert_eq!(attr(" xName=\"1\" Name=\"2\"", "Name"), "2");
        assert_eq!(spoken("Paint.Action.RemoveBackground"), "Remove background");
    }
    #[test]
    fn impact_of_a_process_tree() {
        let p = |name: &str, pid: u32, parent: u32, cpu: u32, disk: u32| format!("<Process Name=\"{name}\" PID=\"{pid}\"><StartTime>t{pid}</StartTime><CommandLine><![CDATA[x]]></CommandLine><DiskUsage Units=\"bytes\">{disk}</DiskUsage><CpuUsage Units=\"us\">{cpu}</CpuUsage><ParentPID>{parent}</ParentPID><ParentStartTime>t{parent}</ParentStartTime></Process>");
        let m = Measured(started(&format!("<StartupData>{}{}{}</StartupData>", p("C:\\A\\a.exe", 1, 9, 1000, 0), p("C:\\B\\b.exe", 2, 1, 2_000_000, 0), p("C:\\C\\c.exe", 3, 9, 400_000, 0))));
        assert_eq!(m.of("c:\\a\\a.exe"), Impact::High);
        assert_eq!(m.of("C:\\C\\"), Impact::Medium);
        assert_eq!(m.of("C:\\D\\d.exe"), Impact::Unknown);
        assert_eq!(impact(1000, 1000), Impact::Low);
        assert_eq!(impact(0, 4 << 20), Impact::High);
    }
    #[test]
    fn drive_letters() {
        assert_eq!(drive_letter("\"d:\\x\\y.exe\""), Some('D'));
        assert_eq!(drive_letter("\\\\?\\C:\\x"), Some('C'));
        assert_eq!(drive_letter("\\\\server\\x"), None);
        assert_eq!(drive_letter("MsiExec.exe /X"), None);
    }
    #[test]
    fn aliases_kept_off() {
        let v = off_list("App_1|a.exe|C:\\x\\a.exe\nApp_1|..\\b.exe|C:\\b.exe\nold|line\n");
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].family.as_str(), v[0].file.as_str(), v[0].exe.as_str()), ("App_1", "a.exe", "C:\\x\\a.exe"));
    }
}
