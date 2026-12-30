// AULA A7Pro 2.4 GHz receiver (38A6:0001, interface 0, FF90:0001, 64-byte reports).
// AULA Audio Center 1.0.1.0 sends the read-only battery query 55 65 01.
// Reply byte 3 identifies external power, rather than active charging: the charge
// light is off at 100% while the cable is connected.
use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::tick_ms;

const VID: u16 = 0x38A6;
const PID: u16 = 0x0001;
const REPORT_LEN: usize = 64;

fn is_battery_collection(c: &HidColl) -> bool {
    c.iface == 0
        && c.page == 0xFF90
        && c.usage == 0x0001
        && c.in_len == REPORT_LEN as u16
        && c.out_len == REPORT_LEN as u16
        && c.feat_len == 0
}

fn read_battery(c: &HidColl) -> Option<(u8, bool)> {
    let dev = HidDev::open(c)?;
    dev.flush();
    let deadline = tick_ms().saturating_add(750);
    if !dev.write(&[0x55, 0x65, 0x01], 200) {
        return None;
    }

    loop {
        let now = tick_ms();
        if now >= deadline {
            break;
        }
        let Some(reply) = dev.read((deadline - now) as u32) else {
            break;
        };
        if reply.len() != REPORT_LEN
            || reply.get(0) != Some(&0x55)
            || reply.get(1) != Some(&0x65)
        {
            continue;
        }
        let (Some(&percent), Some(&power)) = (reply.get(2), reply.get(3)) else {
            continue;
        };
        if percent > 100 || (power != 0x00 && power != 0x02) {
            continue;
        }
        return Some((percent, power == 0x00));
    }
    None
}

pub fn poll_aula_headset(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, PID, is_battery_collection)
        .into_iter()
        .cloned()
        .collect();
    for coll in colls {
        // AULA also uses this VID:PID and collection layout for the A700 (upstream issue #3436).
        if hid::hid_product(&coll) != "AULA-A7Pro" {
            continue;
        }
        let Some((percent, external_power)) = read_battery(&coll) else {
            continue;
        };

        let mut status = DeviceStatus::new(
            "aula:a7pro",
            "AULA A7Pro",
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        status.percent = Some(percent);
        status.charging = external_power && percent < 100;
        status.full = external_power && percent == 100;
        ctx.add(status, VID, PID);
        break;
    }
}
