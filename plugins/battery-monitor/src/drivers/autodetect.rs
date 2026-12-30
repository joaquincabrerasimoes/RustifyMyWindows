// Auto-detect runs after dedicated drivers and the standard HID battery check.
// It queries only unclaimed products with an exact known collection layout.
// A foreign frame can keep a device awake or disrupt its HID channel.
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::hex4;

static AUTO_DETECT_ENABLED: AtomicBool = AtomicBool::new(false);
static STATE: OnceLock<Mutex<State>> = OnceLock::new();

#[derive(Default)]
struct Entry {
    confirmed: bool,
    misses: u32,
    next_try_seconds: u64,
    last_ask_seconds: u64,
}

#[derive(Default)]
struct Memory {
    entries: BTreeMap<String, Entry>,
    changed: bool,
}

impl Memory {
    fn should_try(&self, key: &str, now: u64) -> bool {
        self.entries
            .get(key)
            .is_none_or(|entry| entry.confirmed || now >= entry.next_try_seconds)
    }

    fn asked_recently(&self, key: &str, now: u64, interval: u64) -> bool {
        self.entries.get(key).is_some_and(|entry| {
            entry.last_ask_seconds != 0
                && now.wrapping_sub(entry.last_ask_seconds) < interval
        })
    }

    fn confirmed(&self, key: &str) -> bool {
        self.entries.get(key).is_some_and(|entry| entry.confirmed)
    }

    fn record(&mut self, key: &str, answered: bool, now: u64, keep_trying: bool) {
        let entry = self.entries.entry(key.to_owned()).or_default();
        entry.last_ask_seconds = now;
        if entry.confirmed {
            return;
        }
        if answered {
            *entry = Entry {
                confirmed: true,
                misses: 0,
                next_try_seconds: 0,
                last_ask_seconds: now,
            };
            self.changed = true;
        } else {
            entry.misses = entry.misses.saturating_add(1);
            // After six misses, an unpinned product is asked once an hour.
            // A levelless answer stays pinned and is asked every 20 minutes.
            let delay = if !keep_trying && entry.misses >= 6 {
                3600
            } else {
                match entry.misses.min(5) {
                    0..=2 => 0,
                    3 => 300,
                    4 => 600,
                    _ => 1200,
                }
            };
            entry.next_try_seconds = now.saturating_add(delay);
        }
    }

    fn reset_ask_time_for_absent(&mut self, present: &HashSet<(u16, u16)>) {
        for (key, entry) in &mut self.entries {
            let mut parts = key.rsplit(':');
            let pid = parts.next().and_then(|part| u16::from_str_radix(part, 16).ok());
            let vid = parts.next().and_then(|part| u16::from_str_radix(part, 16).ok());
            if let (Some(vid), Some(pid)) = (vid, pid) {
                if !present.contains(&(vid, pid)) {
                    entry.last_ask_seconds = 0;
                }
            }
        }
    }

    fn parse(&mut self, text: &str) {
        for line in text.lines() {
            let mut fields = line.split_whitespace();
            let Some(key) = fields.next() else { continue };
            let confirmed = fields.next().and_then(|s| s.parse::<i32>().ok());
            let misses = fields.next().and_then(|s| s.parse::<i32>().ok());
            let next = fields.next().and_then(|s| s.parse::<u64>().ok());
            if !key.is_empty()
                && confirmed.is_some_and(|value| value != 0)
                && misses.is_some()
                && next.is_some()
            {
                self.entries.insert(
                    key.to_owned(),
                    Entry {
                        confirmed: true,
                        ..Entry::default()
                    },
                );
            }
        }
    }

    fn serialize(&self) -> String {
        let mut text = String::new();
        for (key, entry) in &self.entries {
            if entry.confirmed {
                text.push_str(key);
                text.push_str("\t1\t0\t0\n");
            }
        }
        text
    }
}

#[derive(Default)]
struct State {
    memory: Memory,
    last_status: BTreeMap<(u16, u16), DeviceStatus>,
    pinned: BTreeMap<(u16, u16), usize>,
    loaded: bool,
}

