//! HID++, how Logitech's devices are asked: the messages, the devices behind a receiver, and the functions of each feature.
//!
//! `[report][device][feature][function << 4 | who asks][parameters...]`: report 0x10 has 7 bytes, 0x11 has 20. An error
//! comes back as feature 0xFF (or 0x8F from the receiver). Only the features named here are ever called: others can
//! change the firmware or the pairing.

use crate::gear::Fail;
use crate::hid::{self, Coll, Dev};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const MAKER: u16 = 0x046D;
/// Who asks, to know our answers from those of other programs. (Battery Monitor is 0x0D.)
const US: u8 = 0x0A;

pub const NAME: u16 = 0x0005;
pub const BATTERY: u16 = 0x1000;
pub const BATTERY_MV: u16 = 0x1001;
pub const BATTERY_UNIFIED: u16 = 0x1004;
pub const DPI: u16 = 0x2201;
pub const RATE: u16 = 0x8060;
pub const RGB: u16 = 0x8071;
pub const PROFILES: u16 = 0x8100;

enum No {
    /// It answered with this error.
    Error(u8),
    Silent,
    Gone,
}

/// The battery.
#[derive(Clone, Copy)]
pub struct Charge {
    pub percent: u8,
    pub charging: bool,
    /// Millivolts, of the ones that say them.
    pub mv: Option<u16>,
}

struct Link {
    short: Option<Dev>,
    long: Option<Dev>,
}
impl Link {
    fn ask(&self, to: u8, feature: u8, function: u8, params: &[u8], wait: u64) -> Result<Vec<u8>, No> {
        let dev = self.long.as_ref().or(self.short.as_ref()).ok_or(No::Gone)?;
        let mut m = vec![0u8; if self.long.is_some() { 20 } else { 7 }];
        if params.len() > m.len() - 4 {
            return Err(No::Error(0));
        }
        let call = function << 4 | US;
        m[..4].copy_from_slice(&[if self.long.is_some() { 0x11 } else { 0x10 }, to, feature, call]);
        m[4..4 + params.len()].copy_from_slice(params);
        let both = || self.long.iter().chain(&self.short);
        both().for_each(Dev::flush);
        if !dev.write(&m) {
            return Err(No::Gone);
        }
        let end = Instant::now() + Duration::from_millis(wait);
        while Instant::now() < end {
            for d in both() {
                // (what else comes is the device moving, or the answer to another program)
                while let Some(r) = d.read(12) {
                    if r.len() < 7 || !matches!(r[0], 0x10 | 0x11) || r[1] != to {
                        continue;
                    }
                    if r[2] == feature && r[3] == call {
                        return Ok(r[4..].to_vec());
                    }
                    if matches!(r[2], 0xFF | 0x8F) && r[3] == feature && r[4] == call {
                        return Err(No::Error(r[5]));
                    }
                    if Instant::now() >= end {
                        break;
                    }
                }
            }
        }
        Err(No::Silent)
    }
    /// Is there a device with this number that speaks HID++ 2?
    fn ping(&self, to: u8) -> Result<bool, No> {
        self.ask(to, 0, 1, &[0, 0, 0x5A], if to == 0xFF { 400 } else { 900 }).map(|r| r[0] >= 2)
    }
}

/// A device: its way in, and its number on the receiver (0xFF: it has none).
pub struct Unit {
    link: Link,
    to: u8,
    pub name: String,
    features: HashMap<u16, u8>,
}

