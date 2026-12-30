// HyperX wireless headsets and Pulsefire mice (HP VID 03F0, older Kingston VID 0951).
// Protocol sources: github.com/Medprj/HyperXWM; github.com/LennardKittner/HyperHeadset
// (MIT); github.com/davidsantanaalves/HyperBatteryMonitor (MIT);
// github.com/auto94/HyperX-Cloud-2-Battery-Monitor;
// github.com/OpenMouse-Project/mouse-protocol, building on
// github.com/evan-razzaque/open-pulsefire-haste;
// github.com/PMarinov1994/ngenuity-linux-cli;
// github.com/esdedev/nogenuity; github.com/Sapd/HeadsetControl.
// When a Stinger Core reply is new: measured by an owner of 0951:170B, github.com/esdedev/nogenuity/issues/6.
// Pulsefire Dart follows github.com/santeri3700/hyperx_pulsefire_dart_reverse_engineering
// (CC0), also implemented in github.com/radoslavchobanov/PlasmaNGenuity (MIT).

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, interpolate, sleep_ms, tick_ms};

const HASTE2_DONGLE: u16 = 0x0F98;
const HASTE2_CABLE: u16 = 0x0D97;

fn query(
    dev: &HidDev,
    request: &[u8],
    timeout_ms: u32,
    mut matches: impl FnMut(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    if !dev.write(request, 500) {
        return None;
    }
    let end = tick_ms().saturating_add(u64::from(timeout_ms));
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let response = dev.read(left.min(u64::from(u32::MAX)) as u32)?;
        if matches(&response) {
            return Some(response);
        }
    }
}

fn base(pid: u16, name: &str) -> DeviceStatus {
    DeviceStatus::new(
        &format!("hyperx:{pid:04X}"),
        name,
        "2.4 GHz receiver",
        DeviceKind::Headset,
    )
}

fn cloud3(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let ask = |cmd| {
        query(&dev, &[0x66, cmd], 800, |r| {
            r.len() >= 5 && r.get(0) == Some(&0x66) && r.get(1) == Some(&cmd)
        })
    };
    let link = ask(0x82)?;
    let core = matches!(coll.pid, 0x069F | 0x0995 | 0x0795);
    // 0795 is the second ID of the same Cloud II Core Wireless headset.
    let mut status = base(
        if coll.pid == 0x0795 { 0x0995 } else { coll.pid },
        if core {
            "HyperX Cloud II Core Wireless"
        } else if coll.pid == 0x0AC1 {
            "HyperX Cloud Flight 2 Wireless"
        } else {
            "HyperX Cloud III Wireless"
        },
    );
    status.connected = link.get(2).copied() != Some(0);
    if status.connected {
        if let Some(r) = ask(0x8A) {
            status.charging = matches!(r.get(2), Some(1 | 2));
            status.full = r.get(2) == Some(&2);
        }
        if let Some(r) = ask(0x89) {
            if let (Some(&high), Some(&low), Some(&percent)) =
                (r.get(2), r.get(3), r.get(4))
            {
                if percent <= 100 {
                    status.percent = Some(percent);
                    status.millivolts = (u16::from(high) << 8) | u16::from(low);
                }
            }
        }
    }
    Some(status)
}

fn cloud2(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let ask = |cmd| {
        query(&dev, &[0x06, 0xFF, 0xBB, cmd], 1000, |r| {
            r.len() >= 8
                && r.get(0) == Some(&0x06)
                && r.get(1) == Some(&0xFF)
                && r.get(2) == Some(&0xBB)
                && r.get(3) == Some(&cmd)
        })
    };
    let level = ask(0x02)?;
    let percent = level.get(7).copied()?;
    if percent > 100 {
        return None;
    }
    let mut status = base(coll.pid, "HyperX Cloud II Wireless");
    status.percent = Some(percent);
    status.millivolts =
        (u16::from(*level.get(5)?) << 8) | u16::from(*level.get(6)?);
    if let Some(r) = ask(0x03) {
        status.charging = matches!(r.get(4), Some(1 | 2));
        status.full = r.get(4) == Some(&2);
    }
    Some(status)
}

