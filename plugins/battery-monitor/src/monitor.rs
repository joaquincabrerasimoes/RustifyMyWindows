//! The thread that reads the devices, the icons, the panels and the warnings.
use crate::json::Json;
use crate::model::DeviceStatus;
use crate::panel::{Content, Gauge, Hero, Item};
use crate::rpc::Host;
use crate::store::{now, Icon, Seen, Store};
use crate::{brands, log, reader, window};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::c_void;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub enum Msg {
    Open(String),
    Close(String),
    /// A link of a panel.
    Link(String),
    /// The devices were read.
    Read,
    /// The user changed something in the window.
    Changed,
}
/// To the thread that reads.
pub enum Ask {
    Now,
    /// A device came or went.
    Arrival,
}
pub struct Shared {
    pub host: Arc<Host>,
    pub store: Mutex<Store>,
    pub tx: Mutex<Sender<Msg>>,
    pub ask: Mutex<Sender<Ask>>,
}
impl Shared {
    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn tell(&self, m: Msg) {
        let _ = self.tx.lock().unwrap_or_else(|p| p.into_inner()).send(m);
    }
    pub fn read_now(&self, a: Ask) {
        let _ = self.ask.lock().unwrap_or_else(|p| p.into_inner()).send(a);
    }
}

// ---- colors ------------------------------------------------------------------------------------

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(root: isize, key: *const u16, value: *const u16, flags: u32, ty: *mut u32, data: *mut c_void, n: *mut u32) -> i32;
}
fn dword(key: &str, value: &str) -> Option<u32> {
    let wz = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(0x80000001u32 as i32 as isize, wz(key).as_ptr(), wz(value).as_ptr(), 0x10, std::ptr::null_mut(), &mut v as *mut u32 as *mut c_void, &mut n) };
    (r == 0).then_some(v)
}
fn light_taskbar() -> bool {
    dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme") == Some(1)
}
/// Windows' accent color, 0xBBGGRR.
pub fn accent_color() -> u32 {
    dword(r"Software\Microsoft\Windows\DWM", "AccentColor").unwrap_or(0xFFD47800) & 0xFF_FFFF
}
fn accent() -> String {
    let c = accent_color();
    format!("#{:02X}{:02X}{:02X}", c & 0xFF, c >> 8 & 0xFF, c >> 16 & 0xFF)
}

/// None: the color of the text.
pub fn color(choice: &str, d: Option<&Seen>, store: &Store) -> Option<String> {
    match choice {
        "auto" => {
            let s = &d?.status;
            let p = s.percent?;
            let warn = store.warn_at(&s.key).unwrap_or(15);
            Some(if s.on_external_power() || p >= 50 { "#22C55E" } else if p <= warn { "#EF4444" } else { "#F59E0B" }.into())
        }
        "brand" => d.and_then(|d| brands::color(&d.status, light_taskbar())).map(String::from),
        "accent" => Some(accent()),
        c if c.starts_with('#') => Some(c.into()),
        _ => None,
    }
}

// ---- what is shown -----------------------------------------------------------------------------