impl Unit {
    /// Without a device behind it, to look at the panel.
    pub fn made_up(name: &str) -> Unit {
        Unit { link: Link { short: None, long: None }, to: 0xFF, name: name.into(), features: HashMap::new() }
    }
    /// 0: it doesn't have it.
    fn index(&mut self, feature: u16) -> Result<u8, Fail> {
        if let Some(i) = self.features.get(&feature) {
            return Ok(*i);
        }
        let i = self.send(0, 0, &feature.to_be_bytes())?[0];
        self.features.insert(feature, i);
        Ok(i)
    }
    pub fn has(&mut self, feature: u16) -> Result<bool, Fail> {
        Ok(self.index(feature)? != 0)
    }
    fn send(&self, index: u8, function: u8, params: &[u8]) -> Result<Vec<u8>, Fail> {
        // (the first question can be lost while it wakes up; asking the same twice does no harm in any of these)
        for again in [true, false] {
            match self.link.ask(self.to, index, function, params, 700) {
                Ok(r) => return Ok(r),
                Err(No::Gone) => return Err(Fail::Gone),
                Err(No::Silent) if again => std::thread::sleep(Duration::from_millis(300)),
                Err(No::Silent) => return Err(Fail::Silent),
                Err(No::Error(_)) => return Err(Fail::Refused),
            }
        }
        Err(Fail::Silent)
    }
    pub fn call(&mut self, feature: u16, function: u8, params: &[u8]) -> Result<Vec<u8>, Fail> {
        match self.index(feature)? {
            0 => Err(Fail::Refused),
            i => self.send(i, function, params),
        }
    }
    /// Once, without trying again: for the pieces of something that is written in order.
    fn call_once(&mut self, feature: u16, function: u8, params: &[u8]) -> Result<(), Fail> {
        let i = self.index(feature)?;
        match self.link.ask(self.to, i, function, params, 1500) {
            Ok(_) => Ok(()),
            Err(No::Gone) => Err(Fail::Gone),
            Err(No::Silent) => Err(Fail::Silent),
            Err(No::Error(_)) => Err(Fail::Refused),
        }
    }

    fn read_name(&mut self) -> Result<(), Fail> {
        let n = self.call(NAME, 0, &[])?[0] as usize;
        let mut name = vec![];
        while name.len() < n {
            let r = self.call(NAME, 1, &[name.len() as u8])?;
            let more = r.iter().take(n - name.len()).take_while(|b| **b != 0);
            let before = name.len();
            name.extend(more);
            if name.len() == before {
                break;
            }
        }
        self.name = String::from_utf8_lossy(&name).trim().to_string();
        Ok(())
    }

    /// None: it doesn't say.
    pub fn battery(&mut self) -> Result<Option<Charge>, Fail> {
        if self.has(BATTERY_UNIFIED)? {
            let r = self.call(BATTERY_UNIFIED, 1, &[])?;
            return Ok((1..=100).contains(&r[0]).then_some(Charge { percent: r[0], charging: (1..=3).contains(&r[2]), mv: None }));
        }
        if self.has(BATTERY_MV)? {
            let r = self.call(BATTERY_MV, 0, &[])?;
            let mv = u16::from_be_bytes([r[0], r[1]]);
            // (more than a cell can have: it is waking up)
            return Ok((3000..=4500).contains(&mv).then(|| Charge { percent: percent(mv), charging: r[2] & 0x80 != 0 && r[2] & 3 != 2, mv: Some(mv) }));
        }
        if self.has(BATTERY)? {
            let r = self.call(BATTERY, 0, &[])?;
            return Ok((1..=100).contains(&r[0]).then_some(Charge { percent: r[0], charging: (1..=4).contains(&r[2]), mv: None }));
        }
        Ok(None)
    }

    // ---- the memory of the mouse

    pub fn read_sector(&mut self, sector: u16, n: usize) -> Result<Vec<u8>, Fail> {
        let mut out = vec![0u8; n];
        let mut at = 0;
        while at < n {
            // (it refuses to read over the end: the last piece ends there)
            let from = at.min(n - 16);
            let (s, f) = (sector.to_be_bytes(), (from as u16).to_be_bytes());
            let r = self.call(PROFILES, 5, &[s[0], s[1], f[0], f[1]])?;
            out[from..from + 16].copy_from_slice(r.get(..16).ok_or(Fail::Refused)?);
            at = from + 16;
        }
        Ok(out)
    }
    /// Writes it and reads it back.
    pub fn write_sector(&mut self, sector: u16, data: &[u8]) -> Result<(), Fail> {
        let (s, n) = (sector.to_be_bytes(), (data.len() as u16).to_be_bytes());
        self.call_once(PROFILES, 6, &[s[0], s[1], 0, 0, n[0], n[1]])?;
        for piece in data.chunks(16) {
            let mut p = [0u8; 16];
            p[..piece.len()].copy_from_slice(piece);
            self.call_once(PROFILES, 7, &p)?;
        }
        self.call_once(PROFILES, 8, &[])?;
        if self.read_sector(sector, data.len())? == data { Ok(()) } else { Err(Fail::Different) }
    }
}