fn cloud2_kingston(coll: &HidColl) -> Option<DeviceStatus> {
    let cloud2 = matches!(coll.pid, 0x1718 | 0x0B92);
    let dev = HidDev::open(coll)?;
    let ask = |cmd| {
        // The Cloud II dongle drops a write unless report 6 is read first,
        // and accepts only one write per handle. Query only its level.
        if cloud2 {
            let _ = dev.get_input(0x06);
        }
        let request = [
            0x06, 0x00, 0x02, 0x00, 0x9A, 0x00, 0x00, 0x68, 0x4A, 0x8E, 0x0A, 0x00,
            0x00, 0x00, 0xBB, cmd, 0x00,
        ];
        query(&dev, &request, 1000, |r| {
            r.len() >= 8
                && r.get(0) == Some(&0x0B)
                && r.get(2) == Some(&0xBB)
                && r.get(3) == Some(&cmd)
        })
    };
    let level = ask(0x02)?;
    let percent = level.get(7).copied()?;
    if percent > 100 {
        return None;
    }
    let mut status = base(
        coll.pid,
        if matches!(coll.pid, 0x16EA | 0x16EB) {
            "HyperX Cloud Flight S"
        } else {
            "HyperX Cloud II Wireless"
        },
    );
    status.percent = Some(percent);
    if !cloud2 {
        if let Some(r) = ask(0x03) {
            status.charging = matches!(r.get(4), Some(1 | 2));
            status.full = r.get(4) == Some(&2);
        }
    }
    Some(status)
}

fn cloud_alpha(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let ask = |cmd| {
        query(&dev, &[0x21, 0xBB, cmd], 1000, |r| {
            r.len() >= 4 && r.get(0) == Some(&0x21) && r.get(2) == Some(&cmd)
        })
    };
    let link = ask(0x03)?;
    let mut status = base(coll.pid, "HyperX Cloud Alpha Wireless");
    status.connected = link.get(3) != Some(&0x01);
    if status.connected {
        if let Some(r) = ask(0x0C) {
            status.charging = r.get(3) == Some(&0x01);
        }
        if let Some(r) = ask(0x0B) {
            if let Some(&percent) = r.get(3) {
                if percent <= 100 {
                    status.percent = Some(percent);
                }
            }
        }
    }
    Some(status)
}

fn cloud_alpha2(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let ask = |cmd: u8, sub| {
        query(&dev, &[cmd, sub], 1000, |r| {
            r.len() >= 8
                && r.get(0) == Some(&(cmd + 1))
                && r.get(1) == Some(&sub)
        })
    };
    let link = ask(0x52, 0x01)?;
    let mut status = base(coll.pid, "HyperX Cloud Alpha 2 Wireless");
    status.connected = link.get(2).copied() != Some(0);
    if status.connected {
        if let Some(r) = ask(0x50, 0x02) {
            if let (Some(&percent), Some(&charge), Some(&low), Some(&high)) =
                (r.get(2), r.get(3), r.get(6), r.get(7))
            {
                if percent <= 100 {
                    status.percent = Some(percent);
                    status.charging = charge == 0x01;
                    status.millivolts =
                        u16::from(low) | (u16::from(high) << 8);
                }
            }
        }
    }
    Some(status)
}

fn haste_original(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let r = query(&dev, &[0x00, 0x51], 800, |r| {
        r.len() >= 6 && r.get(0) == Some(&0x51)
    })?;
    let mut status = base(coll.pid, "HyperX Pulsefire Haste Wireless");
    status.kind = DeviceKind::Mouse;
    status.via = if coll.pid == 0x028E {
        "2.4 GHz receiver"
    } else {
        "USB cable"
    }
    .to_string();
    // Zero and FF mean unavailable, notably in wired mode.
    if let Some(&percent) = r.get(4) {
        if (1..=100).contains(&percent) {
            status.percent = Some(percent);
            status.charging = matches!(r.get(5), Some(0x01 | 0x02));
            status.full = r.get(5) == Some(&0x02);
        }
    }
    Some(status)
}

struct HasteState {
    link_up_at: u64,
    polled: bool,
}

static HASTE_STATE: Mutex<HasteState> = Mutex::new(HasteState {
    link_up_at: 0,
    polled: false,
});

