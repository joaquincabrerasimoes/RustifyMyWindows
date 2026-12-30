// Razer headset vendor protocols. Protocol credits: OpenRazer PRs #2794, #2862
// and #2899; ReedME/omarchy-blackshark-v3; OpenRazer issue #1280;
// HeyOkay/HaloBattery; mehdibouchami/razer-barracuda-x-battery;
// nightdevx/barracuda-x-battery; KhromotozzDevOut/razer-barracuda-battery-tray;
// tochtlani/synapseless; itayavra/batterywatch; WilsonMerlo/BatteryTray;
// Modzeleczek/RazerNariBatteryLevel; juanjodarko/razer-nari-pairing.
// BlackShark V2 HyperSpeed framing: justik13/razer-blackshark-v2-hyperspeed-webhid (MIT).
// Kraken device list and framing: HaloBattery (GPL-3.0).
// Nari status layout: BrimDeck (Apache-2.0).
//
// Barracuda X (2022) receiver queries can mute the headset until it is
// power-cycled and the receiver replugged. Limit query rounds, allow a newly
// seen receiver to settle, and back off after failed rounds.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const VID: u16 = 0x1532;
const MIN_INTERVAL_MS: u64 = 5 * 60 * 1000;

#[derive(Clone)]
struct Cached {
    at: u64,
    status: DeviceStatus,
}

static CACHE: OnceLock<Mutex<BTreeMap<u16, Cached>>> = OnceLock::new();
static HS_SEQ: Mutex<u8> = Mutex::new(0);
static V3X_TXID: Mutex<u8> = Mutex::new(0x40);

fn cached(pid: u16) -> Option<DeviceStatus> {
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let guard = cache.lock().unwrap_or_else(|p| p.into_inner());
    guard
        .get(&pid)
        .filter(|entry| tick_ms().wrapping_sub(entry.at) < MIN_INTERVAL_MS)
        .map(|entry| entry.status.clone())
}

fn save_cache(pid: u16, status: &DeviceStatus) {
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    cache.lock().unwrap_or_else(|p| p.into_inner()).insert(
        pid,
        Cached {
            at: tick_ms(),
            status: status.clone(),
        },
    );
}

fn packet(dir: u8, cls: u8) -> [u8; 64] {
    let mut b = [0; 64];
    b[0] = 0x02;
    b[2] = 0x60;
    b[6] = 0x04;
    b[9] = dir;
    b[10] = cls;
    b[62] = b[..62].iter().fold(0u8, |crc, byte| crc ^ *byte);
    b
}

fn get(dev: &HidDev, cls: u8) -> Option<Vec<u8>> {
    if !dev.write(&packet(0x80, cls), 500) {
        return None;
    }
    let end = tick_ms().saturating_add(600);
    while tick_ms() < end {
        let r = dev.read(end.saturating_sub(tick_ms()) as u32)?;
        if r.len() < 15 {
            return None;
        }
        if r.get(0) == Some(&0x02)
            && r.get(2) == Some(&0x60)
            && r.get(10) == Some(&cls)
        {
            return Some(r);
        }
    }
    None
}

fn name(pid: u16) -> &'static str {
    match pid {
        0x0A4E | 0x0A55 => "Razer BlackShark V3 Pro for Xbox",
        0x101B | 0x101C => "Razer BlackShark V3 Pro for PlayStation",
        0x0A51 | 0x0A58 => "Razer BlackShark V3 for Xbox",
        0x101E => "Razer BlackShark V3 for PlayStation",
        0x0576 | 0x0577 => "Razer BlackShark V3 Pro",
        _ => "Razer BlackShark V3",
    }
}

fn cable(pid: u16) -> bool {
    matches!(pid, 0x0576 | 0x0579 | 0x0A4E | 0x0A51 | 0x101C)
}

