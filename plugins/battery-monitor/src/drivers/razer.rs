// Razer wireless mice, keyboards and dongles (VID 1532).
// Protocol documentation: https://github.com/openrazer/openrazer
// Device IDs: https://github.com/openrazer/openrazer/blob/cd5c4243bfafb08df7e2d2963367c3c150626eac/driver/razerkbd_driver.h
// Device IDs: https://github.com/openrazer/openrazer/blob/cd5c4243bfafb08df7e2d2963367c3c150626eac/driver/razermouse_driver.h
//
// The 90-byte feature report follows report ID 0. Within that report:
// [0] status, [1] transaction ID, [2..3] remaining packets,
// [4] protocol type, [5] data size, [6] command class, [7] command ID,
// [8..87] arguments, [88] XOR of bytes 2..87, [89] reserved.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, guess_kind, hex4, sleep_ms};

const KEYBOARD_PIDS: &[u16] = &[
    0x010D, 0x010E, 0x010F, 0x0111, 0x0113, 0x0118, 0x011A, 0x011B, 0x011C, 0x0201,
    0x0202, 0x0203, 0x0204, 0x0205, 0x0207, 0x0208, 0x0209, 0x020F, 0x0210, 0x0211,
    0x0214, 0x0216, 0x0217, 0x021A, 0x021E, 0x021F, 0x0220, 0x0221, 0x0224, 0x0225,
    0x0226, 0x0227, 0x0228, 0x022A, 0x022B, 0x022C, 0x022D, 0x022F, 0x0232, 0x0233,
    0x0234, 0x0235, 0x0237, 0x0239, 0x023A, 0x023B, 0x023F, 0x0240, 0x0241, 0x0243,
    0x0244, 0x0245, 0x0246, 0x024A, 0x024B, 0x024C, 0x024D, 0x024E, 0x0252, 0x0253,
    0x0255, 0x0256, 0x0257, 0x0258, 0x0259, 0x025A, 0x025C, 0x025D, 0x025E, 0x0266,
    0x0268, 0x0269, 0x026A, 0x026B, 0x026C, 0x026D, 0x026E, 0x026F, 0x0270, 0x0271,
    0x0276, 0x0279, 0x027A, 0x0282, 0x0287, 0x028A, 0x028B, 0x028C, 0x028D, 0x028F,
    0x0290, 0x0292, 0x0293, 0x0294, 0x0295, 0x0296, 0x0298, 0x029D, 0x029E, 0x029F,
    0x02A0, 0x02A1, 0x02A2, 0x02A3, 0x02A5, 0x02A6, 0x02A7, 0x02B0, 0x02B6, 0x02B8,
    0x02B9, 0x02BA, 0x02C5, 0x02C6, 0x02C7, 0x02C9, 0x02CD, 0x02CF, 0x02D2, 0x02D4,
    0x02D5, 0x02D7, 0x02E0, 0x02E1, 0x02EA, 0x0A24,
];

const MOUSE_PIDS: &[u16] = &[
    0x0013, 0x0015, 0x0016, 0x001F, 0x0020, 0x0024, 0x0025, 0x0029, 0x002E, 0x002F,
    0x0032, 0x0034, 0x0036, 0x0037, 0x0038, 0x0039, 0x003E, 0x003F, 0x0040, 0x0041,
    0x0042, 0x0043, 0x0044, 0x0045, 0x0046, 0x0048, 0x004C, 0x004F, 0x0050, 0x0053,
    0x0054, 0x0059, 0x005A, 0x005B, 0x005C, 0x005E, 0x005F, 0x0060, 0x0062, 0x0064,
    0x0065, 0x0067, 0x006A, 0x006B, 0x006C, 0x006E, 0x006F, 0x0070, 0x0071, 0x0072,
    0x0073, 0x0077, 0x0078, 0x007A, 0x007B, 0x007C, 0x007D, 0x0080, 0x0083, 0x0084,
    0x0085, 0x0086, 0x0088, 0x008A, 0x008C, 0x008D, 0x008F, 0x0090, 0x0091, 0x0094,
    0x0095, 0x0096, 0x0098, 0x0099, 0x009A, 0x009C, 0x009E, 0x009F, 0x00A1, 0x00A3,
    0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00AA, 0x00AB, 0x00AF, 0x00B0, 0x00B2, 0x00B3,
    0x00B4, 0x00B6, 0x00B7, 0x00B8, 0x00B9, 0x00BE, 0x00BF, 0x00C0, 0x00C1, 0x00C2,
    0x00C3, 0x00C4, 0x00C5, 0x00C7, 0x00C8, 0x00CB, 0x00CC, 0x00CD, 0x00D0, 0x00D1,
    0x00D3, 0x00D4, 0x00D6, 0x00D7, 0x00DA, 0x00DB, 0x00DE, 0x00DF, 0x00E0, 0x00E5,
    0x00E6,
];

