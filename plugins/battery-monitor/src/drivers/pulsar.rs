// Pulsar X2 V3, X2 V3 eS, Feinmann FO1, ZYWOO, and shared Sonix receivers.
// Sonix protocol: github.com/darthsoup/PulsarBattery and
// github.com/bluesceada/pulsar-mouse-linux.
// Feinmann FO1 capture: github.com/packerlschupfer/pulsar-mouse-linux.
// PRO Dongle B4 captures: github.com/krisgfx9/Wireless-Device-Battery-Monitor/issues/911.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const VID: u16 = 0x3710;
const ONE_K_PID: u16 = 0x5402;
const ONE_K_DEADLINE_MS: u64 = 1000;
const ONE_K_POLL_MS: u64 = 10;
const ONE_K_STALE_POLLS: u32 = 5;
const ONE_K_STALE_RESENDS: u32 = 2;
const ONE_K_RESEND_ROOM_MS: u64 = 350;

struct Product {
    pid: u16,
    cable: bool,
    name: Option<&'static str>,
}

const PRODUCTS: [Product; 7] = [
    Product { pid: 0x3402, cable: true, name: Some("Pulsar X2 V3") },
    Product { pid: 0x3406, cable: true, name: Some("Pulsar X2 V3 eS") },
    Product { pid: 0x5402, cable: false, name: None },
    Product { pid: 0x5403, cable: false, name: None },
    Product { pid: 0x5404, cable: false, name: Some("Pulsar Feinmann FO1") },
    Product { pid: 0x7401, cable: true, name: None },
    Product { pid: 0x5405, cable: false, name: None },
];

#[derive(Default)]
struct B4State {
    devices: BTreeMap<Vec<u16>, HidDev>,
    known_products: BTreeSet<u16>,
}

static B4_STATE: OnceLock<Mutex<B4State>> = OnceLock::new();

fn b4_state() -> &'static Mutex<B4State> {
    B4_STATE.get_or_init(|| Mutex::new(B4State::default()))
}

fn decode_b4_battery(report: &[u8]) -> Option<(u8, bool)> {
    match (
        report.first(),
        report.get(1),
        report.get(5),
        report.get(6),
    ) {
        (Some(&0xB4), Some(&percent), Some(&0x40), Some(&power))
            if percent <= 100 && power <= 1 =>
        {
            Some((percent, power != 0))
        }
        _ => None,
    }
}