fn next_hs_seq() -> u8 {
    let mut seq = HS_SEQ.lock().unwrap_or_else(|p| p.into_inner());
    let result = 0x60 | (*seq & 0x1F);
    *seq = (*seq).wrapping_add(1);
    result
}

fn hs_query_frame(cmd: u8, seq: u8, domain: u8) -> [u8; 64] {
    let mut b = [0; 64];
    b[0] = 0x02;
    b[2] = seq;
    b[6] = 0x04;
    b[9] = domain;
    b[10] = cmd;
    b[62] = b[..62]
        .iter()
        .fold(0u8, |checksum, byte| checksum ^ *byte);
    b
}

fn parse_hs_reply(r: &[u8], cmd: u8, seq: u8, chroma: bool) -> Option<u8> {
    if r.len() < 64
        || r.get(0) != Some(&0x02)
        || r.get(2) != Some(&seq)
        || r.get(10) != Some(&cmd)
        || r.get(12).copied().unwrap_or(0) < 1
    {
        return None;
    }
    let checksum = r[1..62]
        .iter()
        .fold(0u8, |sum, byte| sum ^ *byte);
    if r.get(62) != Some(&checksum) {
        return None;
    }
    // Chroma uses a fixed transaction ID, so its full header rejects stale
    // events, receiver replies and an offline headset.
    if chroma
        && (r.get(1) != Some(&0x02)
            || r.get(3..6) != Some(&[0, 0, 0][..])
            || r.get(6) != Some(&0x05)
            || r.get(7) != Some(&0)
            || r.get(8) != Some(&0x80)
            || r.get(9) != Some(&0x80)
            || r.get(11) != Some(&0x01)
            || r.get(12) != Some(&0x01))
    {
        return None;
    }
    r.get(13).copied()
}

fn hs_query(dev: &HidDev, cmd: u8, chroma: bool) -> Option<u8> {
    let seq = if chroma { 0x60 } else { next_hs_seq() };
    dev.flush();
    if !dev.write(&hs_query_frame(cmd, seq, 0x80), 500) {
        return None;
    }
    let end = tick_ms().saturating_add(650);
    while tick_ms() < end {
        let r = dev.read(end.saturating_sub(tick_ms()) as u32)?;
        if let Some(value) = parse_hs_reply(&r, cmd, seq, chroma) {
            return Some(value);
        }
    }
    None
}

fn poll_blackshark_v2_hyperspeed(ctx: &mut PollContext) {
    let pid = 0x0565; // Dongle; the wired variant is 056E.
    if ctx.is_claimed(VID, pid) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, pid, |c| {
            (c.page == 0xFF14 || c.page == 0xFF00)
                && c.usage == 0x01
                && c.out_len >= 64
                && c.in_len >= 64
        })
        .into_iter()
        .cloned()
        .collect();

    // Prefer the specific vendor control collection.
    for page in [0xFF14, 0xFF00] {
        for coll in colls.iter().filter(|c| c.page == page) {
            let Some(dev) = HidDev::open(coll) else {
                continue;
            };
            let Some(level) = hs_query(&dev, 0x21, false).filter(|v| *v <= 100) else {
                continue;
            };
            let charging = hs_query(&dev, 0x2A, false).is_some_and(|v| v > 0);
            let mut s = DeviceStatus::new(
                &format!("blackshark:{}", hex4(pid)),
                "Razer BlackShark V2 HyperSpeed",
                "2.4 GHz receiver",
                DeviceKind::Headset,
            );
            s.percent = Some(level);
            s.charging = charging;
            ctx.add(s, VID, pid);
            return;
        }
    }
}

