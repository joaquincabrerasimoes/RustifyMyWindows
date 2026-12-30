// Xbox controllers.
//  1. Windows.Gaming.Input (WinRT): every Xbox controller Windows knows (Xbox Wireless adapter, USB, Bluetooth)
//     with a real battery report (remaining / full mWh -> %).
//  2. XInput fallback: coarse levels (empty / low / medium / full) shown as text, also covering headsets plugged
//     into a controller. They fill the bar, but aren't measured percentages.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::Duration;

use crate::devices::PollContext;
use crate::model::{DeviceKind, DeviceStatus};
use crate::reader;
use crate::util::{clamp100, hex4};
use crate::winrt::{get_activation_factory, Com, Guid, HString, RoThread};

const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
const ERROR_SUCCESS: u32 = 0;
const BATTERY_DEVTYPE_GAMEPAD: u8 = 0;
const BATTERY_DEVTYPE_HEADSET: u8 = 1;
const BATTERY_TYPE_DISCONNECTED: u8 = 0;
const BATTERY_TYPE_WIRED: u8 = 1;
const BATTERY_TYPE_UNKNOWN: u8 = 0xFF;

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}

#[repr(C)]
#[derive(Default)]
struct XInputState {
    packet_number: u32,
    gamepad: [u8; 12],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct XInputBatteryInformation {
    battery_type: u8,
    battery_level: u8,
}

#[repr(C)]
#[derive(Default)]
struct XInputCapsEx {
    capabilities: [u8; 20],
    vid: u16,
    pid: u16,
    version: u16,
    unk1: u16,
    unk2: u32,
}

type GetBatteryFn =
    unsafe extern "system" fn(u32, u8, *mut XInputBatteryInformation) -> u32;
type GetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
type GetCapsExFn = unsafe extern "system" fn(u32, u32, u32, *mut XInputCapsEx) -> u32;

#[derive(Default)]
struct XInputApi {
    battery: Option<GetBatteryFn>,
    state: Option<GetStateFn>,
    caps_ex: Option<GetCapsExFn>,
}

fn load_xinput() -> &'static XInputApi {
    static API: OnceLock<XInputApi> = OnceLock::new();
    API.get_or_init(|| {
        let mut api = XInputApi::default();

        for dll in ["xinput1_4.dll", "xinput9_1_0.dll"] {
            let name = dll.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
            // Keep the DLL loaded while API holds pointers to its exports.
            let module =
                unsafe { LoadLibraryExW(name.as_ptr(), 0, LOAD_LIBRARY_SEARCH_SYSTEM32) };
            if module == 0 {
                continue;
            }

            let battery =
                unsafe { GetProcAddress(module, c"XInputGetBatteryInformation".as_ptr().cast()) };
            let state = unsafe { GetProcAddress(module, c"XInputGetState".as_ptr().cast()) };
            let caps_ex = unsafe { GetProcAddress(module, 108usize as *const u8) };

            api.battery = if battery.is_null() {
                None
            } else {
                Some(unsafe { std::mem::transmute::<*const c_void, GetBatteryFn>(battery) })
            };
            api.state = if state.is_null() {
                None
            } else {
                Some(unsafe { std::mem::transmute::<*const c_void, GetStateFn>(state) })
            };
            api.caps_ex = if caps_ex.is_null() {
                None
            } else {
                Some(unsafe { std::mem::transmute::<*const c_void, GetCapsExFn>(caps_ex) })
            };

            if api.battery.is_some() && api.state.is_some() {
                break;
            }
        }

        api
    })
}

fn query_battery(
    get_battery: GetBatteryFn,
    user: u32,
    device_type: u8,
) -> Option<XInputBatteryInformation> {
    let mut battery = XInputBatteryInformation::default();
    if unsafe { get_battery(user, device_type, &mut battery) } != ERROR_SUCCESS
        || battery.battery_type == BATTERY_TYPE_DISCONNECTED
        || battery.battery_type == BATTERY_TYPE_WIRED
    {
        return None;
    }
    Some(battery)
}

/// XInput says that it is connected with a cable, and then never its level.
fn is_wired(get_battery: GetBatteryFn, user: u32) -> bool {
    let mut battery = XInputBatteryInformation::default();
    (unsafe { get_battery(user, BATTERY_DEVTYPE_GAMEPAD, &mut battery) } == ERROR_SUCCESS) && battery.battery_type == BATTERY_TYPE_WIRED
}

fn is_xusb_pad(vid: u16, pid: u16) -> bool {
    vid == 0x045E && matches!(pid, 0x028E | 0x0719 | 0x02A1)
}

fn wgi_has_real_battery(vid: u16, pid: u16) -> bool {
    if vid == 0x2DC8 {
        return pid == 0x2072;
    }
    (vid == 0x045E || vid == 0x3537) && !is_xusb_pad(vid, pid)
}

fn coarse_level(level: u8) -> (u8, String) {
    match level {
        0 => (5, tr!("Empty").to_string()),
        1 => (25, tr!("Low").to_string()),
        2 => (60, tr!("Medium").to_string()),
        _ => (100, tr!("Full").to_string()),
    }
}