struct FamilySpec {
    label: &'static str,
    name: &'static str,
    default_kind: DeviceKind,
    matches: fn(&HidColl) -> bool,
    read: fn(&HidColl, &mut DeviceStatus) -> bool,
    excludes: fn(u16, u16) -> bool,
}

fn no_exclusion(_: u16, _: u16) -> bool {
    false
}

fn not_compx(vid: u16, pid: u16) -> bool {
    crate::drivers::kysona_not_compx::is_not_compx(vid, pid)
}

fn blk_skips_other(vid: u16, pid: u16) -> bool {
    vid == 0x36F9
        || (vid == 0x10D6 && matches!(pid, 0x4801 | 0x4802 | 0x0016 | 0xB011))
}

fn evision_skips_other(vid: u16, pid: u16) -> bool {
    vid == 0x046A || vid == 0x38EE || (vid == 0x320F && matches!(pid, 0x22A0 | 0x22BA))
}

fn race_is_other_vendor(vid: u16, _: u16) -> bool {
    matches!(vid, 0x413C | 0x03F0 | 0x0951)
}

fn compx_layout(c: &HidColl) -> bool {
    c.page == 0xFF02 && c.usage == 0x0002 && c.in_len == 17 && c.out_len == 17
}
fn bitmouse_layout(c: &HidColl) -> bool {
    c.page == 0xFF05 && c.usage == 0x0001 && c.in_len == 64 && c.out_len == 64
}
fn semico_layout(c: &HidColl) -> bool {
    c.iface == 0 && c.page == 0xFF02 && c.usage == 0x0002 && c.in_len == 65 && c.out_len == 65
}
fn telink_layout(c: &HidColl) -> bool {
    c.page == 0x008C && c.usage == 0x0001 && c.in_len == 33 && c.out_len == 33 && c.feat_len == 1001
}
fn sinowealth_layout(c: &HidColl) -> bool {
    c.iface == 1 && c.page == 0xFF00 && c.usage == 0x0001 && c.feat_len == 8
        && c.in_len == 0 && c.out_len == 0
}
fn evision_layout(c: &HidColl) -> bool {
    c.page == 0xFF1C && c.usage == 0x0092 && c.in_len == 64 && c.out_len == 64
}
fn nuphy_layout(c: &HidColl) -> bool {
    c.vid == 0x19F5 && c.page == 0x0001 && c.usage == 0x0000
        && c.in_len == 65 && c.out_len == 65 && c.feat_len == 0
}
fn launcher_layout(c: &HidColl) -> bool {
    c.page == 0xFF0A && c.usage == 0x0001 && c.in_len == 65 && c.out_len == 65
}
fn icarus_layout(c: &HidColl) -> bool {
    c.page == 0xFFB2 && c.usage == 0x0001 && c.in_len == 64 && c.out_len == 64
}
fn cbmouse_layout(c: &HidColl) -> bool {
    c.page == 0xFF02 && c.usage == 0x0000 && c.in_len == 33 && c.out_len == 33
}
fn blk_layout(c: &HidColl) -> bool {
    c.page == 0xFF90 && c.usage == 0x0001 && c.in_len == c.out_len
        && matches!(c.in_len, 64 | 65) && c.feat_len == 0
}
fn xiberia_layout(c: &HidColl) -> bool {
    // VID gates BLK and XIBERIA, which share FF90:0001.
    c.vid == 0x36F9 && matches!(c.page, 0xFF90 | 0xFF82)
        && c.usage == 0x0001 && c.in_len == 64 && c.out_len == 64
}
fn race_layout(c: &HidColl) -> bool {
    c.page == 0xFF13 && c.usage == 0x0001 && c.in_len == 62 && c.out_len == 62
}
fn raigor_layout(c: &HidColl) -> bool {
    c.page == 0xFFB5 && c.usage == 0x0001 && c.in_len == 8 && c.out_len == 8
}
fn drivercore_layout(c: &HidColl) -> bool {
    c.page == 0xFFFF && c.usage == 0x0000 && c.in_len == 0
        && c.out_len == 0 && c.feat_len == 65
}
fn nordic_layout(c: &HidColl) -> bool {
    c.page == 0xFFA0 && c.usage == 0x0001 && c.in_len == 0
        && c.out_len == 0 && c.feat_len == 74
}
fn yjx_layout(c: &HidColl) -> bool {
    c.page == 0xFF01 && c.usage == 0x0010 && c.in_len == 65 && c.out_len == 65
}
fn holtek_layout(c: &HidColl) -> bool {
    c.page == 0xFF10 && c.usage == 0x0001 && c.in_len == 65
        && c.out_len == 65 && c.feat_len == 9
}