fn kraken_query(dev: &HidDev, cmd: u8, domain: u8) -> Option<u8> {
    let seq = next_hs_seq();
    dev.flush();
    if !dev.write(&hs_query_frame(cmd, seq, domain), 500) {
        return None;
    }
    let end = tick_ms().saturating_add(650);
    while tick_ms() < end {
        let r = dev.read(end.saturating_sub(tick_ms()) as u32)?;
        if r.len() < 64
            || r.get(0) != Some(&0x02)
            || r.get(2).is_none_or(|v| (*v & 0x1F) != (seq & 0x1F))
            || r.get(8) != Some(&0x80)
            || !matches!(r.get(9), Some(v) if *v == domain || *v == 0x80)
            || r.get(10) != Some(&cmd)
            || r.get(11) != Some(&0x01)
            || !matches!(r.get(12).copied(), Some(1..=48))
        {
            continue;
        }
        let checksum = r[1..62]
            .iter()
            .fold(0u8, |sum, byte| sum ^ *byte);
        if r.get(62) != Some(&checksum) && r.get(62) != Some(&(checksum ^ 0x02)) {
            continue;
        }
        return r.get(13).copied();
    }
    None
}

fn poll_kraken(ctx: &mut PollContext) {
    for (pid, page, name, is_cable) in [
        (0x056C, 0xFF14, "Razer Kraken V4", false),
        (0x0568, 0xFF00, "Razer Kraken V4 Pro", false),
        (0x0588, 0xFF14, "Razer Kraken Kitty V3 Pro", false),
        (0x056E, 0xFF14, "Razer BlackShark V2 HyperSpeed", true),
    ] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |c| {
                c.page == page && c.usage == 1 && c.out_len == 64 && c.in_len == 64
            })
            .into_iter()
            .cloned()
            .collect();
        let Some(coll) = colls.first() else {
            continue;
        };
        if let Some(status) = cached(pid) {
            ctx.add(status, VID, pid);
            continue;
        }
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        let domain = if is_cable { 0 } else { 0x80 };
        let Some(level) = kraken_query(&dev, 0x21, domain).filter(|v| (1..=100).contains(v))
        else {
            continue;
        };
        let mut s = DeviceStatus::new(
            &format!(
                "{}:{}",
                if is_cable { "blackshark" } else { "kraken" },
                hex4(pid)
            ),
            name,
            if is_cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            },
            DeviceKind::Headset,
        );
        s.percent = Some(level);
        s.charging = kraken_query(&dev, 0x2A, domain) == Some(1);
        save_cache(pid, &s);
        ctx.add(s, VID, pid);
    }
}

fn poll_barracuda_x_chroma(ctx: &mut PollContext) {
    let pid = 0x0574;
    if ctx.is_claimed(VID, pid) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, pid, |c| {
            c.iface == 3
                && c.page == 0xFF14
                && c.usage == 1
                && c.out_len >= 64
                && c.in_len >= 64
        })
        .into_iter()
        .cloned()
        .collect();
    for coll in &colls {
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        let Some(level) = hs_query(&dev, 0x21, true).filter(|v| *v <= 100) else {
            continue;
        };
        let mut s = DeviceStatus::new(
            &format!("barracuda:{}", hex4(pid)),
            "Razer Barracuda X Chroma",
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        s.percent = Some(level);
        s.charging = hs_query(&dev, 0x2A, true) == Some(1);
        ctx.add(s, VID, pid);
        return;
    }
}

