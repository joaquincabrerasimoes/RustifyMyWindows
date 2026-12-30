// Press Play ICARUS V2 Nearlink (7768:6434) and AJAZZ NearLink receivers.
// ICARUS uses a 06 05 request and a 06 05 26 battery reply.
// The AJAZZ setup exchange mirrors read-only output reports captured from the
// official app. The additional AJAZZ models are untested on hardware.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};

const VID: u16 = 0x7768;
const ICARUS_PID: u16 = 0x6434;
const USAGE_PAGE: u16 = 0xFFB2;
const USAGE: u16 = 0x0001;
const REPORT_LENGTH: u16 = 64;
const REPORT_ID: u8 = 0x06;

struct AjazzModel {
    pid: u16,
    key: &'static str,
    name: &'static str,
}

const AJAZZ_MODELS: [AjazzModel; 7] = [
    AjazzModel {
        pid: 0x6425,
        key: "ajazz:aj159nlp-nearlink",
        name: "AJAZZ AJ159NL P",
    },
    AjazzModel {
        pid: 0x6426,
        key: "ajazz:nearlink-6426",
        name: "AJAZZ AJ159 NearLink",
    },
    AjazzModel {
        pid: 0x642D,
        key: "ajazz:nearlink-642d",
        name: "AJAZZ AJ179 NL",
    },
    AjazzModel {
        pid: 0x642E,
        key: "ajazz:nearlink-642e",
        name: "AJAZZ AJ179 NL P",
    },
    AjazzModel {
        pid: 0x6D25,
        key: "ajazz:nearlink-6d25",
        name: "AJAZZ AJ159 NL P",
    },
    AjazzModel {
        pid: 0x6D26,
        key: "ajazz:nearlink-6d26",
        name: "AJAZZ AJ159 NL",
    },
    AjazzModel {
        pid: 0x6438,
        key: "ajazz:nearlink-6438",
        name: "AJAZZ SLE mouse",
    },
];

const AJAZZ_STARTUP_COMMANDS: [&[u8]; 6] = [
    &[0x06, 0x05],
    &[0x06, 0x05],
    &[0x06, 0x07],
    &[0x06, 0x11],
    &[0x06, 0x31, 0x3B],
    &[0x06, 0x31, 0x05, 0x3B],
];

pub fn icarus_query_battery(coll: &HidColl) -> Option<u8> {
    let dev = HidDev::open(coll)?;
    dev.flush();

    let mut request = vec![0; usize::from(coll.out_len)];
    *request.get_mut(0)? = REPORT_ID;
    *request.get_mut(1)? = 0x05;

    let reply = dev.set_output_and_read(&request, 500)?;
    if reply.get(0) != Some(&REPORT_ID)
        || reply.get(1) != Some(&0x05)
        || reply.get(2) != Some(&0x26)
    {
        return None;
    }

    let percent = *reply.get(13)?;
    (percent <= 100).then_some(percent)
}

fn poll_icarus(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, ICARUS_PID) {
        return;
    }

    let colls: Vec<HidColl> = ctx
        .find(VID, ICARUS_PID, |coll| {
            coll.page == USAGE_PAGE
                && coll.usage == USAGE
                && coll.in_len == REPORT_LENGTH
                && coll.out_len == REPORT_LENGTH
        })
        .into_iter()
        .cloned()
        .collect();

    for coll in colls {
        if let Some(percent) = icarus_query_battery(&coll) {
            let mut status = DeviceStatus::new(
                "pressplay:icarus-v2",
                "Press Play ICARUS V2 Nearlink",
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            ctx.add(status, VID, ICARUS_PID);
            break;
        }
    }
}

fn decode_ajazz_status(report: &[u8]) -> Option<(u8, bool)> {
    // Captured input report: 06 FA 03 00 00 03 [percent] [charging].
    if report.get(0) != Some(&0x06)
        || report.get(1) != Some(&0xFA)
        || report.get(2) != Some(&0x03)
        || report.get(5) != Some(&0x03)
    {
        return None;
    }

    let percent = *report.get(6)?;
    let charging = *report.get(7)?;
    if percent > 100 || charging > 1 {
        return None;
    }
    Some((percent, charging != 0))
}

struct AjazzSession {
    // Keep the handle open so status reports can queue between polls.
    device: HidDev,
    percent: Option<u8>,
    charging: bool,
    misses: i32,
}

static AJAZZ_SESSIONS: OnceLock<Mutex<BTreeMap<Vec<u16>, AjazzSession>>> = OnceLock::new();

fn poll_ajazz_model(
    ctx: &mut PollContext,
    model: &AjazzModel,
    present: &mut BTreeSet<Vec<u16>>,
    sessions: &mut BTreeMap<Vec<u16>, AjazzSession>,
) {
    let colls: Vec<HidColl> = ctx
        .find(VID, model.pid, |coll| {
            coll.page == USAGE_PAGE && coll.usage == USAGE
        })
        .into_iter()
        .cloned()
        .collect();

    // Preserve sessions even when another driver has claimed the product.
    present.extend(colls.iter().map(|coll| coll.path.clone()));
    if ctx.is_claimed(VID, model.pid) {
        return;
    }

    for coll in colls {
        if coll.iface != 1
            || coll.in_len != REPORT_LENGTH
            || coll.out_len != REPORT_LENGTH
        {
            continue;
        }

        if !sessions.contains_key(&coll.path) {
            let Some(device) = HidDev::open(&coll) else {
                continue;
            };
            device.flush();
            sessions.insert(
                coll.path.clone(),
                AjazzSession {
                    device,
                    percent: None,
                    charging: false,
                    misses: 0,
                },
            );
        }

        let Some(session) = sessions.get_mut(&coll.path) else {
            continue;
        };

        // Replay the observed setup sequence until a valid status arrives.
        // After five unanswered polls, try it on every tenth poll.
        let ask = session.percent.is_none()
            && (session.misses < 5 || session.misses % 10 == 0);
        if session.percent.is_none() {
            session.misses = session.misses.saturating_add(1);
        }

        if ask {
            for command in AJAZZ_STARTUP_COMMANDS {
                if let Some(reply) = session.device.set_output_and_read(command, 250) {
                    if !reply.is_empty() {
                        if let Some((percent, charging)) = decode_ajazz_status(&reply) {
                            session.percent = Some(percent);
                            session.charging = charging;
                        }
                    }
                }
            }
        }

        // Status is a separate 06 FA input report, not a command echo.
        // Wait longer only while seeking the first reading.
        let first = ask && session.percent.is_none();
        for i in 0..6 {
            let timeout = if i == 0 && first { 1500 } else { 50 };
            let Some(report) = session.device.read(timeout) else {
                break;
            };
            if let Some((percent, charging)) = decode_ajazz_status(&report) {
                session.percent = Some(percent);
                session.charging = charging;
            }
        }

        if let Some(percent) = session.percent {
            let mut status = DeviceStatus::new(
                model.key,
                model.name,
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = session.charging;
            status.grace_sec = 1800;
            ctx.add(status, VID, model.pid);
            break;
        }
    }
}

pub fn poll_pressplay_icarus(ctx: &mut PollContext) {
    poll_icarus(ctx);

    let mut present = BTreeSet::new();
    let mut sessions = AJAZZ_SESSIONS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    for model in &AJAZZ_MODELS {
        poll_ajazz_model(ctx, model, &mut present, &mut sessions);
    }
    sessions.retain(|path, _| present.contains(path));
}