pub fn old(d: &Seen, store: &Store) -> bool {
    now().saturating_sub(d.read) > (store.general.minutes as u64 * 3 * 60).max(600)
}
/// "30%", or what a device says that has no number.
pub fn level(d: &Seen, store: &Store) -> String {
    let s = &d.status;
    if (s.asleep || !s.connected) && !store.general.keep_level {
        return "–".into();
    }
    reading(s, store)
}
fn reading(s: &DeviceStatus, store: &Store) -> String {
    match s.percent {
        Some(p) if s.coarse && store.general.rough_number => format!("~{p}%"),
        _ if !s.level_text.is_empty() => s.level_text.clone(),
        Some(p) => format!("{p}%"),
        None if s.charging => String::new(),
        None => "?".into(),
    }
}
/// The device an icon shows: its own, or the one with the lowest level.
pub fn shown_by<'a>(icon: &Icon, store: &'a Store) -> Option<&'a Seen> {
    if !icon.device.is_empty() {
        return store.seen.iter().find(|d| d.status.key == icon.device);
    }
    let all = store.shown();
    let lowest = |on: bool| all.iter().filter(|d| d.status.connected == on && d.status.percent.is_some()).min_by_key(|d| d.status.percent).copied();
    lowest(true).or_else(|| all.iter().find(|d| d.status.connected).copied()).or_else(|| lowest(false))
}
/// The device whose battery is with the one of the first.
pub fn second<'a>(icon: &Icon, store: &'a Store) -> Option<&'a Seen> {
    if icon.second.is_empty() || icon.device.is_empty() || !icon.has_battery() {
        return None;
    }
    store.seen.iter().find(|d| d.status.key == icon.second)
}
pub fn gauge(icon: &Icon, d: Option<&Seen>, store: &Store) -> Gauge {
    let g = one_gauge(icon, d, store);
    match second(icon, store) {
        Some(b) => g.second(one_gauge(icon, Some(b), store)),
        None => g,
    }
}
fn one_gauge(icon: &Icon, d: Option<&Seen>, store: &Store) -> Gauge {
    let hidden = d.is_some_and(|d| (d.status.asleep || !d.status.connected) && !store.general.keep_level);
    let value = d.filter(|_| !hidden).and_then(|d| d.status.percent).map(|p| p as f32 / 100.0);
    let text = match d {
        Some(d) if icon.number => level(d, store),
        None if icon.number => "–".into(),
        _ => String::new(),
    };
    let mut g = Gauge::new(&icon.style, value, &text)
        .upright(icon.upright && icon.has_battery())
        .glyph(d.map_or("E83F", |d| store.glyph(&d.status)))
        .charging(d.is_some_and(|d| d.status.connected && d.status.charging && !d.status.fully_charged()))
        .dim(d.is_none_or(|d| d.status.asleep || !d.status.connected || old(d, store)));
    if let Some(c) = color(&icon.color, d, store) {
        g = g.color(&c);
    }
    if let Some(c) = color(&icon.glyph_color, d, store) {
        g = g.glyph_color(&c);
    }
    g
}
fn ago(t: u64) -> String {
    let m = now().saturating_sub(t) / 60;
    match m {
        _ if t == 0 => tr!("Not read yet").into(),
        0 => tr!("Read just now").into(),
        1..=59 => tf!("Read {0} min ago", m),
        60..=1439 => tf!("Read {0} h ago", m / 60),
        _ => tf!("Read {0} d ago", m / 1440),
    }
}
pub fn state(d: &Seen) -> String {
    let s = &d.status;
    if s.unsupported {
        return tr!("It doesn't say its battery level").into();
    }
    if !s.connected {
        return tf!("Not connected. {0}", ago(d.read));
    }
    if let Some(w) = s.battery_warning() {
        return w.into();
    }
    if s.asleep {
        tf!("Asleep. {0}", ago(d.read))
    } else if s.fully_charged() {
        tr!("Fully charged").into()
    } else if s.charging {
        tr!("Charging").into()
    } else if s.percent.is_none() && !s.level_text.is_empty() {
        tr!("It doesn't say its battery level").into()
    } else {
        ago(d.read)
    }
}
/// The key of a device may have its address in it.
fn item_id(key: &str) -> String {
    let h = key.bytes().fold(0xCBF29CE484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001B3));
    format!("d{h:x}")
}
fn row(d: &Seen, store: &Store) -> Item {
    let s = &d.status;
    let mut detail = state(d);
    if !s.detail.is_empty() {
        detail = format!("{} · {detail}", s.detail);
    }
    let look = Icon { style: "battery".into(), ..Icon::new(String::new(), &s.key) };
    Item::new(&item_id(&s.key), &store.name(s)).sub(&s.via).detail(&detail).glyph(store.glyph(s)).gauge(gauge(&look, Some(d), store))
}
fn content(icon: &Icon, store: &Store) -> Json {
    let links = |c: Content| c.link("refresh", tr!("Read again")).link("settings", tr!("Settings")).json();
    if icon.device.is_empty() {
        let mut c = Content::new(tr!("Batteries"));
        let (on, off): (Vec<&Seen>, Vec<&Seen>) = store.shown().into_iter().partition(|d| d.status.connected);
        if on.is_empty() && off.is_empty() {
            return links(c.message(tr!("No devices yet"), tr!("Wireless devices appear here when they are on and say their battery level.")));
        }
        if !on.is_empty() {
            c = c.section("", on.into_iter().map(|d| row(d, store)).collect());
        }
        if !off.is_empty() {
            c = c.section(tr!("Not connected"), off.into_iter().map(|d| row(d, store)).collect());
        }
        return links(c);
    }
    let Some(d) = shown_by(icon, store) else {
        return links(Content::new(tr!("Batteries")).message(tr!("This device wasn't found"), tr!("Choose another one in the settings.")));
    };
    let s = &d.status;
    let name = store.name(s);
    let mut signs = Hero::new(&name).sub(&state(d)).glyph(store.glyph(s)).sign(None, &level(d, store), tr!("Battery"));
    if !s.via.is_empty() {
        signs = signs.sign(None, &s.via, tr!("Connection"));
    }
    let mut c = Content::new(&name).hero(signs);
    if s.coarse {
        c = c.section("", vec![Item::new("rough", tr!("Approximate level")).glyph("E7BA").detail(tr!("This device doesn't say an exact percentage"))]);
    }
    let parts: Vec<Item> = s
        .batteries
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let text = b.percent.map_or("?".into(), |p| format!("{p}%"));
            Item::new(&format!("b{i}"), &b.name).gauge(Gauge::new("battery", b.percent.map(|p| p as f32 / 100.0), &text).charging(b.charging && !b.full))
        })
        .collect();
    if !parts.is_empty() {
        c = c.section("", parts);
    }
    if let Some(b) = second(icon, store) {
        c = c.section("", vec![row(b, store)]);
    }
    let mut more = vec![];
    if !s.detail.is_empty() {
        more.push(Item::new("detail", &s.detail));
    }
    if !s.note.is_empty() {
        more.push(Item::new("note", &s.note));
    }
    if s.millivolts > 0 {
        more.push(Item::new("mv", tr!("Voltage")).sub(&format!("{:.2} V", s.millivolts as f32 / 1000.0)));
    }
    if s.has_capacity && s.design_capacity_mwh > 0 {
        more.push(Item::new("cap", tr!("Capacity")).sub(&format!("{} / {} mWh", s.full_charge_capacity_mwh, s.design_capacity_mwh)));
    }
    if !more.is_empty() {
        c = c.section(tr!("Details"), more);
    }
    links(c)
}
fn tip(icon: &Icon, store: &Store) -> String {
    let of = |d: &Seen| format!("{}: {}\n{}", store.name(&d.status), level(d, store), state(d));
    match (shown_by(icon, store), second(icon, store)) {
        (Some(d), Some(b)) => format!("{}\n{}", of(d), of(b)),
        (Some(d), None) | (None, Some(d)) => of(d),
        _ => tr!("Battery Monitor").into(),
    }
}
/// The icons that are on the taskbar now.
fn icons(store: &Store) -> Vec<Icon> {
    // (one with two batteries stays while either is there)
    let on = |i: &Icon| [shown_by(i, store), second(i, store)].into_iter().flatten().any(|d| d.status.connected);
    store.icons.iter().filter(|i| !i.hide_off || on(i)).cloned().collect()
}
pub fn capabilities(store: &Store) -> Json {
    let panels = icons(store)
        .iter()
        .map(|i| {
            let d = shown_by(i, store);
            let title = if i.device.is_empty() { tr!("Batteries").to_string() } else { d.map_or(tr!("Battery").to_string(), |d| store.name(&d.status)) };
            Json::obj(vec![
                ("id", i.id.as_str().into()),
                ("title", title.into()),
                ("glyph", d.map_or("E83F", |d| store.glyph(&d.status)).into()),
                ("tip", tip(i, store).into()),
                ("place", "taskbar".into()),
                ("pinnable", true.into()),
                ("side", if i.left { "left" } else { "right" }.into()),
                ("displays", Json::Arr(i.displays.iter().map(|d| d.as_str().into()).collect())),
                ("gauge", gauge(i, d, store).0),
            ])
        })
        .collect();
    Json::obj(vec![("panels", Json::Arr(panels))])
}