fn poll_avnera_headset(
    ctx: &mut PollContext,
    pid: u16,
    name: &str,
    key: &str,
    iface: i32,
    nari: bool,
) {
    const REPLY: [u8; 9] = [0xFF, 0x0F, 0x05, 0xFE, 0x12, 0x04, 0x1F, 0x08, 0x05];
    const STALE: [u8; 9] = [0xFF, 0x01, 0x00, 0xFE, 0x12, 0x04, 0x1F, 0x08, 0x05];
    if ctx.is_claimed(VID, pid) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, pid, |c| {
            c.iface == iface && c.page == 0xFF00 && c.usage == 1 && c.feat_len == 64
        })
        .into_iter()
        .cloned()
        .collect();
    for coll in &colls {
        let Some(dev) = HidDev::open_feature_only(coll) else {
            continue;
        };
        if !dev.set_feature(&[0xFF, 0x0A, 0, 0xFD, 0x04, 0x12, 0xF1, 0x02, 0x05]) {
            continue;
        }
        for read in 0..5 {
            // Synapse allows the receiver about 100 ms to fetch headset status.
            sleep_ms(100);
            let Some(r) = dev.get_feature(0xFF).filter(|r| r.len() == 64) else {
                continue;
            };
            let fresh = r.starts_with(&REPLY);
            // Let an in-flight request replace an old payload before reporting offline.
            let offline = read == 4 && r.starts_with(&STALE);
            if !fresh && !offline {
                continue;
            }
            let mut s = DeviceStatus::new(key, name, "2.4 GHz receiver", DeviceKind::Headset);
            s.millivolts = if fresh {
                u16::from_be_bytes([r[12], r[13]])
            } else {
                0
            };
            s.connected = s.millivolts != 0;
            if s.connected {
                // Nari cable states: 03 battery, 05 charging, 06 charged.
                s.charging = r[11] == 0x09 || (nari && r[9] == 0x05);
                s.full = r[11] == 0x06 || (nari && r[9] == 0x06);
                // BlackShark can jump to 80% immediately when charging begins.
                if !s.charging && r[14] <= 100 {
                    s.percent = Some(r[14]);
                }
            }
            ctx.add(s, VID, pid);
            return;
        }
    }
}

fn pa_frame(total_len: u8, inner_len: u8, kind: u8, cmd: u8, flag: u8) -> [u8; 64] {
    let mut b = [0; 64];
    b[0] = 0x02;
    b[1] = 0x80;
    b[2] = total_len;
    b[5] = b'P';
    b[6] = b'A';
    b[7] = inner_len;
    b[9] = kind;
    b[10] = cmd;
    b[11] = flag;
    b
}

fn pa_remote(dev: &HidDev, on: bool) -> bool {
    let ok = dev.write(&pa_frame(0x07, 0x0E, 0x02, 0xE1, u8::from(on)), 500);
    sleep_ms(35);
    ok
}

fn pa_query(dev: &HidDev, cmd: u8) -> Option<u8> {
    dev.flush();
    pa_remote(dev, true); // Sacrificial frame wakes a dozing link.
    let mut value = None;
    for _ in 0..3 {
        pa_remote(dev, true);
        if !dev.write(&pa_frame(0x08, 0x08, 0x03, cmd, 0), 500) {
            break;
        }
        let end = tick_ms().saturating_add(150);
        while tick_ms() < end {
            let Some(r) = dev.read(end.saturating_sub(tick_ms()) as u32) else {
                break;
            };
            if r.len() < 16 {
                break;
            }
            if r.get(0) == Some(&0x02)
                && r.get(12) == Some(&cmd)
                && r.get(13) == Some(&0x01)
                && r.get(14).copied().unwrap_or(0) >= 1
            {
                value = r.get(15).copied();
                break;
            }
        }
        if value.is_some() {
            break;
        }
    }
    pa_remote(dev, false);
    value
}

fn poll_blackshark_v2_pro_2023(ctx: &mut PollContext) {
    for pid in [0x0555, 0x0A49] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |c| {
                c.page == 0xFF00 && c.out_len >= 64 && c.in_len >= 16
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in &colls {
            let Some(dev) = HidDev::open(coll) else {
                continue;
            };
            let Some(level) = pa_query(&dev, 0x21).filter(|v| *v <= 100) else {
                continue;
            };
            let mut s = DeviceStatus::new(
                &format!("blackshark:{}", hex4(pid)),
                if pid == 0x0A49 {
                    "Razer BlackShark V2 Pro (Xbox)"
                } else {
                    "Razer BlackShark V2 Pro (2023)"
                },
                "2.4 GHz receiver",
                DeviceKind::Headset,
            );
            s.percent = Some(level);
            s.charging = pa_query(&dev, 0x2A).is_some_and(|v| v > 0);
            ctx.add(s, VID, pid);
            break;
        }
    }
}

fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

struct BarracudaLink {
    dev: HidDev,
    stream: Vec<u8>,
    seq: u8,
    macronix: bool,
    remote_sent: bool,
}

impl BarracudaLink {
    fn open(coll: &HidColl, macronix: bool) -> Option<Self> {
        let dev = HidDev::open(coll)?;
        if macronix {
            dev.flush();
            if !dev.write(&[0x01, 0x40], 500) {
                return None;
            }
            let end = tick_ms().saturating_add(500);
            loop {
                let left = end.saturating_sub(tick_ms());
                if left == 0 {
                    return None;
                }
                let r = dev.read(left as u32)?;
                if r.len() < 4 {
                    return None;
                }
                if r.get(0) == Some(&0x01) && r.get(1) == Some(&0x40) {
                    if r.get(2) != Some(&0x01) || r.get(3) != Some(&0x01) {
                        return None;
                    }
                    break;
                }
            }
        }
        Some(Self {
            dev,
            stream: Vec::new(),
            seq: 0,
            macronix,
            remote_sent: false,
        })
    }

    fn command(&mut self, group: u8, body: &[u8]) -> bool {
        self.seq = self.seq % 127 + 1;
        let mut payload = vec![0x50, 0x41, group, self.seq];
        payload.extend_from_slice(body);
        let mut frame = [0u8; 64];
        if self.macronix {
            frame[0] = 0x01;
            frame[1] = 0x80;
            frame[2] = payload.len() as u8;
            frame[3..3 + payload.len()].copy_from_slice(&payload);
            return self.dev.write(&frame, 500);
        }
        frame[0] = 0x02;
        frame[1] = 0x80;
        frame[2] = payload.len() as u8;
        frame[5..5 + payload.len()].copy_from_slice(&payload);
        let crc = crc16_xmodem(&frame);
        frame[3] = crc as u8;
        frame[4] = (crc >> 8) as u8;
        for attempt in 0..5 {
            if attempt != 0 {
                sleep_ms(50);
            }
            if !self.dev.write(&frame, 500) {
                return false;
            }
            let Some(status) = self.dev.get_input(0x02) else {
                return false;
            };
            match status.get(1) {
                Some(&b'O') => return true,
                Some(&b'F') => {}
                _ => return false,
            }
        }
        false
    }

    fn await_frame(
        &mut self,
        timeout_ms: u64,
        mut matches: impl FnMut(&[u8]) -> bool,
    ) -> Option<Vec<u8>> {
        let end = tick_ms().saturating_add(timeout_ms);
        loop {
            while self.stream.len() >= 2 {
                let start = self
                    .stream
                    .windows(2)
                    .position(|pair| pair == [0x50, 0x49])
                    .unwrap_or(self.stream.len());
                self.stream.drain(..start);
                if self.stream.len() < 10 {
                    break;
                }
                let len = 10
                    + usize::from(u16::from_le_bytes([self.stream[8], self.stream[9]]));
                if self.stream.len() < len {
                    break;
                }
                let frame: Vec<u8> = self.stream.drain(..len).collect();
                if matches(&frame) {
                    return Some(frame);
                }
            }
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                return None;
            }
            let r = self.dev.read(left as u32)?;
            if r.len() < 2 {
                return None;
            }
            if self.macronix {
                if r.len() >= 3
                    && r.get(0) == Some(&0x01)
                    && r.get(1) == Some(&0x80)
                    && usize::from(r[2]) + 3 <= r.len()
                {
                    self.stream
                        .extend_from_slice(&r[3..3 + usize::from(r[2])]);
                }
            } else if r.get(0) == Some(&0x02)
                && usize::from(r[1]) + 2 <= r.len()
            {
                self.stream
                    .extend_from_slice(&r[2..2 + usize::from(r[1])]);
            }
        }
    }

    fn remote_mode(&mut self, on: bool) -> bool {
        if !self.command(0x0E, &[0x02, 0xE1, u8::from(on)]) {
            return false;
        }
        if on {
            self.remote_sent = true;
        }
        let seq = self.seq;
        self.await_frame(800, |r| {
            r.len() >= 13
                && r.get(10) == Some(&0x0E)
                && r.get(11) == Some(&(0x80 | seq))
        })
        .is_some_and(|r| r.get(12) == Some(&0))
    }

    fn get(&mut self, cmd: u8) -> Option<u8> {
        if !self.command(0x08, &[0x03, cmd, 0, 0]) {
            return None;
        }
        let frame = self.await_frame(1000, |r| {
            r.len() >= 13
                && r.get(2) == Some(&0x08)
                && r.get(10) == Some(&cmd)
                && r.get(11) == Some(&0x01)
        })?;
        if frame.get(12).copied().unwrap_or(0) < 1 {
            return None;
        }
        frame.get(13).copied()
    }
}

