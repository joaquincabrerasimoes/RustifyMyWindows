// Flydigi Vader 5 Pro, Apex 5, and Apex 6.
// Protocol reference: SDL/src/joystick/hidapi/SDL_hidapi_flydigi.c and
// https://github.com/HeyOkay/HaloBattery/issues/191 (Windows hardware traces).
// Apex 5 model ID 135 was seen on a real Apex 5 using the 2.4 GHz receiver.
// Only architecture and info queries are sent.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x37D7;

struct Model {
    pid: u16,
    report_id: u8,
    ids: &'static [u8],
    name: &'static str,
    step: u8,
    max_level: u8,
}

const MODELS: [Model; 3] = [
    Model {
        pid: 0x2401,
        report_id: 0x00,
        ids: &[130],
        name: "Flydigi Vader 5 Pro",
        step: 20,
        max_level: 5,
    },
    Model {
        pid: 0x2501,
        report_id: 0x03,
        ids: &[128, 129, 133, 134, 135],
        name: "Flydigi Apex 5",
        step: 20,
        max_level: 5,
    },
    Model {
        pid: 0x2502,
        report_id: 0x00,
        ids: &[149, 150, 152],
        name: "Flydigi Apex 6",
        step: 10,
        max_level: 10,
    },
];

fn reply(dev: &HidDev, command: u8) -> Option<Vec<u8>> {
    let end = tick_ms().saturating_add(800);
    loop {
        let remaining = end.saturating_sub(tick_ms());
        if remaining == 0 {
            return None;
        }
        let mut response = dev.read(remaining.min(u32::MAX as u64) as u32)?;

        // Some firmware retains a numbered input report ID.
        if response.len() >= 4
            && response.get(0) == Some(&0x04)
            && response.get(1) == Some(&0x5A)
            && response.get(2) == Some(&0xA5)
        {
            response.remove(0);
        }
        if response.len() >= 5
            && response.get(0) == Some(&0x5A)
            && response.get(1) == Some(&0xA5)
            && response.get(2) == Some(&command)
        {
            return Some(response);
        }
    }
}

fn poll_model(ctx: &mut PollContext, model: &Model) {
    if ctx.is_claimed(VID, model.pid) {
        return;
    }

    let colls = ctx
        .find(VID, model.pid, |coll| {
            coll.page == 0xFFA0
                && coll.usage == 1
                && coll.in_len >= 12
                && coll.out_len >= 6
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in colls {
        let Some(dev) = HidDev::open(&coll) else {
            continue;
        };
        dev.flush();

        if !dev.write(&[model.report_id, 0x5A, 0xA5, 0x07, 0, 0], 500) {
            continue;
        }
        let modern = reply(&dev, 0x07)
            .is_some_and(|response| response.get(3) == Some(&1) && response.get(4) == Some(&0));

        if !dev.write(&[model.report_id, 0x5A, 0xA5, 0x01, 2, 0], 500) {
            continue;
        }
        let Some(response) = reply(&dev, 0x01) else {
            continue;
        };
        if response.len() < 12 {
            continue;
        }
        let Some(&model_id) = response.get(5) else {
            continue;
        };
        if !model.ids.contains(&model_id) {
            continue;
        }

        let Some(&battery) = response.get(11) else {
            continue;
        };
        let level = battery & 0x0F;
        let state = battery >> 4;
        if state > 2 || level > model.max_level {
            continue;
        }

        let Some(&connection) = response.get(6) else {
            continue;
        };
        if modern {
            if connection > 1 {
                continue;
            }
        } else if connection != 1 && connection != 2 {
            continue;
        }

        let name = if model.pid == 0x2502 && model_id != 149 {
            "Flydigi Apex 6 Pro"
        } else {
            model.name
        };
        let via = if connection == if modern { 1 } else { 2 } {
            "2.4 GHz receiver"
        } else {
            "USB cable"
        };
        let base_key = format!("flydigi:{}", hex4(model.pid));
        let mut status = DeviceStatus::new(&ctx.stable_key(&base_key), name, via, DeviceKind::Gamepad);
        status.percent = Some(if state == 2 {
            100
        } else {
            level * model.step
        });
        status.full = state == 2;
        status.charging = state == 1;
        ctx.add(status, VID, model.pid);
    }
}

pub fn poll_flydigi(ctx: &mut PollContext) {
    for model in &MODELS {
        poll_model(ctx, model);
    }
}