fn read_compx(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some(dev) = HidDev::open(c) else { return false };
    let mut answered = false;
    if let Some(reply) = crate::drivers::kysona::kysona_query(&dev, 0x03) {
        answered = true;
        if let Some(&online) = reply.get(6) {
            status.connected = online != 0;
        }
    }
    if !answered || status.connected {
        if let Some(reply) = crate::drivers::kysona::kysona_query(&dev, 0x04) {
            answered = true;
            status.connected = true;
            if let Some(&level) = reply.get(6) {
                if level <= 100 {
                    status.percent = Some(level);
                }
            }
            if let Some(&charging) = reply.get(7) {
                status.charging = charging != 0;
            }
            if let (Some(&high), Some(&low)) = (reply.get(8), reply.get(9)) {
                status.millivolts = (u16::from(high) << 8) | u16::from(low);
            }
        } else if answered && status.connected {
            status.asleep = true;
        }
    }
    answered
}

fn read_raigor(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some(dev) = HidDev::open(c) else { return false };
    let Some(percent) = crate::drivers::raigor::raigor_query_battery(&dev) else { return false };
    status.percent = Some(percent);
    true
}

fn read_nordic(c: &HidColl, status: &mut DeviceStatus) -> bool {
    HidDev::open_feature_only(c).is_some_and(|dev| {
        crate::drivers::sprime::nordic_status_read(&dev, false, status)
    })
}

fn read_blk(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let reading = crate::drivers::mchose_v9pro::blk_query(c);
    if !reading.answered {
        return false;
    }
    if reading.off {
        status.asleep = true;
    } else {
        status.percent = reading.percent;
        status.charging = reading.charging;
        status.full = reading.full;
    }
    true
}

fn read_race(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some(percent) = crate::drivers::endorfy::race_read_level(c) else { return false };
    status.percent = Some(percent);
    true
}

fn read_xiberia(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some((percent, charging)) = crate::drivers::headset_chips::xiberia_query_battery(c) else {
        return false;
    };
    status.percent = Some(percent);
    status.charging = charging;
    true
}

fn read_nuphy(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some((percent, charging)) = crate::drivers::nuphy::nuphy_query_battery(c) else {
        return false;
    };
    status.percent = Some(percent);
    status.charging = charging;
    true
}

fn read_launcher(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some((percent, charging)) = crate::drivers::darmoshark::launcher_read_battery(c) else {
        return false;
    };
    status.percent = Some(percent);
    status.charging = charging;
    true
}

fn read_cbmouse(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some((percent, charging)) = crate::drivers::aula::cbmouse_read_battery(c) else {
        return false;
    };
    status.percent = Some(percent);
    status.charging = charging;
    true
}

fn read_holtek(c: &HidColl, status: &mut DeviceStatus) -> bool {
    HidDev::open(c).is_some_and(|dev| {
        crate::drivers::atk_bitmouse::holtek_query_battery(&dev, status)
    })
}

fn read_icarus(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some(percent) = crate::drivers::pressplay_icarus::icarus_query_battery(c) else {
        return false;
    };
    status.percent = Some(percent);
    true
}

fn read_sinowealth(c: &HidColl, status: &mut DeviceStatus) -> bool {
    HidDev::open_feature_only(c).is_some_and(|dev| {
        crate::drivers::sinowealth_receiver::sinowealth_query(&dev, status)
    })
}

