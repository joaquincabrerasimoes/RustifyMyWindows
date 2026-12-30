// AULA BY receiver protocol from github.com/PyFlat/Device-Battery-Info,
// github.com/deepan-alve/womier-l65-linux and github.com/ushineko/sanshoku.
// MCHOSE identities and frames from the official M HUB web driver
// (www.mchose.com.cn), also documented by github.com/wushuai0802/myfinder-device-battery.
// HERO 68 Air protocol from an AULA Hub USB capture.
// SC580 protocol from github.com/Crucialjun/omarchy-aula-SC580 (MIT),
// reverse engineered from CBMouse.exe and verified on an SC580.

use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const RECEIVERS: [(u16, u16); 14] = [
    (0x3554, 0xFA09), (0x3554, 0xFB40), (0x41E4, 0x2001),
    (0x41E4, 0x2004), (0x05AC, 0x024F), (0x3554, 0xFA08),
    (0x3837, 0x201B), (0x258A, 0x01BB), (0x258A, 0x0150),
    (0x258A, 0x0148), (0x258A, 0x0233), (0x258A, 0x01E4),
    (0x379A, 0xA009), (0x379A, 0xA006),
];

const RECEIVER_NAMES: [(u16, u16, &str); 8] = [
    (0x3837, 0x201B, "MCHOSE G87 V2"),
    (0x258A, 0x01BB, "MCHOSE Z75S"),
    (0x258A, 0x0150, "Royal Kludge RK-S98"),
    (0x258A, 0x0148, "Royal Kludge RK-M75"),
    (0x258A, 0x0233, "Wireless keyboard"),
    (0x258A, 0x01E4, "LORGAR KBP70TKLW"),
    (0x379A, 0xA009, "HELLYBERRY HK75PW"),
    (0x379A, 0xA006, "HELLYBERRY HK75WL"),
];

const MODELS: [([u8; 6], &str); 20] = [
    ([0x03, 0, 0, 0, 0x02, 0x1C], "MCHOSE G87"),
    ([0x03, 0, 0, 0, 0, 0x77], "MCHOSE K99"),
    ([0x03, 0, 0, 0, 0x01, 0xDF], "MCHOSE K99 V2"),
    ([0x03, 0, 0, 0, 0x01, 0x32], "MCHOSE G98"),
    ([0x03, 0, 0, 0, 0, 0xD6], "MCHOSE X75"),
    ([0x0A, 0, 0, 0, 0, 0x03], "MCHOSE G98 Pro"),
    ([0x03, 0, 0, 0, 0x01, 0xC6], "MCHOSE X75 V2"),
    ([0x03, 0, 0, 0, 0x01, 0x15], "MCHOSE G75 Pro"),
    ([0x0A, 0, 0, 0, 0, 0x18], "MCHOSE G98 V2"),
    ([0x0A, 0, 0, 0, 0, 0x2B], "MCHOSE UT98"),
    ([0x0A, 0, 0, 0, 0, 0x01], "MCHOSE Z75"),
    ([0x0A, 0, 0, 0, 0, 0x09], "MCHOSE Z75S"),
    ([0x03, 0, 0, 0, 0x01, 0xC7], "MCHOSE KX75"),
    ([0x03, 0, 0, 0, 0x01, 0x74], "MCHOSE GX87"),
    ([0x03, 0, 0, 0, 0x01, 0xED], "MCHOSE GX87 V2"),
    ([0x03, 0, 0, 0, 0x01, 0x35], "MCHOSE K87"),
    ([0x03, 0, 0, 0, 0x03, 0x35], "MCHOSE G75 V2"),
    ([0x0A, 0, 0, 0, 0, 0x34], "MCHOSE G87 V2"),
    ([0x03, 0, 0, 0, 0, 0x6A], "Redragon Horus Pro"),
    ([0x03, 0, 0, 0, 0x03, 0xDA], "Redragon Horus Pro V2"),
];

fn requested_name(vid: u16, pid: u16) -> Option<&'static str> {
    RECEIVER_NAMES.iter().find(|r| r.0 == vid && r.1 == pid).map(|r| r.2)
}

fn is_apple_id(vid: u16, pid: u16) -> bool {
    vid == 0x05AC && pid == 0x024F
}

