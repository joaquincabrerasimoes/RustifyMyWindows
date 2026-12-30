// Evision keyboards on the shared 2.4 GHz receiver or USB cable.
// ATK V75X protocol: HaloBattery (github.com/HeyOkay/HaloBattery,
// providers/atk_keyboard.py, MIT) and ATK HUB 3.2.29.
// VGN / VXE models and command: VGN HUB (drive.vgnlab.com.cn).
// The receiver is queried at most every 10 minutes so sleeping keyboards
// are not repeatedly woken.

use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x320F;
const RECEIVER: u16 = 0x5088;
const CABLE: u16 = 0x5055;
const RECEIVER_INTERVAL_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Copy)]
struct Model {
    product: &'static str,
    vgn: bool,
}

const MODELS: &[Model] = &[
    Model { product: "ATK V75X 2.4G Dongle", vgn: false },
    Model { product: "ATK V75X", vgn: false },
    Model { product: "VGN S99 2.4G Dongle", vgn: true },
    Model { product: "VGN S99", vgn: true },
    Model { product: "VGN V98pro V2 2.4G Dongle", vgn: true },
    Model { product: "VGN V98pro V2", vgn: true },
    Model { product: "VGN V98 PRO 2.4G Dongle", vgn: true },
    Model { product: "VGN V98pro", vgn: true },
    Model { product: "VGN N75 PRO 2.4G Dongle", vgn: true },
    Model { product: "VGN N75 PRO", vgn: true },
    Model { product: "VGN VXE75 V2 2.4G Dongle", vgn: true },
    Model { product: "VGN VXE75 V2", vgn: true },
    Model { product: "VGN VXE75 2.4G Dongle", vgn: true },
    Model { product: "VGN VXE75", vgn: true },
    Model { product: "VXE V87 2.4G Dongle", vgn: true },
    Model { product: "VXE V87 RGB", vgn: true },
    // Generic receiver name, including the Feker Alice80.
    Model { product: "Wireless Gaming Keyboard", vgn: false },
    // First Wobkey Rainy 75 hardware uses this Evision controller on the cable ID.
    Model { product: "Rainy 75", vgn: false },
];

fn find_model(name: &str) -> Option<Model> {
    let name = name.trim_end_matches(' ');
    MODELS.iter().copied().find(|model| name.eq_ignore_ascii_case(model.product))
}

fn keyboard_name(product: &str) -> &str {
    const SUFFIX: &str = " 2.4G Dongle";
    if product.len() > SUFFIX.len()
        && product
            .get(product.len() - SUFFIX.len()..)
            .is_some_and(|end| end.eq_ignore_ascii_case(SUFFIX))
    {
        &product[..product.len() - SUFFIX.len()]
    } else {
        product
    }
}

fn advance_sequence(sequence: &mut u16) {
    *sequence = *sequence % u16::MAX + 1;
}

fn read_battery(coll: &HidColl, vgn: bool, sequence: &mut u16) -> Option<(u8, bool)> {
    advance_sequence(sequence);
    let dev = HidDev::open(coll)?;
    dev.flush();

    let mut request = [0u8; 32];
    request[0] = 0x04;
    request[1] = *sequence as u8;
    request[2] = (*sequence >> 8) as u8;
    request[3] = 0x1A;
    request[4] = if vgn { 0x06 } else { 0x00 };
    if !dev.write(&request, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(2500);
    while tick_ms() < end {
        let Some(reply) = dev.read(100) else {
            continue;
        };
        if reply.len() < 10
            || reply.get(0) != Some(&0x04)
            || reply.get(1) != Some(&request[1])
            || reply.get(2) != Some(&request[2])
            || reply.get(3) != Some(&0x1A)
            || reply.get(5) != Some(&0)
            || reply.get(6) != Some(&0)
        {
            continue;
        }
        let (Some(&percent), Some(&state)) = (reply.get(8), reply.get(9)) else {
            continue;
        };
        if percent > 100 || state > 2 {
            return None;
        }
        return Some((percent, state == 1 || state == 2));
    }
    None
}

const Z87_VID: u16 = 0x373B;

#[derive(Clone, Copy)]
struct Z87Model {
    pid: u16,
    product: &'static str,
    key: &'static str,
    name: &'static str,
}

const Z87_MODELS: &[Z87Model] = &[
    Z87Model {
        pid: 0x1012,
        product: "ATK Z87 Dongle",
        key: "atk_keyboard:1012",
        name: "ATK Z87",
    },
    Z87Model {
        pid: 0x305F,
        product: "ATK V100 2.4G Dongle",
        key: "atk_keyboard:305F",
        name: "ATK V100",
    },
];

#[derive(Default)]
struct Z87Cache {
    sequence: u16,
    next_ask: u64,
    percent: Option<u8>,
    charging: bool,
}

#[derive(Default)]
struct KeyboardState {
    sequence: u16,
    next_ask: u64,
    last_percent: Option<u8>,
    last_charging: bool,
    z87: [Z87Cache; 2],
}

fn state() -> &'static Mutex<KeyboardState> {
    static STATE: OnceLock<Mutex<KeyboardState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(KeyboardState::default()))
}