fn keyboard_battery_tid(pid: u16) -> u8 {
    // OpenRazer razerkbd_driver.c: razer_attr_read_charge_level / charge_status.
    match pid {
        0x025C | 0x0271 | 0x0290 | 0x0296 | 0x02BA | 0x02C9 | 0x02D2 | 0x02D5 => 0x9F,
        0x0258 | 0x0292 | 0x0298 | 0x02B9 | 0x02CD | 0x02D4 | 0x02D7 => 0x1F,
        0x025A => 0x3F,
        _ => 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rz {
    Ok,
    Offline,
    Unsupported,
    NoReply,
}

fn command(
    dev: &HidDev,
    tid: u8,
    class: u8,
    id: u8,
    size: u8,
    args: &mut Vec<u8>,
    first_arg: u8,
) -> Rz {
    let mut report = [0u8; 91];
    report[2] = tid;
    report[6] = size;
    report[7] = class;
    report[8] = id;
    report[9] = first_arg;
    report[89] = report[3..89]
        .iter()
        .fold(0u8, |crc, byte| crc ^ byte);

    let slot_query = class == 0x00 && id == 0xBF;
    let attempts = if slot_query { 4 } else { 8 };
    let mut send = true;
    let mut result = Rz::NoReply;

    for attempt in 0..attempts {
        if send && !dev.set_feature(&report) {
            return Rz::NoReply;
        }

        // The slot list is local to the receiver. A long wait lets Synapse replace the reply.
        sleep_ms(if slot_query || keyboard_battery_tid(dev.coll().pid) != 0 {
            5
        } else if attempt == 0 {
            15
        } else {
            40
        });

        send = true;
        result = Rz::NoReply;
        let Some(response) = dev.get_feature(0) else {
            continue;
        };
        if response.len() < 91 {
            continue;
        }

        let reply_crc = response
            .get(3..89)
            .map(|bytes| bytes.iter().fold(0u8, |crc, byte| crc ^ byte));
        // Synapse shares the feature-report mailbox. A different reply needs a fresh request.
        if response.get(2) != Some(&tid)
            || response.get(3) != Some(&0)
            || response.get(4) != Some(&0)
            || response.get(5) != Some(&0)
            || response.get(6) != Some(&size)
            || response.get(7) != Some(&class)
            || response.get(8) != Some(&id)
            || response.get(89).copied() != reply_crc
        {
            continue;
        }

        match response.get(1).copied() {
            Some(0x01) => {
                send = false; // Busy: wait for this request to finish.
            }
            Some(0x02) => {
                if let Some(values) = response.get(9..89) {
                    args.clear();
                    args.extend_from_slice(values);
                    return Rz::Ok;
                }
            }
            Some(0x04) => {
                result = Rz::Offline; // Retry a transient receiver timeout.
            }
            Some(0x05 | 0x03) => return Rz::Unsupported,
            _ => {}
        }
    }
    result
}

fn clean_name(mut name: String) -> String {
    for suffix in [
        " Dongle",
        " (Wired)",
        " (Wireless)",
        " Wireless Receiver",
        " Receiver",
        " HyperSpeed Dongle",
    ] {
        if name.len() > suffix.len() && name.ends_with(suffix) {
            name.truncate(name.len() - suffix.len());
        }
    }
    if name.is_empty() {
        name = "Razer device".to_string();
    }
    name
}

fn kind(colls: &[HidColl], vid: u16, pid: u16) -> DeviceKind {
    // Both keyboards and mice can expose keyboard and mouse collections.
    if vid == 0x1532 {
        if KEYBOARD_PIDS.contains(&pid) {
            return DeviceKind::Keyboard;
        }
        if MOUSE_PIDS.contains(&pid) {
            return DeviceKind::Mouse;
        }
    }
    hid::kind_from_collections(colls, vid, pid)
}

#[derive(Clone, Copy)]
struct ReceiverSlot {
    pid: u16,
    tid: u8,
    active: bool,
}

fn read_receiver_slots(dev: &HidDev) -> Option<[ReceiverSlot; 2]> {
    // HyperSpeed Multi-Device slot list (OpenRazer issue #1892).
    // Each entry is [active, PID high, PID low].
    let mut args = Vec::new();
    if command(dev, 0x1F, 0x00, 0xBF, 0x31, &mut args, 0x10) != Rz::Ok
        || args.first().copied() != Some(2)
    {
        return None;
    }

    let (Some(&first_active), Some(&first_hi), Some(&first_lo)) =
        (args.get(1), args.get(2), args.get(3))
    else {
        return None;
    };
    let (Some(&second_active), Some(&second_hi), Some(&second_lo)) =
        (args.get(4), args.get(5), args.get(6))
    else {
        return None;
    };
    if first_active > 1 || second_active > 1 {
        return None;
    }

    let slots = [
        ReceiverSlot {
            pid: (u16::from(first_hi) << 8) | u16::from(first_lo),
            tid: 0x1F,
            active: first_active == 1,
        },
        ReceiverSlot {
            pid: (u16::from(second_hi) << 8) | u16::from(second_lo),
            tid: 0x9F,
            active: second_active == 1,
        },
    ];

    // A vacant slot falls back to the normal single-device path.
    if slots[0].pid == 0
        || slots[0].pid == 0xFFFF
        || slots[1].pid == 0
        || slots[1].pid == 0xFFFF
        || slots[0].pid == slots[1].pid
    {
        return None;
    }
    Some(slots)
}

fn slot_name(ctx: &PollContext, pid: u16, device_kind: DeviceKind) -> String {
    for coll in &ctx.colls {
        if coll.vid == 0x1532 && coll.pid == pid {
            let name = hid::hid_product(coll);
            if !name.is_empty() {
                return clean_name(name);
            }
        }
    }

    // A child on the shared receiver has no USB product string of its own.
    match pid {
        0x00A8 => "Razer Naga V2 Pro".to_string(),
        0x00DF => "Razer Viper V3 Pro SE".to_string(),
        0x0296 => "Razer DeathStalker V2 Pro Tenkeyless".to_string(),
        0x02D5 => "Razer BlackWidow V4 Tenkeyless HyperSpeed".to_string(),
        _ if device_kind == DeviceKind::Mouse => format!("Razer Mouse ({})", hex4(pid)),
        _ => format!("Razer Keyboard ({})", hex4(pid)),
    }
}

fn set_battery_reading(
    status: &mut DeviceStatus,
    dev: &HidDev,
    tid: u8,
    result: Rz,
    args: &[u8],
) {
    status.connected = result == Rz::Ok;
    if !status.connected {
        return;
    }
    if let Some(&raw) = args.get(1) {
        status.percent = Some(clamp100((i32::from(raw) * 100 + 127) / 255));
    }
    let mut charging_args = Vec::new();
    if command(dev, tid, 0x07, 0x84, 0x02, &mut charging_args, 0) == Rz::Ok {
        status.charging = charging_args.get(1) == Some(&1);
    }
}

struct LastReading {
    path: Vec<u16>,
    status: DeviceStatus,
}

static LAST_GOOD: OnceLock<Mutex<BTreeMap<u16, LastReading>>> = OnceLock::new();

fn add_reading(ctx: &mut PollContext, first_razer: usize, status: DeviceStatus, vid: u16, pid: u16) {
    // The same device can answer through its cable, its receiver or a shared receiver.
    let existing = ctx.out[first_razer..]
        .iter()
        .position(|other| other.key == status.key || other.name == status.name)
        .map(|offset| first_razer + offset);

    if let Some(index) = existing {
        ctx.claim(vid, pid);
        if let Some(other) = ctx.out.get_mut(index) {
            // A live reading wins over an asleep one.
            if status.percent.is_some() && other.percent.is_none() {
                other.connected = true;
                other.percent = status.percent;
                other.asleep = false;
            }
            other.charging |= status.charging;
        }
    } else {
        ctx.add(status, vid, pid);
    }
}

pub fn poll_razer(ctx: &mut PollContext) {
    let mut last_good = LAST_GOOD
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    last_good.retain(|_, reading| {
        if ctx.colls.iter().any(|coll| coll.path == reading.path) {
            return true;
        }
        // A removed receiver is different from a mouse sleeping behind it.
        let mut gone = reading.status.clone();
        gone.connected = false;
        gone.percent = None;
        gone.charging = false;
        ctx.out.push(gone);
        false
    });

    let first_razer = ctx.out.len();
    for (vid, pid) in ctx.products(0x1532) {
        let device_kind = kind(&ctx.colls, vid, pid);
        let collections: Vec<HidColl> = ctx
            .find(vid, pid, |coll| coll.feat_len == 91)
            .into_iter()
            .cloned()
            .collect();

        for coll in collections {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let mut args = Vec::new();

            let slots = if device_kind == DeviceKind::Mouse
                || device_kind == DeviceKind::Keyboard
            {
                read_receiver_slots(&dev)
            } else {
                None
            };
            if let Some(slots) = slots {
                for slot in slots {
                    let result = if slot.active {
                        command(&dev, slot.tid, 0x07, 0x80, 0x02, &mut args, 0)
                    } else {
                        Rz::Offline
                    };
                    if result != Rz::Ok && result != Rz::Offline {
                        continue;
                    }

                    let slot_kind = if slot.tid == 0x1F {
                        DeviceKind::Mouse
                    } else {
                        DeviceKind::Keyboard
                    };
                    let mut status = DeviceStatus::new(
                        &format!("razer:{}", hex4(slot.pid)),
                        &slot_name(ctx, slot.pid, slot_kind),
                        "Razer receiver",
                        slot_kind,
                    );
                    status.grace_sec = 120;
                    set_battery_reading(&mut status, &dev, slot.tid, result, &args);
                    add_reading(ctx, first_razer, status, vid, pid);
                }
                ctx.claim(vid, pid);
                break;
            }

            let keyboard_tid = keyboard_battery_tid(pid);
            let tids: &[u8] = if keyboard_tid != 0 {
                std::slice::from_ref(&keyboard_tid)
            } else {
                &[0x1F, 0x3F, 0xFF, 0x08, 0x9F]
            };
            let mut result = Rz::NoReply;
            let mut tid = 0;
            let mut saw_offline = false;
            for &candidate in tids {
                let response = command(&dev, candidate, 0x07, 0x80, 0x02, &mut args, 0);
                if response == Rz::Ok {
                    result = response;
                    tid = candidate;
                    break;
                }
                // A timeout may also mean the wrong transaction ID: keep trying.
                saw_offline |= response == Rz::Offline;
            }
            if result != Rz::Ok && saw_offline {
                result = Rz::Offline;
            }
            if result != Rz::Ok && result != Rz::Offline {
                continue;
            }

            let name = clean_name(hid::hid_product(&coll));
            let mut resolved_kind = device_kind;
            if resolved_kind == DeviceKind::Other {
                resolved_kind = guess_kind(&name);
            }
            let key = if pid == 0x00A5 || pid == 0x00A6 {
                // The Viper V2 Pro changes PID between cable and receiver (PR #1422).
                "razer:00A6".to_string()
            } else {
                format!("razer:{}", hex4(pid))
            };
            let via = if pid == 0x00A5 {
                "USB cable"
            } else {
                "Razer receiver"
            };
            let mut status = DeviceStatus::new(&key, &name, via, resolved_kind);
            status.grace_sec = 120; // Retain the last reading briefly when Synapse blocks a reply.
            set_battery_reading(&mut status, &dev, tid, result, &args);

            if result == Rz::Offline {
                // Receiver timeouts cannot distinguish sleep from the power switch (PR #3787).
                status.asleep =
                    status.kind == DeviceKind::Mouse && last_good.contains_key(&pid);
                status.connected = status.asleep;
            } else if status.kind == DeviceKind::Mouse {
                last_good.insert(
                    pid,
                    LastReading {
                        path: coll.path.clone(),
                        status: status.clone(),
                    },
                );
            }
            add_reading(ctx, first_razer, status, vid, pid);

            // Ask the keyboard receiver about its paired mouse only when a separate mouse
            // device is absent. Older mice can use 0x3F; it aliases 0x1F when both reply.
            let separate_mouse = ctx.colls.iter().any(|other| {
                other.vid == 0x1532
                    && other.pid != pid
                    && kind(&ctx.colls, other.vid, other.pid) == DeviceKind::Mouse
            });
            if keyboard_tid == 0x9F && !separate_mouse {
                for mouse_tid in [0x1F, 0x3F] {
                    let mut mouse_args = Vec::new();
                    let mouse_result =
                        command(&dev, mouse_tid, 0x07, 0x80, 0x02, &mut mouse_args, 0);
                    if mouse_result == Rz::Offline || mouse_result == Rz::NoReply {
                        break;
                    }
                    if mouse_result != Rz::Ok {
                        continue;
                    }
                    let Some(&raw) = mouse_args.get(1) else {
                        continue;
                    };

                    let mouse_key = format!("razer:{}:{:02X}", hex4(pid), mouse_tid);
                    let mut mouse = DeviceStatus::new(
                        &mouse_key,
                        "Razer mouse",
                        "Razer receiver",
                        DeviceKind::Mouse,
                    );
                    mouse.grace_sec = 120;
                    mouse.percent = Some(clamp100((i32::from(raw) * 100 + 127) / 255));
                    let mut charging_args = Vec::new();
                    if command(
                        &dev,
                        mouse_tid,
                        0x07,
                        0x84,
                        0x02,
                        &mut charging_args,
                        0,
                    ) == Rz::Ok
                        && charging_args.len() > 1
                    {
                        mouse.charging = charging_args.get(1) == Some(&1);
                    }
                    add_reading(ctx, first_razer, mouse, vid, pid);
                    break;
                }
            }
            break;
        }
    }
}
