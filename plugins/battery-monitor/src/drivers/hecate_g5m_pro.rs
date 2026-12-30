// HECATE G5M PRO Dual 8K (35BB:D3F9 receiver, D3F8 USB).
// Unlike D3FB, it has no Kysona report 08.
// A0 02 is the read-only device-info query also used by ml903_nearlink,
// with a different reply. Captured on firmware 2.2.0.0 and checked
// against HECATE Connect.

use std::cell::RefCell;

use crate::devices::PollContext;
use crate::hid::HidDev;
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{ask_hid, tick_ms};

#[derive(Default)]
struct Dual8kReconnect {
    reconnecting: bool,
    confirm_at: u64,
}

impl Dual8kReconnect {
    fn check(&mut self, status: &mut DeviceStatus, cable: bool, now_ms: u64) {
        if cable || status.asleep || !status.connected {
            self.reconnecting = true;
            self.confirm_at = 0;
            return;
        }
        if self.reconnecting && status.percent == Some(100) {
            if self.confirm_at == 0 {
                self.confirm_at = now_ms.wrapping_add(2000);
            }
            if now_ms < self.confirm_at {
                status.percent = None;
                status.retry_after_ms = (self.confirm_at - now_ms) as u32;
                return;
            }
        }
        self.reconnecting = false;
        self.confirm_at = 0;
    }
}

thread_local! {
    static RECONNECT: RefCell<Dual8kReconnect> = RefCell::new(Dual8kReconnect::default());
}

pub fn poll_hecate_g5m_pro(ctx: &mut PollContext) {
    const VID: u16 = 0x35BB;
    const CABLE: u16 = 0xD3F8;
    const RECEIVER: u16 = 0xD3F9;

    let mut status = DeviceStatus::new("", "", "", DeviceKind::Other);
    let mut link = 0;

    // The receiver stays enumerated but stops answering when the cable is plugged in.
    // Try USB first and keep one stable key across both links.
    for pid in [CABLE, RECEIVER] {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |c| {
                c.page == 0xFFA0
                    && c.usage == 0x0002
                    && c.in_len == 64
                    && c.out_len == 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(coll) = colls.first() else {
            continue;
        };
        ctx.claim(VID, pid);
        if link != 0 && !status.asleep {
            break;
        }
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        link = pid;
        status.asleep = !ask_hid(
            &dev,
            &[0xA0, 0x02],
            if pid == CABLE { 250 } else { 500 },
            true,
            |r| {
                if r.len() != 64
                    || r.get(0) != Some(&0xA1)
                    || r.get(1) != Some(&0x02)
                    || r.get(26) != Some(&0x02)
                    || r.get(27) != Some(&0x25)
                    || r.get(28) != Some(&1)
                {
                    return false;
                }
                let usb = pid == CABLE
                    && r.get(30) == Some(&0x02)
                    && r.get(31) == Some(&0x26)
                    && r.get(32) == Some(&1)
                    && r.get(33) == Some(&3);
                let Some(&level) = r.get(29) else {
                    return false;
                };
                if level <= 100 {
                    if pid == CABLE && level == 100 && !usb {
                        return false;
                    }
                    status.percent = Some(level);
                    status.full = usb && level == 100;
                    return true;
                }
                if !usb || level != 0xBC {
                    return false;
                }
                status.charging = true;
                status.level_text = tr!("charging").to_string();
                true
            },
        );
    }

    if link == 0 {
        return;
    }
    // HECATE Connect briefly reports 100% on wireless reconnect before
    // correcting it. Hold that first reading out of the UI and history.
    RECONNECT.with(|state| state.borrow_mut().check(&mut status, link == CABLE, tick_ms()));
    status.key = "hecate:g5mpro:dual8k".to_string();
    status.name = "HECATE G5M PRO Dual 8K".to_string();
    status.kind = DeviceKind::Mouse;
    status.via = if link == CABLE {
        "USB cable"
    } else {
        "2.4 GHz receiver"
    }
    .to_string();
    status.grace_sec = 1800;
    ctx.add(status, VID, link);
}
