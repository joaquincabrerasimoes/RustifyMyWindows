// Google Fast Pair battery broadcast layout:
// developers.google.com/nearby/fast-pair/specifications/extensions/batterynotification
// Match broadcasts by the public Bluetooth address paired in Windows.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::util::tick_ms;

#[derive(Clone, Copy, Debug, Default)]
pub struct FastPairBattery {
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
    pub left_charging: bool,
    pub right_charging: bool,
    pub case_charging: bool,
    pub tick: u64,
}

static BATTERY: OnceLock<Mutex<HashMap<u64, FastPairBattery>>> = OnceLock::new();

fn battery_map() -> &'static Mutex<HashMap<u64, FastPairBattery>> {
    BATTERY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn component(byte: u8) -> (Option<u8>, bool) {
    let level = byte & 0x7F;
    if level <= 100 {
        (Some(level), byte & 0x80 != 0)
    } else {
        (None, false)
    }
}

fn parse(data: &[u8]) -> Option<FastPairBattery> {
    if data.len() < 2 || data[0] != 0x00 {
        return None;
    }

    let mut index = 1;
    while index < data.len() {
        let header = data[index];
        let length = usize::from(header >> 4);
        let field_type = header & 0x0F;
        let end = index.checked_add(1 + length)?;
        let field = data.get(index + 1..end)?;
        if (field_type == 3 || field_type == 4) && length >= 1 {
            let mut battery = FastPairBattery::default();
            (battery.left, battery.left_charging) = component(field[0]);
            if let Some(&byte) = field.get(1) {
                (battery.right, battery.right_charging) = component(byte);
            }
            if let Some(&byte) = field.get(2) {
                (battery.case, battery.case_charging) = component(byte);
            }
            return (battery.left.is_some()
                || battery.right.is_some()
                || battery.case.is_some())
            .then_some(battery);
        }
        index = end;
    }
    None
}

pub fn on_advert(addr: u64, data: &[u8]) {
    if let Some(mut battery) = parse(data) {
        battery.tick = tick_ms();
        battery_map()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(addr, battery);
    }
}

pub fn fast_pair_lookup(addr: u64) -> Option<FastPairBattery> {
    let now = tick_ms();
    battery_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&addr)
        .copied()
        .filter(|battery| now.wrapping_sub(battery.tick) < 5 * 60 * 1000)
}