fn is_by_collection(c: &HidColl) -> bool {
    if matches!(c.vid, 0x3837 | 0x258A | 0x379A) {
        return c.page == 0xFF02 && c.usage == 0x0002
            && c.in_len == 20 && c.out_len == 20;
    }
    if !is_apple_id(c.vid, c.pid) {
        return (c.page == 0xFF02 || c.page == 0xFF04)
            && c.usage == 0x0002 && c.out_len >= 20 && c.in_len >= 20;
    }
    c.iface == 1 && c.page == 0xFF02 && c.usage == 0x0002
        && c.in_len == 20 && c.out_len == 20
}

fn has_mchose_layout(ctx: &PollContext, vid: u16, pid: u16) -> bool {
    !ctx.find(vid, pid, |c| {
        c.iface == 1 && c.page == 0xFF04 && c.usage == 0x0002
            && c.feat_len > 0 && c.in_len == 0 && c.out_len == 0
    }).is_empty()
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |total, byte| total.wrapping_add(*byte))
}

fn send_request(dev: &HidDev, cmd: u8, packets: u8) -> bool {
    let mut req = [0u8; 20];
    req[0] = 0x13;
    req[1] = cmd;
    req[2] = packets;
    req[19] = sum(&req[..19]);
    dev.write(&req, 500)
}

// Resend every 1.3 seconds within one absolute deadline.
fn exchange(dev: &HidDev, cmd: u8, total_ms: u64) -> Option<Vec<u8>> {
    let start = tick_ms();
    let end = start.saturating_add(total_ms);
    let mut sent = 0u64;
    dev.flush();
    loop {
        let now = tick_ms();
        if now >= end {
            return None;
        }
        if now >= start.saturating_add(sent.saturating_mul(1300)) {
            if !send_request(dev, cmd, (sent & 1) as u8) {
                return None;
            }
            sent += 1;
        }
        let next_send = start.saturating_add(sent.saturating_mul(1300));
        let wait = next_send.min(end).saturating_sub(now).max(1) as u32;
        let before = tick_ms();
        let Some(reply) = dev.read(wait) else {
            // A read that fails immediately indicates an I/O error.
            if tick_ms().saturating_sub(before).saturating_add(20) < u64::from(wait) {
                return None;
            }
            continue;
        };
        if reply.len() < 20 || reply.get(0) != Some(&0x13)
            || reply.get(1).map(|byte| byte & 0x7F) != Some(cmd)
        {
            continue;
        }
        if reply.get(4..19).is_some_and(|data| data.iter().all(|byte| *byte == 0)) {
            continue;
        }
        let checksum = reply.get(19) == Some(&sum(&reply[..19]));
        let mchose = reply.get(19) == Some(&0)
            && reply.get(2) == Some(&1)
            && reply.get(3) == Some(&0);
        if checksum || mchose {
            return Some(reply);
        }
    }
}

fn identify_model(dev: &HidDev) -> Option<&'static str> {
    let reply = exchange(dev, 0x05, 1300)?;
    for offset in [5, 4] {
        if let Some(code) = reply.get(offset..offset + 6) {
            if let Some((_, name)) = MODELS.iter()
                .find(|(model, _)| code == model.as_slice())
            {
                return Some(*name);
            }
        }
    }
    None
}

const HERO_ID: u8 = 0x09;
const HERO_MAGIC: u8 = 0x66;
const HERO_DATA: u8 = 0x0E;
const HERO_ACK: u8 = 0x00;
const HERO_TRAILER_HOST: u8 = 0x08;
const HERO_TRAILER_DEV: u8 = 0x07;
const HERO_DEADLINE_MS: u64 = 1000;
const HERO_RESEND_MS: u64 = 150;

fn hero_header(counter: u8, index: u8, frame_type: u8) -> [u8; 20] {
    let mut frame = [0u8; 20];
    frame[0] = HERO_ID;
    frame[1] = HERO_MAGIC;
    frame[2] = 0x05 | if counter & 4 != 0 { 0x80 } else { 0 };
    frame[3] = index | if counter & 2 != 0 { 0x80 } else { 0 };
    frame[4] = frame_type | if counter & 1 != 0 { 0x80 } else { 0 };
    frame
}