fn haste_wireless(coll: &HidColl) -> Option<DeviceStatus> {
    let wired = coll.pid == HASTE2_CABLE;
    let dev = HidDev::open(coll)?;
    let link = query(&dev, &[0x52, 0x01], 1000, |r| {
        r.len() >= 8
            && r.get(0) == Some(&0x53)
            && r.get(1) == Some(&0x01)
    });
    // A missing link reply after reconnect is allowed; the battery reply decides.
    let linked =
        wired || link.as_ref().is_none_or(|r| r.get(2).copied() != Some(0));
    let mut battery = None;
    if linked {
        // An FF reply means the dongle is waking the mouse. Repeat at most four times.
        for _ in 0..4 {
            let mut waking = false;
            let reply = query(&dev, &[0x50, 0x02], 1000, |r| {
                if r.first() == Some(&0xFF) {
                    waking = true;
                    return true;
                }
                r.len() >= 8
                    && r.get(0) == Some(&0x51)
                    && r.get(1) == Some(&0x02)
            });
            match reply {
                Some(r) if !waking => {
                    if r.get(2).is_some_and(|&percent| percent <= 100) {
                        battery = Some(r);
                    }
                    break;
                }
                Some(_) => sleep_ms(30),
                None => break,
            }
        }
    }
    if link.is_none() && battery.is_none() {
        return None;
    }

    // For roughly five seconds after power-on, the mouse can report 40%
    // instead of its real level. The first app poll assumes it has settled.
    let now = tick_ms();
    let mut state = HASTE_STATE.lock().unwrap_or_else(|p| p.into_inner());
    if !linked {
        state.link_up_at = 0;
    } else if state.link_up_at == 0 {
        state.link_up_at = if state.polled {
            now
        } else {
            now.saturating_sub(6000)
        };
    }
    state.polled = true;
    let settled = now.saturating_sub(state.link_up_at) >= 6000;
    drop(state);

    // The cable uses the dongle key so battery history continues while charging.
    let mut status = base(
        if wired { HASTE2_DONGLE } else { coll.pid },
        match coll.pid {
            0x0AB5 => "HyperX Pulsefire Haste 2 Core Wireless",
            0x0DA0 => "HyperX Pulsefire Haste 2 Mini",
            0x06BF => "HyperX Pulsefire Saga Pro",
            0x0CBD => "HyperX Pulsefire Haste 2 Pro",
            _ => "HyperX Pulsefire Haste 2 Wireless",
        },
    );
    status.kind = DeviceKind::Mouse;
    if wired {
        status.via = "USB cable".to_string();
    }
    status.connected = linked;
    if settled {
        if let Some(r) = battery {
            status.percent = r.get(2).copied();
            status.charging = matches!(r.get(3), Some(0x01 | 0x02));
            if let (Some(&low), Some(&high)) = (r.get(6), r.get(7)) {
                status.millivolts =
                    u16::from(low) | (u16::from(high) << 8);
            }
        }
    }
    Some(status)
}

fn pulsefire_dart(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let r = query(&dev, &[0x00, 0x51], 1000, |r| {
        r.len() >= 6 && r.get(0) == Some(&0x51)
    })?;
    let mut status = base(coll.pid, "HyperX Pulsefire Dart");
    status.kind = DeviceKind::Mouse;
    // Other heartbeat layouts answer without a battery level.
    if r.get(1) != Some(&0x00)
        || r.get(2) != Some(&0x00)
        || r.get(3) != Some(&0x03)
        || !r.get(4).is_some_and(|&percent| percent <= 100)
    {
        status.asleep = true;
    } else {
        status.percent = r.get(4).copied();
        status.charging = r.get(5) == Some(&0x01);
    }
    Some(status)
}

