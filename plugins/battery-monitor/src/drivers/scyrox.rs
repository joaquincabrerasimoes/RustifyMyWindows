// Scyrox V12 receivers use a read-only profile request on FF00:0002.
// V6S/V8S and older V6/V8 devices use different commands or vendor IDs.
// Protocol sources: late-autumn-gif/mousedock (MIT), ReferenceBatteryProtocol.cs
// and ScyroxV12Dpi.cs; also MoFeng2223/BrimDeck, Brands/Scyrox.cs.
// The V12M receiver was reported in issue #1380.

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x395A;
const MODELS: [(u16, &str); 4] = [
    (0x0006, "Scyrox V12M"),
    (0x000A, "Scyrox V12M Ultra"),
    (0x0008, "Scyrox V12L Ultra"),
    (0x0004, "Scyrox V12L"),
];

fn read_battery(dev: &HidDev) -> Option<u8> {
    let mut request = [0u8; 64];
    request[0] = 0x08;
    request[1] = 0x01; // Read current profiles.
    request[63] = 0x09; // Low byte of 08 + 01.
    dev.flush();
    if !dev.write(&request, 500) {
        return None;
    }
    let deadline = tick_ms().saturating_add(1500);
    let mut percent = None;
    loop {
        let remaining = deadline.saturating_sub(tick_ms());
        if remaining == 0 {
            break;
        }
        let Some(report) = dev.read(remaining.min(u64::from(u32::MAX)) as u32) else {
            break;
        };
        if report.len() != 64
            || report.first() != Some(&0x08)
            || report.get(1) != Some(&0x01)
        {
            continue;
        }
        if report.get(3) == Some(&0) {
            break; // End of stream, or our own request echoed back.
        }
        let (Some(&active), Some(&profile), Some(&stages), Some(&error)) = (
            report.get(4),
            report.get(5),
            report.get(7),
            report.get(62),
        ) else {
            continue;
        };
        if error == 1 || active > 3 || active != profile || !(1..=5).contains(&stages) {
            continue;
        }
        let Some(&level) = report.get(20) else {
            continue;
        };
        if level > 100 {
            break;
        }
        percent = Some(level);
        break;
    }
    dev.flush(); // Drop the rest of the profile stream.
    percent
}

pub fn poll_scyrox(ctx: &mut PollContext) {
    for (pid, name) in MODELS {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |coll| {
                coll.page == 0xFF00
                    && coll.usage == 0x0002
                    && coll.out_len == 64
                    && coll.in_len == 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let Some(percent) = read_battery(&dev) else {
                continue;
            };
            let key = format!("scyrox:{}", hex4(pid));
            let mut status =
                DeviceStatus::new(&key, name, "2.4 GHz receiver", DeviceKind::Mouse);
            status.grace_sec = 1800;
            status.percent = Some(percent);
            ctx.add(status, VID, pid);
            break;
        }
    }
}
