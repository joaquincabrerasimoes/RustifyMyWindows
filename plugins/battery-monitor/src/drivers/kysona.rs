// Kysona, Pulsar, ATK / VXE, G-Wolves, Hitscan, Redragon, HECATE and HATOR mice.
// Protocol reference: Linux drivers/hid/hid-kysona.c (Lode Willems) and the
// hid-pulsar patch discussion. ATK / VXE IDs and protocol:
// github.com/S1berla/vxe-r1-pro-max-battery,
// github.com/orcunturkol/BatteryTray (PR #1), and
// HeyOkay/HaloBattery issue #273.
// Redragon IDs: github.com/EliottV17/redragon-battery-omarchy and
// github.com/pingpingjinping/g49-web-control.
// Pulsar model table: https://bbb.pulsar.gg/cMouse/devicename.json.
// Pulsar's ReadCIDMID command is also documented by
// github.com/DenzoNL/lamzuctl.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::drivers::glorious::{gwolves_is_cable, gwolves_model_name};
use crate::drivers::kysona_not_compx::is_not_compx;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

#[derive(Clone, Copy)]
struct R1Link {
    rx_vid: u16,
    rx_pid: u16,
    tx_vid: u16,
    tx_pid: u16,
}

// A cable reports under its receiver's key so charging updates the same entry.
// F58A/F58C is verified; the SE+ pair came from a charging device dump.
// F505/F506 follows the order in PR #69.
const R1_LINKS: [R1Link; 4] = [
    R1Link { rx_vid: 0x3554, rx_pid: 0xF58A, tx_vid: 0x3554, tx_pid: 0xF58C },
    R1Link { rx_vid: 0x3554, rx_pid: 0xF58A, tx_vid: 0x373B, tx_pid: 0x1272 },
    R1Link { rx_vid: 0x373B, rx_pid: 0x1085, tx_vid: 0x3554, tx_pid: 0xF58F },
    R1Link { rx_vid: 0x3554, rx_pid: 0xF505, tx_vid: 0x3554, tx_pid: 0xF506 },
];

fn is_redragon(vid: u16, pid: u16) -> bool {
    vid == 0x3554 && matches!(pid, 0xF55D | 0xF5D5 | 0xF55E)
}

fn is_vxe_r1(vid: u16, pid: u16) -> bool {
    if vid == 0x3554 && pid == 0xF58E {
        return true;
    }
    R1_LINKS.iter().any(|link| {
        (vid == link.rx_vid && pid == link.rx_pid)
            || (vid == link.tx_vid && pid == link.tx_pid)
    })
}

// FB40 is shared by BY keyboards and IO mouse receivers. The mouse has a
// 17-byte FF02 report collection and an 8-byte FF04 feature collection.
fn is_io_mouse_fb40(ctx: &PollContext) -> bool {
    let mouse = !ctx.find(0x3554, 0xFB40, |c| {
        c.iface == 1
            && c.page == 0xFF02
            && c.usage == 0x0002
            && c.in_len == 17
            && c.out_len == 17
    }).is_empty();
    let feature = !ctx.find(0x3554, 0xFB40, |c| {
        c.iface == 1
            && c.page == 0xFF04
            && c.usage == 0x0002
            && c.feat_len == 8
            && c.in_len == 0
            && c.out_len == 0
    }).is_empty();
    mouse && feature
}

fn is_r11_ultra(vid: u16, pid: u16) -> bool {
    vid == 0x3554 && matches!(pid, 0xFB43 | 0xFB44)
}

fn key_ids(vid: u16, pid: u16) -> (u16, u16) {
    if is_r11_ultra(vid, pid) {
        return (0x3554, 0xFB44);
    }
    for link in R1_LINKS {
        if (vid == link.rx_vid && pid == link.rx_pid)
            || (vid == link.tx_vid && pid == link.tx_pid)
        {
            return (link.rx_vid, link.rx_pid);
        }
    }
    (vid, pid)
}

fn is_vxe_cable(vid: u16, pid: u16) -> bool {
    R1_LINKS.iter().any(|link| vid == link.tx_vid && pid == link.tx_pid)
}

