// AKG N9 Hybrid on its USB-C dongle. The dongle uses Airoha RACE
// protocol on vendor collection FF13:0001, interface 3.
//
// The request is a single read-only battery query. A wrapper whose byte
// count disagrees with its RACE length can lock the dongle until replugged,
// so validate the complete request before sending it.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};

const VID: u16 = 0x0ECB;
const N9_HYBRID_DONGLE: u16 = 0x20D9;
const BATTERY_ID: u16 = 0x0CD6;
const REPORT_LEN: usize = 62;

fn build_request() -> Vec<u8> {
    let payload = [BATTERY_ID as u8, (BATTERY_ID >> 8) as u8, 0x00];
    let mut race = vec![0x05, 0x5A, payload.len() as u8, 0x00];
    race.extend_from_slice(&payload);

    let mut req = vec![0; REPORT_LEN];
    req[0] = 0x06;
    req[1] = race.len() as u8;
    req[2] = 0x80;
    req[3..3 + race.len()].copy_from_slice(&race);
    req
}

fn well_formed(req: &[u8]) -> bool {
    if req.len() != REPORT_LEN || req.first() != Some(&0x06) || req.get(2) != Some(&0x80) {
        return false;
    }
    let Some(n) = req.get(1).map(|v| *v as usize) else {
        return false;
    };
    if n < 4 || 3 + n > req.len() || req.get(3) != Some(&0x05) {
        return false;
    }
    let Some(lo) = req.get(5) else {
        return false;
    };
    let Some(hi) = req.get(6) else {
        return false;
    };
    let race_len = usize::from(u16::from_le_bytes([*lo, *hi]));
    race_len + 4 == n
}

#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    acked: bool,
    level: Option<u8>,
}

impl Stream {
    fn add(&mut self, r: &[u8]) {
        if r.len() < 4 || r.first() != Some(&0x07) || r.get(1) == Some(&0) {
            return;
        }
        let Some(valid_len) = r.get(1).map(|v| *v as usize) else {
            return;
        };
        let end = r.len().min(3 + valid_len);
        if let Some(valid) = r.get(3..end) {
            self.bytes.extend_from_slice(valid);
        }
        self.parse();
    }

    fn parse(&mut self) {
        loop {
            if self.bytes.is_empty() {
                return;
            }
            if self.bytes.first() != Some(&0x05) {
                self.bytes.remove(0); // Resync on the next frame start.
                continue;
            }
            let Some(header) = self.bytes.get(0..4) else {
                return;
            };
            let len = usize::from(u16::from_le_bytes([header[2], header[3]]));
            if len > 256 {
                self.bytes.remove(0);
                continue;
            }
            let Some(frame) = self.bytes.get(0..4 + len) else {
                return; // The rest of this frame is still to come.
            };
            let kind = frame.get(1).copied().unwrap_or_default();
            let id = if len >= 2 {
                frame
                    .get(4)
                    .zip(frame.get(5))
                    .map(|(lo, hi)| u16::from_le_bytes([*lo, *hi]))
                    .unwrap_or_default()
            } else {
                0
            };
            if id == BATTERY_ID && kind == 0x5B {
                self.acked = true;
            }
            if id == BATTERY_ID && kind == 0x5D && self.acked && len >= 5
                && frame.get(6) == Some(&0x00)
            {
                if let Some(value @ 0..=100) = frame.get(8).copied() {
                    self.level = Some(value);
                }
            }
            self.bytes.drain(..4 + len);
        }
    }
}

fn drain(d: &HidDev) {
    for _ in 0..32 {
        let Some(r) = d.get_input(0x07) else {
            return;
        };
        if r.len() < 2 || r.get(1) == Some(&0) {
            return;
        }
    }
}

fn exchange(d: &HidDev, req: &[u8]) -> Option<u8> {
    drain(d);
    if !d.write(req, 500) {
        return None;
    }

    let mut stream = Stream::default();
    let end = tick_ms().saturating_add(600);
    while tick_ms() < end {
        sleep_ms(15);
        if let Some(r) = d.get_input(0x07) {
            stream.add(&r);
            if stream.level.is_some() {
                return stream.level;
            }
        }
    }
    None
}

fn read_level(c: &HidColl) -> Option<u8> {
    let req = build_request();
    if !well_formed(&req) || usize::from(c.out_len) != req.len() {
        return None;
    }
    let d = HidDev::open(c)?;
    for _ in 0..2 {
        if let Some(level) = exchange(&d, &req) {
            return Some(level);
        }
    }
    None
}

pub fn poll_akg(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, N9_HYBRID_DONGLE) {
        return;
    }
    let colls = ctx
        .find(VID, N9_HYBRID_DONGLE, |c| {
            c.iface == 3
                && c.page == 0xFF13
                && c.usage == 0x0001
                && c.in_len == 62
                && c.out_len == 62
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for c in &colls {
        let Some(level) = read_level(c) else {
            continue;
        };
        let mut s = DeviceStatus::new(
            &format!("akg:{}", hex4(N9_HYBRID_DONGLE)),
            "AKG N9 Hybrid",
            "USB dongle",
            DeviceKind::Headset,
        );
        s.percent = Some(level);
        // Multipoint and Bluetooth source switches can leave the dongle
        // without battery answers for a while.
        s.grace_sec = 600;
        ctx.add(s, VID, N9_HYBRID_DONGLE);
        break;
    }
}