fn cloud_flight(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let r = query(&dev, &[0x21, 0xFF, 0x05], 1000, |r| r.len() >= 5)?;
    let mv = (i32::from(*r.get(3)?) << 8) | i32::from(*r.get(4)?);
    let mut status = base(coll.pid, "HyperX Cloud Flight");
    status.millivolts = mv as u16;
    if mv > 0x100B {
        status.charging = true;
    } else if mv <= 3648 {
        status.percent = Some(clamp100((0.00125 * f64::from(mv)) as i32));
    } else if mv > 3975 {
        status.percent = Some(100);
    } else {
        let v = f64::from(mv);
        let percent = 0.00000002547505 * v.powi(4)
            - 0.0003900299 * v.powi(3)
            + 2.238321 * v * v
            - 5706.256 * v
            + 5452299.0;
        status.percent = Some(clamp100(percent.round() as i32));
    }
    Some(status)
}

fn cloud3s(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let ask = |cmd| {
        query(&dev, &[0x0C, 0x02, 0x03, 0x01, 0x00, cmd], 1000, |r| {
            r.len() >= 7
                && r.get(0) == Some(&0x0C)
                && r.get(5) == Some(&cmd)
                && r.get(6) != Some(&0xFF)
        })
    };
    let link = ask(0x02)?;
    let mut status = base(
        coll.pid,
        if coll.pid == 0x03C6 {
            "HyperX Cloud Stinger 3 Wireless"
        } else {
            "HyperX Cloud III S Wireless"
        },
    );
    status.connected = link.get(6) == Some(&2);
    if status.connected {
        if let Some(r) = ask(0x06) {
            if let Some(&percent) = r.get(6) {
                if percent <= 100 {
                    status.percent = Some(percent);
                }
            }
        }
        if let Some(r) = ask(0x48) {
            status.charging = matches!(r.get(6), Some(1 | 2));
        }
    }
    Some(status)
}

const STINGER_CORE_CONNECTION: &[u8] = &[
    0xFF, 0x07, 0x00, 0xFD, 0x04, 0x00, 0x00, 0x02, 0x82, 0x03, 0x05, 0x29,
    0x0F, 0x00, 0x00, 0x03, 0x68, 0x10, 0x00, 0x00,
];
const STINGER_CORE_BATTERY: &[u8] = &[
    0xFF, 0x07, 0x00, 0xFD, 0x04, 0x0C, 0xF1, 0x02, 0x01, 0x04, 0xF0, 0x0C,
];
const STINGER_CORE_PCT: [i32; 11] = [100, 90, 80, 70, 60, 50, 40, 30, 20, 10, 0];
const STINGER_CORE_CHARGING_MV: [i32; 11] =
    [4130, 4090, 4050, 4000, 3967, 3946, 3930, 3916, 3871, 3831, 3400];
const STINGER_CORE_DISCHARGING_MV: [i32; 11] =
    [4121, 4042, 3954, 3905, 3838, 3785, 3763, 3738, 3700, 3651, 3517];

fn stinger_core_exchange(
    dev: &HidDev,
    command: &[u8],
    good: impl Fn(&[u8]) -> bool,
) -> (bool, Vec<u8>) {
    if !dev.set_feature(command) {
        return (false, Vec::new());
    }
    let mut last = Vec::new();
    for _ in 0..10 {
        sleep_ms(20);
        let Some(r) = dev.get_feature(0xFF) else {
            return (false, last);
        };
        last = r;
        if last.len() < 13 {
            return (false, last);
        }
        if good(&last) {
            return (true, last);
        }
    }
    (false, last)
}