// HECATE headsets under this VID speak another protocol. These are the mouse IDs
// from HECATE Connect's Config.ini.
fn is_hecate_mouse(pid: u16) -> bool {
    matches!(pid, 0xD3FA | 0xD3FB | 0xD3FC | 0xD3FD)
}

fn is_cable(vid: u16, pid: u16) -> bool {
    let hecate_cable = vid == 0x35BB && matches!(pid, 0xD3FA | 0xD3FC | 0xD3FD);
    // Pulsar dongles have 5xxx IDs; cabled mice have 3xxx, 7xxx or 9xxx IDs.
    let pulsar_cable = vid == 0x3710 && (pid >> 12) != 5;
    (vid == 0x33E4 && gwolves_is_cable(pid))
        || hecate_cable
        || pulsar_cable
        || (vid == 0x3554 && matches!(pid, 0xF55E | 0xFB43))
        || (vid == 0x373B && pid == 0x103F)
        || is_vxe_cable(vid, pid)
}

fn checksum(bytes: &[u8]) -> u8 {
    let sum = bytes.iter().take(16).fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    0x55u8.wrapping_sub(sum)
}

/// Sends a 17-byte report 08 command and waits up to 500 ms for its
/// checksummed reply.
pub fn kysona_query(dev: &HidDev, command: u8) -> Option<Vec<u8>> {
    let mut request = vec![0u8; 17];
    request[0] = 0x08;
    request[1] = command;
    request[16] = checksum(&request);

    dev.flush();
    if !dev.write(&request, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left as u32)?;
        if reply.len() < 17 {
            return None;
        }
        if reply.get(0) == Some(&0x08)
            && reply.get(1) == Some(&command)
            && reply.get(16) == Some(&checksum(&reply))
        {
            return Some(reply);
        }
    }
}

fn clean_name(mut name: String, vid: u16, pid: u16) -> String {
    if vid == 0x33E4 {
        return gwolves_model_name(pid).unwrap_or("").to_string();
    }
    if is_redragon(vid, pid) {
        return "Redragon wireless mouse".to_string();
    }
    if is_vxe_r1(vid, pid) {
        return "VXE Dragonfly R1".to_string();
    }
    if is_r11_ultra(vid, pid) {
        return "Attack Shark R11 Ultra".to_string();
    }
    for suffix in [" Dongle", " Receiver", " 2.4G", " Wireless Receiver"] {
        if name.len() > suffix.len() && name.ends_with(suffix) {
            name.truncate(name.len() - suffix.len());
        }
    }
    if vid == 0x3770 {
        return "Hitscan Hyperlight".to_string();
    }
    if vid == 0x35BB {
        return "HECATE mouse".to_string();
    }
    if vid == 0x379A {
        return match pid {
            0x3328 => "HATOR Quasar 3 PRO",
            0x0CEC => "HATOR Quasar 3 Ultra",
            _ => "HATOR Quasar 3 Ultima",
        }.to_string();
    }
    if name.is_empty() {
        name = if vid == 0x373B {
            "ATK wireless mouse"
        } else {
            "Wireless mouse"
        }.to_string();
    }
    name
}