fn hero_data_frame(counter: u8, index: u8, msg: &[u8; 56]) -> [u8; 20] {
    let mut frame = hero_header(counter, index, HERO_DATA);
    let start = usize::from(index - 1) * 14;
    frame[5..19].copy_from_slice(&msg[start..start + 14]);
    frame[19] = sum(&frame[1..19]);
    frame
}

fn hero_trailer(counter: u8, msg: &[u8; 56]) -> [u8; 20] {
    let mut frame = hero_header(counter, 5, HERO_TRAILER_HOST);
    frame[12] = 0xFFu8.wrapping_sub(sum(msg));
    frame[13] = sum(&frame[1..13]);
    frame
}

fn hero_ack(reply: &[u8]) -> Option<[u8; 20]> {
    let mut frame = [0u8; 20];
    frame[0] = HERO_ID;
    frame[1] = HERO_MAGIC;
    frame[2] = *reply.get(2)?;
    frame[3] = *reply.get(3)?;
    frame[4] = *reply.get(4)? & 0x80;
    frame[5] = sum(&frame[1..5]);
    Some(frame)
}

fn is_ack_for(reply: &[u8], frame: &[u8; 20]) -> bool {
    reply.get(4).is_some_and(|byte| {
        byte & 0x7F == HERO_ACK && byte & 0x80 == frame[4] & 0x80
    }) && reply.get(2) == Some(&frame[2])
        && reply.get(3) == Some(&frame[3])
        && reply.get(5).copied() == reply.get(1..5).map(|bytes| sum(bytes))
}

struct HeroLink<'a> {
    dev: &'a HidDev,
    end: u64,
    level: Option<u8>,
    flags: Option<u8>,
    in_reply: bool,
    reply_done: bool,
    io_error: bool,
}

impl<'a> HeroLink<'a> {
    fn new(dev: &'a HidDev) -> Self {
        Self {
            dev,
            end: tick_ms().saturating_add(HERO_DEADLINE_MS),
            level: None,
            flags: None,
            in_reply: false,
            reply_done: false,
            io_error: false,
        }
    }

    fn remaining(&self) -> u32 {
        self.end.saturating_sub(tick_ms()).min(u32::MAX as u64) as u32
    }

    fn send_message(&mut self, msg: &[u8; 56]) -> bool {
        let mut counter = 1u8;
        for index in 1..=4 {
            if !self.send_frame(&hero_data_frame(counter, index, msg)) {
                return false;
            }
            counter = (counter + 1) & 7;
        }
        self.send_frame(&hero_trailer(counter, msg))
    }

    fn wait_for_battery(&mut self) -> Option<(u8, bool)> {
        while !(self.level.is_some() && self.reply_done) {
            if self.read_frame(self.remaining()).is_none() {
                break;
            }
        }
        self.level.map(|level| (level, self.flags.is_some_and(|flags| flags & 0x10 != 0)))
    }

    fn send_frame(&mut self, frame: &[u8; 20]) -> bool {
        while self.remaining() > 0 {
            if !self.dev.write(frame, 500) {
                return false;
            }
            let resend_at = tick_ms().saturating_add(HERO_RESEND_MS);
            loop {
                let wait = resend_at.saturating_sub(tick_ms())
                    .min(u64::from(self.remaining()));
                if wait == 0 {
                    break;
                }
                match self.read_frame(wait as u32) {
                    Some(reply) if is_ack_for(&reply, frame) => return true,
                    Some(_) => {}
                    None if self.io_error => return false,
                    None => break,
                }
            }
        }
        false
    }

