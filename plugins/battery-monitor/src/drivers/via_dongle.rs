// Keyboards on the shared Wireless 2.4G Dongle 36B0:3002 and PMO Hub keyboards
// on their USB cable. Both firmware families use the raw HID collection on
// interface 1, usage FF60:0061.
//
// PMO Hub protocol source: somebody2506's reverse engineering of pmohub.cn in
// issue 343, pmohub.cn's web driver, and testing on a PMO Wave 75 RGB.
// VIA protocol source: HaloBattery (github.com/HeyOkay/HaloBattery),
// providers/urx.py and docs/protocols.md, based on URX HUB's web driver and
// confirmed on a Core75 in HaloBattery issue 245.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{hid_product, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x36B0;
const DONGLE: u16 = 0x3002;

const PMO_BOARDS: &[(u16, &str)] = &[
    (0x3009, "WAVE 75"),
    (0x3004, "Aurora 80"),
    (0x302B, "PMO P75"),
    (0x3012, "PMO 80"),
];

fn pmo_name(pid: u16) -> Option<&'static str> {
    PMO_BOARDS
        .iter()
        .find(|(board_pid, _)| *board_pid == pid)
        .map(|(_, name)| *name)
}

fn is_raw_hid(c: &HidColl) -> bool {
    c.iface == 1
        && c.page == 0xFF60
        && c.usage == 0x0061
        && c.in_len == c.out_len
        && (c.out_len == 33 || c.out_len == 65)
}

// Reads until a sufficiently long reply begins with the requested echo.
// Other reports, such as status pushes, are ignored until the deadline.
fn ask(dev: &HidDev, req: &[u8], echo: &[u8], ms: u32) -> Vec<u8> {
    dev.flush();
    if !dev.write(req, 500) {
        return Vec::new();
    }

    let end = tick_ms() + u64::from(ms);
    loop {
        let now = tick_ms();
        if now >= end {
            return Vec::new();
        }
        let left = (end - now).min(u64::from(u32::MAX)) as u32;
        let Some(reply) = dev.read(left) else {
            return Vec::new();
        };
        if reply.len() < echo.len() + 6 || !reply.starts_with(echo) {
            continue;
        }
        return reply;
    }
}

// PMO Hub frames include report ID zero before the payload.
fn pmo_frame(payload: usize, cmd: u8, len: u8) -> Vec<u8> {
    let mut frame = vec![0; 1 + payload];
    frame[1] = 0xAA;
    frame[2] = cmd;
    frame[5] = len;
    frame
}

fn pmo_ok(reply: &[u8]) -> bool {
    reply.len() > 8 && reply.get(7) == Some(&0x55)
}

// START and STOP bracket every successful battery read. The charging byte
// following the percent stayed zero on a charging Wave 75, so it is unused.
fn pmo_query(dev: &HidDev, paired: Option<&mut u16>) -> Option<u8> {
    let payload = usize::from(dev.coll().out_len) - 1;
    let len = (payload - 8) as u8;
    let start_frame = pmo_frame(payload, 0x10, len);
    let mut start = ask(dev, &start_frame, &[0xAA, 0x10, 0x00, 0x00], 600);
    if start.is_empty() {
        start = ask(dev, &start_frame, &[0xAA, 0x10, 0x00, 0x00], 600);
    }

    if !pmo_ok(&start) {
        let stop_frame = pmo_frame(payload, 0x11, len);
        if start.is_empty() {
            // START may have been taken even when its answer was lost.
            let _ = dev.write(&stop_frame, 500);
        } else {
            let _ = ask(dev, &stop_frame, &[0xAA, 0x11, 0x00, 0x00], 300);
        }
        return None;
    }

    if let Some(paired) = paired {
        if let (Some(&vid_lo), Some(&vid_hi), Some(&pid_lo), Some(&pid_hi)) =
            (start.get(9), start.get(10), start.get(11), start.get(12))
        {
            if u16::from_le_bytes([vid_lo, vid_hi]) == VID {
                *paired = u16::from_le_bytes([pid_lo, pid_hi]);
            }
        }
    }

    let battery = ask(
        dev,
        &pmo_frame(payload, 0x30, 0x18),
        &[0xAA, 0x30, 0x00, 0x00],
        600,
    );
    let level = if pmo_ok(&battery) {
        battery.get(8).copied().filter(|level| *level <= 100)
    } else {
        None
    };

    let _ = ask(
        dev,
        &pmo_frame(payload, 0x11, len),
        &[0xAA, 0x11, 0x00, 0x00],
        600,
    );
    level
}

// VIA custom value 7 on channel 0 is a read-only battery percentage.
fn via_query(dev: &HidDev) -> Option<u8> {
    let mut req = vec![0; usize::from(dev.coll().out_len)];
    req[1] = 0x08;
    req[2] = 0x00;
    req[3] = 0x07;

    // The first request can be missed while the wireless link wakes up.
    for _ in 0..2 {
        let reply = ask(dev, &req, &[0x08, 0x00, 0x07], 600);
        if !reply.is_empty() {
            return reply.get(3).copied().filter(|level| (1..=100).contains(level));
        }
    }
    None
}

