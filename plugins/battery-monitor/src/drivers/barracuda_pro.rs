// Razer Barracuda Pro on its 2.4 GHz receiver (1532:053A).
// Ported from HaloBattery (https://github.com/HeyOkay/HaloBattery,
// providers/barracuda.py, MIT), tested there on a real Barracuda Pro.
// The PA protocol layout came from a USB capture of Razer Synapse refreshing
// the battery page. Remote mode is enabled for one query and then disabled,
// as Synapse does; it is not stored on the headset.
use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::sleep_ms;

const VID: u16 = 0x1532;
const PID: u16 = 0x053A;

fn query(cmd: u8) -> [u8; 64] {
    let mut frame = [0; 64];
    frame[..9].copy_from_slice(&[0x01, 0x80, 0x08, 0x50, 0x41, 0x08, 0x08, 0x03, cmd]);
    frame
}

fn remote(on: bool) -> [u8; 64] {
    let mut frame = [0; 64];
    frame[..10].copy_from_slice(&[
        0x01, 0x80, 0x07, 0x50, 0x41, 0x0E, 0x08, 0x02, 0xE1, u8::from(on),
    ]);
    frame
}

fn drain(dev: &HidDev) {
    for _ in 0..8 {
        match dev.read(20) {
            Some(reply) if !reply.is_empty() => {}
            _ => break,
        }
    }
}

fn ask(dev: &HidDev, cmd: u8) -> Option<u8> {
    for _ in 0..4 {
        drain(dev);
        if !dev.write(&query(cmd), 500) {
            return None;
        }
        for _ in 0..6 {
            let Some(reply) = dev.read(150) else {
                continue;
            };
            if reply.len() < 17
                || reply.get(13) != Some(&cmd)
                || !matches!(reply.get(14), Some(0x01 | 0x02))
            {
                continue;
            }
            let Some(&length) = reply.get(15) else {
                continue;
            };
            if length > 0 && length <= 32 {
                return reply.get(16).copied();
            }
        }
    }
    None
}

pub fn poll_barracuda_pro(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, PID, |c| c.page == 0xFF00 && c.out_len >= 64)
        .into_iter()
        .cloned()
        .collect();
    let Some(coll) = colls.first() else {
        return;
    };
    let Some(dev) = HidDev::open(coll) else {
        return;
    };

    let mut status = DeviceStatus::new(
        "barracuda:053A",
        "Razer Barracuda Pro",
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );
    let mut remote_enabled = false;
    for attempt in 0..3 {
        if remote_enabled {
            break;
        }
        drain(&dev);
        remote_enabled = dev.write(&remote(true), 500);
        if !remote_enabled {
            sleep_ms(150 * (attempt + 1));
        }
    }

    let mut level = None;
    let mut charging = None;
    if remote_enabled {
        sleep_ms(50);
        level = ask(&dev, 0x21);
        if level.is_some() {
            charging = ask(&dev, 0x2A);
        }
        drain(&dev);
        let _ = dev.write(&remote(false), 500);
    }

    match level {
        Some(percent) if percent <= 100 => {
            status.percent = Some(percent);
            status.charging = charging.is_some_and(|value| value > 0);
        }
        _ => {
            status.connected = false; // Receiver present; headset off or out of range.
        }
    }
    ctx.add(status, VID, PID);
}