fn stinger_core(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let note = |text: &str| {
        crate::reader::info(&format!("hyperx {:04X}:{:04X}", coll.vid, coll.pid), text);
    };
    // A reply that was read before comes back as FF 01 00 with the rest unchanged. FF 12 05 is the
    // battery, also one that came too late for the last reading.
    let read_before = |r: &[u8]| r.get(1) == Some(&0x01) && r.get(2) == Some(&0x00);
    let (fresh, connection) =
        stinger_core_exchange(&dev, STINGER_CORE_CONNECTION, |r| {
            !read_before(r) && !(r.get(1) == Some(&0x12) && r.get(2) == Some(&0x05))
        });
    // Some receivers expose only FF 01 00 on connection reads.
    if !fresh && !(connection.len() >= 13 && read_before(&connection)) {
        note("no answer about the connection");
        return None;
    }
    // Bytes 4 and 5 are those of the request, swapped: with 0C 04 it is the last battery reply,
    // where byte 11 is part of the voltage.
    let link = if !fresh && connection.get(4..6) == Some(&[0x0C, 0x04][..]) {
        None
    } else {
        connection.get(11).copied()
    };
    let mut status = base(
        coll.pid,
        match coll.pid {
            0x173F => "HyperX Cloud Core Wireless",
            0x0A8E => "HyperX Cloud Stinger Core Wireless DTS",
            _ => "HyperX Cloud Stinger Core Wireless",
        },
    );
    status.connected = link == Some(0x01);
    // An old reply that says neither on (1) nor off (3): only a headset that is on has a new
    // battery reply.
    let unsure = !fresh && !matches!(link, Some(0x01 | 0x03));
    if !status.connected && !unsure {
        note("the headset is off");
        return Some(status);
    }
    let (got_battery, r) =
        stinger_core_exchange(&dev, STINGER_CORE_BATTERY, |r| {
            r.get(0) == Some(&0xFF)
                && r.get(1) == Some(&0x12)
                && r.get(2) == Some(&0x05)
        });
    if !got_battery {
        note(if unsure { "no new answers: taken as off" } else { "on, no answer about the battery" });
        return Some(status);
    }
    status.connected = true;
    let code = r.get(9).copied()?;
    if !matches!(code, 0x03 | 0x05 | 0x06) {
        note(&format!("unknown charge state {code:02X}"));
        return Some(status);
    }
    note("answers");
    let low = *r.get(11)?;
    let high = *r.get(12)?;
    status.millivolts = u16::from(low) | (u16::from(high) << 8);
    status.charging = code == 0x05;
    status.percent = Some(if code == 0x06 {
        100
    } else {
        interpolate(
            i32::from(status.millivolts),
            if code == 0x05 {
                &STINGER_CORE_CHARGING_MV
            } else {
                &STINGER_CORE_DISCHARGING_MV
            },
            &STINGER_CORE_PCT,
        )
    });
    Some(status)
}

fn query_stinger2(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let ask = |cmd| {
        query(&dev, &[0x06, 0xFF, 0xBB, cmd], 1000, |r| {
            r.len() >= 8
                && r.get(0) == Some(&0x06)
                && r.get(1) == Some(&0xFF)
                && r.get(2) == Some(&0xBB)
                && r.get(3) == Some(&cmd)
        })
    };
    let link = ask(0x01)?;
    let mut status = base(coll.pid, "HyperX Cloud Stinger 2 Wireless");
    status.connected = link.get(4) == Some(&0x01);
    if !status.connected {
        return Some(status);
    }
    if let Some(r) = ask(0x02) {
        if let Some(&percent) = r.get(7) {
            if percent <= 100 {
                status.percent = Some(percent);
            }
        }
    }
    if status.percent.is_some() {
        if let Some(r) = ask(0x03) {
            status.charging = matches!(r.get(4), Some(0x01 | 0x02));
            status.full = r.get(4) == Some(&0x02);
        }
    }
    Some(status)
}

// At most one Stinger 2 query round per minute. A receiver first seen after
// the app starts settles for 15 seconds; failed rounds back off for 2, 4, 8,
// 16, then 30 minutes.
#[derive(Default)]
struct Stinger2Gate {
    seen: bool,
    queried: bool,
    not_before: u64,
    last_query: u64,
    retry_at: u64,
    failures: u32,
}

impl Stinger2Gate {
    fn seen(&mut self, now: u64, app_running: bool) {
        if !self.seen {
            self.seen = true;
            self.not_before = if app_running {
                now.saturating_add(15_000)
            } else {
                now
            };
        }
    }

    fn may_query(&self, now: u64) -> bool {
        self.seen
            && now >= self.not_before
            && now >= self.retry_at
            && (!self.queried || now.saturating_sub(self.last_query) >= 60_000)
    }

    fn backing_off(&self, now: u64) -> bool {
        self.failures > 0 && now < self.retry_at
    }

    fn begin(&mut self, now: u64) {
        self.queried = true;
        self.last_query = now;
    }

    fn succeeded(&mut self) {
        self.failures = 0;
        self.retry_at = 0;
    }

