// First-generation MCHOSE A5 Pro and A5 Pro Max, VID 2023.
// Sources: z750sasr/mchose-a5-pro-max-web-driver (MIT), HaloBattery (MIT),
// Klegus/mchose-macos (MIT), and OpenMouse-Project/mouse-protocol.
// The receiver only answers while the mouse is awake.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

const VID: u16 = 0x2023;
const REPORT_ID: u8 = 0;
const ROUTE_MOUSE: u8 = 0x02;
const PAGE: u8 = 0;
const CMD_BATTERY: u8 = 0x83;
const OK: u8 = 0xA1;

struct Model {
    pid: u16,
    name: &'static str,
    cable: bool,
}

const MODELS: [Model; 5] = [
    Model { pid: 0xF013, name: "MCHOSE A5 Pro / Pro Max", cable: false },
    Model { pid: 0xF015, name: "MCHOSE A5 Pro / Pro Max", cable: false },
    Model { pid: 0xF017, name: "MCHOSE A5 Pro", cable: true },
    Model { pid: 0xF018, name: "MCHOSE A5 Pro Max", cable: false },
    Model { pid: 0xF019, name: "MCHOSE A5 Pro Max", cable: true },
];

static ANSWERED: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();

fn answered() -> &'static Mutex<HashSet<u16>> {
    ANSWERED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn request(len: usize) -> Vec<u8> {
    let mut req = vec![0; len];
    req[0] = REPORT_ID;
    req[3] = ROUTE_MOUSE;
    req[4] = 2; // Payload length in the reference.
    req[5] = PAGE;
    req[6] = CMD_BATTERY;
    req
}

fn parse(reply: &[u8]) -> Option<(u8, bool)> {
    if reply.len() < 9 || (reply.first() != Some(&OK) && reply.get(1) != Some(&OK)) {
        return None;
    }
    let at = if reply.get(1) == Some(&OK) { 1 } else { 0 };
    if reply.get(at + 4) != Some(&PAGE)
        || reply.get(at + 5) != Some(&CMD_BATTERY)
    {
        return None;
    }
    let level = *reply.get(at + 7)?;
    if level == 0xFF {
        return None;
    }
    Some((level.min(100), *reply.get(at + 6)? != 0))
}

// 1: battery read; 0: no mouse answer; -1: collection could not be queried.
fn query(coll: &HidColl, level: &mut u8, charging: &mut bool) -> i8 {
    let Some(dev) = HidDev::open_feature_only(coll) else {
        return -1;
    };
    let req = request(usize::from(coll.feat_len));
    if !dev.set_feature(&req) {
        return -1;
    }
    sleep_ms(34);
    for attempt in 0..8 {
        if attempt == 3 {
            if !dev.set_feature(&req) {
                return -1;
            }
            sleep_ms(34);
        }
        if let Some(reply) = dev.get_feature(REPORT_ID) {
            if let Some((value, is_charging)) = parse(&reply) {
                *level = value;
                *charging = is_charging;
                return 1;
            }
        }
        sleep_ms(30);
    }
    0
}

pub fn poll_mchose_a5(ctx: &mut PollContext) {
    for model in MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }
        let mut colls: Vec<HidColl> = ctx
            .find(VID, model.pid, |c| c.page == 0xFFFF && c.feat_len >= 65)
            .into_iter()
            .cloned()
            .collect();
        // Interface 2 is where the protocol references talk to the device.
        colls.sort_by_key(|c| c.iface != 2);

        let mut state = -1i8;
        let mut level = 0u8;
        let mut charging = false;
        for coll in &colls {
            let result = query(coll, &mut level, &mut charging);
            state = state.max(result);
            if result == 1 {
                break;
            }
        }
        if state < 0 {
            continue;
        }

        let mut status = DeviceStatus::new(
            &format!("mchose-a5:{}", hex4(model.pid)),
            model.name,
            if model.cable { "USB cable" } else { "2.4 GHz receiver" },
            DeviceKind::Mouse,
        );
        if state == 1 {
            answered()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(model.pid);
            status.percent = Some(level);
            status.charging = charging;
        } else {
            let has_answered = answered()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(&model.pid);
            if model.cable || !has_answered {
                continue;
            }
            status.asleep = true;
        }
        ctx.add(status, VID, model.pid);
    }
}