fn read_bitmouse(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some(dev) = HidDev::open(c) else { return false };
    let Some(level) = crate::drivers::atk_bitmouse::bitmouse_query(&dev, 0x07) else {
        return false;
    };
    if !(1..=100).contains(&level) {
        return false;
    }
    status.percent = Some(level);
    status.charging = crate::drivers::atk_bitmouse::bitmouse_query(&dev, 0x0F) == Some(1);
    true
}

fn read_semico(c: &HidColl, status: &mut DeviceStatus) -> bool {
    HidDev::open(c).is_some_and(|dev| crate::drivers::semico::semico_query(&dev, status))
}

fn read_telink(c: &HidColl, status: &mut DeviceStatus) -> bool {
    crate::drivers::machenike::telink_status_read(c, c.vid, status)
}

fn read_yjx(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some((percent, charging)) = crate::drivers::mchose_g3::mchose_g3_query(c) else {
        return false;
    };
    status.percent = Some(percent);
    status.charging = charging;
    true
}

fn read_evision(c: &HidColl, status: &mut DeviceStatus) -> bool {
    HidDev::open(c).is_some_and(|dev| {
        crate::drivers::endorfy::evision_read_battery(&dev, status)
    })
}

fn read_drivercore(c: &HidColl, status: &mut DeviceStatus) -> bool {
    let Some(dev) = HidDev::open_feature_only(c) else { return false };
    let Some((percent, charging)) = crate::drivers::lamzu::driver_core_read(&dev) else {
        return false;
    };
    status.connected = percent > 0; // Zero means the dongle has no mouse.
    if percent > 0 {
        status.percent = Some(percent);
    }
    status.charging = charging;
    true
}

static FAMILIES: [FamilySpec; 18] = [
    FamilySpec { label: "Compx", name: "compx", default_kind: DeviceKind::Mouse, matches: compx_layout, read: read_compx, excludes: not_compx },
    FamilySpec { label: "ATK BitMouse", name: "bitmouse", default_kind: DeviceKind::Mouse, matches: bitmouse_layout, read: read_bitmouse, excludes: no_exclusion },
    FamilySpec { label: "Semico", name: "semico", default_kind: DeviceKind::Keyboard, matches: semico_layout, read: read_semico, excludes: not_compx },
    FamilySpec { label: "Telink", name: "telink", default_kind: DeviceKind::Mouse, matches: telink_layout, read: read_telink, excludes: no_exclusion },
    FamilySpec { label: "Sinowealth", name: "sinowealth", default_kind: DeviceKind::Mouse, matches: sinowealth_layout, read: read_sinowealth, excludes: no_exclusion },
    FamilySpec { label: "EVision", name: "evision", default_kind: DeviceKind::Keyboard, matches: evision_layout, read: read_evision, excludes: evision_skips_other },
    FamilySpec { label: "NuPhy", name: "nuphy", default_kind: DeviceKind::Keyboard, matches: nuphy_layout, read: read_nuphy, excludes: no_exclusion },
    FamilySpec { label: "Launcher", name: "launcher", default_kind: DeviceKind::Mouse, matches: launcher_layout, read: read_launcher, excludes: no_exclusion },
    FamilySpec { label: "ICARUS", name: "icarus", default_kind: DeviceKind::Mouse, matches: icarus_layout, read: read_icarus, excludes: no_exclusion },
    FamilySpec { label: "CBMouse", name: "cbmouse", default_kind: DeviceKind::Mouse, matches: cbmouse_layout, read: read_cbmouse, excludes: no_exclusion },
    FamilySpec { label: "BLK", name: "blk", default_kind: DeviceKind::Headset, matches: blk_layout, read: read_blk, excludes: blk_skips_other },
    FamilySpec { label: "XIBERIA", name: "xiberia", default_kind: DeviceKind::Headset, matches: xiberia_layout, read: read_xiberia, excludes: no_exclusion },
    FamilySpec { label: "Airoha RACE", name: "race", default_kind: DeviceKind::Headset, matches: race_layout, read: read_race, excludes: race_is_other_vendor },
    FamilySpec { label: "Raigor", name: "raigor", default_kind: DeviceKind::Mouse, matches: raigor_layout, read: read_raigor, excludes: no_exclusion },
    FamilySpec { label: "DriverCore", name: "drivercore", default_kind: DeviceKind::Mouse, matches: drivercore_layout, read: read_drivercore, excludes: no_exclusion },
    FamilySpec { label: "Nordic status", name: "nordic", default_kind: DeviceKind::Mouse, matches: nordic_layout, read: read_nordic, excludes: no_exclusion },
    FamilySpec { label: "YJX", name: "yjx", default_kind: DeviceKind::Mouse, matches: yjx_layout, read: read_yjx, excludes: no_exclusion },
    FamilySpec { label: "ATK Holtek", name: "holtek", default_kind: DeviceKind::Mouse, matches: holtek_layout, read: read_holtek, excludes: no_exclusion },
];