fn query_barracuda_x(coll: &HidColl, pid: u16) -> Option<DeviceStatus> {
    let mut link = BarracudaLink::open(coll, pid == 0x0552)?;
    let mut level = None;
    let mut cable = None;
    if link.remote_mode(true) {
        level = link.get(0x21);
        if level.is_some_and(|v| v <= 100) {
            cable = link.get(0x2A);
        }
    }
    // Switch remote mode off after an accepted remote-on request, even when
    // the headset did not acknowledge that request.
    if link.remote_sent {
        link.remote_mode(false);
    }
    let level = level.filter(|v| *v <= 100)?;
    let mut s = DeviceStatus::new(
        &format!("barracuda:{}", hex4(pid)),
        "Razer Barracuda X (2022)",
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );
    s.percent = Some(level);
    s.charging = cable == Some(1);
    Some(s)
}

const BARRACUDA_MIN_GAP_MS: u64 = 60 * 1000;
const BARRACUDA_SETTLE_MS: u64 = 15 * 1000;
const BARRACUDA_BACKOFF_BASE_MS: u64 = 2 * 60 * 1000;
const BARRACUDA_BACKOFF_MAX_MS: u64 = 30 * 60 * 1000;

#[derive(Default)]
struct BarracudaGate {
    seen: bool,
    queried: bool,
    not_before: u64,
    last_query: u64,
    retry_at: u64,
    failures: u32,
}

impl BarracudaGate {
    fn seen(&mut self, now: u64, app_running: bool) {
        if !self.seen {
            self.seen = true;
            self.not_before = if app_running {
                now.saturating_add(BARRACUDA_SETTLE_MS)
            } else {
                now
            };
        }
    }

    fn may_query(&self, now: u64) -> bool {
        self.seen
            && now >= self.not_before
            && now >= self.retry_at
            && (!self.queried
                || now.wrapping_sub(self.last_query) >= BARRACUDA_MIN_GAP_MS)
    }

    fn backing_off(&self, now: u64) -> bool {
        self.failures > 0 && now < self.retry_at
    }

    fn begin(&mut self, now: u64) {
        self.queried = true;
        self.last_query = now;
    }

    fn succeeded(&mut self) {
        self.failures = 0;
        self.retry_at = 0;
    }

    fn failed(&mut self, now: u64) {
        let shift = self.failures.min(4);
        self.failures = self.failures.saturating_add(1);
        self.retry_at = now.saturating_add(
            (BARRACUDA_BACKOFF_BASE_MS << shift).min(BARRACUDA_BACKOFF_MAX_MS),
        );
    }
}

#[derive(Default)]
struct Receiver {
    gate: BarracudaGate,
    last: Option<DeviceStatus>,
}

