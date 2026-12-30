// Logitech HID++ (VID 046D): Unifying / Bolt / Lightspeed / Nano receivers, wired or Bluetooth
// devices, and G headsets. Features are discovered through the root feature.
//
// Message: [report][device index][feature index][function << 4 | software id][params...]
// 0x10 is a 7-byte report; 0x11 is a 20-byte report.
// HID++ 2.0 error: [.., 0xFF, feature, function|software id, code]
// HID++ 1.0 error: [.., 0x8F, sub id, address, code]
//
// References: Logitech HID++ 2.0 specification drafts, github.com/pwr-Solaar/Solaar,
// github.com/Sapd/HeadsetControl (headset voltage calibration); PRO X Wireless: G HUB's
// power model for 046D:0ABA (pro_headset/pro_x_wireless_headset_battery.xml). G903 on its C539 receiver: PeriControl,
// checked with a real one.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{BatteryOutcome, DeviceKind, DeviceStatus};
use crate::util::{
    apply_mx_master4_policy, guess_kind, hex4, interpolate, is_mx_master4_name,
    stamp_battery_report, tick_ms,
};

const SW_ID: u8 = 0x0D;
/// More than one Li-Ion cell can have.
const MAX_CELL_MV: u16 = 4500;
static HIDPP_SEEN: OnceLock<Mutex<BTreeSet<u16>>> = OnceLock::new();

fn seen_products() -> &'static Mutex<BTreeSet<u16>> {
    HIDPP_SEEN.get_or_init(|| Mutex::new(BTreeSet::new()))
}

fn is_passthrough_dongle(pid: u16) -> bool {
    // Solaar PR #3352, PASSTHROUGH_DONGLE_IDS.
    pid == 0xC54F
}

fn has_passthrough_collections(pid: u16) -> bool {
    matches!(pid, 0xC54F | 0xC0A9 | 0xC0A4 | 0xC36D)
}

struct Reply {
    result: i8, // 1: reply, 0: error reply, -1: no answer
    error: u8,
    timed_out: bool,
}

struct Hidpp {
    short: Option<HidDev>,
    long: Option<HidDev>,
    io_failure: bool,
    failure_count: u32,
    request_outcome: BatteryOutcome,
}

impl Hidpp {
    fn open(short: Option<&HidColl>, long: Option<&HidColl>) -> Option<Self> {
        let short = short.and_then(HidDev::open);
        let long = long.and_then(HidDev::open);
        if short.is_none() && long.is_none() {
            return None;
        }
        Some(Self {
            short,
            long,
            io_failure: false,
            failure_count: 0,
            request_outcome: BatteryOutcome::NoResponse,
        })
    }

    fn request(
        &mut self,
        idx: u8,
        b2: u8,
        b3: u8,
        params: &[u8],
        response: &mut Vec<u8>,
        force_short: bool,
        timeout_ms: u32,
    ) -> Reply {
        self.request_outcome = BatteryOutcome::NoResponse;
        let use_long = self.long.is_some() && !force_short;
        let Some(sender) = (if use_long {
            self.long.as_ref()
        } else {
            self.short.as_ref()
        }) else {
            return Reply {
                result: -1,
                error: 0,
                timed_out: false,
            };
        };

        let mut message = vec![0; if use_long { 20 } else { 7 }];
        message[0] = if use_long { 0x11 } else { 0x10 };
        message[1] = idx;
        message[2] = b2;
        message[3] = b3;
        for (slot, value) in message[4..].iter_mut().zip(params.iter().copied()) {
            *slot = value;
        }

        if let Some(dev) = &self.long {
            dev.flush();
        }
        if let Some(dev) = &self.short {
            dev.flush();
        }
        if !sender.write(&message, 500) {
            self.io_failure = true;
            self.failure_count += 1;
            self.request_outcome = BatteryOutcome::QueryFailed;
            return Reply {
                result: -1,
                error: 0,
                timed_out: false,
            };
        }

        let end = tick_ms().saturating_add(u64::from(timeout_ms));
        while tick_ms() < end {
            for dev in [self.long.as_ref(), self.short.as_ref()]
                .into_iter()
                .flatten()
            {
                while tick_ms() < end {
                    let Some(report) = dev.read(15) else {
                        break;
                    };
                    if report.len() < 7 {
                        break;
                    }
                    if !matches!(report.first().copied(), Some(0x10 | 0x11))
                        || report.get(1).copied() != Some(idx)
                    {
                        continue;
                    }
                    if report.get(2).copied() == Some(b2)
                        && report.get(3).copied() == Some(b3)
                    {
                        response.clear();
                        response.extend_from_slice(&report[4..]);
                        self.request_outcome = BatteryOutcome::Reported;
                        return Reply {
                            result: 1,
                            error: 0,
                            timed_out: false,
                        };
                    }
                    if matches!(report.get(2).copied(), Some(0xFF | 0x8F))
                        && report.get(3).copied() == Some(b2)
                        && report.get(4).copied() == Some(b3)
                    {
                        self.failure_count += 1;
                        self.request_outcome = BatteryOutcome::QueryFailed;
                        return Reply {
                            result: 0,
                            error: report.get(5).copied().unwrap_or(0),
                            timed_out: false,
                        };
                    }
                }
            }
        }
        Reply {
            result: -1,
            error: 0,
            timed_out: true,
        }
    }