    fn failed(&mut self, now: u64) {
        let shift = self.failures.min(4);
        self.failures = self.failures.saturating_add(1);
        self.retry_at = now.saturating_add((120_000_u64 << shift).min(1_800_000));
    }
}

#[derive(Default)]
struct Stinger2Receiver {
    gate: Stinger2Gate,
    last: Option<DeviceStatus>,
}

#[derive(Default)]
struct Stinger2State {
    receivers: BTreeMap<Vec<u16>, Stinger2Receiver>,
    polled: bool,
}

static STINGER2_STATE: OnceLock<Mutex<Stinger2State>> = OnceLock::new();

fn poll_stinger2(ctx: &mut PollContext) {
    const VID: u16 = 0x03F0;
    const PID: u16 = 0x0D93;
    let state = STINGER2_STATE.get_or_init(|| Mutex::new(Stinger2State::default()));
    let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
    let app_running = state.polled;
    state.polled = true;

    if ctx.is_claimed(VID, PID) {
        return;
    }
    let present = ctx.colls.iter().any(|c| c.vid == VID && c.pid == PID);
    let colls: Vec<HidColl> = ctx
        .find(VID, PID, |c| c.page == 0xFF90 && c.usage == 0x0303)
        .into_iter()
        .cloned()
        .collect();
    state
        .receivers
        .retain(|path, _| colls.iter().any(|c| &c.path == path));
    if !present {
        return;
    }
    ctx.claim(VID, PID);
    let Some(coll) = colls.first() else {
        return;
    };

    let receiver = state.receivers.entry(coll.path.clone()).or_default();
    let now = tick_ms();
    receiver.gate.seen(now, app_running);
    if !receiver.gate.may_query(now) {
        if let Some(mut last) = receiver.last.clone() {
            if receiver.gate.backing_off(now) && last.connected {
                last.asleep = true;
                last.percent = None;
            }
            ctx.add(last, VID, PID);
        }
        return;
    }

    receiver.gate.begin(now);
    let answer = query_stinger2(coll);
    if let Some(ref status) = answer {
        if !status.connected || status.percent.is_some() {
            receiver.gate.succeeded();
            receiver.last = Some(status.clone());
            ctx.add(status.clone(), VID, PID);
            return;
        }
    }
    receiver.gate.failed(now);
    if let Some(status) = answer {
        // Linked, but the level was missing.
        ctx.add(status, VID, PID);
    } else if let Some(mut last) = receiver.last.clone() {
        if last.connected {
            last.asleep = true;
            last.percent = None;
        }
        ctx.add(last, VID, PID);
    }
}

struct Model {
    vid: u16,
    pids: &'static [u16],
    accept: fn(&HidColl) -> bool,
    poll: fn(&HidColl) -> Option<DeviceStatus>,
}

