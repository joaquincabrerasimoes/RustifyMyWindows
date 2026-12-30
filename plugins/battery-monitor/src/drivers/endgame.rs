// Endgame Gear 4K wireless mice on the shared 3367:1970 dongle.
// Protocol sources: github.com/johanneszab/vole (re/PROTOCOL.md) and
// github.com/Janlhin/Endgame_Gear_Web_Configurator (src/session.ts, transport.ts).
// The 0F probe is sent only after failure; sending it every poll keeps the mouse awake.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms};

const VID: u16 = 0x3367;
const DONGLE_4K: u16 = 0x1970;

static LAST_NAME: OnceLock<Mutex<HashMap<Vec<u16>, &'static str>>> = OnceLock::new();

fn mouse_name(pid: u16) -> Option<&'static str> {
    match pid {
        0x1972 => Some("Endgame Gear OP1w 4k"),
        0x1984 => Some("Endgame Gear OP1w 4k v2"),
        0x1968 => Some("Endgame Gear XM2w 4k"),
        0x1982 => Some("Endgame Gear XM2w 4k v2"),
        _ => None,
    }
}

// Returns the status byte and reply, or -1 on an I/O or framing error.
fn command(dev: &HidDev, cmd: u8, target: u8) -> (i32, Vec<u8>) {
    let mut req = vec![0_u8; 64];
    req[0] = 0xA1;
    req[1] = cmd;
    req[2] = target;
    if !dev.set_feature(&req) {
        return (-1, Vec::new());
    }

    for attempt in 0..3_u64 {
        sleep_ms(150 + attempt * 100);
        let Some(reply) = dev.get_feature(0xA1) else {
            return (-1, Vec::new());
        };
        if reply.len() < 20 || reply.first() != Some(&0xA1) {
            return (-1, Vec::new());
        }
        let Some(&status) = reply.get(1) else {
            return (-1, Vec::new());
        };
        if status != 0x03 {
            return (i32::from(status), reply);
        }
    }
    (0x03, Vec::new())
}

pub fn poll_endgame(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, DONGLE_4K) {
        return;
    }

    let colls = ctx
        .find(VID, DONGLE_4K, |c| {
            c.page == 0xFF01 && c.usage == 0x0002 && c.feat_len >= 64
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in colls {
        let Some(dev) = HidDev::open_feature_only(&coll) else {
            continue;
        };

        let (mut status, mut reply) = command(&dev, 0xB4, 0x00);
        if status != 0x01 {
            if command(&dev, 0x0F, 0x0F).0 != 0x01 {
                let _ = command(&dev, 0x0F, 0x01);
            }
            (status, reply) = command(&dev, 0xB4, 0x00);
        }

        let awake = status == 0x01 && reply.get(16).is_some_and(|percent| *percent <= 100);
        let asleep = status == 0x08 || status == 0x11;
        if !awake && !asleep {
            continue;
        }

        let mut device = DeviceStatus::new(
            &format!("endgame:{}", hex4(DONGLE_4K)),
            "Endgame Gear 4k wireless mouse",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        device.asleep = asleep; // 08 / 11: show the last known value dimmed.

        if awake {
            device.percent = reply.get(16).copied();
            let (info_status, info) = command(&dev, 0x0E, 0x00);
            if info_status == 0x01
                && info.get(16) == Some(&0x67)
                && info.get(17) == Some(&0x33)
            {
                if let (Some(&lo), Some(&hi)) = (info.get(18), info.get(19)) {
                    if let Some(name) = mouse_name(u16::from_le_bytes([lo, hi])) {
                        let names = LAST_NAME.get_or_init(|| Mutex::new(HashMap::new()));
                        names
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(coll.path.clone(), name);
                    }
                }
            }
        }

        if let Some(names) = LAST_NAME.get() {
            if let Some(name) = names
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&coll.path)
                .copied()
            {
                device.name = name.to_string();
            }
        }

        ctx.add(device, VID, DONGLE_4K);
        break;
    }
}