    // Acknowledge keyboard data and trailer frames, including unrelated messages.
    fn read_frame(&mut self, mut wait_ms: u32) -> Option<Vec<u8>> {
        loop {
            if wait_ms == 0 {
                return None;
            }
            let before = tick_ms();
            let report = self.dev.read(wait_ms);
            let took = tick_ms().saturating_sub(before);
            let Some(reply) = report else {
                if took.saturating_add(20) < u64::from(wait_ms) {
                    self.io_error = true;
                }
                return None;
            };
            wait_ms = wait_ms.saturating_sub(took.min(u64::from(u32::MAX)) as u32);
            if reply.len() < 20 || reply.get(0) != Some(&HERO_ID)
                || reply.get(1) != Some(&HERO_MAGIC)
            {
                continue;
            }
            match reply.get(4).map(|byte| byte & 0x7F) {
                Some(HERO_DATA) => {
                    if reply.get(19) != Some(&sum(&reply[1..19])) {
                        continue;
                    }
                    if let Some(ack) = hero_ack(&reply) {
                        self.dev.write(&ack, 500);
                    }
                    if reply.get(3).is_some_and(|byte| byte & 0x7F == 1) {
                        self.inspect(&reply);
                    }
                }
                Some(HERO_TRAILER_DEV) => {
                    if let Some(ack) = hero_ack(&reply) {
                        self.dev.write(&ack, 500);
                    }
                    if self.in_reply {
                        self.reply_done = true;
                    }
                    self.in_reply = false;
                }
                _ => {}
            }
            return Some(reply);
        }
    }

    fn inspect(&mut self, reply: &[u8]) {
        self.in_reply = false;
        if reply.get(5) == Some(&0x87) {
            if let Some(level @ 1..=100) = reply.get(11).copied() {
                self.level = Some(level);
                self.flags = reply.get(12).copied();
                self.in_reply = true;
            }
        } else if reply.get(5) == Some(&0xFE)
            && reply.get(6) == Some(&0x05)
            && self.level.is_none()
        {
            if let Some(level @ 1..=100) = reply.get(7).copied() {
                self.level = Some(level);
                self.flags = reply.get(8).copied();
            }
        }
    }
}

fn query_hero_battery(dev: &HidDev) -> Option<(u8, bool)> {
    let mut msg = [0u8; 56];
    msg[0] = 0x09;
    msg[1] = 0x87;
    msg[4] = 0x01;
    dev.flush();
    let mut link = HeroLink::new(dev);
    if !link.send_message(&msg) {
        return None;
    }
    link.wait_for_battery()
}

#[derive(Clone, Copy, Default)]
struct ReceiverState {
    answered: bool,
    misses: i32,
    backoffs: i32,
    first_miss: u64,
    next_try: u64,
}

static RECEIVER_STATES: OnceLock<Mutex<[ReceiverState; RECEIVERS.len()]>> = OnceLock::new();

fn receiver_states() -> &'static Mutex<[ReceiverState; RECEIVERS.len()]> {
    RECEIVER_STATES.get_or_init(|| Mutex::new([ReceiverState::default(); RECEIVERS.len()]))
}

const SC_GET_INFO: u8 = 0x30;
const AJAZZ_GET_INFO: u8 = 0x10;
const SC_OK: u8 = 0;
const SC_BUSY: u8 = 1;
const SC_OFFLINE: u8 = 2;
const SC_DEADLINE_MS: u64 = 1000;
const SC_RESEND_MS: u64 = 250;

enum ScResult {
    Ok(Vec<u8>),
    Offline,
    NoReading,
    Failed,
}

// One request when allow_resend is false; no AJ179 command follows any SC580 answer.
fn sc580_info(dev: &HidDev, allow_resend: bool) -> ScResult {
    let mut req = [0u8; 33];
    req[1] = SC_GET_INFO;
    req[3] = 0x01;
    let end = tick_ms().saturating_add(SC_DEADLINE_MS);
    dev.flush();
    while tick_ms() < end {
        if !dev.write(&req, 500) {
            return ScResult::Failed;
        }
        let resend_at = if allow_resend {
            tick_ms().saturating_add(SC_RESEND_MS)
        } else {
            end
        };
        let mut retry = false;
        while !retry {
            let wait = resend_at.min(end).saturating_sub(tick_ms());
            if wait == 0 {
                break;
            }
            let before = tick_ms();
            let report = dev.read(wait as u32);
            let Some(reply) = report else {
                if tick_ms().saturating_sub(before).saturating_add(20) < wait {
                    return ScResult::Failed;
                }
                continue;
            };
            if reply.len() < 32 {
                continue;
            }
            if matches!(reply.get(0), Some(&0xD1) | Some(&0xD2)) {
                continue;
            }
            if reply.get(0) != Some(&SC_GET_INFO) {
                if allow_resend {
                    retry = true;
                }
                continue;
            }
            match reply.get(1).copied() {
                Some(SC_OK) => {
                    if reply.get(31) != Some(&sum(&reply[4..31])) {
                        continue;
                    }
                    return ScResult::Ok(reply[4..31].to_vec());
                }
                Some(SC_OFFLINE) => return ScResult::Offline,
                Some(SC_BUSY) => {
                    if !allow_resend {
                        return ScResult::NoReading;
                    }
                    sleep_ms(300.min(end.saturating_sub(tick_ms())));
                    retry = true;
                }
                _ => {
                    if !allow_resend {
                        return ScResult::NoReading;
                    }
                    retry = true;
                }
            }
        }
    }
    ScResult::Failed
}

