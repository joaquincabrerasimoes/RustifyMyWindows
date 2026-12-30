// Jabra GN Protocol (GNP) framing from github.com/Watchdog0x/jabridge
// (cmd/jabridge/jabraApi.go) and HeadsetControl's GNP driver. Verified in the
// original on a Link 390 (0B0E:2E51) with an Evolve3 75, and on the Evolve3
// 75's own USB cable (0B0E:2548). DECT IDs come from Jabra Direct's
// DeviceInfo.xml. A Link dongle uses headset address 04; a USB cable uses 08.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{hid_product, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const JABRA: u16 = 0x0B0E;
const DONGLE_HEADSET: u8 = 0x04;
const USB_HEADSET: u8 = 0x08;
const NAK_PEER_OFFLINE: u8 = 0xF3;
const SILENT_RETRY_MS: u64 = 5 * 60 * 1000;

const DECT_BASES: &[u16] = &[
    0x1000, 0x1016, 0x1017, 0x1018, 0x1021, 0x1022, 0x1023, 0x1037, 0x1038, 0x1039,
    0x1041, 0x1042, 0x1043, 0x1110, 0x1112, 0x1113, 0x1118, 0x111A, 0x111B, 0x111D,
    0x111E, 0x111F, 0x1120, 0x1121, 0x1122, 0x1123, 0x1124, 0x1126, 0x1131, 0x1132,
    0x1133, 0x1134, 0x1135, 0x1136, 0x1140, 0x1141, 0x1142, 0x1146, 0x1147, 0x1148,
    0x114A, 0x114B, 0x114C, 0x114D, 0x114E, 0x114F, 0x1150, 0x1151, 0xA700, 0xA701,
    0xA702, 0xA703, 0xA704, 0xA705, 0xA706, 0xAE60, 0xAE62, 0xAE63,
];

struct State {
    sequence: u8,
    addresses: BTreeMap<u16, u8>,
    skip_until: BTreeMap<u16, u64>,
    names: BTreeMap<u16, String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            sequence: 0x20,
            addresses: BTreeMap::new(),
            skip_until: BTreeMap::new(),
            names: BTreeMap::new(),
        }
    }
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

enum Reply {
    Ok(Vec<u8>),
    Nak(u8),
    None,
}

fn query(dev: &HidDev, state: &mut State, dst: u8, cls: u8, op: u8, timeout_ms: u64) -> Reply {
    let sequence = state.sequence;
    state.sequence = state.sequence.wrapping_add(1);

    dev.flush();
    if !dev.write(&[0x05, dst, 0x00, sequence, 0x46, cls, op], 300) {
        return Reply::None;
    }

    let deadline = tick_ms().saturating_add(timeout_ms);
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            return Reply::None;
        }
        let Some(reply) = dev.read(remaining as u32) else {
            return Reply::None;
        };
        if reply.len() < 7 {
            continue;
        }
        if reply.first().copied() != Some(0x05)
            || reply.get(1).copied() != Some(0x00)
            || reply.get(2).copied() != Some(dst)
            || reply.get(3).copied() != Some(sequence)
            || reply.get(4).copied().unwrap_or(0) & 0xC0 != 0xC0
        {
            continue;
        }
        if reply.get(5).copied() == Some(0xFE) {
            return Reply::Nak(reply.get(6).copied().unwrap_or(0));
        }

        let length = usize::from(reply.get(4).copied().unwrap_or(0) & 0x3F);
        if reply.get(5).copied() != Some(cls)
            || reply.get(6).copied() != Some(op)
            || length < 6
            || length + 1 > reply.len()
        {
            continue;
        }
        let Some(payload) = reply.get(7..length + 1) else {
            continue;
        };
        return Reply::Ok(payload.to_vec());
    }
}