const MODELS: &[Model] = &[
    Model {
        vid: 0x03F0,
        pids: &[0x0FCC, 0x05B7, 0x0C9D, 0x0AC1],
        accept: |c| c.out_len == 62 && c.in_len == 62,
        poll: cloud3,
    },
    // Cloud II Core Wireless uses the Cloud III exchange with 64-byte reports.
    Model {
        vid: 0x03F0,
        pids: &[0x069F, 0x0995, 0x0795],
        accept: |c| c.page >= 0xFF00 && c.out_len >= 62 && c.in_len >= 62,
        poll: cloud3,
    },
    // Cloud III S and Stinger 3 use the 64/64-byte collection, including
    // the non-vendor usage page 01C0.
    Model {
        vid: 0x03F0,
        pids: &[0x06BE, 0x02CC, 0x03C6],
        accept: |c| c.out_len == 64 && c.in_len == 64,
        poll: cloud3s,
    },
    Model {
        vid: 0x03F0,
        pids: &[0x0696, 0x018B, 0x0C8C, 0x1718],
        accept: |c| c.page == 0xFF90 && c.usage == 0x0303,
        poll: cloud2,
    },
    Model {
        vid: 0x0951,
        pids: &[0x1718, 0x0B92],
        accept: |c| c.out_len == 62,
        poll: cloud2_kingston,
    },
    Model {
        vid: 0x0951,
        pids: &[0x16EA, 0x16EB],
        accept: |c| {
            c.page == 0xFF13
                && c.usage == 0x0001
                && c.in_len == 62
                && c.out_len == 62
        },
        poll: cloud2_kingston,
    },
    Model {
        vid: 0x03F0,
        pids: &[0x098D, 0x1743, 0x1765],
        accept: |c| c.page >= 0xFF00 && c.out_len >= 3,
        poll: cloud_alpha,
    },
    Model {
        vid: 0x03F0,
        pids: &[0x08BE],
        accept: |c| c.page == 0xFF13 && c.usage == 0xFF00,
        poll: cloud_alpha2,
    },
    Model {
        vid: 0x03F0,
        pids: &[0x028E, 0x048E],
        accept: |c| {
            c.page == 0xFF00
                && c.usage == 0x0001
                && c.in_len >= 65
                && c.out_len >= 65
        },
        poll: haste_original,
    },
    // The cable precedes the Haste 2 dongle so it wins when both are present.
    Model {
        vid: 0x03F0,
        pids: &[0x0AB5, HASTE2_CABLE, HASTE2_DONGLE, 0x0DA0, 0x06BF],
        accept: |c| c.page >= 0xFF00 && c.out_len >= 2 && c.in_len >= 8,
        poll: haste_wireless,
    },
    Model {
        vid: 0x03F0,
        pids: &[0x0CBD],
        accept: |c| {
            c.page == 0xFF00
                && c.usage == 0x0001
                && c.in_len == 64
                && c.out_len == 64
        },
        poll: haste_wireless,
    },
    Model {
        vid: 0x0951,
        pids: &[0x16E1],
        accept: |c| c.page == 0xFF00 && c.out_len >= 2 && c.in_len >= 6,
        poll: pulsefire_dart,
    },
    Model {
        vid: 0x0951,
        pids: &[0x16C4, 0x1723, 0x1749],
        accept: |c| c.page >= 0xFF00 && c.out_len >= 3,
        poll: cloud_flight,
    },
    Model {
        vid: 0x03F0,
        pids: &[0x0E90],
        accept: |c| c.page >= 0xFF00 && c.out_len >= 3,
        poll: cloud_flight,
    },
    Model {
        vid: 0x03F0,
        pids: &[0x0A93, 0x0A8E, 0x0B93],
        accept: |c| {
            c.page == 0xFF00 && c.usage == 0x0001 && c.feat_len >= 32
        },
        poll: stinger_core,
    },
    Model {
        vid: 0x0951,
        pids: &[0x170B, 0x1713, 0x173F],
        accept: |c| {
            c.page == 0xFF00 && c.usage == 0x0001 && c.feat_len >= 32
        },
        poll: stinger_core,
    },
];

/// For the log: a receiver we know, without the collection its queries go to.
fn unexpected_layout(ctx: &PollContext, vid: u16, pid: u16) {
    let found: Vec<String> = ctx
        .colls
        .iter()
        .filter(|c| c.vid == vid && c.pid == pid)
        .map(|c| format!("{:04X}/{:04X} {}/{}/{}", c.page, c.usage, c.in_len, c.out_len, c.feat_len))
        .collect();
    if !found.is_empty() {
        crate::reader::info(
            &format!("hyperx {vid:04X}:{pid:04X}"),
            &format!("other collections than expected: {}", found.join(", ")),
        );
    }
}

pub fn poll_hyperx(ctx: &mut PollContext) {
    poll_stinger2(ctx);
    for model in MODELS {
        for &pid in model.pids {
            if ctx.is_claimed(model.vid, pid) {
                continue;
            }
            let colls: Vec<HidColl> = ctx
                .find(model.vid, pid, model.accept)
                .into_iter()
                .cloned()
                .collect();
            if colls.is_empty() {
                unexpected_layout(ctx, model.vid, pid);
            }
            for coll in colls {
                if let Some(status) = (model.poll)(&coll) {
                    ctx.add(status, model.vid, pid);
                    // On its cable, the mouse would also appear as an off dongle
                    // under the same key.
                    if model.vid == 0x03F0 && pid == HASTE2_CABLE {
                        ctx.claim(0x03F0, HASTE2_DONGLE);
                    }
                    break;
                }
            }
        }
    }
}
