// Plantronics / Poly headsets behind the BT600 USB Bluetooth adapter.
// Ported from HaloBattery (github.com/HeyOkay/HaloBattery,
// providers/plantronics.py, MIT), itself from HeadsetControl's
// plantronics_bt600.hpp.
//
// Report 07 uses a 64-byte, zero-padded frame on collection FFA2:0003.
// The attach sequence precedes the battery query. Only battery data is read.
use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4};

const VID: u16 = 0x047F;
const REPORT: u8 = 0x07;
const ADDR_DONGLE: u8 = 0x00;
const ADDR_HEADSET: u8 = 0x20;
const REPLY_DONGLE: u8 = 0x00;
const REPLY_HEADSET: u8 = 0x02;
const OP_HELLO: u8 = 0x01;
const OP_GET: u8 = 0x02;
const OP_HELLO_ACK: u8 = 0x08;
const OP_GET_REPLY: u8 = 0x03;
const GRP_HELLO: u8 = 0x01;
const ITEM_HELLO: u8 = 0x02;
const GRP_BATTERY: u8 = 0x0A;
const ITEM_BATTERY: u8 = 0x1A;

fn frame(op: u8, grp: u8, item: u8, addr: u8) -> [u8; 64] {
    let mut frame = [0u8; 64];
    frame[..11].copy_from_slice(&[
        REPORT,
        0x01,
        0x01,
        0x10,
        if op == OP_GET { 0x06 } else { 0x07 },
        addr,
        0x00,
        0x00,
        op,
        grp,
        item,
    ]);
    frame
}

fn is_reply(r: &[u8], op: u8, grp: u8, item: u8, addr: u8) -> bool {
    r.len() > 10
        && r[0] == REPORT
        && r[1] == 0x01
        && r[2] == 0x01
        && r[3] == 0x10
        && r[5] == addr
        && r[9] == grp
        && r[10] == item
        && r[8] == op
}

// Skip events; stop after 16 reports or a one-second silence.
fn await_reply(d: &HidDev, op: u8, grp: u8, item: u8, addr: u8) -> Option<Vec<u8>> {
    for _ in 0..16 {
        let r = d.read(1000)?;
        if is_reply(&r, op, grp, item, addr) {
            return Some(r);
        }
    }
    None
}

fn read_battery(c: &HidColl) -> Option<(u8, bool)> {
    let d = HidDev::open(c)?;
    d.flush();
    d.write(&[0x06, 0x01], 500); // Adapter attach nudge.
    d.write(&frame(OP_HELLO, GRP_HELLO, ITEM_HELLO, ADDR_DONGLE), 500);
    let _ = await_reply(&d, OP_HELLO_ACK, GRP_HELLO, ITEM_HELLO, REPLY_DONGLE);

    if !d.write(&frame(OP_HELLO, GRP_HELLO, ITEM_HELLO, ADDR_HEADSET), 500) {
        return None;
    }
    await_reply(
        &d,
        OP_HELLO_ACK,
        GRP_HELLO,
        ITEM_HELLO,
        REPLY_HEADSET,
    )?;

    if !d.write(&frame(OP_GET, GRP_BATTERY, ITEM_BATTERY, ADDR_HEADSET), 500) {
        return None;
    }
    let r = await_reply(
        &d,
        OP_GET_REPLY,
        GRP_BATTERY,
        ITEM_BATTERY,
        REPLY_HEADSET,
    )?;
    let (&level, &count, &charging) = (r.get(11)?, r.get(12)?, r.get(13)?);
    if count < 2 || level >= count {
        return None; // Not the adapter's own scale.
    }

    Some((
        clamp100(i32::from(level) * 100 / (i32::from(count) - 1)),
        charging != 0,
    ))
}

pub fn poll_plantronics(ctx: &mut PollContext) {
    for pid in [0x02E6u16, 0x02EE, 0x02F7] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, pid, |c| c.page == 0xFFA2 && c.usage == 0x0003)
            .into_iter()
            .cloned()
            .collect();

        for c in colls {
            let Some((percent, charging)) = read_battery(&c) else {
                continue;
            };
            let mut s = DeviceStatus::new(
                &format!("plantronics:{}", hex4(pid)),
                "Poly / Plantronics headset",
                "BT600 adapter",
                DeviceKind::Headset,
            );
            s.percent = Some(percent);
            s.charging = charging;
            ctx.add(s, VID, pid);
            break;
        }
    }
}
