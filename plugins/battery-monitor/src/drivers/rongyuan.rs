// Rongyuan 2.4 GHz receivers used by Attack Shark, Ajazz, and other mice and keyboards.
// Receiver list and protocol: github.com/qu1ncky/BatteryTray
// (RongyuanDongleProvider, MIT), based on the official ATTACK SHARK web driver.
// AJAZZ mouse IDs and the routing sequence come from the GearHub web driver at qmk.top.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

#[derive(Clone, Copy, Default)]
struct MouseIdState {
    id: u32,
    tries: u8,
}

const ID_TRIES: u8 = 3;
static MOUSE_IDS: Mutex<BTreeMap<Vec<u16>, MouseIdState>> = Mutex::new(BTreeMap::new());

const RECEIVERS: &[u32] = &[
    0x046A012F, 0x0DB0197E, 0x0DB08E9A, 0x145F0376, 0x145F038D, 0x14A5C045,
    0x25AA2008, 0x25AA4008, 0x25AA4018, 0x31514011, 0x31514014, 0x31514017,
    0x31514021, 0x31514027, 0x3151402D, 0x31514038, 0x31515006, 0x31515007,
    0x31515008, 0x31515020, 0x31515026, 0x3151502B, 0x31515031, 0x31515037,
    0x31515038, 0x3151503D, 0x3151503F, 0x31515040, 0x31515042, 0x31515045,
    0x3151504B, 0x3151504E, 0x31515050, 0x31515052, 0x31515055, 0x3151505A,
    0x342DE3E0, 0x342DE3E1, 0x342DE3E2, 0x342DE3E6, 0x342DE3E7, 0x342DE3E8,
    0x342DE3F5, 0x342DE3F6, 0x342DE3F7, 0x342DE3FB, 0x342DE3FC, 0x342DE3FD,
    0x347AA302, 0x347AA305, 0x374AA205, 0x374AA217, 0x374AA220, 0x374AA223,
    0x374AA226, 0x374AA229, 0x374AA234, 0x374AA237, 0x374AA251, 0x374AA263,
    0x374AA268, 0x374AA272, 0x374AA311, 0x374AA314, 0x374AA319, 0x374AA322,
    0x374AA281, 0x374AA334, 0x374AA329, 0x374AA340, 0x374AA355, 0x379A1804,
    0x379A1806, 0x379A1807, 0x38A90002, 0x38EE0000, 0x38EE0002, 0x38EE0004,
    0x38EE0039, 0x391D1A04, 0x391D1A08, 0x391D1A0E, 0x391D1A13, 0x391D1A25,
    0x391D1A2B, 0x391D1A34, 0x391D2017, 0x391D2A05,
];

fn is_receiver(vid: u16, pid: u16) -> bool {
    RECEIVERS.contains(&((u32::from(vid) << 16) | u32::from(pid)))
}

fn ajazz_mouse_name(id: u32) -> Option<&'static str> {
    match id {
        1754 | 3767 => Some("AJAZZ AJ159 PRO"),
        1755 | 3346 | 3806 => Some("AJAZZ AJ159 APEX"),
        3407 => Some("AJAZZ AJ159P MC PRO"),
        1851 | 3766 => Some("AJAZZ AJ179 PRO"),
        1852 | 3849 => Some("AJAZZ AJ179 APEX"),
        3441 => Some("AJAZZ AJ179P MC PRO"),
        _ => None,
    }
}