#[derive(Default)]
struct BarracudaState {
    polled: bool,
    receivers: BTreeMap<Vec<u16>, Receiver>,
}

static BARRACUDA: OnceLock<Mutex<BarracudaState>> = OnceLock::new();

fn last_barracuda(rx: &Receiver, stale: bool) -> Option<DeviceStatus> {
    let mut s = rx.last.clone()?;
    if stale && s.connected {
        s.asleep = true;
        s.percent = None;
    }
    Some(s)
}

fn poll_barracuda_x(ctx: &mut PollContext) {
    let state = BARRACUDA.get_or_init(|| Mutex::new(BarracudaState::default()));
    let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
    let app_running = state.polled;
    state.polled = true;
    let mut paths = Vec::new();

    for pid in [0x054E, 0x0550, 0x0552] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        if !ctx.colls.iter().any(|c| c.vid == VID && c.pid == pid) {
            continue;
        }
        // Claim a present receiver so the generic HID fallback never probes it.
        ctx.claim(VID, pid);
        let usage = if pid == 0x0552 { 0 } else { 1 };
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |c| {
                c.page == 0xFF00
                    && c.usage == usage
                    && c.out_len >= 64
                    && c.in_len >= 64
            })
            .into_iter()
            .cloned()
            .collect();
        let Some(coll) = colls.first() else {
            continue;
        };
        paths.push(coll.path.clone());
        let rx = state.receivers.entry(coll.path.clone()).or_default();
        let now = tick_ms();
        rx.gate.seen(now, app_running);
        if !rx.gate.may_query(now) {
            if let Some(s) = last_barracuda(rx, rx.gate.backing_off(now)) {
                ctx.add(s, VID, pid);
            }
            continue;
        }
        rx.gate.begin(now);
        if let Some(s) = query_barracuda_x(coll, pid) {
            rx.gate.succeeded();
            rx.last = Some(s.clone());
            ctx.add(s, VID, pid);
        } else {
            rx.gate.failed(now);
            if let Some(s) = last_barracuda(rx, true) {
                ctx.add(s, VID, pid);
            }
        }
    }
    state.receivers.retain(|path, _| paths.contains(path));
}

fn v3x_get(dev: &HidDev, cmd: u8) -> Option<u8> {
    for _ in 0..4 {
        let txid = {
            let mut current = V3X_TXID.lock().unwrap_or_else(|p| p.into_inner());
            *current = (*current).wrapping_add(1);
            *current
        };
        let mut req = [0u8; 64];
        req[0] = 0x07;
        req[2] = txid;
        req[6] = 0x02;
        req[7] = 0x07;
        req[8] = cmd;
        req[62] = req[3..=60]
            .iter()
            .fold(0u8, |crc, byte| crc ^ *byte);
        if !dev.set_feature(&req) {
            return None;
        }
        sleep_ms(60);
        let Some(r) = dev.get_feature(0x07).filter(|r| r.len() >= 63) else {
            continue;
        };
        if r.get(2) != Some(&txid)
            || r.get(7) != Some(&0x07)
            || r.get(8) != Some(&cmd)
            || r.get(6).copied().unwrap_or(0) < 2
        {
            continue;
        }
        if r.get(1) != Some(&0x02) && r.get(1) != Some(&0x01) {
            return None;
        }
        return r.get(10).copied();
    }
    None
}

