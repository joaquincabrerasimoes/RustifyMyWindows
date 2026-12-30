// 8BitDo wireless controllers and keyboards (VID 2DC8).
// D-input report layout: SDL, src/joystick/hidapi/SDL_hidapi_8bitdo.c
// (HandleStatePacket).
// Vendor protocol: MiguelSanzBr/8bitdo-ultimate2-linux,
// docs/PROTOCOL.md.
// Retro 87 keyboard requests were captured from 8BitDo Ultimate Software V2.
// Other 8BitDo keyboards are not probed: the Retro 18 Numpad has the same
// vendor collection but does not answer these requests.

use std::sync::Mutex;

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x2DC8;
const PID_DONGLE: u16 = 0x6013;
const PID_DONGLE_24G_IDLE: u16 = 0x3109;
const ULTIMATE_2_REPORT_LEN: usize = 34; // Firmware 1.02 sends 12-byte reports without battery.

static LAST_ULTIMATE_2_PCT: Mutex<Option<u8>> = Mutex::new(None);

struct Model {
    pid: u16,
    name: Option<&'static str>,
    needs_feature_06: bool,
}

const MODELS: &[Model] = &[
    Model { pid: 0x310B, name: Some("8BitDo Ultimate 2 Wireless"), needs_feature_06: false },
    Model { pid: 0x6012, name: Some("8BitDo Ultimate 2 Wireless"), needs_feature_06: false },
    Model { pid: 0x6013, name: Some("8BitDo Ultimate 2 Wireless"), needs_feature_06: false },
    Model { pid: 0x202F, name: Some("8BitDo Ultimate 3-mode"), needs_feature_06: false },
    Model { pid: 0x202E, name: Some("8BitDo Ultimate 3-mode"), needs_feature_06: false },
    Model { pid: 0x301B, name: Some("8BitDo Ultimate 2C Wireless"), needs_feature_06: false },
    Model { pid: 0x301A, name: Some("8BitDo Ultimate 2C Wireless"), needs_feature_06: false },
    Model { pid: 0x310A, name: Some("8BitDo Ultimate 2C Wireless"), needs_feature_06: false },
    Model { pid: 0x3012, name: Some("8BitDo Ultimate 2.4G"), needs_feature_06: false },
    Model { pid: 0x3013, name: Some("8BitDo Ultimate 2.4G"), needs_feature_06: false },
    Model { pid: 0x3109, name: Some("8BitDo Ultimate 2.4G"), needs_feature_06: false },
    Model { pid: 0x6007, name: Some("8BitDo Ultimate Bluetooth"), needs_feature_06: false },
    Model { pid: 0x6009, name: Some("8BitDo Pro 3"), needs_feature_06: true },
    Model { pid: 0x6003, name: Some("8BitDo Pro 2"), needs_feature_06: true },
    Model { pid: 0x6006, name: Some("8BitDo Pro 2"), needs_feature_06: true },
    Model { pid: 0x6001, name: Some("8BitDo SN30 Pro"), needs_feature_06: true },
    Model { pid: 0x6101, name: Some("8BitDo SN30 Pro"), needs_feature_06: true },
    Model { pid: 0x6000, name: Some("8BitDo SF30 Pro"), needs_feature_06: true },
    Model { pid: 0x6100, name: Some("8BitDo SF30 Pro"), needs_feature_06: true },
    Model { pid: 0x3106, name: None, needs_feature_06: false },
];

fn find_model(pid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.pid == pid)
}

fn is_ultimate_2(pid: u16) -> bool {
    matches!(pid, 0x310B | 0x6012 | 0x6013)
}

fn model_name(coll: &HidColl) -> String {
    if let Some(name) = find_model(coll.pid).and_then(|model| model.name) {
        return name.to_owned();
    }
    let product = hid::hid_product(coll);
    if product.is_empty() {
        "8BitDo Wireless Controller".to_owned()
    } else if product.starts_with("8BitDo") || product.starts_with("8Bitdo") {
        product
    } else {
        format!("8BitDo {product}")
    }
}