fn headset_name(dev: &HidDev, state: &mut State, address: u8) -> String {
    let Reply::Ok(payload) = query(dev, state, address, 0x02, 0x00, 400) else {
        return String::new();
    };
    let Some(&name_len) = payload.first() else {
        return String::new();
    };
    let name_len = usize::from(name_len);
    if name_len == 0 {
        return String::new();
    }
    let Some(bytes) = payload.get(1..name_len + 1) else {
        return String::new();
    };
    String::from_utf8(bytes.to_vec()).unwrap_or_default()
}

pub fn poll_jabra(ctx: &mut PollContext) {
    let mutex = STATE.get_or_init(|| Mutex::new(State::default()));
    let mut state = mutex.lock().unwrap_or_else(|p| p.into_inner());
    let now = tick_ms();

    for (vid, pid) in ctx.products(JABRA) {
        if DECT_BASES.binary_search(&pid).is_ok() {
            continue;
        }
        if state.skip_until.get(&pid).is_some_and(|&until| now < until) {
            continue;
        }

        let mut colls: Vec<HidColl> = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFF00
                    && (coll.usage == 0x05 || coll.usage == 0x01)
                    && coll.out_len >= 64
                    && coll.in_len >= 64
            })
            .into_iter()
            .cloned()
            .collect();
        // Products with both collections answer on usage 05.
        colls.sort_by_key(|coll| if coll.usage == 0x05 { 0 } else { 1 });

        let mut reported = false;
        let mut probed = false;
        let mut skippable = true;
        let mut all_nak = true;

        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let known = state.addresses.get(&pid).copied();
            let dongle = known.map_or_else(
                || hid_product(&coll).contains("Link"),
                |address| address == DONGLE_HEADSET,
            );
            let order: Vec<u8> = match known {
                Some(address) => vec![address],
                None if dongle => vec![DONGLE_HEADSET, USB_HEADSET],
                None => vec![USB_HEADSET, DONGLE_HEADSET],
            };

            if dongle || order.len() == 1 {
                skippable = false;
            }

            let mut answer: Option<(u8, bool, Vec<u8>)> = None;
            for address in order {
                match query(&dev, &mut state, address, 0x12, 0x02, 700) {
                    Reply::Ok(payload) if payload.len() >= 2 => {
                        answer = Some((address, false, payload));
                        break;
                    }
                    Reply::Nak(reason) => {
                        // A dongle can report its headset offline while remaining present.
                        if address == DONGLE_HEADSET
                            && (dongle || reason == NAK_PEER_OFFLINE)
                        {
                            answer = Some((address, true, Vec::new()));
                            break;
                        }
                    }
                    Reply::Ok(_) | Reply::None => all_nak = false,
                }
            }

            let Some((address, offline, payload)) = answer else {
                state.addresses.remove(&pid);
                probed = true;
                continue;
            };
            state.addresses.insert(pid, address);

            let key = format!("jabra:{}", hex4(pid));
            let via = if address == DONGLE_HEADSET {
                "Jabra Link dongle"
            } else {
                "USB cable"
            };
            let mut status = DeviceStatus::new(&key, "", via, DeviceKind::Headset);
            if offline {
                status.connected = false;
                status.name = state
                    .names
                    .remove(&pid)
                    .unwrap_or_else(|| "Jabra headset".to_owned());
            } else {
                status.percent = payload.get(1).copied().filter(|&value| value <= 100);
                status.charging = payload.first().is_some_and(|flags| flags & 0x01 != 0);
                if !state.names.contains_key(&pid) {
                    let name = headset_name(&dev, &mut state, address);
                    state.names.insert(
                        pid,
                        if name.is_empty() {
                            "Jabra headset".to_owned()
                        } else {
                            name
                        },
                    );
                }
                status.name = state.names.get(&pid).cloned().unwrap_or_default();
            }

            ctx.add(status, JABRA, pid);
            reported = true;
            break;
        }

        if !reported && probed && skippable {
            state.skip_until.insert(
                pid,
                if all_nak {
                    u64::MAX
                } else {
                    now.saturating_add(SILENT_RETRY_MS)
                },
            );
        }
    }
}
