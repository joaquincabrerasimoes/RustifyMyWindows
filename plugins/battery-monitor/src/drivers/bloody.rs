// Bloody Wireless M-Esport mice (R72 / R73 / R76 / R77 series, VID 0x1956).
// Source: Bloody Wireless M-Esport Editor (2026.0908), ESAPI.dll and embedded
// VendorConfig.ini. Verified live on an R72 Ultra through receiver 1956:3031.
// Wired PIDs and charging flags come from the editor and simulated tests.
// Only the editor's firmware/link and status notification queries are sent.
// Older R36 Pro/Ultra devices use a different protocol and are not matched.

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x1956;
const RECEIVER_PIDS: [u16; 4] = [0x3031, 0x3064, 0x3088, 0x2088];

#[derive(Clone, Copy)]
struct Model {
    model_id: u8,
    wired_pid: u16,
    name: &'static str,
}

const MODELS: [Model; 28] = [
    Model { model_id: 0x01, wired_pid: 0x3065, name: "Bloody R72 Ultra" },
    Model { model_id: 0x02, wired_pid: 0x3066, name: "Bloody R72 Pro" },
    Model { model_id: 0x03, wired_pid: 0x3067, name: "Bloody R73 Ultra" },
    Model { model_id: 0x04, wired_pid: 0x3068, name: "Bloody R73 Pro" },
    Model { model_id: 0x0B, wired_pid: 0x3046, name: "Bloody R72 Ultra Duo" },
    Model { model_id: 0x0C, wired_pid: 0x3047, name: "Bloody R72 Pro Duo" },
    Model { model_id: 0x0F, wired_pid: 0x3050, name: "Bloody R73 Ultra Duo" },
    Model { model_id: 0x10, wired_pid: 0x3051, name: "Bloody R73 Pro Duo" },
    Model { model_id: 0x15, wired_pid: 0x3078, name: "Bloody R72 Ultra Duo3" },
    Model { model_id: 0x16, wired_pid: 0x3079, name: "Bloody R72 Pro Duo3" },
    Model { model_id: 0x17, wired_pid: 0x3080, name: "Bloody R73 Ultra Duo3" },
    Model { model_id: 0x18, wired_pid: 0x3081, name: "Bloody R73 Pro Duo3" },
    Model { model_id: 0x19, wired_pid: 0x3117, name: "Bloody R76 Ultra Duo3" },
    Model { model_id: 0x1A, wired_pid: 0x3118, name: "Bloody R76 Pro Duo3" },
    Model { model_id: 0x1C, wired_pid: 0x3154, name: "Bloody R72A2 Ultra" },
    Model { model_id: 0x32, wired_pid: 0x3082, name: "Bloody R72 Ultra3" },
    Model { model_id: 0x33, wired_pid: 0x3083, name: "Bloody R72 Pro3" },
    Model { model_id: 0x34, wired_pid: 0x3084, name: "Bloody R73 Ultra3" },
    Model { model_id: 0x35, wired_pid: 0x3085, name: "Bloody R73 Pro3" },
    Model { model_id: 0x36, wired_pid: 0x3115, name: "Bloody R76 Ultra3" },
    Model { model_id: 0x37, wired_pid: 0x3116, name: "Bloody R76 Pro3" },
    Model { model_id: 0x38, wired_pid: 0x3139, name: "Bloody R77 Ultra3" },
    Model { model_id: 0x40, wired_pid: 0x2149, name: "Bloody R73-61F Ultra" },
    Model { model_id: 0x41, wired_pid: 0x2150, name: "Bloody R73-61F Pro" },
    Model { model_id: 0x42, wired_pid: 0x1149, name: "Bloody R72 Ultra+60E" },
    Model { model_id: 0x43, wired_pid: 0x1150, name: "Bloody R72 Pro+60E" },
    Model { model_id: 0x44, wired_pid: 0x3165, name: "Bloody R72 Ultra3" },
    Model { model_id: 0x45, wired_pid: 0x3172, name: "Bloody R72 Ultra Duo" },
];

#[derive(Default)]
struct FirmwareInfo {
    model_id: u8,
    rf_connected: bool,
}

#[derive(Default)]
struct NotifyState {
    percent: Option<u8>,
    saw_battery: bool,
    charging: bool,
    dock_charging: bool,
    done: bool,
}

fn is_cmd_coll(coll: &HidColl) -> bool {
    // Windows HIDP_CAPS counts the leading zero report ID; Linux hidraw omits it.
    coll.page == 0xFF02
        && coll.usage == 0x0001
        && coll.feat_len == 9
        && (coll.in_len == 65 || coll.in_len == 64)
}

fn is_notify_coll(coll: &HidColl) -> bool {
    coll.page == 0xFF01 && coll.usage == 0x0001 && coll.in_len == 8
}

fn find_model_by_id(model_id: u8) -> Option<&'static Model> {
    if model_id == 0 {
        return None;
    }
    MODELS.iter().find(|model| model.model_id == model_id)
}

fn find_model_by_wired_pid(pid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.wired_pid == pid)
}