fn last_ultimate_2_pct() -> Option<u8> {
    *LAST_ULTIMATE_2_PCT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn remember_ultimate_2_pct(percent: u8) {
    *LAST_ULTIMATE_2_PCT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(percent);
}

fn query_vendor(dev: &HidDev, request: &[u8], cmd_lo: u8, cmd_hi: u8) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(request, 500) {
        return None;
    }
    let end = tick_ms().saturating_add(300);
    while let Some(left) = end.checked_sub(tick_ms()).filter(|left| *left > 0) {
        let response = dev.read(left.min(u32::MAX as u64) as u32)?;
        if response.len() < 19 {
            break;
        }
        if response.get(0) == Some(&0x02)
            && response.get(1) == Some(&0x04)
            && response.get(4) == Some(&cmd_lo)
            && response.get(5) == Some(&cmd_hi)
        {
            return Some(response);
        }
    }
    None
}

fn poll_vendor_collection(coll: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(coll)?;
    let ult2 = is_ultimate_2(coll.pid);
    let key = if ult2 {
        "8bitdo:ultimate2".to_owned()
    } else {
        format!("8bitdo:{}", hex4(coll.pid))
    };
    let mut status = DeviceStatus::new(
        &key,
        &model_name(coll),
        "2.4 GHz dongle or USB",
        DeviceKind::Gamepad,
    );
    status.grace_sec = 1800;

    let mut wired = false;
    let mut is_dongle = false;
    if let Some(response) = query_vendor(&dev, &[0x81, 0x04, 0x00, 0x01], 0x00, 0x01) {
        if let (Some(&lo), Some(&hi)) = (response.get(22), response.get(23)) {
            let internal_pid = u16::from_le_bytes([lo, hi]);
            is_dongle = internal_pid == PID_DONGLE || internal_pid == PID_DONGLE_24G_IDLE;
            wired = !is_dongle;
        }
    }

    if wired {
        status.via = "USB cable".to_owned();
        status.connected = true;
        status.charging = true;
        if let Some(response) = query_vendor(
            &dev,
            &[0x81, 0x04, 0x21, 0x01, 0x00, 0x00, 0x06],
            0x21,
            0x01,
        ) {
            if let Some(&byte) = response.get(18) {
                let percent = byte & 0x7F;
                if (1..=100).contains(&percent) {
                    status.percent = Some(percent);
                    if ult2 {
                        remember_ultimate_2_pct(percent);
                    }
                    return Some(status);
                }
            }
        }
        if ult2 {
            status.percent = last_ultimate_2_pct();
        }
        return Some(status);
    }

    let mut linked_known = false;
    let mut linked = true;
    if let Some(response) = query_vendor(&dev, &[0x81, 0x04, 0x20, 0x01], 0x20, 0x01) {
        if let Some(&byte) = response.get(18) {
            linked_known = true;
            linked = byte != 0;
        }
    }

    if !linked_known || linked {
        if let Some(response) = query_vendor(
            &dev,
            &[0x81, 0x04, 0x21, 0x01, 0x00, 0x00, 0x06],
            0x21,
            0x01,
        ) {
            if let Some(&byte) = response.get(18) {
                let percent = byte & 0x7F;
                if (1..=100).contains(&percent) {
                    status.via = "2.4 GHz dongle".to_owned();
                    status.connected = true;
                    status.percent = Some(percent);
                    status.charging = byte & 0x80 != 0 && percent < 100;
                    if ult2 {
                        remember_ultimate_2_pct(percent);
                    }
                    return Some(status);
                }
            }
        }
    }

    if is_dongle || coll.pid == PID_DONGLE || coll.pid == PID_DONGLE_24G_IDLE {
        if ult2 && last_ultimate_2_pct().is_some() {
            status.connected = true;
            status.percent = None;
            status.asleep = true;
        } else {
            status.connected = false;
        }
        return Some(status);
    }
    None
}

