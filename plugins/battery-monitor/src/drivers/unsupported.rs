// Reports mice and keyboards that no driver produced a battery level for, so the menu can say
// "seen, but not supported (VID:PID)" instead of the device silently missing. Runs after every
// other driver; these results carry `unsupported` and never reach the taskbar or tray.
use std::collections::HashSet;

use crate::devices::PollContext;
use crate::drivers::generic::hid_container;
use crate::hid;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::hex4;

pub fn poll_unsupported(ctx: &mut PollContext) {
    let mut reported = HashSet::new();
    for coll in &ctx.colls {
        if ctx.is_claimed(coll.vid, coll.pid) {
            reported.insert(hid_container(&coll.path));
        }
    }

    let mut done = HashSet::new();
    for coll in &ctx.colls {
        if ctx.is_claimed(coll.vid, coll.pid) || done.contains(&(coll.vid, coll.pid)) {
            continue;
        }

        let container = hid_container(&coll.path);
        if ctx.bt_containers.contains(&container) || reported.contains(&container) {
            continue;
        }

        let kind = hid::kind_from_collections(&ctx.colls, coll.vid, coll.pid);
        if kind != DeviceKind::Mouse && kind != DeviceKind::Keyboard {
            continue;
        }
        done.insert((coll.vid, coll.pid));

        // Not every collection carries the product string.
        let mut name = String::new();
        for other in &ctx.colls {
            if name.is_empty() && other.vid == coll.vid && other.pid == coll.pid {
                name = hid::hid_product(other);
            }
        }

        // Windows has no wired / wireless flag, so go by the product string.
        let low = name.to_lowercase();
        let wireless = ["wireless", "receiver", "dongle", "2.4g", "bluetooth"]
            .iter()
            .any(|word| low.contains(word));
        if !wireless {
            continue;
        }

        let mut status = DeviceStatus::new(
            &format!("unsupported:{}:{}", hex4(coll.vid), hex4(coll.pid)),
            &format!("{} ({}:{})", name, hex4(coll.vid), hex4(coll.pid)),
            "",
            kind,
        );
        status.unsupported = true;
        ctx.out.push(status);
    }
}