// ---- warnings ----------------------------------------------------------------------------------

/// What was said already since the device was charged last.
#[derive(Default)]
struct Said {
    low: bool,
    critical: bool,
    emergency: bool,
    full: bool,
    last: Option<u8>,
    charging_blind: bool,
    saw_charging: bool,
}
enum Low {
    No,
    Low,
    Critical,
}
/// Each once per discharge: the level of the device, then 10% and 5%. Only for what was read right now;
/// charging, or 10 points above the level, allows them again.
fn low(s: &DeviceStatus, at: Option<u8>, tiers: bool, l: &mut Said) -> Low {
    let clear = |l: &mut Said| (l.low, l.critical, l.emergency) = (false, false, false);
    let Some(at) = at else {
        clear(l);
        return Low::No;
    };
    if !s.connected || s.asleep || s.power_pending() {
        return Low::No;
    }
    if s.on_external_power() || s.percent.is_some_and(|p| p > at.saturating_add(10)) {
        clear(l);
        return Low::No;
    }
    let Some(p) = s.percent else { return Low::No };
    if tiers && p <= 5 && !l.emergency {
        (l.low, l.critical, l.emergency) = (true, true, true);
        return Low::Critical;
    }
    if tiers && at > 10 && p <= 10 && !l.critical {
        (l.low, l.critical) = (true, true);
        return Low::Critical;
    }
    if p <= at && !l.low {
        l.low = true;
        return Low::Low;
    }
    Low::No
}
/// Once per charge, and only when it is seen becoming full.
fn full(s: &DeviceStatus, l: &mut Said) -> bool {
    if !s.connected || s.asleep {
        return false;
    }
    let Some(_) = s.percent else {
        l.charging_blind |= s.charging && !s.full;
        return false;
    };
    if s.power_pending() {
        return false;
    }
    if !s.on_external_power() {
        (l.full, l.charging_blind, l.saw_charging) = (false, false, false);
        return false;
    }
    let rose = l.last.is_some_and(|p| p < 100) || (s.full && l.charging_blind);
    l.charging_blind = false;
    if !s.fully_charged() {
        l.saw_charging = s.charge_known && s.charging;
        return false;
    }
    let tell = !l.full && if s.charge_known { l.saw_charging } else { rose };
    l.full = true;
    tell
}
fn warn(sh: &Shared, fresh: &[DeviceStatus], said: &mut BTreeMap<String, Said>) {
    let store = sh.store().clone();
    for s in fresh {
        if s.unsupported || store.prefs(&s.key).hidden {
            continue;
        }
        let l = said.entry(s.key.clone()).or_default();
        let name = store.name(s);
        let text = s.percent.map_or(String::new(), |_| reading(s, &store));
        match low(s, store.warn_at(&s.key), store.general.tiers, l) {
            Low::No => {}
            Low::Low => sh.host.toast(&tf!("{0}: low battery", name), &tf!("{0} left.", text), ""),
            Low::Critical => sh.host.toast(&tf!("{0}: battery critically low", name), &tf!("{0} left. Charge it now.", text), ""),
        }
        if full(s, l) && store.general.full {
            sh.host.toast(&tf!("{0}: fully charged", name), tr!("You can unplug it."), "");
        }
        if s.percent.is_some() {
            l.last = s.percent;
        }
    }
}