fn never_probe(vid: u16, pid: u16) -> bool {
    matches!(vid, 0x054C | 0x045E | 0x057E)
        || matches!(
            (vid, pid),
            (0x0ECB, 0x20D9)
                | (0x03F0, 0x0D93)
                | (0x3554, 0xFA09)
                | (0x3554, 0xFB40)
                | (0x1915, 0xAC0B)
        )
}

fn looks_like_bootloader(name: &str) -> bool {
    let lower = name.to_lowercase();
    if ["boot", "dfu", "firmware", "upgrade", "updater"]
        .iter()
        .any(|part| lower.contains(part))
    {
        return true;
    }
    for word in ["isp", "ota"] {
        for (start, _) in lower.match_indices(word) {
            let before = lower[..start].chars().next_back();
            let after = lower[start + word.len()..].chars().next();
            if before.is_none_or(|ch| !ch.is_alphanumeric())
                && after.is_none_or(|ch| !ch.is_alphanumeric())
            {
                return true;
            }
        }
    }
    false
}

fn family_key(spec: &FamilySpec, vid: u16, pid: u16) -> String {
    format!("{}:{vid:04X}:{pid:04X}", spec.name)
}

fn memory_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let folder = PathBuf::from(base).join("WirelessBattery");
    let _ = fs::create_dir(&folder);
    Some(folder.join("autodetect2.tsv"))
}

fn load_memory(memory: &mut Memory) {
    if let Some(path) = memory_path() {
        if let Ok(bytes) = fs::read(path) {
            memory.parse(&String::from_utf8_lossy(&bytes));
        }
    }
}

fn save_memory(memory: &mut Memory) {
    if let Some(path) = memory_path() {
        if fs::write(path, memory.serialize()).is_ok() {
            memory.changed = false;
        }
    }
}