// A zeroed B4 output report requests status; it does not change settings.
fn query_b4_battery(dev: &HidDev) -> Option<(u8, bool)> {
    let deadline = tick_ms().saturating_add(1000);
    let mut request = [0u8; 65];
    request[1] = 0xB4;

    let result = dev.write_and_read_result(&request, 1000);
    if !result.write_succeeded {
        return None;
    }

    let mut report = result.response;
    for _ in 0..5 {
        if let Some(reading) = report.as_deref().and_then(decode_b4_battery) {
            return Some(reading);
        }
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        report = dev.read((deadline - now).min(50) as u32);
    }
    None
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Reply {
    Battery,
    Offline,
    None,
}

fn sonix_request(cat: u8, reg: u8, sub: u8) -> [u8; 65] {
    let mut request = [0u8; 65];
    request[2] = cat;
    request[3] = reg;
    request[4] = sub;
    let sum: u16 = request[1..63].iter().map(|&byte| u16::from(byte)).sum();
    request[63] = sum as u8;
    request[64] = (sum >> 8) as u8;
    request
}

fn query(dev: &HidDev, cat: u8, reg: u8, sub: u8) -> (Reply, Vec<u8>) {
    let request = sonix_request(cat, reg, sub);
    let mut saw_offline = false;

    for _ in 0..3 {
        if !dev.set_feature(&request) {
            return (Reply::None, Vec::new());
        }
        for _ in 0..6 {
            sleep_ms(50);
            let Some(report) = dev.get_feature(0) else {
                return (Reply::None, Vec::new());
            };
            if report.len() < 65 {
                return (Reply::None, Vec::new());
            }
            if report.get(2..5) != Some(&request[2..5]) {
                continue;
            }
            if report.get(1) == Some(&0x01) {
                return (Reply::Battery, report[1..].to_vec());
            }
            // 02 and 05 can both be pending. Only the last matching status matters.
            saw_offline = report.get(1) == Some(&0x05);
        }
    }

    (
        if saw_offline { Reply::Offline } else { Reply::None },
        Vec::new(),
    )
}

fn read_battery(dev: &HidDev) -> (Reply, Option<u8>) {
    let (reply, packet) = query(dev, 0x08, 0x81, 0x01);
    if reply != Reply::Battery {
        return (reply, None);
    }
    match packet.get(6).copied().filter(|&percent| percent <= 100) {
        Some(percent) => (Reply::Battery, Some(percent)),
        None => (Reply::None, None),
    }
}

fn paired_mouse_name(vid: u16, pid: u16) -> Option<&'static str> {
    if vid != VID {
        return None;
    }
    match pid {
        0x3401 => Some("Pulsar Xlite v4"),
        0x3409 => Some("Pulsar X3"),
        _ => None,
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Link {
    Ok,
    NoLink,
    NoReply,
    IoError,
}

fn echoes(report: &[u8], request: &[u8]) -> bool {
    report.get(2..5).is_some_and(|echo| request.get(2..5) == Some(echo))
}

struct OneKDongle<'a> {
    dev: &'a HidDev,
    deadline: u64,
    previous: Vec<u8>,
    idle: bool,
}

impl<'a> OneKDongle<'a> {
    fn new(dev: &'a HidDev, deadline: u64) -> Self {
        Self {
            dev,
            deadline,
            previous: Vec::new(),
            idle: false,
        }
    }

    fn read(&mut self, cat: u8, reg: u8, sub: u8) -> (Link, Vec<u8>) {
        let request = sonix_request(cat, reg, sub);
        let previous = std::mem::replace(&mut self.previous, request.to_vec());

        // An earlier request may still be pending in the dongle. Do not send over 02.
        if !self.idle {
            loop {
                let Some(report) = self.dev.get_feature(0) else {
                    return (Link::IoError, Vec::new());
                };
                if report.len() < 65 {
                    return (Link::IoError, Vec::new());
                }
                if report.get(1) != Some(&0x02) {
                    break;
                }
                if tick_ms() >= self.deadline {
                    return (Link::NoReply, Vec::new());
                }
                sleep_ms(ONE_K_POLL_MS);
            }
        }

        self.idle = false;
        if !self.dev.set_feature(&request) {
            return (Link::IoError, Vec::new());
        }

        let mut sends = 1u32;
        let mut stale = 0u32;
        let mut shown = false;
        loop {
            let Some(report) = self.dev.get_feature(0) else {
                return (Link::IoError, Vec::new());
            };
            if report.len() < 65 {
                return (Link::IoError, Vec::new());
            }

            if echoes(&report, &request) {
                stale = 0;
                match report.get(1) {
                    Some(&0x01) => {
                        self.idle = true;
                        return (Link::Ok, report[1..].to_vec());
                    }
                    Some(&0x05) => {
                        self.idle = true;
                        return (Link::NoLink, Vec::new());
                    }
                    _ => {
                        // A pending request is never resent.
                        shown = true;
                    }
                }
            } else if report.get(1) == Some(&0x01)
                && (shown || echoes(&report, &previous))
            {
                stale += 1;
                if stale >= ONE_K_STALE_POLLS
                    && sends <= ONE_K_STALE_RESENDS
                    && tick_ms().saturating_add(ONE_K_RESEND_ROOM_MS) < self.deadline
                {
                    if !self.dev.set_feature(&request) {
                        return (Link::IoError, Vec::new());
                    }
                    sends += 1;
                    stale = 0;
                }
            } else {
                stale = 0;
            }

            if tick_ms() >= self.deadline {
                return (Link::NoReply, Vec::new());
            }
            sleep_ms(ONE_K_POLL_MS);
        }
    }
}

fn poll_one_k(ctx: &mut PollContext) {
    if !ctx.colls.iter().any(|coll| coll.vid == VID && coll.pid == ONE_K_PID) {
        return;
    }

    // Claim it even when silent: the Kysona report 08 probe must not reach this dongle.
    ctx.claim(VID, ONE_K_PID);
    let collections = ctx
        .find(VID, ONE_K_PID, |coll| {
            coll.iface == 3
                && coll.page == 0xFFFF
                && coll.usage == 0x0001
                && coll.feat_len == 65
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        let Some(dev) = HidDev::open_feature_only(&coll) else {
            continue;
        };
        let mut dongle = OneKDongle::new(&dev, tick_ms().saturating_add(ONE_K_DEADLINE_MS));
        let (battery_link, packet) = dongle.read(0x08, 0x81, 0x01);
        if battery_link == Link::IoError {
            continue;
        }

        let mut status = DeviceStatus::new(
            &format!("pulsar:{}", hex4(ONE_K_PID)),
            "Pulsar wireless mouse",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        status.grace_sec = 1800;

        if battery_link == Link::Ok {
            match packet.get(6).copied() {
                Some(percent @ 1..=100) => {
                    status.percent = Some(percent);
                    let (link, charging_packet) = dongle.read(0x08, 0x83, 0x01);
                    if link == Link::Ok {
                        status.charging = charging_packet.get(6) == Some(&1);
                    }
                }
                _ => status.connected = false,
            }
        } else {
            status.asleep = true;
        }

        // The dongle can identify its paired mouse while that mouse sleeps.
        if battery_link != Link::NoReply {
            let (link, identity) = dongle.read(0x01, 0x84, 0x04);
            if link == Link::Ok {
                if let Some(bytes) = identity.get(6..10) {
                    let vid = u16::from_le_bytes([bytes[0], bytes[1]]);
                    let pid = u16::from_le_bytes([bytes[2], bytes[3]]);
                    if let Some(name) = paired_mouse_name(vid, pid) {
                        status.name = name.to_string();
                    }
                }
            }
        }

        ctx.add(status, VID, ONE_K_PID);
        break;
    }
}

pub fn poll_pulsar(ctx: &mut PollContext) {
    let mut present_b4_devices = BTreeSet::new();
    let enumerated_b4_products = ctx
        .colls
        .iter()
        .filter(|coll| coll.vid == VID && (coll.pid == 0x5405 || coll.pid == 0x7401))
        .map(|coll| coll.pid)
        .collect::<BTreeSet<_>>();
    let mut b4 = b4_state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    for product in PRODUCTS {
        if ctx.is_claimed(VID, product.pid) {
            continue;
        }
        if product.pid == ONE_K_PID {
            poll_one_k(ctx);
            continue;
        }

        if product.pid == 0x5405 || product.pid == 0x7401 {
            let direct_mouse = product.pid == 0x7401;
            let mut matching_collection = false;
            let mut reported = false;
            let collections = ctx
                .find(VID, product.pid, |coll| {
                    coll.page == 0x0001
                        && coll.usage == 0x0000
                        && coll.in_len == 65
                        && coll.out_len == 65
                })
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();

            for coll in collections {
                matching_collection = true;
                present_b4_devices.insert(coll.path.clone());
                if !b4.devices.contains_key(&coll.path) {
                    let Some(dev) = HidDev::open(&coll) else {
                        continue;
                    };
                    b4.devices.insert(coll.path.clone(), dev);
                }

                let reading = b4.devices.get(&coll.path).and_then(query_b4_battery);
                let Some((percent, charging)) = reading else {
                    b4.devices.remove(&coll.path);
                    continue;
                };
                b4.known_products.insert(product.pid);

                let product_name = if direct_mouse {
                    hid::hid_product(&coll)
                } else {
                    String::new()
                };
                let name = if product_name.is_empty() {
                    "Pulsar wireless mouse"
                } else {
                    &product_name
                };
                let via = if direct_mouse { "USB cable" } else { "2.4 GHz receiver" };
                let mut status = DeviceStatus::new(
                    &format!("pulsar:{}", hex4(product.pid)),
                    name,
                    via,
                    DeviceKind::Mouse,
                );
                status.percent = Some(percent);
                status.charging = charging;
                status.grace_sec = 1800;
                ctx.add(status, VID, product.pid);
                reported = true;
                break;
            }

            if matching_collection
                && !reported
                && !direct_mouse
                && b4.known_products.contains(&product.pid)
            {
                let mut status = DeviceStatus::new(
                    &format!("pulsar:{}", hex4(product.pid)),
                    "Pulsar wireless mouse",
                    "2.4 GHz receiver",
                    DeviceKind::Mouse,
                );
                status.asleep = true;
                status.grace_sec = 1800;
                ctx.add(status, VID, product.pid);
            }
            continue;
        }

        let mut collections = ctx
            .find(VID, product.pid, |coll| {
                if coll.feat_len < 65 {
                    return false;
                }
                if product.pid != 0x5404 {
                    return true;
                }
                // FO1 has two FFFF collections; interface 3 is its control channel.
                coll.iface == 3
                    && coll.page == 0xFFFF
                    && coll.usage == 0x0001
                    && coll.in_len == 65
                    && coll.out_len == 65
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        collections.sort_by(|a, b| b.iface.cmp(&a.iface));

        for coll in collections {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let (reply, percent) = read_battery(&dev);
            if reply == Reply::None {
                continue;
            }

            let mut status = DeviceStatus::new(
                &format!("pulsar:{}", hex4(product.pid)),
                product.name.unwrap_or("Pulsar wireless mouse"),
                if product.cable { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            if product.cable {
                status.charging = true;
            } else {
                let name = hid::hid_product(&coll);
                let generic = name.is_empty()
                    || name.contains("Dongle")
                    || name.contains("Receiver");
                if product.name.is_none() && !generic {
                    status.name = name;
                }
                status.connected = reply == Reply::Battery && percent.is_some_and(|p| p > 0);
            }
            if reply == Reply::Battery {
                status.percent = percent.filter(|&p| p > 0 || product.cable);
            }
            ctx.add(status, VID, product.pid);
            break;
        }
    }

    // 484D:1002 has the FO1 dongle layout; this hardware query is untested.
    if !ctx.is_claimed(0x484D, 0x1002) {
        let collections = ctx
            .find(0x484D, 0x1002, |coll| {
                coll.iface == 3
                    && coll.page == 0xFFFF
                    && coll.usage == 0x0001
                    && coll.in_len == 65
                    && coll.out_len == 65
                    && coll.feat_len == 65
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in collections {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let (reply, percent) = read_battery(&dev);
            if reply != Reply::Battery {
                continue;
            }
            let Some(percent) = percent.filter(|&p| p >= 1) else {
                continue;
            };
            let mut status = DeviceStatus::new(
                "pulsar:484D:1002",
                "Pulsar wireless mouse",
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.grace_sec = 1800;
            ctx.add(status, 0x484D, 0x1002);
            break;
        }
    }

    b4.devices.retain(|path, _| present_b4_devices.contains(path));
    for &pid in &b4.known_products {
        if enumerated_b4_products.contains(&pid) {
            continue;
        }
        let mut status = DeviceStatus::new(
            &format!("pulsar:{}", hex4(pid)),
            if pid == 0x7401 {
                "Pulsar ZYWOO The Chosen X"
            } else {
                "Pulsar wireless mouse"
            },
            if pid == 0x7401 { "USB cable" } else { "2.4 GHz receiver" },
            DeviceKind::Mouse,
        );
        status.connected = false;
        ctx.add(status, VID, pid);
    }
}