    fn call(
        &mut self,
        idx: u8,
        feature: u8,
        function: u8,
        params: &[u8],
        response: &mut Vec<u8>,
    ) -> bool {
        self.request(
            idx,
            feature,
            (function << 4) | SW_ID,
            params,
            response,
            false,
            500,
        )
        .result
            == 1
    }

    fn feature_index(&mut self, idx: u8, feature_id: u16) -> u8 {
        let mut response = Vec::new();
        if self.call(
            idx,
            0,
            0,
            &[(feature_id >> 8) as u8, feature_id as u8],
            &mut response,
        ) {
            response.first().copied().unwrap_or(0)
        } else {
            0
        }
    }
}

fn li_ion_percent(mv: i32) -> u8 {
    const V: [i32; 13] = [
        4186, 4067, 3989, 3922, 3859, 3811, 3778, 3751, 3717, 3671, 3646, 3579, 3500,
    ];
    const P: [i32; 13] = [100, 90, 80, 70, 60, 50, 40, 30, 20, 10, 5, 2, 0];
    interpolate(mv, &V, &P)
}

fn headset_percent(pid: u16, mv: i32) -> u8 {
    const G533_V: [i32; 6] = [4200, 3850, 3790, 3750, 3680, 3330];
    const G533_P: [i32; 6] = [100, 50, 30, 20, 5, 0];
    const G535_V: [i32; 6] = [4175, 3817, 3766, 3730, 3664, 3310];
    const G535_P: [i32; 6] = [100, 50, 30, 20, 5, 0];
    const G633_V: [i32; 8] = [4100, 3950, 3850, 3750, 3650, 3500, 3300, 3150];
    const G633_P: [i32; 8] = [100, 80, 60, 40, 20, 10, 5, 0];
    // G733: G HUB's g733_0ab5/battery_0ab5.xml discharge curve at 5% intervals.
    const G733_V: [i32; 21] = [
        4175, 4127, 4086, 4054, 4001, 3968, 3944, 3914, 3875, 3840, 3818, 3800, 3783,
        3771, 3759, 3744, 3725, 3695, 3675, 3630, 3341,
    ];
    const G733_P: [i32; 21] = [
        100, 95, 90, 85, 80, 75, 70, 65, 60, 55, 50, 45, 40, 35, 30, 25, 20, 15, 10, 5, 0,
    ];
    const GPRO_V: [i32; 6] = [4150, 3830, 3780, 3740, 3670, 3320];
    const GPRO_P: [i32; 6] = [100, 50, 30, 20, 5, 0];
    const PROX_V: [i32; 21] = [
        4102, 4046, 3993, 3950, 3915, 3877, 3838, 3809, 3789, 3772, 3758, 3747, 3736,
        3722, 3707, 3687, 3661, 3644, 3548, 3426, 3293,
    ];
    const PROX_P: [i32; 21] = [
        100, 95, 90, 85, 80, 75, 70, 65, 60, 55, 50, 45, 40, 35, 30, 25, 20, 15, 10, 5, 0,
    ];
    const DEFAULT_V: [i32; 6] = [4100, 3850, 3780, 3730, 3650, 3300];
    const DEFAULT_P: [i32; 6] = [100, 50, 30, 20, 5, 0];

    let (v, p): (&[i32], &[i32]) = match pid {
        0x0A66 => (&G533_V, &G533_P),
        0x0AC4 => (&G535_V, &G535_P),
        0x0A5C | 0x0A89 | 0x0A5B | 0x0A87 | 0x0AFE => (&G633_V, &G633_P),
        0x0AB5 => (&G733_V, &G733_P),
        0x0AAA | 0x0ABA => (&PROX_V, &PROX_P),
        0x0AA7 | 0x0AFB => (&GPRO_V, &GPRO_P),
        _ => (&DEFAULT_V, &DEFAULT_P),
    };
    interpolate(mv, v, p)
}

