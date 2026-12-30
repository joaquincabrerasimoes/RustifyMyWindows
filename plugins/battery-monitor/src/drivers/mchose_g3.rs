// MCHOSE G3 V2, VID 3837, on vendor collection FF01:0010.
// Protocol: github.com/Jstdi001/MCHOSE-Monitor (MIT), verified on G3 V2.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x3837;
const WIRED_PID: u16 = 0x418C;
const WIRELESS_PID: u16 = 0x4245;
const QUERY: [u8; 11] = [
    0x00, 0x55, 0x30, 0xA5, 0x0B, 0x2E, 0x01, 0x01, 0x01, 0x00, 0x00,
];

pub fn mchose_g3_query(coll: &HidColl) -> Option<(u8, bool)> {
    let dev = HidDev::open(coll)?;
    dev.flush();
    if !dev.write(&QUERY, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(1000);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if reply.len() >= 10 && reply.get(0) == Some(&0xAA) && reply.get(1) == Some(&0x30) {
            let percent = *reply.get(8)?;
            if !(1..=100).contains(&percent) {
                return None;
            }
            return Some((percent, reply.get(9) == Some(&1)));
        }
    }
}

pub fn poll_mchose_g3(ctx: &mut PollContext) {
    // Prefer the cable when both transports are connected.
    let mut found = false;
    for pid in [WIRED_PID, WIRELESS_PID] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |c| {
                c.page == 0xFF01
                    && c.usage == 0x0010
                    && c.out_len >= 65
                    && c.in_len >= 65
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in colls {
            if found {
                ctx.claim(VID, pid);
                break;
            }
            let Some((percent, charging)) = mchose_g3_query(&coll) else {
                continue;
            };

            let name = hid::hid_product(&coll);
            let name = if name.is_empty() {
                "MCHOSE G3 V2".to_string()
            } else {
                name
            };
            let mut status = DeviceStatus::new(
                "mchose:g3v2",
                &name,
                if pid == WIRED_PID { "USB cable" } else { "2.4 GHz receiver" },
                DeviceKind::Mouse,
            );
            status.percent = Some(percent);
            status.charging = charging;
            status.grace_sec = 1800;
            ctx.add(status, VID, pid);
            found = true;
            break;
        }
    }
}
