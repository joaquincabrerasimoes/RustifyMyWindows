// Switch Pro-compatible controllers, including GameSir Tarantula Pro in
// Switch mode. SDL's SDL_hidapi_switch.c documents the battery bits in
// full input report 0x30. The driver only listens.

use crate::devices::PollContext;
use crate::hid::{hid_product, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

pub fn poll_switch_pro(ctx: &mut PollContext) {
    const VID: u16 = 0x057E;
    const PID: u16 = 0x2009;

    let colls = ctx
        .find(VID, PID, |c| {
            c.page == 0x01 && (c.usage == 0x04 || c.usage == 0x05) && c.in_len >= 13
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in colls {
        let Some(dev) = HidDev::open_read_only(&coll) else {
            continue;
        };

        let deadline = tick_ms().saturating_add(350);
        while tick_ms() < deadline {
            let remaining = deadline.saturating_sub(tick_ms());
            let Some(report) = dev.read(remaining.min(u32::MAX as u64) as u32) else {
                break;
            };
            if report.len() < 13 || report.get(0) != Some(&0x30) {
                continue;
            }
            let Some(&battery_byte) = report.get(2) else {
                continue;
            };

            let level = (battery_byte & 0xE0) >> 5;
            if level > 4 {
                continue;
            }

            // Use the HID path for identity, as in the PlayStation driver.
            let mut path_hash = 2166136261u32;
            for &ch in &coll.path {
                path_hash ^= u32::from(ch);
                path_hash = path_hash.wrapping_mul(16777619);
            }

            let product = hid_product(&coll);
            let name = if product.is_empty() {
                "Nintendo Switch Pro Controller".to_owned()
            } else {
                product
            };
            let mut status = DeviceStatus::new(
                &format!("switchpro:{path_hash}"),
                &name,
                "Switch mode",
                DeviceKind::Gamepad,
            );
            status.percent = Some(25 * level);
            status.coarse = true;
            status.level_text = match level {
                0 => tr!("Empty"),
                1 => tr!("Critical"),
                2 => tr!("Low"),
                3 => tr!("Medium"),
                _ => tr!("Full"),
            }
            .into();
            status.charging = battery_byte & 0x10 != 0 && level < 4;
            status.grace_sec = 300;
            ctx.add(status, VID, PID);
            break;
        }
    }
}