fn brand(product: &str) -> String {
    product
        .split_whitespace()
        .filter(|word| {
            !matches!(
                word.to_uppercase().as_str(),
                "2.4G"
                    | "2.4GHZ"
                    | "8K"
                    | "4K"
                    | "2K"
                    | "1K"
                    | "RECEIVER"
                    | "WIRELESS"
                    | "DONGLE"
                    | "USB"
                    | "KEYBOARD"
                    | "MOUSE"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn query_status(dev: &HidDev) -> Option<Vec<u8>> {
    for attempt in 0..3 {
        if attempt != 0 {
            sleep_ms(100);
        }
        let mut cmd = vec![0; usize::from(dev.coll().feat_len)];
        *cmd.get_mut(1)? = 0xF7;
        if !dev.set_feature(&cmd) {
            return None;
        }
        sleep_ms(20);
        if let Some(reply) = dev.get_feature(0) {
            if let Some(fields) = reply.get(2..7) {
                if fields.iter().any(|&byte| byte != 0) {
                    return Some(reply);
                }
            }
        }
    }
    None
}

// Index 6 means ready to send; index 1 means the mouse answered.
fn wait_status(dev: &HidDev, index: usize) -> bool {
    let mut cmd = vec![0; usize::from(dev.coll().feat_len)];
    let Some(command) = cmd.get_mut(1) else {
        return false;
    };
    *command = 0xF7;
    for _ in 0..5 {
        sleep_ms(100);
        if !dev.set_feature(&cmd) {
            return false;
        }
        sleep_ms(10);
        if dev
            .get_feature(0)
            .and_then(|reply| reply.get(index).copied())
            == Some(1)
        {
            return true;
        }
    }
    false
}

fn read_mouse_id(dev: &HidDev) -> u32 {
    let len = usize::from(dev.coll().feat_len);
    if len < 9 {
        return 0;
    }

    let mut route = vec![0; len];
    let mut info = vec![0; len];
    let mut fetch = vec![0; len];
    route[1] = 0xF6;
    route[2] = 0x05;
    info[1] = 0x8F;
    info[8] = 0xFF - 0x8F;
    fetch[1] = 0xFC;

    if !dev.set_feature(&route)
        || !wait_status(dev, 6)
        || !dev.set_feature(&info)
        || !wait_status(dev, 1)
        || !dev.set_feature(&fetch)
    {
        return 0;
    }

    sleep_ms(10);
    let Some(reply) = dev.get_feature(0) else {
        return 0;
    };
    if reply.get(1) != Some(&0x8F) {
        return 0;
    }
    let Some(id_bytes) = reply.get(2..6) else {
        return 0;
    };
    let Ok(id_bytes) = <[u8; 4]>::try_from(id_bytes) else {
        return 0;
    };
    let id = u32::from_le_bytes(id_bytes);
    if id == u32::MAX { 0 } else { id }
}

pub fn poll_rongyuan(ctx: &mut PollContext) {
    let mut products = Vec::new();
    for coll in &ctx.colls {
        let pair = (coll.vid, coll.pid);
        if is_receiver(coll.vid, coll.pid)
            && !ctx.is_claimed(coll.vid, coll.pid)
            && !products.contains(&pair)
        {
            products.push(pair);
        }
    }

    // Keep IDs only for receivers still present with an online mouse.
    let mut seen_ids = BTreeMap::new();
    for (vid, pid) in products {
        let colls = ctx
            .find(vid, pid, |coll| {
                coll.iface == 2
                    && coll.page == 0xFFFF
                    && coll.usage == 0x0002
                    && coll.feat_len >= 7
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let Some(reply) = query_status(&dev) else {
                continue;
            };

            let product = hid::hid_product(&coll);
            let generic = product.is_empty()
                || product.contains("Receiver")
                || product.contains("2.4G");
            let mut mouse_name = None;
            let mut mouse_id_asked = false;

            if vid == 0x3151 && reply.get(5) == Some(&0) {
                let mut state = MOUSE_IDS
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .get(&coll.path)
                    .copied()
                    .unwrap_or_default();

                // Route to the mouse only when the keyboard slot is empty.
                if state.id == 0 && state.tries < ID_TRIES && reply.get(4) != Some(&0) {
                    state.id = read_mouse_id(&dev);
                    state.tries += 1;
                }
                if state.tries != 0 {
                    seen_ids.insert(coll.path.clone(), state);
                }
                mouse_name = ajazz_mouse_name(state.id);
                mouse_id_asked = state.tries != 0;
            }

            // Slots: keyboard percent, mouse percent, keyboard offline, mouse offline.
            for keyboard in [true, false] {
                let offline_index = if keyboard { 4 } else { 5 };
                if reply.get(offline_index) != Some(&0) {
                    continue;
                }
                let level_index = if keyboard { 2 } else { 3 };
                let Some(&level) = reply.get(level_index) else {
                    continue;
                };

                let brand = brand(&product);
                let other_brand =
                    !brand.is_empty() && !brand.to_uppercase().contains("ATTACK SHARK");
                let name = if vid == 0x3151 && pid == 0x402D && !keyboard && !other_brand {
                    "Attack Shark R3".to_string()
                } else if vid == 0x3151 && pid == 0x5038 && keyboard {
                    "MonsGeek keyboard".to_string()
                } else if let Some(mouse_name) = mouse_name.filter(|_| !keyboard) {
                    mouse_name.to_string()
                } else if generic && !brand.is_empty() && (keyboard || !mouse_id_asked) {
                    format!(
                        "{} wireless {}",
                        brand,
                        if keyboard { "keyboard" } else { "mouse" }
                    )
                } else if vid == 0x3151
                    && pid == 0x5006
                    && keyboard
                    && product.contains("Akko")
                {
                    "Akko Air 01".to_string()
                } else if generic {
                    if keyboard {
                        "Wireless keyboard".to_string()
                    } else {
                        "Wireless mouse".to_string()
                    }
                } else {
                    product.clone()
                };

                let key = format!(
                    "rongyuan:{}:{}:{}",
                    hex4(vid),
                    hex4(pid),
                    if keyboard { "kb" } else { "ms" }
                );
                let kind = if keyboard {
                    DeviceKind::Keyboard
                } else {
                    DeviceKind::Mouse
                };
                let mut status =
                    DeviceStatus::new(&key, &name, "2.4 GHz receiver", kind);

                // These devices set the offline flag while sleeping.
                if vid == 0x3151
                    && ((keyboard && (pid == 0x5038 || pid == 0x4011))
                        || (!keyboard && pid == 0x402D))
                {
                    status.grace_sec = 1800;
                }
                if (1..=100).contains(&level) {
                    status.percent = Some(level);
                }
                ctx.out.push(status);
            }

            ctx.claim(vid, pid);
            break;
        }
    }

    *MOUSE_IDS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = seen_ids;
}