fn parse_firmware_reply(report: &[u8], out: &mut FirmwareInfo) -> bool {
    if report.len() < 6 || report.first() != Some(&0x80) {
        return false;
    }
    if let (Some(&model_id), Some(&rf_connected)) = (report.get(4), report.get(5)) {
        out.model_id = model_id;
        out.rf_connected = rf_connected != 0;
        true
    } else {
        false
    }
}

fn apply_notify_report(report: &[u8], state: &mut NotifyState) {
    if report.len() < 3 || report.first() != Some(&0x06) {
        return;
    }

    match report.get(1) {
        Some(&0x56) if report.len() >= 4 => {
            state.saw_battery = true;
            if let (Some(&percent), Some(&charging)) = (report.get(2), report.get(3)) {
                if percent <= 100 {
                    state.percent = Some(percent);
                    state.charging = charging != 0;
                }
            }
        }
        Some(&0x58) => {
            state.dock_charging = report.get(2).is_some_and(|&value| value != 0);
        }
        Some(&0x55) if report.get(2) == Some(&0xBB) && state.saw_battery => {
            state.done = true;
        }
        _ => {}
    }
}

fn query_firmware(cmd_dev: &HidDev, out: &mut FirmwareInfo, deadline: u64) -> bool {
    cmd_dev.flush();
    if !cmd_dev.set_feature(&[0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7F]) {
        return false;
    }

    let fw_end = tick_ms().saturating_add(250).min(deadline);
    loop {
        let left = fw_end.saturating_sub(tick_ms());
        if left == 0 {
            return false;
        }
        let Some(report) = cmd_dev.read(left.min(u32::MAX as u64) as u32) else {
            return false;
        };
        if parse_firmware_reply(&report, out) {
            return true;
        }
    }
}

fn read_notify_burst(
    cmd_dev: &HidDev,
    notify_dev: &HidDev,
    state: &mut NotifyState,
    deadline: u64,
) {
    notify_dev.flush();
    if !cmd_dev.set_feature(&[0x00, 0x80, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80]) {
        return;
    }

    while !state.done {
        let left = deadline.saturating_sub(tick_ms());
        if left == 0 {
            break;
        }
        let Some(report) = notify_dev.read(left.min(u32::MAX as u64) as u32) else {
            break;
        };
        apply_notify_report(&report, state);
    }
}

fn poll_product(ctx: &mut PollContext, pid: u16, receiver: bool) {
    let cmd_colls: Vec<HidColl> = ctx.find(VID, pid, is_cmd_coll).into_iter().cloned().collect();
    let notify_colls: Vec<HidColl> =
        ctx.find(VID, pid, is_notify_coll).into_iter().cloned().collect();
    let (Some(cmd_coll), Some(notify_coll)) = (cmd_colls.first(), notify_colls.first()) else {
        return;
    };

    let Some(cmd_dev) = HidDev::open(cmd_coll) else {
        return;
    };
    let Some(notify_dev) =
        HidDev::open_read_only(notify_coll).or_else(|| HidDev::open(notify_coll))
    else {
        return;
    };

    let deadline = tick_ms().saturating_add(600);
    let mut fw = FirmwareInfo::default();
    if receiver {
        if !query_firmware(&cmd_dev, &mut fw, deadline) {
            return;
        }
        if !fw.rf_connected {
            ctx.claim(VID, pid); // Receiver alive; mouse asleep or turned off.
            return;
        }
    }

    let model = if receiver {
        find_model_by_id(fw.model_id)
    } else {
        find_model_by_wired_pid(pid)
    };
    let key = format!("bloody:{}", hex4(model.map_or(pid, |model| model.wired_pid)));
    let name = model.map_or("Bloody Wireless Mouse", |model| model.name);
    let existing = ctx.out.iter().position(|status| status.key == key);

    if existing.is_some() && receiver {
        ctx.claim(VID, pid); // USB cable already reported this mouse.
        return;
    }

    let mut state = NotifyState::default();
    read_notify_burst(&cmd_dev, &notify_dev, &mut state, deadline);
    let Some(percent) = state.percent else {
        if receiver {
            ctx.claim(VID, pid);
        }
        return;
    };

    let mut status = DeviceStatus::new(
        &key,
        name,
        if receiver { "2.4 GHz receiver" } else { "USB cable" },
        DeviceKind::Mouse,
    );
    status.percent = Some(percent);
    status.charging = state.charging || state.dock_charging;
    status.grace_sec = 1800;

    if let Some(index) = existing {
        if !receiver {
            ctx.out[index] = status;
        }
        ctx.claim(VID, pid);
    } else {
        ctx.add(status, VID, pid);
    }
}

pub fn poll_bloody(ctx: &mut PollContext) {
    let mut wired_pids = Vec::new();
    let mut receiver_pids = Vec::new();

    for (_, pid) in ctx.products(VID) {
        if find_model_by_wired_pid(pid).is_some() {
            wired_pids.push(pid);
        } else if RECEIVER_PIDS.contains(&pid) {
            receiver_pids.push(pid);
        }
    }

    // Poll wired mice first so cable charging state wins over a connected dongle.
    for pid in wired_pids {
        poll_product(ctx, pid, false);
    }
    for pid in receiver_pids {
        poll_product(ctx, pid, true);
    }
}
