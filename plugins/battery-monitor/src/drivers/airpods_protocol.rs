// Apple AirPods / Beats battery protocol decoders and BLE broadcast selection.
//
// AAP protocol details: librepods (docs/AAP Definitions.md), arctumn/ntpods,
// kylianxdev/Earlo, and FIocker/aap-head-tracker.
// BLE Continuity layout: OpenPods, AirPodsDesktop, and librepods.

pub const AAP_PSM: u16 = 0x1001;
pub const AAP_HEADER: [u8; 4] = [0x04, 0x00, 0x04, 0x00];
pub const AAP_HANDSHAKE: [u8; 16] = [
    0x00, 0x00, 0x04, 0x00, 0x01, 0x00, 0x02, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
pub const AAP_HOST_CAPABILITIES: [u8; 14] = [
    0x04, 0x00, 0x04, 0x00, 0x4D, 0x00, 0xFF, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];
pub const AAP_REQUEST_NOTIFICATIONS: [u8; 10] = [
    0x04, 0x00, 0x04, 0x00, 0x0F, 0x00, 0xFF, 0xFF, 0xFF, 0xFF,
];

#[derive(Clone, Copy, Debug, Default)]
pub struct BatteryReading {
    pub single_model: bool,
    pub single: Option<u8>,
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub box_level: Option<u8>,
    pub single_charging: bool,
    pub left_charging: bool,
    pub right_charging: bool,
    pub box_charging: bool,
}

impl BatteryReading {
    pub fn has_any(&self) -> bool {
        self.single.is_some()
            || self.left.is_some()
            || self.right.is_some()
            || self.box_level.is_some()
    }
}

// [04 00 04 00] [04 00] [count]
// { [type] [01] [level 0..100] [status] [01] } * count
pub fn parse_battery_packet(data: &[u8]) -> Option<BatteryReading> {
    if data.len() < 7
        || data.get(..4) != Some(AAP_HEADER.as_slice())
        || data.get(4) != Some(&0x04)
        || data.get(5) != Some(&0x00)
    {
        return None;
    }

    let count = usize::from(*data.get(6)?);
    if !(1..=4).contains(&count) || data.len() < 7 + count * 5 {
        return None;
    }

    let mut parsed = BatteryReading::default();
    for i in 0..count {
        let off = 7 + i * 5;
        let kind = *data.get(off)?;
        let raw_level = *data.get(off + 2)?;
        let raw_status = *data.get(off + 3)?;

        // Disconnected, absent, invalid, or uninitialized slot.
        if raw_status == 0x04
            || raw_level == 0xFF
            || raw_level > 100
            || (raw_status == 0x00 && raw_level == 0)
        {
            continue;
        }

        // 0x05 means charging in the case.
        let charging = raw_status == 0x01 || raw_status == 0x05;
        match kind {
            0x01 => {
                parsed.single_model = true;
                parsed.single = Some(raw_level);
                parsed.single_charging = charging;
            }
            0x02 => {
                parsed.right = Some(raw_level);
                parsed.right_charging = charging;
            }
            0x04 => {
                parsed.left = Some(raw_level);
                parsed.left_charging = charging;
            }
            0x08 => {
                parsed.box_level = Some(raw_level);
                parsed.box_charging = charging;
            }
            _ => {}
        }
    }

    parsed.has_any().then_some(parsed)
}

// Preserve components omitted or disconnected in a partial packet.
pub fn merge_battery(dst: &mut BatteryReading, src: &BatteryReading) {
    if src.single_model {
        dst.single_model = true;
    }
    if let Some(level) = src.single {
        dst.single = Some(level);
        dst.single_charging = src.single_charging;
    }
    if let Some(level) = src.left {
        dst.left = Some(level);
        dst.left_charging = src.left_charging;
    }
    if let Some(level) = src.right {
        dst.right = Some(level);
        dst.right_charging = src.right_charging;
    }
    if let Some(level) = src.box_level {
        dst.box_level = Some(level);
        dst.box_charging = src.box_charging;
    }
}

// Extract complete packets from a stream, retaining an incomplete trailing packet or prefix.
pub fn extract_battery_packets(buf: &mut Vec<u8>, merged: &mut BatteryReading) -> bool {
    const MAX_BUFFER_BYTES: usize = 4096;
    let mut updated = false;
    let mut cursor = 0;
    let mut wait_more = false;

    while cursor + 4 <= buf.len() {
        let Some(relative_pos) = buf[cursor..]
            .windows(AAP_HEADER.len())
            .position(|window| window == AAP_HEADER)
        else {
            cursor = buf.len();
            break;
        };
        let pos = cursor + relative_pos;

        if pos + 7 > buf.len() {
            buf.drain(..pos);
            wait_more = true;
            break;
        }

        if buf.get(pos + 4) == Some(&0x04) && buf.get(pos + 5) == Some(&0x00) {
            let count = usize::from(*buf.get(pos + 6).unwrap_or(&0));
            if (1..=4).contains(&count) {
                let packet_len = 7 + count * 5;
                if pos + packet_len > buf.len() {
                    buf.drain(..pos);
                    wait_more = true;
                    break;
                }
                if let Some(packet) = buf.get(pos..pos + packet_len).and_then(parse_battery_packet) {
                    merge_battery(merged, &packet);
                    updated = true;
                }
                cursor = pos + packet_len;
                continue;
            }
        }

        cursor = pos + 4;
    }

    if !wait_more {
        let available = buf.len().saturating_sub(cursor);
        let keep = (1..=available.min(3))
            .rev()
            .find(|&length| buf.ends_with(&AAP_HEADER[..length]))
            .unwrap_or(0);
        if keep > 0 {
            let discard = buf.len() - keep;
            buf.drain(..discard);
        } else {
            buf.clear();
        }
    }

    if buf.len() > MAX_BUFFER_BYTES {
        let discard = buf.len() - 3;
        buf.drain(..discard);
    }
    updated
}

#[derive(Clone, Copy, Debug)]
pub struct Advert {
    pub model: u16,
    pub single: bool,
    pub left_broadcasts: bool,
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub box_level: Option<u8>,
    pub left_chg: bool,
    pub right_chg: bool,
    pub box_chg: bool,
    pub rssi: i32,
    pub tick: u64,
}

impl Default for Advert {
    fn default() -> Self {
        Self {
            model: 0,
            single: false,
            left_broadcasts: false,
            left: None,
            right: None,
            box_level: None,
            left_chg: false,
            right_chg: false,
            box_chg: false,
            rssi: -127,
            tick: 0,
        }
    }
}

pub fn level(nibble: u8) -> Option<u8> {
    (nibble <= 10).then_some(nibble * 10)
}

pub fn is_single_battery_model(model: u16) -> bool {
    matches!(
        model,
        0x200A // AirPods Max (Lightning)
            | 0x201F // AirPods Max (USB-C)
            | 0x202D // AirPods Max 2
            | 0x2003 // Powerbeats 3
            | 0x2005 // BeatsX
            | 0x2006 // Beats Solo 3
            | 0x2009 // Beats Studio 3
            | 0x200C // Beats Solo Pro
            | 0x200D // Powerbeats 4
            | 0x2010 // Beats Flex
            | 0x2017 // Beats Studio Pro
            | 0x2025 // Beats Solo 4
            | 0x201A // Beats Pill (2024), a speaker
    )
}

pub fn is_speaker_model(model: u16) -> bool {
    model == 0x201A
}

pub fn parse_proximity_tlv(data: &[u8]) -> Option<Advert> {
    // Paired status mode; 0x00 is pairing mode.
    if data.len() < 27
        || data.get(0) != Some(&0x07)
        || data.get(1) != Some(&0x19)
        || data.get(2) != Some(&0x01)
    {
        return None;
    }

    let model = u16::from(*data.get(3)?) | (u16::from(*data.get(4)?) << 8);
    if model & 0xFF00 != 0x2000 {
        return None;
    }

    let flags = *data.get(5)?;
    let levels = *data.get(6)?;
    let case_and_charging = *data.get(7)?;
    let current = levels & 0x0F;
    let other = levels >> 4;
    let charging = case_and_charging >> 4;
    let mut advert = Advert {
        model,
        single: is_single_battery_model(model),
        left_broadcasts: flags & 0x20 != 0,
        ..Advert::default()
    };

    if advert.single {
        let mut percent = level(current);
        let mut is_charging = charging & 0x01 != 0;
        if current == 0 && (1..=10).contains(&other) {
            percent = level(other);
            is_charging = charging & 0x02 != 0;
        }
        advert.left = percent;
        advert.left_chg = is_charging;
        return percent.map(|_| advert);
    }

    advert.left = level(if advert.left_broadcasts { current } else { other });
    advert.right = level(if advert.left_broadcasts { other } else { current });
    advert.left_chg = advert.left.is_some()
        && (charging & (if advert.left_broadcasts { 0x01 } else { 0x02 })) != 0;
    advert.right_chg = advert.right.is_some()
        && (charging & (if advert.left_broadcasts { 0x02 } else { 0x01 })) != 0;
    advert.box_level = level(case_and_charging & 0x0F);
    advert.box_chg = advert.box_level.is_some() && (charging & 0x04) != 0;

    (advert.left.is_some() || advert.right.is_some() || advert.box_level.is_some())
        .then_some(advert)
}

pub fn parse(buf: &[u8]) -> Option<Advert> {
    // Another Continuity TLV may precede type 0x07.
    let mut i = 0;
    while i + 1 < buf.len() {
        let kind = *buf.get(i)?;
        let length = usize::from(*buf.get(i + 1)?);
        let end = i + 2 + length;
        if end > buf.len() {
            break;
        }
        if kind == 0x07 {
            if let Some(advert) = buf.get(i..end).and_then(parse_proximity_tlv) {
                return Some(advert);
            }
        }
        i = end;
    }
    None
}

// A 10-second active RSSI window lets stale rotating addresses yield promptly.
pub fn pick_best_advert(
    adverts: &[Advert],
    pid: u16,
    connected: bool,
    now_tick: u64,
) -> Option<Advert> {
    const ACTIVE_WINDOW_MS: u64 = 10_000;
    let max_age = if connected { 300_000 } else { 90_000 };
    let min_rssi = if connected { -90 } else { -80 };
    let mut best: Option<Advert> = None;

    for advert in adverts {
        if pid != 0 && advert.model != pid {
            continue;
        }
        let age = now_tick.saturating_sub(advert.tick);
        if age > max_age || advert.rssi < min_rssi {
            continue;
        }

        let active = age < ACTIVE_WINDOW_MS;
        let replace = match best {
            None => true,
            Some(previous) => {
                let best_age = now_tick.saturating_sub(previous.tick);
                let best_active = best_age < ACTIVE_WINDOW_MS;
                (active && !best_active)
                    || (active
                        && best_active
                        && (advert.rssi > previous.rssi
                            || (advert.rssi == previous.rssi
                                && advert.tick > previous.tick)))
                    || (!active && !best_active && advert.tick > previous.tick)
            }
        };
        if replace {
            best = Some(*advert);
        }
    }

    let mut best = best?;
    if !best.single {
        let need_left = best.left.is_none();
        let need_right = best.right.is_none();
        let need_box = best.box_level.is_none();
        let mut fill_left_tick = 0;
        let mut fill_right_tick = 0;
        let mut fill_box_tick = 0;

        for advert in adverts {
            if advert.model != best.model || advert.single || advert.rssi < min_rssi {
                continue;
            }
            if (i64::from(advert.rssi) - i64::from(best.rssi)).abs() > 15 {
                continue;
            }
            if advert.tick.abs_diff(best.tick) > 15_000 {
                continue;
            }

            if need_left {
                if let Some(level) = advert.left {
                    if best.left.is_none() || advert.tick >= fill_left_tick {
                        best.left = Some(level);
                        best.left_chg = advert.left_chg;
                        fill_left_tick = advert.tick;
                    }
                }
            }
            if need_right {
                if let Some(level) = advert.right {
                    if best.right.is_none() || advert.tick >= fill_right_tick {
                        best.right = Some(level);
                        best.right_chg = advert.right_chg;
                        fill_right_tick = advert.tick;
                    }
                }
            }
            if need_box {
                if let Some(level) = advert.box_level {
                    if best.box_level.is_none() || advert.tick >= fill_box_tick {
                        best.box_level = Some(level);
                        best.box_chg = advert.box_chg;
                        fill_box_tick = advert.tick;
                    }
                }
            }
        }
    }

    Some(best)
}