fn via_name(coll: &HidColl) -> String {
    let mut name = hid_product(coll);
    if name.contains("Dongle") {
        return "Wireless keyboard".to_string();
    }
    for suffix in [" 2.4G", " Wireless"] {
        if name.len() > suffix.len() && name.ends_with(suffix) {
            name.truncate(name.len() - suffix.len());
        }
    }
    if name.is_empty() {
        "Wireless keyboard".to_string()
    } else {
        name
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Proto {
    Unknown,
    Pmo,
    Via,
}

struct State {
    proto: Proto,
    misses: i32,
    next_try: u64,
    paired: u16,
}

impl Default for State {
    fn default() -> Self {
        Self {
            proto: Proto::Unknown,
            misses: 0,
            next_try: 0,
            paired: 0,
        }
    }
}

static STATES: OnceLock<Mutex<BTreeMap<u16, State>>> = OnceLock::new();

fn missed(state: &mut State) {
    state.misses += 1;
    // A known protocol may stop answering while the keyboard sleeps or moves
    // to its cable. After six misses, allow either firmware to be probed again.
    if state.misses >= 6 {
        state.proto = Proto::Unknown;
    }
    let seconds = if state.proto != Proto::Unknown {
        20
    } else {
        (30_i32 << (state.misses - 1).min(4)).min(300)
    };
    state.next_try = tick_ms() + seconds as u64 * 1000;
}

fn answered(state: &mut State, proto: Proto) {
    state.proto = proto;
    state.misses = 0;
    state.next_try = 0;
}

fn make(key_pid: u16, name: &str, via: &str, level: u8) -> DeviceStatus {
    let mut status = DeviceStatus::new(
        &format!("via:{}:{}", hex4(VID), hex4(key_pid)),
        name,
        via,
        DeviceKind::Keyboard,
    );
    status.percent = Some(level);
    status.grace_sec = 1800;
    status
}

fn poll_cable(ctx: &mut PollContext, states: &mut BTreeMap<u16, State>, pid: u16) -> bool {
    if ctx.is_claimed(VID, pid) {
        return false;
    }
    let colls: Vec<HidColl> = ctx.find(VID, pid, is_raw_hid).into_iter().cloned().collect();
    if colls.is_empty() {
        states.remove(&pid);
        return false;
    }

    let state = states.entry(pid).or_default();
    if tick_ms() < state.next_try {
        return false;
    }
    for coll in &colls {
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        let Some(level) = pmo_query(&dev, None) else {
            continue;
        };
        answered(state, Proto::Pmo);
        ctx.add(
            make(pid, pmo_name(pid).unwrap_or("Wireless keyboard"), "USB cable", level),
            VID,
            pid,
        );
        return true;
    }
    missed(state);
    false
}

fn poll_dongle(ctx: &mut PollContext, states: &mut BTreeMap<u16, State>, cable_answered: bool) {
    if ctx.is_claimed(VID, DONGLE) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, DONGLE, |coll| is_raw_hid(coll) && coll.out_len == 33)
        .into_iter()
        .cloned()
        .collect();
    let Some(coll) = colls.first() else {
        states.remove(&DONGLE);
        return;
    };

    let state = states.entry(DONGLE).or_default();
    // A PMO keyboard on its cable leaves its dongle unanswered.
    if cable_answered && state.proto != Proto::Via {
        ctx.claim(VID, DONGLE);
        return;
    }
    if tick_ms() < state.next_try {
        return;
    }
    let Some(dev) = HidDev::open(coll) else {
        return;
    };

    let mut order = [Proto::Pmo, Proto::Via];
    if state.proto == Proto::Via
        || (state.proto == Proto::Unknown && hid_product(coll).contains("URX"))
    {
        order.swap(0, 1);
    }
    let tries = if state.proto == Proto::Unknown { 2 } else { 1 };
    for proto in order.into_iter().take(tries) {
        if proto == Proto::Pmo {
            let mut paired = 0;
            let Some(level) = pmo_query(&dev, Some(&mut paired)) else {
                continue;
            };
            if paired != 0 {
                state.paired = paired;
            }
            answered(state, Proto::Pmo);
            let key_pid = if state.paired != 0 { state.paired } else { DONGLE };
            ctx.add(
                make(
                    key_pid,
                    pmo_name(key_pid).unwrap_or("Wireless keyboard"),
                    "2.4 GHz receiver",
                    level,
                ),
                VID,
                DONGLE,
            );
            return;
        }

        let Some(level) = via_query(&dev) else {
            continue;
        };
        answered(state, Proto::Via);
        ctx.add(
            make(DONGLE, &via_name(coll), "2.4 GHz receiver", level),
            VID,
            DONGLE,
        );
        return;
    }
    missed(state);
}

pub fn poll_via_dongle(ctx: &mut PollContext) {
    let states = STATES.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut states = states.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    let mut cable_answered = false;
    for &(pid, _) in PMO_BOARDS {
        cable_answered |= poll_cable(ctx, &mut states, pid);
    }
    poll_dongle(ctx, &mut states, cable_answered);
}