const IID_STATICS: Guid = Guid { data1: 0xEB8D0792, data2: 0xE95A, data3: 0x4B19, data4: [0xAF, 0xC7, 0x0A, 0x59, 0xF8, 0xBF, 0x75, 0x9E] };
const IID_CONTROLLER2: Guid = Guid { data1: 0x43C0C035, data2: 0xBB73, data3: 0x4756, data4: [0xA7, 0x87, 0x3E, 0xD6, 0xBE, 0xA6, 0x17, 0xBD] };
const IID_BATTERY_INFO: Guid = Guid { data1: 0xDCECC681, data2: 0x3963, data3: 0x4DA6, data4: [0x95, 0x5D, 0x55, 0x3F, 0x3B, 0x6F, 0x61, 0x61] };
// Windows.System.Power.BatteryStatus
const NOT_PRESENT: i32 = 0;
const CHARGING: i32 = 3;

/// A property that is a number, by its place in the interface (the first 6 are IInspectable's).
fn number<T: Copy>(object: &Com, slot: usize, zero: T) -> Option<T> {
    let mut value = zero;
    let get: unsafe extern "system" fn(*mut c_void, *mut T) -> i32 = unsafe { object.slot(slot) };
    (unsafe { get(object.raw(), &mut value) } >= 0).then_some(value)
}
/// The same for one that is an object.
fn object(of: &Com, slot: usize) -> Option<Com> {
    let raw = number(of, slot, std::ptr::null_mut::<c_void>())?;
    unsafe { Com::from_raw(raw) }
}
/// An `IReference<Int32>`.
fn reference(of: &Com, slot: usize) -> i32 {
    object(of, slot).and_then(|r| number(&r, 6, 0i32)).unwrap_or(0)
}

/// Adds the controllers with a real percentage: how many, and how many of them aren't Microsoft's.
fn poll_wgi(ctx: &mut PollContext) -> (usize, usize) {
    thread_local! {
        static STATICS: Option<(RoThread, Com)> = {
            let thread = RoThread::new();
            let statics = get_activation_factory("Windows.Gaming.Input.RawGameController", IID_STATICS);
            if statics.is_some() {
                // the controller list fills in asynchronously after first use
                std::thread::sleep(Duration::from_millis(300));
            }
            thread.zip(statics)
        };
    }
    let Some(list) = STATICS.with(|s| s.as_ref().and_then(|s| object(&s.1, 10))) else { return (0, 0) };
    let (mut added, mut third_party) = (0, 0);
    for i in 0..number(&list, 7, 0u32).unwrap_or(0) {
        let get_at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 = unsafe { list.slot(6) };
        let mut raw = std::ptr::null_mut();
        if unsafe { get_at(list.raw(), i, &mut raw) } < 0 {
            continue;
        }
        let Some(pad) = (unsafe { Com::from_raw(raw) }) else { continue };
        let (vid, pid) = (number(&pad, 10, 0u16).unwrap_or(0), number(&pad, 9, 0u16).unwrap_or(0));
        // a vendor driver already reads this pad
        if ctx.is_claimed(vid, pid) || !wgi_has_real_battery(vid, pid) {
            continue;
        }
        let Some(report) = pad.query(IID_BATTERY_INFO).and_then(|info| object(&info, 6)) else { continue };
        let (remaining, full) = (reference(&report, 9), reference(&report, 8));
        let state = number(&report, 10, NOT_PRESENT).unwrap_or(NOT_PRESENT);
        if full <= 0 || state == NOT_PRESENT {
            continue;
        }
        // GIP reports a generic "Xbox One Game Controller" for third-party pads.
        let name = match (vid, pid) {
            (0x3537, _) => "GameSir controller".to_string(),
            (0x2DC8, 0x2072) => "8BitDo Ultimate 3 Controller for Xbox".to_string(),
            (0x2DC8, _) => "8BitDo controller".to_string(),
            _ => pad
                .query(IID_CONTROLLER2)
                .and_then(|p| number(&p, 8, std::ptr::null_mut()))
                .and_then(|h| unsafe { HString::from_raw(h) })
                .map(|h| h.to_string_lossy())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "Xbox controller".to_string()),
        };
        let mut status = DeviceStatus::new(&format!("xbox:{}:{i}", hex4(pid)), &name, "Xbox Wireless / Bluetooth", DeviceKind::Gamepad);
        status.percent = Some(clamp100((remaining as i64 * 100 / full as i64).clamp(0, 100) as i32));
        status.charging = state == CHARGING;
        status.has_capacity = true;
        status.full_charge_capacity_mwh = full as u32;
        status.design_capacity_mwh = reference(&report, 7).max(0) as u32;
        ctx.add(status, vid, pid);
        added += 1;
        if vid != 0x045E {
            third_party += 1;
        }
    }
    (added, third_party)
}

