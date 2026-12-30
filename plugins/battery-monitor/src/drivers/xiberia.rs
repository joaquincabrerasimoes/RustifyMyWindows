// XIBERIA K03S Wireless 7.1, receiver 36F9:C001, FF90:0001 (64-byte reports).
// Read-only BLK battery command from src/drivers/mchose_v9pro.cpp and MCHOSE M HUB.
// Hardware lead: https://github.com/wushuai0802/myfinder-device-battery/issues/528
// Local K03S capture: 55 65 01 00 ... -> 55 65 2D 02 ... (45%, discharging).
// The T7 request 55 65 00 00 is echoed unchanged on this receiver: NOT a 0% sample.
// Match the product string as C001 is also shared by S21/K05S, not tested here.

use crate::devices::PollContext;
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x36F9;
const PID: u16 = 0xC001;
const TIMEOUT_MS: u32 = 1000;

fn parse_battery(reply: &[u8], status: &mut DeviceStatus) -> bool {
    if reply.len() != 64
        || reply.first() != Some(&0x55)
        || reply.get(1) != Some(&0x65)
    {
        return false;
    }

    let (Some(&level), Some(&state)) = (reply.get(2), reply.get(3)) else {
        return false;
    };
    if level > 100 {
        return false;
    }

    if state == 2 {
        status.percent = Some(level);
        status.asleep = false;
        return true;
    }

    // State 00 with level 0/1 is ambiguous with echoed requests.
    // The charging percentage has not been validated: expose charging only.
    if state == 0 && level > 1 {
        status.charging = true;
        status.asleep = false;
        return true;
    }

    // Reject query echoes and states not observed on this hardware.
    false
}

pub fn poll_xiberia(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }

    let collections = ctx
        .find(VID, PID, |coll| {
            coll.iface == 0
                && coll.page == 0xFF90
                && coll.usage == 1
                && coll.in_len == 64
                && coll.out_len == 64
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        if hid::hid_product(&coll) != "XIBERIA K03S Wireless 7.1" {
            continue;
        }

        let mut status = DeviceStatus::new(
            "xiberia:k03s:c001",
            "XIBERIA K03S Wireless 7.1",
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        status.asleep = true;
        status.grace_sec = 1800;

        if let Some(dev) = HidDev::open(&coll) {
            dev.flush();

            let mut request = [0u8; 64];
            request[0] = 0x55;
            request[1] = 0x65;
            request[2] = 0x01;

            let deadline = tick_ms().saturating_add(u64::from(TIMEOUT_MS));
            let result = dev.write_and_read_result(&request, TIMEOUT_MS);

            if result.write_succeeded {
                let mut reply = result.response;
                for count in 0..32 {
                    let Some(bytes) = reply else {
                        break;
                    };
                    if parse_battery(&bytes, &mut status) {
                        break;
                    }

                    let now = tick_ms();
                    if now >= deadline || count == 31 {
                        break;
                    }
                    reply = dev.read((deadline - now).min(u64::from(u32::MAX)) as u32);
                }
            }
        }

        ctx.add(status, VID, PID);
        return;
    }
}