pub fn poll_auto_detect(ctx: &mut PollContext) {
    if !AUTO_DETECT_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let mut state = STATE
        .get_or_init(|| Mutex::new(State::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !state.loaded {
        load_memory(&mut state.memory);
        state.loaded = true;
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let present: HashSet<(u16, u16)> = ctx.colls.iter().map(|c| (c.vid, c.pid)).collect();
    state.memory.reset_ask_time_for_absent(&present);
    state.last_status.retain(|product, _| present.contains(product));

    // The first collection of each product is enough to identify a candidate.
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for c in &ctx.colls {
        let product = (c.vid, c.pid);
        if ctx.is_claimed(c.vid, c.pid)
            || never_probe(c.vid, c.pid)
            || ctx.looked_up(c.vid, c.pid)
            || !seen.insert(product)
        {
            continue;
        }
        if FAMILIES.iter().any(|spec| {
            !(spec.excludes)(c.vid, c.pid)
                && state.memory.should_try(&family_key(spec, c.vid, c.pid), now)
                && !ctx.find(c.vid, c.pid, spec.matches).is_empty()
        }) {
            candidates.push(c.clone());
        }
    }
    if candidates.is_empty() {
        return;
    }

    let reported: HashSet<String> = ctx
        .colls
        .iter()
        .filter(|c| ctx.is_claimed(c.vid, c.pid))
        .map(|c| crate::drivers::generic::hid_container(&c.path))
        .collect();

    for first in candidates {
        let (vid, pid) = (first.vid, first.pid);
        let product = (vid, pid);
        let container = crate::drivers::generic::hid_container(&first.path);
        if ctx.bt_containers.contains(&container) || reported.contains(&container) {
            continue;
        }

        let mut name = String::new();
        for other in &ctx.colls {
            if name.is_empty() && other.vid == vid && other.pid == pid {
                name = hid::hid_product(other);
            }
        }
        if looks_like_bootloader(&name) {
            continue;
        }

        let known = FAMILIES.iter().enumerate().filter_map(|(index, spec)| {
            (state.memory.confirmed(&family_key(spec, vid, pid))
                && !(spec.excludes)(vid, pid))
                .then_some(index)
        }).last();
        let pinned = state.pinned.get(&product).copied();
        let mut used = None;

        for (index, spec) in FAMILIES.iter().enumerate() {
            if known.is_some_and(|known_index| known_index != index)
                || pinned.is_some_and(|pinned_index| pinned_index != index)
                || (spec.excludes)(vid, pid)
            {
                continue;
            }
            let matching: Vec<HidColl> = ctx
                .find(vid, pid, spec.matches)
                .into_iter()
                .cloned()
                .collect();
            if matching.is_empty() {
                continue;
            }
            let key = family_key(spec, vid, pid);
            if !state.memory.should_try(&key, now) {
                continue;
            }

            // EVision follows the keyboard driver's ten-minute pacing.
            if spec.name == "evision" && state.memory.asked_recently(&key, now, 600) {
                if let Some(cached) = state.last_status.get(&product) {
                    ctx.add(cached.clone(), vid, pid);
                } else if known.is_some() {
                    ctx.claim(vid, pid);
                }
                break;
            }

            let mut status = DeviceStatus::new("", "", "", DeviceKind::Other);
            let mut answered = false;
            for collection in &matching {
                answered = (spec.read)(collection, &mut status);
                if answered {
                    break;
                }
            }
            // A levelless reply pins its family without confirming a battery level.
            let levelless = !status.connected
                || status.asleep
                || !matches!(status.percent, Some(1..=100));
            if answered && known.is_none() && levelless {
                state.last_status.remove(&product);
                state.pinned.insert(product, index);
                state.memory.record(&key, false, now, true);
                break;
            }

            state.memory.record(&key, answered, now, pinned.is_some());
            if !answered {
                state.last_status.remove(&product);
                if known.is_some() {
                    ctx.claim(vid, pid);
                }
            }
            if answered && !status.connected {
                state.last_status.remove(&product);
                ctx.claim(vid, pid);
                answered = false;
            }
            if answered {
                used = Some((index, status));
                break;
            }
        }

        let Some((index, mut status)) = used else { continue };
        let spec = &FAMILIES[index];
        status.key = format!("auto:{}:{}:{}", spec.name, hex4(vid), hex4(pid));
        let generic = name.to_lowercase();
        status.name = if name.is_empty()
            || generic.contains("receiver")
            || generic.contains("dongle")
        {
            format!(
                "{} ({}:{})",
                if name.is_empty() { tr!("Wireless device") } else { &name },
                hex4(vid),
                hex4(pid)
            )
        } else {
            name
        };
        status.kind = if spec.default_kind == DeviceKind::Mouse {
            hid::kind_from_collections(&ctx.colls, vid, pid)
        } else {
            spec.default_kind
        };
        if status.kind == DeviceKind::Other {
            status.kind = spec.default_kind;
        }
        status.via = "2.4 GHz receiver".to_owned();
        status.detail = tf!("Auto-detected ({0} protocol)", spec.label);
        status.grace_sec = 1800;
        state.last_status.insert(product, status.clone());
        ctx.add(status, vid, pid);
    }

    if state.memory.changed {
        save_memory(&mut state.memory);
    }
}