// Pulsar XS-1 model IDs from the web driver. Placeholder entries are omitted.
fn pulsar_model_name(cid: u8, mid: u8) -> Option<&'static str> {
    if cid != 87 || mid == 0 {
        return None;
    }
    let name = match mid {
        1..=6 | 9 | 10 | 12..=16 | 43 | 44 | 82 | 85 | 86 | 95 | 96 | 130..=132 => "Pulsar X2 CrazyLight Mini",
        27 | 70 | 79..=81 | 83 | 84 | 87..=90 | 109 => "Pulsar X2 CrazyLight Medium",
        41 => "Pulsar X2 CrazyLight 5th Anniversary Edition",
        42 => "Pulsar X2 CrazyLight WildScape Desert Edition",
        139 | 146 => "Pulsar X2 CrazyLight 2 Mini",
        140 | 147 => "Pulsar X2 CrazyLight 2 Medium",
        23 | 24 | 97 | 117 => "Pulsar X2H CrazyLight Mini",
        29 | 76 | 98 | 119 => "Pulsar X2H CrazyLight Medium",
        25 | 26 | 105 => "Pulsar X2N CrazyLight Mini",
        77 | 78 | 106 => "Pulsar X2N CrazyLight Medium",
        126 => "Pulsar X2F CrazyLight",
        19 | 20 | 102 => "Pulsar X3 CrazyLight Mini",
        72 | 73 | 103 => "Pulsar X3 CrazyLight Medium",
        21 | 22 => "Pulsar X3 LHD CrazyLight Mini",
        74 | 75 | 104 => "Pulsar X3 LHD CrazyLight Medium",
        17 | 18 | 116 => "Pulsar Xlite CrazyLight Mini",
        34 | 71 | 118 => "Pulsar Xlite CrazyLight Medium",
        28 => "Pulsar X2 Mini By You XS-1",
        30 => "Pulsar X2H Medium By You XS-1",
        31 => "Pulsar X2A Medium By You XS-1",
        32 => "Pulsar X2A Mini By You XS-1",
        33 => "Pulsar Xlite Mini By You XS-1",
        35 => "Pulsar Xlite Large By You XS-1",
        36 | 67 => "Pulsar Lab. X2F",
        91 | 127..=129 => "Pulsar eS FS-1",
        101 => "Pulsar Feinmann F01",
        7 | 8 | 37 | 40 => "Pulsar TenZ",
        107 | 123 => "Pulsar TenZ 2.0",
        110 | 122 => "Pulsar TenZ Signature Edition 2.0",
        68 | 69 | 100 => "Pulsar ZywOo The Chosen Mouse Gen.2",
        133..=136 => "Pulsar ZywOo The Chosen Mouse Gen.3",
        38 => "Pulsar JV-X",
        39 => "Pulsar Susanto-X",
        112 | 120 | 124 | 125 => "Pulsar Susanto-X 2.0",
        92 => "Pulsar BUZZ-X",
        93 => "Pulsar STA-X",
        94 => "Pulsar CARPE-X",
        99 => "Pulsar Jinggg-X",
        11 | 45..=66 => "Pulsar X VSPO!",
        _ => return None,
    };
    Some(name)
}

#[derive(Default)]
struct PulsarState {
    known: BTreeMap<u16, String>,
    silent: BTreeSet<u16>,
}

static PULSAR_STATE: OnceLock<Mutex<PulsarState>> = OnceLock::new();

fn pulsar_model(dev: &HidDev, pid: u16, awake: bool) -> String {
    let state = PULSAR_STATE.get_or_init(|| Mutex::new(PulsarState::default()));
    let should_query = {
        let state = state.lock().unwrap_or_else(|p| p.into_inner());
        awake && !state.silent.contains(&pid)
    };

    if should_query {
        let reply = kysona_query(dev, 0x10);
        let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
        match reply {
            None => {
                state.silent.insert(pid);
            }
            Some(reply) if reply.get(2) == Some(&0) && reply.get(5).is_some_and(|v| *v >= 2) => {
                if let (Some(&cid), Some(&mid)) = (reply.get(6), reply.get(7)) {
                    state.known.insert(
                        pid,
                        pulsar_model_name(cid, mid).unwrap_or("").to_string(),
                    );
                }
            }
            Some(_) => {}
        }
    }

    let state = state.lock().unwrap_or_else(|p| p.into_inner());
    state.known.get(&pid).cloned().unwrap_or_default()
}

type KysonaEntries = BTreeMap<String, DeviceStatus>;

static LAST_LIVE: OnceLock<Mutex<KysonaEntries>> = OnceLock::new();

// If nothing is live, retain the previous readings while the mouse sleeps.
// Once a mouse is live, entries that went silent or answered "not connected"
// are marked off so the tray hides them.
fn hide_silent_kysona(
    live: KysonaEntries,
    mut off: KysonaEntries,
    out: &mut Vec<DeviceStatus>,
) {
    if live.is_empty() {
        return;
    }

    let last_live = LAST_LIVE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut last_live = last_live.lock().unwrap_or_else(|p| p.into_inner());
    for (key, status) in last_live.iter() {
        if !live.contains_key(key) {
            off.entry(key.clone()).or_insert_with(|| status.clone());
        }
    }
    for (key, mut status) in off {
        if live.contains_key(&key) {
            continue;
        }
        status.connected = false;
        status.percent = None;
        status.charging = false;
        out.push(status);
    }
    *last_live = live;
}