fn poll_dinput_gamepad(coll: &HidColl) -> Option<DeviceStatus> {
    let model = find_model(coll.pid);
    let mut dev = None;
    if model.is_some_and(|model| model.needs_feature_06) && coll.feat_len > 0 {
        dev = HidDev::open(coll);
        if let Some(handle) = dev.as_ref() {
            let _ = handle.get_feature(0x06);
        }
    }
    let dev = match dev {
        Some(handle) => handle,
        None => HidDev::open_read_only(coll)?,
    };

    let min_len = if coll.pid == 0x6012 {
        ULTIMATE_2_REPORT_LEN
    } else {
        15
    };
    let end = tick_ms().saturating_add(600);
    let mut reading = None;
    while reading.is_none() && end > tick_ms() {
        if let Some(response) = dev.read(100) {
            if response.len() >= min_len
                && response
                    .first()
                    .is_some_and(|id| *id == 0x01 || *id == 0x04)
                && response.get(14).is_some_and(|byte| byte & 0x7F <= 100)
            {
                reading = response.get(14).copied();
            }
        }
    }
    let byte = reading?;
    let ult2 = is_ultimate_2(coll.pid);
    let key = if ult2 {
        "8bitdo:ultimate2".to_owned()
    } else {
        format!("8bitdo:{}", hex4(coll.pid))
    };
    let path = coll.path_string();
    let via = if path.contains("00001124") || path.contains("00001812") {
        "Bluetooth"
    } else {
        "2.4 GHz dongle or USB"
    };
    let mut status = DeviceStatus::new(&key, &model_name(coll), via, DeviceKind::Gamepad);
    let percent = byte & 0x7F;
    status.connected = true;
    status.percent = Some(percent);
    status.charging = byte & 0x80 != 0 && percent < 100;
    status.grace_sec = 180;
    if ult2 && percent > 0 {
        remember_ultimate_2_pct(percent);
    }
    Some(status)
}

struct KeyboardModel {
    pid: u16,
    name: &'static str,
    key: &'static str,
    cable: bool,
}

const KEYBOARDS: &[KeyboardModel] = &[
    KeyboardModel {
        pid: 0x202E,
        name: "8BitDo Retro 87 Keyboard",
        key: "8bitdo:retro87",
        cable: false,
    },
    KeyboardModel {
        pid: 0x2028,
        name: "8BitDo Retro 87 Keyboard",
        key: "8bitdo:retro87",
        cable: true,
    },
];

fn find_keyboard(pid: u16) -> Option<&'static KeyboardModel> {
    KEYBOARDS.iter().find(|model| model.pid == pid)
}

fn has_keyboard_collection(ctx: &PollContext, pid: u16) -> bool {
    ctx.colls.iter().any(|coll| {
        coll.vid == VID && coll.pid == pid && coll.page == 0x0001 && coll.usage == 0x0006
    })
}

fn is_gamepad(ctx: &PollContext, pid: u16) -> bool {
    ctx.colls.iter().any(|coll| {
        coll.vid == VID
            && coll.pid == pid
            && coll.page == 0x0001
            && (coll.usage == 0x0004 || coll.usage == 0x0005)
    })
}

enum KeyboardAnswer {
    Report(Vec<u8>),
    NotAvailable,
    Nothing,
}

// The receiver also streams 02 04 03 09 10; skip that report.
fn keyboard_query(dev: &HidDev, command: u8) -> KeyboardAnswer {
    dev.flush();
    if !dev.write(&[0x81, 0x04, command], 500) {
        return KeyboardAnswer::Nothing;
    }
    let end = tick_ms().saturating_add(300);
    while let Some(left) = end.checked_sub(tick_ms()).filter(|left| *left > 0) {
        let Some(response) = dev.read(left.min(u32::MAX as u64) as u32) else {
            break;
        };
        if response.len() < 3 {
            break;
        }
        if response.get(0) != Some(&0x02) || response.get(1) != Some(&0x04) {
            continue;
        }
        if response.get(2) == Some(&0xC0) {
            return KeyboardAnswer::NotAvailable;
        }
        if response.len() >= 11
            && response.get(2) == Some(&0x03)
            && response.get(3) == Some(&command)
        {
            return KeyboardAnswer::Report(response);
        }
    }
    KeyboardAnswer::Nothing
}

