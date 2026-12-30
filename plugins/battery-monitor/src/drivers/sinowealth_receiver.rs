// Protocol reference:
// https://github.com/OpenMouse-Project/mouse-protocol/blob/main/docs/redragon-m690-pro-testing.md

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::sleep_ms;

fn query(dev: &HidDev, command: u8) -> Option<Vec<u8>> {
    let mut request = [0; 8];
    request[0] = 5;
    request[1] = command;
    if !dev.set_feature(&request) {
        return None;
    }
    sleep_ms(100);
    let reply = dev.get_feature(5)?;
    if reply.len() == 8 && reply.get(0) == Some(&5) && reply.get(1) == Some(&command) {
        Some(reply)
    } else {
        None
    }
}

// The receiver's two read queries are 05 80 for link, then 05 90 for battery.
pub fn sinowealth_query(dev: &HidDev, status: &mut DeviceStatus) -> bool {
    let Some(link) = query(dev, 0x80) else {
        return false;
    };
    if link.get(2) != Some(&1) {
        return false;
    }
    let Some(battery) = query(dev, 0x90) else {
        return false;
    };
    if battery.get(2) != Some(&0x11) {
        return false;
    }
    let Some(&percent) = battery.get(3) else {
        return false;
    };
    if percent > 100 {
        return false;
    }
    status.percent = Some(percent);
    true
}

pub fn poll_sinowealth_receiver(ctx: &mut PollContext) {
    const VID: u16 = 0x258A;
    const PID: u16 = 0x002F;
    if ctx.is_claimed(VID, PID) {
        return;
    }

    // The USB ID is shared by other receivers; require the documented collection.
    let colls = ctx
        .find(VID, PID, |c| {
            c.iface == 1
                && c.page == 0xFF00
                && c.usage == 1
                && c.feat_len == 8
                && c.in_len == 0
                && c.out_len == 0
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in colls {
        let Some(dev) = HidDev::open_feature_only(&coll) else {
            continue;
        };
        let mut status = DeviceStatus::new(
            "sinowealth:258A:002F",
            "Sinowealth wireless mouse",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        if !sinowealth_query(&dev, &mut status) {
            continue;
        }
        ctx.add(status, coll.vid, coll.pid);
        break;
    }
}
