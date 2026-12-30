// NZXT Lift Elite Wireless on its dongle (1E71:2101) or USB cable (1E71:2129).
// Ported from HaloBattery (github.com/HeyOkay/HaloBattery,
// providers/nzxt.py, MIT), which decoded USB captures of NZXT CAM 4.76.5.
// Only the telemetry property read is sent. The dongle's 4E E5 ack is skipped.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};

const VID: u16 = 0x1E71;
const RECEIVER: u16 = 0x2101;
const CABLE: u16 = 0x2129;

fn read_telemetry(coll: &HidColl) -> Option<(u8, u16, bool)> {
    let device = HidDev::open(coll)?;
    device.flush();

    let mut request = vec![0x4E, 0x02, 0x81, 0x00, 0xB0];
    if coll.out_len == 65 {
        request.insert(0, 0);
    }
    request.resize(if coll.out_len == 65 { 65 } else { 64 }, 0);
    if !device.write(&request, 500) {
        return None;
    }

    for _ in 0..10 {
        let reply = device.read(150)?;
        if reply.len() < 27 || reply.get(0) != Some(&0x4E) {
            continue;
        }
        if reply.get(1) == Some(&0xE5) {
            continue;
        }
        if reply.get(1) != Some(&0x02) || reply.get(2) != Some(&0x97) {
            continue;
        }
        let level = u16::from(*reply.get(17)?) | (u16::from(*reply.get(18)?) << 8);
        if level > 100 {
            return None;
        }
        let mv = (u16::from(*reply.get(8)?) << 8) | u16::from(*reply.get(9)?);
        let charging = *reply.get(22)? & 1 != 0;
        return Some((level as u8, mv, charging));
    }
    None
}

pub fn poll_nzxt(ctx: &mut PollContext) {
    // One entry covers both IDs. The cable reading wins when both answer.
    let mut any = false;
    let mut reading = None;
    for pid in [CABLE, RECEIVER] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |c| c.page == 0xFFCA && c.usage == 0x0001)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        if colls.is_empty() {
            continue;
        }
        any = true;
        ctx.claim(VID, pid);
        for coll in colls {
            if reading.is_none() {
                reading = read_telemetry(&coll);
            }
        }
    }
    if !any {
        return;
    }

    let mut status = DeviceStatus::new(
        "nzxt:2101",
        "NZXT Lift Elite",
        "2.4 GHz receiver",
        DeviceKind::Mouse,
    );
    status.grace_sec = 1800;
    if let Some((percent, mv, charging)) = reading {
        status.percent = Some(percent);
        status.charging = charging;
        if (3000..=4500).contains(&mv) {
            status.millivolts = mv;
        }
    } else {
        // The mouse may be off, or NZXT CAM may hold the dongle.
        status.asleep = true;
    }
    ctx.out.push(status);
}