pub fn poll_kysona(ctx: &mut PollContext) {
    let mut seen_names = Vec::<String>::new();
    let mut live = KysonaEntries::new();
    let mut off = KysonaEntries::new();

    for vendor in [0x3554, 0x373B, 0x3770, 0x33E4, 0x3710, 0x35BB, 0x379A] {
        for (vid, pid) in ctx.products(vendor) {
            // Other HATOR IDs are Rongyuan receivers and keyboards.
            if vid == 0x379A && !matches!(pid, 0x3328 | 0x0CEC | 0x3319) {
                continue;
            }
            // Products assigned another protocol by their vendor software must
            // never receive mouse frames.
            if is_not_compx(vid, pid) {
                continue;
            }
            if vid == 0x3554
                && (pid == 0xFA09 || (pid == 0xFB40 && !is_io_mouse_fb40(ctx)))
            {
                continue;
            }
            if vid == 0x35BB && !is_hecate_mouse(pid) {
                continue;
            }

            let mut colls = ctx.find(vid, pid, |c| {
                (c.out_len == 17 && c.in_len == 17)
                    || (c.page >= 0xFF00 && c.out_len >= 17 && c.in_len >= 17)
            }).into_iter().cloned().collect::<Vec<HidColl>>();

            // The battery channel is FF02:0002 where it exists.
            colls.sort_by_key(|c| !(c.page == 0xFF02 && c.usage == 0x0002));

            for coll in colls {
                let Some(dev) = HidDev::open(&coll) else {
                    continue;
                };

                let mut status = DeviceStatus::new("", "", "", DeviceKind::Other);
                let mut answered = false;
                let mut battery = false;

                if let Some(reply) = kysona_query(&dev, 0x03) {
                    answered = true;
                    status.connected = reply.get(6).is_some_and(|value| *value != 0);
                }

                if !answered || status.connected {
                    if let Some(reply) = kysona_query(&dev, 0x04) {
                        answered = true;
                        battery = true;
                        status.connected = true;
                        status.percent = reply.get(6).copied().filter(|value| *value <= 100);
                        status.charging = reply.get(7).is_some_and(|value| *value != 0);
                        if let (Some(&high), Some(&low)) = (reply.get(8), reply.get(9)) {
                            status.millivolts = (u16::from(high) << 8) | u16::from(low);
                        }
                    } else if answered && status.connected {
                        status.asleep = true;
                    }
                }

                if !answered {
                    continue;
                }

                let (key_vid, key_pid) = key_ids(vid, pid);
                status.key = format!("kysona:{}:{}", hex4(key_vid), hex4(key_pid));
                if vid == 0x3710 {
                    status.name = pulsar_model(&dev, pid, battery);
                }
                if status.name.is_empty() {
                    status.name = clean_name(hid::hid_product(&coll), vid, pid);
                }
                status.kind = hid::kind_from_collections(&ctx.colls, vid, pid);
                if (vid == 0x3554 && pid == 0xFB40) || status.kind == DeviceKind::Other {
                    status.kind = DeviceKind::Mouse;
                }
                status.via = if is_cable(vid, pid) {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                }.to_string();
                status.grace_sec = 1800;

                // A receiver also reports "not connected" while its mouse sleeps.
                if !status.connected {
                    ctx.claim(vid, pid);
                    off.insert(status.key.clone(), status);
                    break;
                }

                // Charging over cable can expose the same mouse twice.
                if seen_names.contains(&status.name) {
                    ctx.claim(vid, pid);
                    for existing in &mut ctx.out {
                        if existing.name == status.name && status.charging {
                            existing.charging = true;
                        }
                    }
                } else {
                    seen_names.push(status.name.clone());
                    ctx.add(status.clone(), vid, pid);
                    live.insert(status.key.clone(), status);
                }
                break;
            }
        }
    }

    hide_silent_kysona(live, off, &mut ctx.out);
}