fn poll_sc580(ctx: &mut PollContext) {
    const KEY: &str = "aula:sc580";
    for (vid, pid, cable) in [(0x088D, 0x062E, true), (0x089D, 0x062F, false)] {
        if ctx.is_claimed(vid, pid) {
            continue;
        }
        if ctx.out.iter().any(|status| status.key == KEY) {
            ctx.claim(vid, pid);
            continue;
        }
        let colls = ctx.find(vid, pid, |coll| {
            coll.page == 0xFF02 && coll.usage == 0
                && coll.out_len >= 33 && coll.in_len >= 33
        }).into_iter().cloned().collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let result = sc580_info(&dev, true);
            if matches!(&result, ScResult::Failed) {
                continue;
            }
            ctx.claim(vid, pid);
            // Status 2 means the mouse is asleep or out of range. Keep its last level.
            let offline = match &result {
                ScResult::Offline => true,
                ScResult::Ok(data) => data.get(10) == Some(&0),
                ScResult::NoReading | ScResult::Failed => false,
            };
            let ScResult::Ok(data) = result else {
                if offline {
                    let mut status = DeviceStatus::new(
                        KEY, "AULA SC580",
                        if cable { "USB cable" } else { "2.4 GHz receiver" },
                        DeviceKind::Mouse,
                    );
                    status.asleep = true;
                    status.grace_sec = 1800;
                    ctx.out.push(status);
                }
                break;
            };
            if !offline && !data.get(9).is_some_and(|level| *level <= 100) {
                break;
            }
            let mut status = DeviceStatus::new(
                KEY, "AULA SC580",
                if cable { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            if offline {
                status.asleep = true;
            } else if data.get(8) == Some(&1) {
                // Charging reports a fixed 100, so retain the last real level.
                status.charging = true;
            } else {
                status.percent = data.get(9).copied();
            }
            status.grace_sec = 1800;
            ctx.out.push(status);
            break;
        }
    }
}

fn decode_cbmouse_payload(command: u8, payload: &[u8]) -> Option<(Option<u8>, bool)> {
    if payload.len() < 27 || payload.iter().all(|byte| *byte == 0)
        || payload.get(10) == Some(&0)
    {
        return None;
    }
    let level = *payload.get(9)?;
    if level > 100 {
        return None;
    }
    match command {
        SC_GET_INFO => {
            let charging = payload.get(8) == Some(&1);
            Some((if charging { None } else { Some(level) }, charging))
        }
        AJAZZ_GET_INFO => Some((
            Some(level),
            payload.get(8).is_some_and(|state| *state != 0),
        )),
        _ => None,
    }
}

// CBMouse 33-byte summed battery frame. An SC580 answer prevents the AJ179 query.
pub fn cbmouse_read_battery(coll: &HidColl) -> Option<(u8, bool)> {
    let dev = HidDev::open(coll)?;
    match sc580_info(&dev, false) {
        ScResult::Ok(payload) => {
            let (level, charging) = decode_cbmouse_payload(SC_GET_INFO, &payload)?;
            return level.map(|percent| (percent, charging));
        }
        ScResult::Failed => {}
        ScResult::Offline | ScResult::NoReading => return None,
    }

    dev.flush();
    if !dev.write(&[0x00, AJAZZ_GET_INFO], 500) {
        return None;
    }
    let deadline = tick_ms().saturating_add(1500);
    while tick_ms() < deadline {
        let remaining = deadline.saturating_sub(tick_ms()) as u32;
        let reply = dev.read(remaining)?;
        if reply.len() < 32 || reply.get(0) != Some(&AJAZZ_GET_INFO)
            || reply.get(1) != Some(&0)
            || reply.get(31) != Some(&sum(&reply[4..31]))
        {
            continue;
        }
        let (level, charging) = decode_cbmouse_payload(AJAZZ_GET_INFO, &reply[4..31])?;
        return level.map(|percent| (percent, charging));
    }
    None
}

pub fn poll_aula(ctx: &mut PollContext) {
    poll_sc580(ctx);

    for (index, &(vid, pid)) in RECEIVERS.iter().enumerate() {
        let key = format!("aula:{}:{}", hex4(vid), hex4(pid));
        let present = !ctx.find(vid, pid, |_| true).is_empty();
        {
            let mut states = receiver_states().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let state = &mut states[index];
            if !present {
                *state = ReceiverState::default();
            }
            if !state.answered && ctx.seen_before(&key) {
                state.answered = true;
            }
            if ctx.is_claimed(vid, pid)
                || (!state.answered && state.next_try != 0 && tick_ms() < state.next_try)
            {
                continue;
            }
        }
        if is_apple_id(vid, pid) && !has_mchose_layout(ctx, vid, pid) {
            continue;
        }
        let colls = ctx.find(vid, pid, is_by_collection)
            .into_iter().cloned().collect::<Vec<_>>();
        let mut tried = false;
        let mut answered = false;
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let product = hid::hid_product(&coll);
            let generic = product.contains("2.4G Wireless Receiver")
                || product.contains("MCHOSE 2.4G Wireless");
            let model = if generic || is_apple_id(vid, pid) {
                identify_model(&dev)
            } else {
                None
            };
            let mchose = vid == 0x41E4 || is_apple_id(vid, pid) || model.is_some();
            tried = true;
            let Some(reply) = exchange(&dev, 0x4A, 4000) else {
                continue;
            };
            let Some(level @ 1..=100) = reply.get(5).copied() else {
                continue;
            };
            answered = true;
            let name = if let Some(model) = model {
                model.to_owned()
            } else if let Some(requested) = requested_name(vid, pid) {
                requested.to_owned()
            } else if is_apple_id(vid, pid) && !generic && !product.is_empty() {
                product
            } else if mchose {
                "MCHOSE wireless keyboard".to_owned()
            } else {
                "AULA wireless keyboard".to_owned()
            };
            let mut status = DeviceStatus::new(
                &key, &name, "2.4 GHz receiver", DeviceKind::Keyboard,
            );
            status.charging = reply.get(6).is_some_and(|state| state >> 4 == 1);
            // A wired keyboard can hold a stale level; 100 is still shown.
            if !status.charging || level == 100 {
                status.percent = Some(level);
            }
            status.grace_sec = 1800;
            ctx.add(status, vid, pid);
            break;
        }
        let mut states = receiver_states().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = &mut states[index];
        if answered {
            state.answered = true;
        } else if tried && !state.answered {
            let now = tick_ms();
            if state.misses == 0 {
                state.first_miss = now;
            }
            state.misses += 1;
            // Silent shared receivers back off after five minutes.
            if state.misses >= 3 && now.saturating_sub(state.first_miss) >= 5 * 60 * 1000 {
                let doublings = state.backoffs.min(4) as u32;
                state.backoffs += 1;
                let delay = (5u64 * 60 * 1000 << doublings).min(60 * 60 * 1000);
                state.next_try = now.saturating_add(delay);
            }
        }
    }

    for (vid, pid) in ctx.products(0x372E) {
        if pid != 0x106C {
            continue;
        }
        let colls = ctx.find(vid, pid, |coll| {
            coll.page == 0xFF60 && coll.usage == 0x0061
                && coll.out_len >= 20 && coll.in_len >= 20
        }).into_iter().cloned().collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let Some((level, charging)) = query_hero_battery(&dev) else {
                continue;
            };
            let key = format!("aula:{}:{}", hex4(vid), hex4(pid));
            let mut status = DeviceStatus::new(
                &key, "AULA wireless keyboard", "2.4 GHz receiver",
                DeviceKind::Keyboard,
            );
            status.percent = Some(level);
            status.charging = charging;
            ctx.add(status, vid, pid);
            break;
        }
    }
}
