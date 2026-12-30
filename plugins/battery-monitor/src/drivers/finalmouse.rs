// Finalmouse ULX and SLX dongle protocol from xpanel, as ported by
// OpenMouse mouse-protocol: https://github.com/OpenMouse-Project/mouse-protocol
// and FinalmousePollingRateSwitcher:
// https://github.com/xBambooz/FinalmousePollingRateSwitcher
// Only the original GET commands are sent.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x361D;
const VOLTAGE: u8 = 5;
const LINK: u8 = 36;
const CHARGING: u8 = 37;
const STATE_OF_CHARGE: u8 = 38;
const WAKE_ALL: u8 = 96;

struct Model {
    pid: u16,
    name: &'static str,
    slx: bool,
    out_id: u8,
    in_id: u8,
    first_get: u8,
}

const MODELS: [Model; 3] = [
    Model {
        pid: 0x0100,
        name: "Finalmouse UltralightX",
        slx: false,
        out_id: 0x04,
        in_id: 0x05,
        first_get: 21,
    },
    Model {
        pid: 0x0300,
        name: "Finalmouse Starlight X",
        slx: true,
        out_id: 0x01,
        in_id: 0x02,
        first_get: 57,
    },
    Model {
        pid: 0x0301,
        name: "Finalmouse Starlight X",
        slx: true,
        out_id: 0x01,
        in_id: 0x02,
        first_get: 57,
    },
];

fn percent_from_millivolts(mv: i32) -> u8 {
    const MV: [i32; 7] = [3000, 3620, 3660, 3740, 3880, 4170, 4380];
    const PCT: [f64; 7] = [0.2, 5.0, 10.0, 25.0, 50.0, 75.0, 100.0];

    if mv <= MV[0] {
        return 0;
    }
    for index in 1..MV.len() {
        if mv <= MV[index] {
            let fraction = f64::from(mv - MV[index - 1])
                / f64::from(MV[index] - MV[index - 1]);
            return (PCT[index - 1]
                + (PCT[index] - PCT[index - 1]) * fraction
                + 0.5)
                .floor() as u8;
        }
    }
    100
}

#[derive(Default)]
struct Status {
    soc: Option<u8>,
    mv: u16,
    charging: Option<u8>,
    link: Option<u8>,
}

fn valid_millivolts(mv: u16) -> bool {
    mv > 0 && mv < 5000
}

fn decode(reply: &[u8], in_id: u8, status: &mut Status) {
    if reply.len() < 4 || reply[0] != in_id {
        return;
    }
    let inner = usize::from(reply[1]).min(reply.len() - 2);
    if inner < 2 {
        return;
    }
    let length = usize::from(reply[3]).min(inner - 2);
    let Some(payload) = reply.get(4..4 + length) else {
        return;
    };

    match reply[2] {
        VOLTAGE if length >= 2 => {
            let mv = u16::from_le_bytes([payload[0], payload[1]]);
            if valid_millivolts(mv) {
                status.mv = mv;
            }
        }
        STATE_OF_CHARGE if length >= 3 && payload[0] <= 100 => {
            status.soc = Some(payload[0]);
            let mv = u16::from_le_bytes([payload[1], payload[2]]);
            if valid_millivolts(mv) {
                status.mv = mv;
            }
        }
        CHARGING if length >= 1 => status.charging = Some(payload[0]),
        LINK if length >= 1 => status.link = Some(payload[0]),
        _ => {}
    }
}

fn get(device: &HidDev, report_id: u8, command: u8) -> bool {
    device.write(&[report_id, 2, 0x80 | command, 0], 500)
}

fn query(device: &HidDev, model: &Model, status: &mut Status) -> bool {
    if !get(device, model.out_id, model.first_get)
        || !get(device, model.out_id, WAKE_ALL)
    {
        return false;
    }

    // Wait up to one second for the burst. After a level arrives, allow
    // another 150 ms for charging; SLX keeps waiting for its own percentage.
    let mut end = tick_ms().saturating_add(1000);
    let mut shortened = false;
    loop {
        let level = status.soc.is_some() || (!model.slx && status.mv > 0);
        if level && status.charging.is_some() {
            break;
        }
        if level && !shortened {
            end = end.min(tick_ms().saturating_add(150));
            shortened = true;
        }
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            break;
        }
        let Some(reply) = device.read(left.min(u64::from(u32::MAX)) as u32) else {
            break;
        };
        decode(&reply, model.in_id, status);
    }
    true
}

pub fn poll_finalmouse(ctx: &mut PollContext) {
    for model in &MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }

        let mut collections: Vec<HidColl> = ctx
            .find(VID, model.pid, |coll| {
                coll.page == 0xFF00
                    && (model.slx || coll.usage == 1)
                    && coll.in_len >= 4
                    && coll.out_len >= 4
            })
            .into_iter()
            .cloned()
            .collect();

        // The SLX usage is unknown; try usage 1 first.
        collections.sort_by_key(|coll| coll.usage != 1);

        for coll in &collections {
            let Some(device) = HidDev::open(coll) else {
                continue;
            };
            let mut reading = Status::default();
            if !query(&device, model, &mut reading) {
                continue;
            }

            let mut status = DeviceStatus::new(
                &format!("finalmouse:{}", hex4(model.pid)),
                model.name,
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            if let Some(percent) = reading.soc {
                status.percent = Some(percent);
            } else if reading.mv > 0 {
                status.percent = Some(percent_from_millivolts(i32::from(reading.mv)));
            } else if reading.link == Some(0) {
                status.asleep = true;
            } else {
                continue;
            }

            status.millivolts = reading.mv;
            status.charging = reading.charging == Some(1);
            status.grace_sec = 1800;
            ctx.add(status, VID, model.pid);
            break;
        }
    }
}