fn poll_keyboard(coll: &HidColl, status: &mut DeviceStatus, cable: bool) -> bool {
    let Some(dev) = HidDev::open(coll) else {
        return false;
    };
    if !cable {
        let disconnected = match keyboard_query(&dev, 0x0B) {
            KeyboardAnswer::NotAvailable => true,
            KeyboardAnswer::Report(response) => response.get(10) == Some(&0),
            KeyboardAnswer::Nothing => false,
        };
        if disconnected {
            // The cable entry carries the reading; the receiver only claims itself.
            status.connected = false;
            return true;
        }
    }
    let KeyboardAnswer::Report(response) = keyboard_query(&dev, 0x0A) else {
        return false;
    };
    let Some(&percent) = response.get(10) else {
        return false;
    };
    if percent > 100 {
        return false;
    }
    status.connected = true;
    status.percent = Some(percent);
    if cable {
        status.charging = percent < 100;
        status.full = percent == 100;
    }
    true
}

fn poll_keyboards(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(VID) {
        let Some(model) = find_keyboard(pid) else {
            continue;
        };
        if ctx.is_claimed(vid, pid)
            || !has_keyboard_collection(ctx, pid)
            || is_gamepad(ctx, pid)
        {
            continue;
        }
        let collections = ctx
            .find(vid, pid, |coll| {
                coll.page == 0xFFA0
                    && coll.usage == 0x0001
                    && coll.in_len >= 64
                    && coll.out_len >= 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in collections {
            let via = if model.cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(model.key, model.name, via, DeviceKind::Keyboard);
            status.connected = true;
            status.grace_sec = 1800;
            if !poll_keyboard(&coll, &mut status, model.cable) {
                continue;
            }
            if status.connected {
                ctx.add(status, vid, pid);
            } else {
                ctx.claim(vid, pid);
            }
            break;
        }
    }
}

pub fn poll_8bitdo(ctx: &mut PollContext) {
    // Retro 87's receiver shares the Ultimate 3-mode controller's PID.
    poll_keyboards(ctx);

    let mut live_ultimate_2 = false;
    let products = ctx.products(VID);

    // Poll active devices first so an idle dongle does not overwrite their reading.
    for pass in 0..2 {
        for &(vid, pid) in &products {
            let idle_dongle = pid == PID_DONGLE || pid == PID_DONGLE_24G_IDLE;
            if (pass == 0) == idle_dongle || ctx.is_claimed(vid, pid) {
                continue;
            }

            let vendor_collections = ctx
                .find(vid, pid, |coll| {
                    (coll.page == 0xFF7A || coll.page == 0xFFA0)
                        && coll.usage == 0x0001
                        && coll.in_len >= 64
                        && coll.out_len >= 64
                })
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();
            for coll in vendor_collections {
                if let Some(status) = poll_vendor_collection(&coll) {
                    if is_ultimate_2(pid) && status.connected && status.percent.is_some() {
                        live_ultimate_2 = true;
                    }
                    if is_ultimate_2(pid)
                        && idle_dongle
                        && (!status.connected || status.percent.is_none())
                        && live_ultimate_2
                    {
                        ctx.claim(vid, pid);
                    } else {
                        ctx.add(status, vid, pid);
                    }
                    break;
                }
            }

            if !ctx.is_claimed(vid, pid) && find_model(pid).is_some() {
                let gamepad_collections = ctx
                    .find(vid, pid, |coll| {
                        coll.page == 0x0001
                            && (coll.usage == 0x0005 || coll.usage == 0x0004)
                            && coll.in_len >= 15
                    })
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>();
                for coll in gamepad_collections {
                    if let Some(status) = poll_dinput_gamepad(&coll) {
                        if is_ultimate_2(pid) && status.connected && status.percent.is_some() {
                            live_ultimate_2 = true;
                        }
                        ctx.add(status, vid, pid);
                        break;
                    }
                }
            }
        }
    }
}