// ---- threads -----------------------------------------------------------------------------------

/// Reads the devices, again and again. A receiver appears before its device answers, so there are more readings right
/// after the start and after a device came.
pub fn read(sh: Arc<Shared>, rx: Receiver<Ask>) {
    const START: [u64; 3] = [3, 7, 15];
    const ARRIVAL: [u64; 4] = [3, 5, 10, 15];
    let mut soon: Vec<u64> = START.to_vec();
    let mut said = BTreeMap::new();
    let mut saved = 0;
    let dir = sh.store().dir.clone();
    let mut reader = reader::Reader::new(dir.clone());
    // the first reading shows each device at once: it takes long, and may not get to its end
    let mut first = true;
    let log = |level: &str, text: &str| log::write(&sh.host, &dir, level, text);
    {
        let (minutes, known, icons) = {
            let st = sh.store();
            (st.general.minutes, st.seen.len(), st.icons.len())
        };
        log("info", &format!("Battery Monitor {}, {}: reads every {minutes} min; {known} devices known, {icons} icons", env!("CARGO_PKG_VERSION"), log::windows()));
    }
    loop {
        let (known, minutes, g435) = {
            let st = sh.store();
            (st.seen.iter().map(|d| d.status.key.clone()).collect::<HashSet<_>>(), st.general.minutes, st.general.g435)
        };
        let done = reader.read(&known, g435, sh.host.setting("verbose") == "1", &log, &mut |s| {
            if first && s.retry_after_ms == 0 {
                sh.store().found(s);
                sh.tell(Msg::Read);
            }
        });
        first &= done.is_none();
        let finished = done.is_some();
        let mut list = done.unwrap_or_default();
        let mut wait = if soon.is_empty() { minutes as u64 * 60_000 } else { soon.remove(0) * 1000 };
        // a driver that wants to look again before it says anything
        list.retain(|s| {
            if s.retry_after_ms > 0 {
                wait = wait.min(s.retry_after_ms.max(500) as u64);
            }
            s.retry_after_ms == 0
        });
        warn(&sh, &list, &mut said);
        if finished {
            let mut st = sh.store();
            st.merge(list);
            if now() - saved > 300 {
                saved = now();
                st.save_seen();
            }
        }
        sh.tell(Msg::Read);
        match rx.recv_timeout(Duration::from_millis(wait)) {
            Ok(Ask::Now) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Ask::Arrival) => {
                log("debug", "a device came or went");
                // several come for one device
                std::thread::sleep(Duration::from_millis(1500));
                if soon.is_empty() {
                    soon = ARRIVAL.to_vec();
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
        while rx.try_recv().is_ok() {}
    }
}

/// Talks with Rusty Explorer; never waits for a device.
pub fn work(sh: Arc<Shared>, rx: Receiver<Msg>) {
    let mut open = BTreeSet::new();
    let mut caps = String::new();
    let mut sent: BTreeMap<String, String> = BTreeMap::new();
    let mut shown: BTreeMap<String, String> = BTreeMap::new();
    while let Ok(m) = rx.recv() {
        match m {
            Msg::Open(p) => {
                shown.remove(&p);
                open.insert(p);
                sh.read_now(Ask::Now);
            }
            Msg::Close(p) => {
                open.remove(&p);
            }
            Msg::Link(l) => match l.as_str() {
                "settings" => window::open(&sh),
                _ => sh.read_now(Ask::Now),
            },
            Msg::Read => {}
            Msg::Changed => sh.store().save(),
        }
        let store = sh.store().clone();
        let list = icons(&store);
        // the icons themselves: which there are and their names. A level that changed is sent on its own.
        let now: String = list.iter().map(|i| format!("{}\n{}\n{}\n", i.id, i.left, shown_by(i, &store).map_or(String::new(), |d| store.name(&d.status)))).collect();
        if now != caps {
            caps = now;
            sent.clear();
            sh.host.capabilities(capabilities(&store));
        }
        for i in &list {
            let (g, t) = (gauge(i, shown_by(i, &store), &store), tip(i, &store));
            let key = format!("{}{t}", g.0.to_string());
            if sent.get(&i.id) != Some(&key) {
                sent.insert(i.id.clone(), key);
                sh.host.panel_gauge(&i.id, g, &t);
            }
            if open.contains(&i.id) {
                let c = content(i, &store);
                let text = c.to_string();
                if shown.get(&i.id) != Some(&text) {
                    shown.insert(i.id.clone(), text);
                    sh.host.panel_update(&i.id, c);
                }
            }
        }
        let n = store.shown().iter().filter(|d| d.status.connected).count() as i64;
        sh.host.status(&tn!(n, "1 device connected", "{0} devices connected", n));
        window::news();
    }
}

// ---- devices that come and go ------------------------------------------------------------------

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
#[repr(C)]
struct Filter {
    size: u32,
    flags: u32,
    kind: u32,
    reserved: u32,
    /// A union as large as 200 characters, which starts with the class.
    class: Guid,
    rest: [u8; 384],
}
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Register_Notification(f: *const Filter, context: *mut c_void, callback: unsafe extern "system" fn(isize, *mut c_void, u32, *const c_void, u32) -> u32, h: *mut isize) -> u32;
}
unsafe extern "system" fn changed(_: isize, context: *mut c_void, _: u32, _: *const c_void, _: u32) -> u32 {
    (*(context as *const Shared)).read_now(Ask::Arrival);
    0
}
/// For as long as the process lives.
pub fn watch(sh: &Arc<Shared>) {
    // GUID_DEVINTERFACE_HID
    let class = Guid(0x4D1E55B2, 0xF16F, 0x11CF, [0x88, 0xCB, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30]);
    let f = Filter { size: std::mem::size_of::<Filter>() as u32, flags: 0, kind: 0, reserved: 0, class, rest: [0; 384] };
    let mut h = 0;
    unsafe { CM_Register_Notification(&f, Arc::into_raw(sh.clone()) as *mut c_void, changed, &mut h) };
}

/// Made-up devices, to see how everything looks: `--shot <folder>` also writes the panels, for
/// `rusty-explorer.exe --panel-shot`.
pub fn sample(host: Arc<Host>, dir: &std::path::Path) -> Arc<Shared> {
    use crate::model::{BatteryComponent, DeviceKind};
    let mut store = Store::load(&dir.to_string_lossy());
    let mut list = vec![];
    for (key, name, via, kind, percent, charging) in [
        ("logi:1", "Logitech G502 X", "2.4 GHz receiver", DeviceKind::Mouse, 72, false),
        ("razer:1", "Razer BlackWidow V3 Pro", "2.4 GHz receiver", DeviceKind::Keyboard, 38, false),
        ("steelseries:1", "SteelSeries Arctis Nova 7", "2.4 GHz receiver", DeviceKind::Headset, 12, false),
        ("xbox:1", "Xbox Wireless Controller", "Bluetooth", DeviceKind::Gamepad, 55, true),
        ("airpods:1", "AirPods Pro", "Bluetooth", DeviceKind::Headset, 80, false),
    ] {
        let mut s = DeviceStatus::new(key, name, via, kind);
        s.percent = Some(percent);
        s.charging = charging;
        list.push(s);
    }
    list[4].batteries = [("Left", 80), ("Right", 84), ("Case", 45)].map(|(n, p)| BatteryComponent { name: n.into(), percent: Some(p), charging: n == "Case", full: false }).to_vec();
    list[2].asleep = true;
    (list[3].coarse, list[3].level_text, list[3].percent) = (true, "Medium".into(), Some(60));
    let mut none = DeviceStatus::new("x:1", "Wireless mouse", "2.4 GHz receiver", DeviceKind::Mouse);
    none.unsupported = true;
    list.push(none);
    store.merge(list);
    if store.icons.len() < 2 {
        for (key, style, color) in [("logi:1", "battery", "auto"), ("razer:1", "bar", "brand"), ("xbox:1", "ring", "auto"), ("airpods:1", "outline", "#3B82F6"), ("steelseries:1", "inside", "auto"), ("logi:1", "inside", "auto"), ("logi:1", "battery", "auto"), ("airpods:1", "outline", "auto")] {
            store.add_icon(key);
            if let Some(i) = store.icons.last_mut() {
                (i.style, i.color) = (style.into(), color.into());
            }
        }
        // the last three stand up
        store.icons.iter_mut().rev().take(3).for_each(|i| i.upright = true);
        // two batteries in one
        for (style, upright) in [("inside", false), ("outline", false), ("battery", false), ("inside", true)] {
            store.add_icon("steelseries:1");
            if let Some(i) = store.icons.last_mut() {
                (i.style, i.second, i.upright) = (style.into(), "airpods:1".into(), upright);
            }
        }
    }
    for i in &store.icons {
        let _ = std::fs::write(dir.join(format!("panel-{}.json", i.id)), content(i, &store).to_string());
    }
    let (tx, ask) = (std::sync::mpsc::channel().0, std::sync::mpsc::channel().0);
    Arc::new(Shared { host, store: Mutex::new(store), tx: Mutex::new(tx), ask: Mutex::new(ask) })
}