fn kind_from_type(value: u8) -> DeviceKind {
    match value {
        0x00 | 0x02 => DeviceKind::Keyboard,
        0x03 | 0x04 | 0x05 => DeviceKind::Mouse,
        0x08 => DeviceKind::Headset,
        0x0B | 0x0C => DeviceKind::Gamepad,
        _ => DeviceKind::Other,
    }
}

fn read_battery_20(
    h: &mut Hidpp,
    idx: u8,
    pid: u16,
    status: &mut DeviceStatus,
    reported_name: bool,
) -> bool {
    let mut response = Vec::new();

    if reported_name && is_mx_master4_name(&status.name) {
        // Only protocol percentages may seed the MX Master 4 raw report.
        let mut feature = h.feature_index(idx, 0x1004);
        if feature == 0 && h.request_outcome != BatteryOutcome::Reported {
            status.outcome = h.request_outcome;
            return true;
        }
        let unified = feature != 0;
        if unified {
            if !h.call(idx, feature, 0, &[], &mut response) {
                status.outcome = h.request_outcome;
                return true;
            }
            if response.len() < 2 {
                status.outcome = BatteryOutcome::InvalidResponse;
                return true;
            }
            if response[1] & 2 == 0 {
                status.outcome = BatteryOutcome::Unavailable;
                return true;
            }
        } else {
            feature = h.feature_index(idx, 0x1000);
            if feature == 0 {
                status.outcome = if h.request_outcome == BatteryOutcome::Reported {
                    BatteryOutcome::Unavailable
                } else {
                    h.request_outcome
                };
                return true;
            }
        }
        if !h.call(
            idx,
            feature,
            if unified { 1 } else { 0 },
            &[],
            &mut response,
        ) {
            status.outcome = h.request_outcome;
            return true;
        }
        if response.len() < 3 || response[0] > 100 {
            status.outcome = BatteryOutcome::InvalidResponse;
            return true;
        }
        status.percent = Some(response[0]); // Preserve zero, including charging-complete replies.
        status.charging = if unified {
            (1..=3).contains(&response[2])
        } else {
            (1..=4).contains(&response[2])
        };
        status.full = response[2] == 3;
        status.outcome = BatteryOutcome::Reported;
        return true;
    }

    let feature = h.feature_index(idx, 0x1004);
    if feature != 0 && h.call(idx, feature, 1, &[], &mut response) && response.len() >= 3 {
        let (soc, level, state) = (response[0], response[1], response[2]);
        if (1..=100).contains(&soc) {
            status.percent = Some(soc);
        } else if level != 0 {
            status.percent = Some(if level & 8 != 0 {
                100
            } else if level & 4 != 0 {
                60
            } else if level & 2 != 0 {
                20
            } else {
                5
            });
            status.coarse = true;
            status.level_text = if level & 8 != 0 {
                tr!("Full")
            } else if level & 4 != 0 {
                tr!("Good")
            } else if level & 2 != 0 {
                tr!("Low")
            } else {
                tr!("Critical")
            }
            .to_string();
        }
        status.charging = (1..=3).contains(&state);
        status.full = state == 3;
        return true;
    }

    let feature = h.feature_index(idx, 0x1000);
    if feature != 0 && h.call(idx, feature, 0, &[], &mut response) && response.len() >= 3 {
        let state = response[2];
        status.charging = (1..=4).contains(&state);
        status.full = state == 3;
        status.percent = (response[0] <= 100).then_some(response[0]);
        if status.percent == Some(0) && state == 3 {
            status.percent = Some(100);
        }
        return true;
    }

    let feature = h.feature_index(idx, 0x1001);
    if feature != 0 && h.call(idx, feature, 0, &[], &mut response) && response.len() >= 3 {
        // A mouse that is waking up can answer 11520 mV, which would be 100%.
        let mut mv = (u16::from(response[0]) << 8) | u16::from(response[1]);
        for _ in 0..2 {
            if mv <= MAX_CELL_MV {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            if h.call(idx, feature, 0, &[], &mut response) && response.len() >= 3 {
                mv = (u16::from(response[0]) << 8) | u16::from(response[1]);
            }
        }
        if mv > MAX_CELL_MV {
            // (it is there; the last level is kept)
            status.outcome = BatteryOutcome::InvalidResponse;
            return true;
        }
        status.millivolts = mv;
        // Bit 7: on external power; then bits 0-1: 0 charging, 1 full, 2 it can't charge.
        let powered = response[2] & 0x80 != 0;
        status.full = powered && response[2] & 0x03 == 1;
        status.charging = powered && response[2] & 0x03 != 2;
        if status.millivolts != 0 {
            status.percent = Some(li_ion_percent(i32::from(status.millivolts)));
            status.percent_from_voltage = true;
        }
        return true;
    }

    let feature = h.feature_index(idx, 0x1F20);
    if feature != 0 && h.call(idx, feature, 0, &[], &mut response) && response.len() >= 3 {
        status.millivolts = (u16::from(response[0]) << 8) | u16::from(response[1]);
        status.charging = response[2] == 0x03;
        if status.millivolts != 0 {
            status.percent = Some(headset_percent(pid, i32::from(status.millivolts)));
            status.percent_from_voltage = true;
        }
        // G HUB's PRO X Wireless charging curve.
        if matches!(pid, 0x0AAA | 0x0ABA) {
            status.charge_curve = 1;
        }
        return true;
    }
    false
}

fn read_name_and_type_20(h: &mut Hidpp, idx: u8, status: &mut DeviceStatus) -> bool {
    let feature = h.feature_index(idx, 0x0005);
    if feature == 0 {
        return false;
    }
    let mut reported_name = false;
    let mut response = Vec::new();
    if h.call(idx, feature, 0, &[], &mut response) {
        if let Some(&length) = response.first() {
            let mut name = Vec::new();
            while name.len() < usize::from(length) {
                if !h.call(idx, feature, 1, &[name.len() as u8], &mut response)
                    || response.is_empty()
                {
                    break;
                }
                let before = name.len();
                for &byte in &response {
                    if name.len() >= usize::from(length) || byte == 0 {
                        break;
                    }
                    name.push(byte);
                }
                if name.len() == before {
                    break;
                }
            }
            if !name.is_empty() {
                reported_name = name.len() == usize::from(length);
                let name: String = name.into_iter().map(char::from).collect();
                status.name = if name.starts_with("Logitech")
                    || name.starts_with("G ")
                    || name.starts_with("MX")
                {
                    name
                } else {
                    format!("Logitech {name}")
                };
            }
        }
    }
    if h.call(idx, feature, 2, &[], &mut response) {
        if let Some(&device_type) = response.first() {
            status.kind = kind_from_type(device_type);
        }
    }
    reported_name
}

fn read_unit_id_20(h: &mut Hidpp, idx: u8) -> String {
    let feature = h.feature_index(idx, 0x0003);
    if feature == 0 {
        return String::new();
    }
    let mut response = Vec::new();
    if !h.call(idx, feature, 0, &[], &mut response) || response.len() < 5 {
        return String::new();
    }
    if response[1..5].iter().all(|&byte| byte == 0) {
        return String::new();
    }
    format!(
        "{}{}",
        hex4((u16::from(response[1]) << 8) | u16::from(response[2])),
        hex4((u16::from(response[3]) << 8) | u16::from(response[4]))
    )
}

fn read_battery_10(h: &mut Hidpp, idx: u8, status: &mut DeviceStatus) -> bool {
    let mut response = Vec::new();
    if h.request(idx, 0x81, 0x0D, &[], &mut response, true, 500)
        .result
        == 1
        && response.len() >= 3
        && (1..=100).contains(&response[0])
    {
        status.percent = Some(response[0]);
        status.charging = (0x21..=0x26).contains(&response[2]);
        return true;
    }
    if h.request(idx, 0x81, 0x07, &[], &mut response, true, 500)
        .result
        == 1
        && response.len() >= 2
        && response[0] != 0
    {
        const PERCENT: [u8; 8] = [0, 5, 10, 20, 35, 50, 75, 100];
        status.percent = Some(PERCENT[usize::from(response[0].min(7))]);
        status.coarse = true;
        status.level_text = if response[0] >= 7 {
            tr!("Full")
        } else if response[0] >= 5 {
            tr!("Good")
        } else if response[0] >= 3 {
            tr!("Low")
        } else {
            tr!("Critical")
        }
        .to_string();
        status.charging = (0x21..=0x26).contains(&response[1]);
        return true;
    }
    false
}

// Collections of one interface differ in "&colNN" and the final instance "&NNNN".
fn normalized_physical_path(coll: &HidColl) -> String {
    let path = coll.path_string().to_lowercase();
    let mut parts = path.split('#');
    let _prefix = parts.next();
    let (Some(hardware), Some(instance), Some(_guid)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return String::new();
    };
    let mut hardware = hardware.to_string();
    if let Some(position) = hardware.find("&col") {
        let end = (position + 6).min(hardware.len());
        hardware.replace_range(position..end, "");
    }
    let instance = instance.rsplit_once('&').map_or(instance, |(head, _)| head);
    format!("{hardware}#{instance}")
}

// A path fallback identifies presence. A sibling supplies a container only when
// its normalized path matches and all matching container evidence agrees.
fn physical_key(coll: &HidColl, collections: &[HidColl]) -> String {
    if !coll.transport_id.is_empty() && !coll.transport_id.starts_with("path:") {
        return coll.transport_id.clone();
    }
    let path = normalized_physical_path(coll);
    if path.is_empty() {
        return coll.transport_id.clone();
    }
    let mut container = String::new();
    for sibling in collections {
        if sibling.vid != coll.vid
            || sibling.pid != coll.pid
            || !sibling.transport_id.starts_with("container:")
            || normalized_physical_path(sibling) != path
        {
            continue;
        }
        if !container.is_empty() && container != sibling.transport_id {
            return path;
        }
        container.clone_from(&sibling.transport_id);
    }
    if container.is_empty() {
        path
    } else {
        container
    }
}

fn poll_logitech_device(
    ctx: &mut PollContext,
    pid: u16,
    shorts: &[HidColl],
    longs: &[HidColl],
    suffix: &str,
    group: &str,
) -> bool {
    let Some(physical) = longs.first().or_else(|| shorts.first()) else {
        return false;
    };
    let transport = if group.starts_with("container:") {
        group.to_string()
    } else {
        physical.transport_id.clone()
    };
    let Some(mut hidpp) = Hidpp::open(shorts.first(), longs.first()) else {
        if !transport.is_empty() {
            ctx.transport_outcomes
                .insert(transport, BatteryOutcome::QueryFailed);
        }
        return false;
    };
    if !transport.is_empty() {
        ctx.transport_outcomes
            .insert(transport.clone(), BatteryOutcome::NoResponse);
    }

    let product = hid::hid_product(physical);
    let is_receiver = product.contains("Receiver") || product.contains("USB Receiver");
    let path = physical.path_string().to_lowercase();
    let bluetooth = path.contains("{00001812-") || path.contains("{00001124-");
    let passthrough = is_passthrough_dongle(pid);
    let mut response = Vec::new();

    // A successful HID++ 2.0 ping at index FF means a direct link.
    let indices: Vec<u8> = if passthrough {
        vec![1]
    } else if bluetooth
        || (!is_receiver
            && hidpp
                .request(
                    0xFF,
                    0,
                    0x10 | SW_ID,
                    &[0, 0, 0x5A],
                    &mut response,
                    false,
                    400,
                )
                .result
                == 1
            && response.len() >= 3
            && response[0] >= 2)
    {
        vec![0xFF]
    } else {
        vec![1, 2, 3, 4, 5, 6]
    };

    let mut any = false;
    // Extra wake pings per physical receiver, never per slot: C534 gets one, C539 (G903) two, with a pause.
    let mut wake_retries = match pid {
        0xC534 => 1,
        0xC539 => 2,
        _ => 0,
    };
    for idx in indices {
        let mut status = DeviceStatus::new(
            &format!("logi:{}{suffix}:{idx}", hex4(pid)),
            if idx == 0xFF && !product.is_empty() {
                &product
            } else {
                "Logitech wireless device"
            },
            if idx == 0xFF {
                "USB / Bluetooth"
            } else {
                "Logitech receiver"
            },
            if passthrough {
                DeviceKind::Mouse
            } else if idx == 0xFF && !product.is_empty() {
                guess_kind(&product)
            } else {
                guess_kind("Logitech wireless device")
            },
        );
        status.grace_sec = if idx == 0xFF { 0 } else { 1800 };
        status.vid = 0x046D;
        status.pid = pid;
        if bluetooth {
            status.bt_container = crate::drivers::generic::hid_container(&physical.path);
        }

        // Bolt peripherals can take 600–800 ms to wake; empty slots reply quickly.
        let ping_timeout = if idx == 0xFF { 400 } else { 1000 };
        let failures_before = hidpp.failure_count;
        let mut reply = hidpp.request(
            idx,
            0,
            0x10 | SW_ID,
            &[0, 0, 0x5A],
            &mut response,
            false,
            ping_timeout,
        );
        // (HID++ 1.0 error 09: the receiver knows the device but doesn't reach it)
        while idx != 0xFF
            && wake_retries > 0
            && ((reply.result == -1 && reply.timed_out)
                || (pid == 0xC539 && reply.result == 0 && reply.error == 0x09))
        {
            wake_retries -= 1;
            if pid == 0xC539 {
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            reply = hidpp.request(
                idx,
                0,
                0x10 | SW_ID,
                &[0, 0, 0x5A],
                &mut response,
                false,
                ping_timeout,
            );
        }
        if !transport.is_empty() {
            ctx.slot_outcomes.insert(
                (transport.clone(), i32::from(idx)),
                if reply.result == 1 {
                    if response.len() >= 3 && response[0] >= 2 {
                        BatteryOutcome::NoResponse
                    } else {
                        BatteryOutcome::InvalidResponse
                    }
                } else {
                    hidpp.request_outcome
                },
            );
        }

        let mut found = false;
        if reply.result == 1 && response.len() >= 3 && response[0] >= 2 {
            let reported_name = read_name_and_type_20(&mut hidpp, idx, &mut status);
            found = read_battery_20(&mut hidpp, idx, pid, &mut status, reported_name);
            if found
                && reported_name
                && is_mx_master4_name(&status.name)
                && status.percent.is_some()
            {
                stamp_battery_report(&mut status);
            }
            let unit = if found {
                read_unit_id_20(&mut hidpp, idx)
            } else {
                String::new()
            };
            if reported_name {
                apply_mx_master4_policy(&mut status, &transport, u32::from(idx), &unit);
            } else {
                status.transport_id = transport.clone();
                status.transport_slot = i32::from(idx);
                status.logical_identity = unit.clone();
            }
            if !unit.is_empty() {
                status.key = format!("logi:unit:{unit}");
                // Preserve the entry while a cable hands the device back to its receiver.
                status.grace_sec = if idx == 0xFF {
                    if bluetooth { 1800 } else { 60 }
                } else {
                    status.grace_sec
                };
            }
            if found
                && status.kind == DeviceKind::Other
                && longs.first().is_some_and(|coll| coll.page == 0xFF43)
            {
                status.kind = DeviceKind::Headset;
            }
        } else if reply.result == 0 && reply.error == 0x01 {
            // "Invalid sub id" identifies a HID++ 1.0 device.
            found = read_battery_10(&mut hidpp, idx, &mut status);
        }

        // For the log: why a device of a receiver isn't shown. (Empty slots answer with other errors.)
        let answer = match (reply.result, reply.error) {
            (1, _) if found => "answers",
            (1, _) => "answers, but not its battery",
            (0, 0x09) => "paired, but asleep or off",
            (0, 0x01) if found => "answers (HID++ 1.0)",
            (0, _) => "",
            _ if reply.timed_out => "no answer: asleep, off or empty",
            _ => "couldn't be asked",
        };
        if !answer.is_empty() {
            crate::reader::info(&format!("HID++ {}{suffix} slot {idx}", hex4(pid)), answer);
        }

        if found {
            if status.kind == DeviceKind::Other {
                status.kind = guess_kind(&status.name);
            }
            ctx.add(status, 0x046D, pid);
            any = true;
        } else if !transport.is_empty() && hidpp.failure_count != failures_before {
            ctx.slot_outcomes.insert(
                (transport.clone(), i32::from(idx)),
                BatteryOutcome::QueryFailed,
            );
        }
    }
    if !transport.is_empty() && hidpp.io_failure {
        ctx.transport_outcomes
            .insert(transport, BatteryOutcome::QueryFailed);
    }
    any
}

pub fn poll_logitech(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x046D) {
        let passthrough = has_passthrough_collections(pid);
        let all_shorts: Vec<HidColl> = ctx
            .find(vid, pid, |coll| {
                coll.out_len == 7
                    && ((coll.page == 0xFF00 && coll.usage == 0x0001)
                        || (passthrough && coll.page == 0xFF43 && coll.usage == 0x0301))
            })
            .into_iter()
            .cloned()
            .collect();
        let all_longs: Vec<HidColl> = ctx
            .find(vid, pid, |coll| {
                coll.out_len == 20
                    && ((coll.page == 0xFF00 && coll.usage == 0x0002)
                        || (coll.page == 0xFF43
                            && (coll.usage == 0x0202
                                || (passthrough && coll.usage == 0x0302))))
            })
            .into_iter()
            .cloned()
            .collect();

        let mut groups = Vec::<String>::new();
        for coll in all_shorts.iter().chain(&all_longs) {
            let key = physical_key(coll, &ctx.colls);
            if !groups.contains(&key) {
                groups.push(key);
            }
        }

        let mut any = false;
        for (group_index, group) in groups.iter().enumerate() {
            let shorts: Vec<HidColl> = all_shorts
                .iter()
                .filter(|coll| physical_key(coll, &ctx.colls) == *group)
                .cloned()
                .collect();
            let longs: Vec<HidColl> = all_longs
                .iter()
                .filter(|coll| physical_key(coll, &ctx.colls) == *group)
                .cloned()
                .collect();
            // The first receiver retains its original key; identical receivers get #2, etc.
            let suffix = if group_index == 0 {
                String::new()
            } else {
                format!("#{}", group_index + 1)
            };
            if poll_logitech_device(ctx, pid, &shorts, &longs, &suffix, group) {
                any = true;
            }
        }

        let mut seen = seen_products()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if any {
            seen.insert(pid);
        }
        if any || seen.contains(&pid) {
            ctx.claim(vid, pid);
        }
    }
}