fn read_z87_battery(coll: &HidColl, sequence: &mut u16) -> Option<(u8, bool)> {
    advance_sequence(sequence);
    let dev = HidDev::open(coll)?;
    dev.flush();

    // HidDev pads this 32-byte request to the Z87's 64-byte output report.
    let mut request = [0u8; 32];
    request[0] = 0x04;
    request[1] = *sequence as u8;
    request[2] = (*sequence >> 8) as u8;
    request[3] = 0x1A;
    let end = tick_ms().saturating_add(1000);
    if !dev.write(&request, 500) {
        return None;
    }

    loop {
        let now = tick_ms();
        if now >= end {
            return None;
        }
        let timeout = end.saturating_sub(now).min(u32::MAX as u64) as u32;
        let reply = dev.read(timeout)?;
        if reply.len() < 4
            || reply.get(0) != Some(&0x04)
            || reply.get(1) != Some(&request[1])
            || reply.get(2) != Some(&request[2])
        {
            continue;
        }
        if coll.vid == Z87_VID && reply.get(3) == Some(&0xFF) {
            return None; // Sleeping keyboard.
        }
        if reply.len() < 10
            || reply.get(3) != Some(&0x1A)
            || reply.get(5) != Some(&0)
            || reply.get(6) != Some(&0)
        {
            continue;
        }
        let (Some(&percent), Some(&charge_state)) = (reply.get(8), reply.get(9)) else {
            continue;
        };
        if percent > 100 || charge_state > 2 {
            return None;
        }
        return Some((percent, charge_state == 1 || charge_state == 2));
    }
}

fn poll_z87_model(ctx: &mut PollContext, model: Z87Model, cache: &mut Z87Cache) {
    if ctx.is_claimed(Z87_VID, model.pid) {
        return;
    }

    let collections = ctx
        .find(Z87_VID, model.pid, |coll| {
            coll.page == 0xFF1C
                && coll.usage == 0x0092
                && coll.in_len == 64
                && coll.out_len == 64
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        let product = hid::hid_product(&coll);
        if !product.trim_end_matches(' ').eq_ignore_ascii_case(model.product) {
            continue;
        }

        let now = tick_ms();
        if now >= cache.next_ask {
            cache.next_ask = now.saturating_add(RECEIVER_INTERVAL_MS);
            if let Some((percent, charging)) = read_z87_battery(&coll, &mut cache.sequence) {
                cache.percent = Some(percent);
                cache.charging = charging;
            } else {
                cache.percent = None;
                cache.charging = false;
                cache.next_ask = now.saturating_add(30 * 1000);
            }
        }

        let mut status = DeviceStatus::new(
            model.key,
            model.name,
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        status.grace_sec = 1800;
        status.percent = cache.percent;
        status.charging = cache.charging;
        status.asleep = status.percent.is_none();
        ctx.add(status, Z87_VID, model.pid);
        return;
    }

    // Reconnects should not inherit an old receiver reading.
    *cache = Z87Cache::default();
}

pub fn poll_atk_keyboard(ctx: &mut PollContext) {
    let mut state = state().lock().unwrap_or_else(|poison| poison.into_inner());

    // Keep the Z87 caches separate from the VGN/VXE/Feker/V75X path.
    for (index, model) in Z87_MODELS.iter().copied().enumerate() {
        poll_z87_model(ctx, model, &mut state.z87[index]);
    }

    // The cable wins when both connections are present.
    for pid in [CABLE, RECEIVER] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let cable = pid == CABLE;
        let collections = ctx
            .find(VID, pid, |coll| coll.page == 0xFF1C && coll.usage == 0x0092)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            let product = hid::hid_product(&coll);
            let Some(model) = find_model(&product) else {
                continue;
            };

            let mut status = DeviceStatus::new(
                "atk_keyboard:5088",
                keyboard_name(model.product),
                if cable { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Keyboard,
            );
            status.grace_sec = 1800;

            let now = tick_ms();
            let ask = cable || now >= state.next_ask;
            let mut reading = None;
            if ask {
                reading = read_battery(&coll, model.vgn, &mut state.sequence);
                if let Some((percent, charging)) = reading {
                    state.last_percent = Some(percent);
                    state.last_charging = charging;
                    state.next_ask = now.saturating_add(RECEIVER_INTERVAL_MS);
                } else {
                    let delay = if state.last_percent.is_none() {
                        30 * 1000
                    } else {
                        RECEIVER_INTERVAL_MS
                    };
                    state.next_ask = now.saturating_add(delay);
                }
            }

            if ask {
                if let Some((percent, charging)) = reading {
                    status.percent = Some(percent);
                    status.charging = charging;
                } else {
                    // No reply: asleep, off or busy. Retain the cached value for later polls.
                    status.asleep = true;
                }
            } else {
                status.percent = state.last_percent;
                status.charging = state.last_charging;
                status.asleep = status.percent.is_none();
            }

            ctx.add(status, VID, pid);
            if cable {
                ctx.claim(VID, RECEIVER);
            }
            return;
        }
    }
}
