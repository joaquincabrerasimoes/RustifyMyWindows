// BenQ ZOWIE wireless mice (VID 04A5). Only the read-only battery commands
// below are sent; other EC-CW commands can reboot the receiver and unpair it.
// EC-CW protocol: github.com/yleshchuk/zowie-battery.
// DW protocol and charging trend: github.com/IgnacioBarb/zowie-battery-tray (MIT).
// The U2 receiver uses the DW command and reply layout. Dock charging is
// inferred from voltage changes because the dock adds no USB mouse device.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, interpolate, tick_ms};

const VID: u16 = 0x04A5;

fn zowie_percent(mv: i32) -> u8 {
    interpolate(
        mv,
        &[4200, 4000, 3890, 3760, 3680, 3500],
        &[100, 75, 50, 25, 10, 0],
    )
}

#[derive(Default)]
struct ChargeTrend {
    has: bool,
    charging: bool,
    peak: i32,
    trough: i32,
}

impl ChargeTrend {
    fn update(&mut self, mv: i32) -> bool {
        if !self.has {
            self.has = true;
            self.charging = mv >= 4250;
            self.peak = mv;
            self.trough = mv;
        } else if self.charging {
            self.peak = self.peak.max(mv);
            if mv <= self.peak - 20 {
                self.charging = false;
                self.trough = mv;
            }
        } else {
            self.trough = self.trough.min(mv);
            if mv >= self.trough + 50 {
                self.charging = true;
                self.peak = mv;
            }
        }
        self.charging
    }
}

static TRENDS: OnceLock<Mutex<BTreeMap<u16, ChargeTrend>>> = OnceLock::new();

fn poll_cw(ctx: &mut PollContext, pid: u16) -> bool {
    let colls = ctx
        .find(VID, pid, |c| {
            (c.page >= 0xFF00 || c.page == 0x00FF) && c.out_len == 65
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in &colls {
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        dev.flush();
        if !dev.write(&[0x00, 0xA5, 0x03], 500) {
            continue;
        }
        let Some(reply) = dev.read(1000) else {
            continue;
        };
        let (Some(&lo), Some(&hi), Some(&reported_percent)) =
            (reply.get(0), reply.get(1), reply.get(2))
        else {
            continue;
        };
        let mv = i32::from(lo) | (i32::from(hi) << 8);
        if mv != 0 && !(3000..=4500).contains(&mv) {
            continue;
        }

        let key = format!("zowie:{}", hex4(pid));
        let mut status = DeviceStatus::new(
            &key,
            "ZOWIE EC-CW",
            if pid == 0x8005 {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            },
            DeviceKind::Mouse,
        );
        status.charging = pid == 0x8005;
        if mv == 0 {
            status.connected = false;
        } else {
            status.millivolts = mv as u16;
            status.percent = Some(if (1..=100).contains(&reported_percent) {
                reported_percent
            } else {
                zowie_percent(mv)
            });
        }
        ctx.add(status, VID, pid);
        return true;
    }
    false
}

fn poll_dw(ctx: &mut PollContext, pid: u16) -> bool {
    let cmd = ctx
        .find(VID, pid, |c| c.page == 0xFF03 && c.out_len == 16)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let rep = ctx
        .find(VID, pid, |c| c.page == 0xFF04 && c.in_len == 16)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    if cmd.is_empty() || rep.is_empty() {
        return false;
    }

    // Open the reply channel first.
    let Some(input) = HidDev::open(&rep[0]) else {
        return false;
    };
    let Some(output) = HidDev::open(&cmd[0]) else {
        return false;
    };
    input.flush();
    if !output.write(&[0x08, 0xB4, 0x15], 500) {
        return false;
    }

    let end = tick_ms().saturating_add(1500);
    let reply = loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return false;
        }
        let Some(candidate) = input.read(left.min(u32::MAX as u64) as u32) else {
            return false;
        };
        if candidate.len() < 5 {
            return false;
        }
        if candidate.get(0) == Some(&0x09) {
            break candidate;
        }
    };

    let (Some(&hi), Some(&lo), Some(&marker)) =
        (reply.get(1), reply.get(2), reply.get(4))
    else {
        return false;
    };
    if hi == 0xE6 || marker != 0xC8 {
        return false;
    }

    let mv = (i32::from(hi) * 256 + i32::from(lo)) * 10;
    let cable = pid != 0x800A && pid != 0x8008;
    let mut name = hid::hid_product(&cmd[0]);
    if pid == 0x8008 {
        name = "ZOWIE U2".to_string();
    } else if name.is_empty() || name.contains("Receiver") {
        name = "ZOWIE DW mouse".to_string();
    }

    let key = format!("zowie:{}", hex4(pid));
    let mut status = DeviceStatus::new(
        &key,
        &name,
        if cable {
            "USB cable"
        } else {
            "2.4 GHz receiver"
        },
        DeviceKind::Mouse,
    );
    if mv == 0 {
        status.connected = false;
    } else {
        status.millivolts = mv as u16;
        status.percent = Some(zowie_percent(mv));
        let mut trends = TRENDS
            .get_or_init(|| Mutex::new(BTreeMap::new()))
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        status.charging = cable || trends.entry(pid).or_default().update(mv);
    }
    ctx.add(status, VID, pid);
    true
}

pub fn poll_zowie(ctx: &mut PollContext) {
    for (_, pid) in ctx.products(VID) {
        if pid == 0x8005 || pid == 0x8006 {
            poll_cw(ctx, pid);
        } else {
            // Only devices with the DW command and reply collections are queried.
            poll_dw(ctx, pid);
        }
    }
}