pub fn poll_xinput(ctx: &mut PollContext) {
    // (only one that is connected: Windows also lists those it remembers, and that one may be here with a cable now)
    let bt_xbox = ctx
        .out
        .iter()
        .any(|status| status.connected && status.via == "Bluetooth" && status.name.contains("Xbox"));

    // (a step of its own: without it, controllers still have the levels of XInput)
    let (precise, third_party) = if !bt_xbox && reader::step(reader::GAMING) { poll_wgi(ctx) } else { (0, 0) };
    reader::step("poll_xinput");
    crate::trace::other("controllers of Windows.Gaming.Input", || {
        if bt_xbox { "not asked: Windows' Bluetooth has the level already".into() } else if reader::skipped(reader::GAMING) { "left out: it ended the reading before".into() } else { format!("{precise} with a level") }
    });
    // GameSir pads answer XInput's headset query with their own battery ("Full") even with nothing plugged in,
    // so skip headsets when every precisely shown controller is third-party.
    let skip_headset = precise > 0 && third_party == precise;

    let api = load_xinput();
    let (Some(get_battery), Some(get_state)) = (api.battery, api.state) else {
        crate::trace::other("controllers of XInput", || "Windows has no XInput that says levels".into());
        return;
    };

    let mut seen_2c = false;

    for user in 0..4u32 {
        // The Xbox Wireless adapter answers battery queries for empty slots.
        let mut state = XInputState::default();
        let there = unsafe { get_state(user, &mut state) };
        if there != ERROR_SUCCESS {
            crate::trace::other(&format!("controller {} of XInput", user + 1), || format!("not there (error {there})"));
            continue;
        }

        let mut caps = XInputCapsEx::default();
        let known_pad = api.caps_ex.is_some_and(|get_caps_ex| {
            (unsafe { get_caps_ex(1, user, 0, &mut caps) }) == ERROR_SUCCESS && caps.vid != 0
        });
        if known_pad && ctx.is_claimed(caps.vid, caps.pid) {
            crate::trace::other(&format!("controller {} of XInput", user + 1), || format!("{}:{}, read by another driver", hex4(caps.vid), hex4(caps.pid)));
            continue;
        }

        let coarse_only = known_pad && !wgi_has_real_battery(caps.vid, caps.pid);
        let pad = query_battery(get_battery, user, BATTERY_DEVTYPE_GAMEPAD);
        crate::trace::other(&format!("controller {} of XInput", user + 1), || {
            let ids = if known_pad { format!("{}:{}", hex4(caps.vid), hex4(caps.pid)) } else { "unknown ids".into() };
            let level = pad.map_or("no battery (with a cable, or it doesn't say)".into(), |b| format!("battery type {}, level {} of 3", b.battery_type, b.battery_level));
            format!("{ids}, {level}")
        });

        // Microsoft's have a battery, also while a cable feeds them: without a level from Windows.Gaming.Input they are
        // shown without one, instead of disappearing.
        if known_pad && caps.vid == 0x045E && !coarse_only && !bt_xbox && precise == 0 && pad.is_none() && is_wired(get_battery, user) {
            let mut status = DeviceStatus::new(&format!("xinput:{user}:{BATTERY_DEVTYPE_GAMEPAD}"), &format!("Xbox controller {}", user + 1), "USB cable", DeviceKind::Gamepad);
            (status.vid, status.pid) = (caps.vid, caps.pid);
            status.level_text = tr!("Wired").to_string();
            status.raw_report_policy = true; // (not the level it had without the cable)
            ctx.out.push(status);
        }

        if known_pad
            && caps.vid == 0x2DC8
            && caps.pid == 0x310A
            && pad.is_none()
            && !seen_2c
        {
            let mut status = DeviceStatus::new(
                "unsupported:2DC8:310A",
                "8BitDo Ultimate 2C (battery info only via Bluetooth)",
                "2.4 GHz / USB",
                DeviceKind::Gamepad,
            );
            status.unsupported = true;
            ctx.out.push(status);
            seen_2c = true;
        }

        for device_type in [BATTERY_DEVTYPE_GAMEPAD, BATTERY_DEVTYPE_HEADSET] {
            if device_type == BATTERY_DEVTYPE_GAMEPAD && (bt_xbox || precise > 0) && !coarse_only {
                continue; // already shown precisely
            }
            if device_type == BATTERY_DEVTYPE_HEADSET && skip_headset {
                continue;
            }

            let battery = if device_type == BATTERY_DEVTYPE_GAMEPAD {
                let Some(battery) = pad else {
                    continue;
                };
                battery
            } else {
                let Some(battery) =
                    query_battery(get_battery, user, BATTERY_DEVTYPE_HEADSET)
                else {
                    continue;
                };

                if battery.battery_type == BATTERY_TYPE_UNKNOWN || pad == Some(battery) {
                    continue;
                }
                battery
            };

            let (kind, name) = if device_type == BATTERY_DEVTYPE_GAMEPAD {
                (DeviceKind::Gamepad, format!("Xbox controller {}", user + 1))
            } else {
                (DeviceKind::Headset, String::from("Xbox headset"))
            };
            let key = format!("xinput:{user}:{device_type}");
            let mut status = DeviceStatus::new(&key, &name, "Xbox Wireless", kind);
            let (percent, level_text) = coarse_level(battery.battery_level);
            status.percent = Some(percent);
            status.level_text = level_text;
            status.coarse = true;
            ctx.out.push(status);
        }
    }
}