/// Of the voltage of a cell that isn't charging much.
fn percent(mv: u16) -> u8 {
    const CURVE: [(u16, u8); 13] = [(4186, 100), (4067, 90), (3989, 80), (3922, 70), (3859, 60), (3811, 50), (3778, 40), (3751, 30), (3717, 20), (3671, 10), (3646, 5), (3579, 2), (3500, 0)];
    if mv >= CURVE[0].0 {
        return 100;
    }
    for w in CURVE.windows(2) {
        let ((v1, p1), (v0, p0)) = (w[0], w[1]);
        if mv >= v0 {
            return (p0 as f32 + (p1 - p0) as f32 * (mv - v0) as f32 / (v1 - v0) as f32).round() as u8;
        }
    }
    0
}

/// All that answer now.
pub fn find() -> Vec<Unit> {
    // (receivers of a kind that hands the messages of the mouse on as they are)
    let through = |pid: u16| matches!(pid, 0xC54F | 0xC0A9 | 0xC0A4 | 0xC36D);
    let all = hid::list(&[MAKER]);
    let short = |c: &Coll| c.output == 7 && (c.page == 0xFF00 && c.usage == 1 || through(c.pid) && c.page == 0xFF43 && c.usage == 0x0301);
    let long = |c: &Coll| c.output == 20 && (c.page == 0xFF00 && c.usage == 2 || c.page == 0xFF43 && (c.usage == 0x0202 || through(c.pid) && c.usage == 0x0302));
    let mut groups: Vec<(u16, &str)> = vec![];
    for c in all.iter().filter(|c| short(c) || long(c)) {
        if !groups.contains(&(c.pid, &c.group)) {
            groups.push((c.pid, &c.group));
        }
    }
    let mut out = vec![];
    for (pid, group) in groups {
        let one = |f: &dyn Fn(&Coll) -> bool| all.iter().find(|c| c.pid == pid && c.group == group && f(c));
        let open = || {
            let l = Link { short: one(&short).and_then(Dev::open), long: one(&long).and_then(Dev::open) };
            (l.short.is_some() || l.long.is_some()).then_some(l)
        };
        let Some(first) = one(&long).or(one(&short)) else { continue };
        let Some(link) = open() else { continue };
        let receiver = hid::product(first).contains("Receiver");
        let numbers: &[u8] = if through(pid) { &[1] } else if first.bluetooth || !receiver && matches!(link.ping(0xFF), Ok(true)) { &[0xFF] } else { &[1, 2, 3, 4, 5, 6] };
        let mut found: Vec<u8> = vec![];
        // a mouse that sleeps may need to be asked more than once
        for sweep in 0..3 {
            let mut silent = false;
            for n in numbers {
                match link.ping(*n) {
                    Ok(true) => found.push(*n),
                    // (9: the receiver knows it, and doesn't reach it. A place without a device has other errors)
                    Err(No::Silent) | Err(No::Error(9)) => silent = true,
                    _ => {}
                }
                // (the receivers of gaming mice have one device, and the other places take long to answer)
                if silent && !found.is_empty() {
                    break;
                }
            }
            if !found.is_empty() || !silent {
                break;
            }
            if sweep < 2 {
                std::thread::sleep(Duration::from_millis(400));
            }
        }
        for n in found {
            let Some(link) = open() else { break };
            let mut u = Unit { link, to: n, name: String::new(), features: HashMap::new() };
            let _ = u.read_name();
            if u.name.is_empty() {
                u.name = "Logitech".into();
            }
            out.push(u);
        }
    }
    out
}