fn poll_blackshark_v3_x(ctx: &mut PollContext) {
    for pid in [0x057D, 0x057C, 0x0A5B, 0x1021] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |c| c.iface == 0 && c.feat_len >= 64)
            .into_iter()
            .cloned()
            .collect();
        let Some(coll) = colls.first() else {
            continue;
        };
        if let Some(s) = cached(pid) {
            ctx.add(s, VID, pid);
            continue;
        }
        let Some(dev) = HidDev::open_feature_only(coll) else {
            continue;
        };
        let Some(level) = v3x_get(&dev, 0x80).filter(|v| *v <= 100) else {
            continue;
        };
        let charging = v3x_get(&dev, 0x84);
        let name = match pid {
            0x0A5B => "Razer BlackShark V3 X for Xbox",
            0x1021 => "Razer BlackShark V3 X for PlayStation",
            _ => "Razer BlackShark V3 X",
        };
        let mut s = DeviceStatus::new(
            &format!("blackshark:{}", hex4(pid)),
            name,
            if pid == 0x057C {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            },
            DeviceKind::Headset,
        );
        s.percent = Some(level);
        s.charging = charging == Some(1);
        save_cache(pid, &s);
        ctx.add(s, VID, pid);
    }
}

fn poll_blackshark_v3(ctx: &mut PollContext) {
    for pid in [
        0x0576, 0x0577, 0x0579, 0x057A, 0x0A4E, 0x0A55, 0x101B, 0x0A51,
        0x0A58, 0x101C, 0x101E,
    ] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |c| {
                c.iface == 5 && c.out_len >= 64 && c.in_len >= 15
            })
            .into_iter()
            .cloned()
            .collect();
        let Some(coll) = colls.first() else {
            continue;
        };
        if let Some(s) = cached(pid) {
            ctx.add(s, VID, pid);
            continue;
        }
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        // Handshake expected before reads: initialization and charging state
        // on both links.
        dev.write(&packet(0x00, 0x02), 500);
        dev.write(&packet(0x00, 0x2A), 500);
        dev.write(&packet(0x80, 0x2A), 500);
        sleep_ms(250);
        dev.flush();

        let reading = get(&dev, 0x21);
        let level = reading.as_ref().and_then(|r| r.get(13)).copied();
        let key = format!("blackshark:{}", hex4(pid));
        let via = if cable(pid) {
            "USB cable"
        } else {
            "2.4 GHz receiver"
        };
        // 0xFF denotes a present dongle with its headset off or radio unavailable.
        let Some(level) = level.filter(|v| *v <= 100) else {
            let mut off = DeviceStatus::new(&key, name(pid), via, DeviceKind::Headset);
            off.connected = false;
            ctx.add(off, VID, pid);
            continue;
        };
        let cable_charging = get(&dev, 0x2A)
            .and_then(|r| r.get(13).copied())
            == Some(1);
        let mut s = DeviceStatus::new(&key, name(pid), via, DeviceKind::Headset);
        s.percent = Some(level);
        s.charging = reading
            .as_ref()
            .and_then(|r| r.get(14))
            .is_some_and(|v| *v != 0)
            || cable_charging;
        save_cache(pid, &s);
        ctx.add(s, VID, pid);
    }
}

pub fn poll_razer_headsets(ctx: &mut PollContext) {
    poll_blackshark_v2_hyperspeed(ctx);
    poll_kraken(ctx);
    poll_barracuda_x_chroma(ctx);
    poll_barracuda_x(ctx);
    poll_avnera_headset(
        ctx,
        0x0528,
        "Razer BlackShark V2 Pro (2020)",
        "blackshark:0528",
        3,
        false,
    );
    poll_avnera_headset(
        ctx,
        0x0536,
        "Razer Barracuda X (2021)",
        "barracuda:0536",
        3,
        false,
    );
    // Nari uses byte 9 for cable state. The Essential battery reply remains
    // unconfirmed in the source.
    poll_avnera_headset(ctx, 0x051C, "Razer Nari", "razer:nari:051c", 5, true);
    poll_avnera_headset(
        ctx,
        0x051A,
        "Razer Nari Ultimate",
        "razer:nari:051a",
        5,
        true,
    );
    poll_avnera_headset(
        ctx,
        0x051E,
        "Razer Nari Essential",
        "razer:nari:051e",
        5,
        true,
    );
    poll_blackshark_v2_pro_2023(ctx);
    poll_blackshark_v3_x(ctx);
    poll_blackshark_v3(ctx);
}
