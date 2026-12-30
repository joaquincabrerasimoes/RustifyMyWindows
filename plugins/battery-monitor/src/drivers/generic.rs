// Fallback battery readings for standard HID battery usages and Windows Bluetooth device properties.
// Generic HID polling excludes digitizers: reading an XP-Pen Deco Fun S battery report flipped its Y axis.

use crate::devices::PollContext;
use crate::devprops::{
    all_present_devices, interface_container_id, DevPropKey, Guid, DEVPKEY_BLUETOOTH_BATTERY,
    DEVPKEY_BLUETOOTH_CLASS_OF_DEVICE, DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::drivers::ble_adverts::ensure_ble_watcher;
use crate::drivers::fastpair::{fast_pair_lookup, FastPairBattery};
use crate::drivers::huawei_freebuds::{
    huawei_free_buds_name, keep_huawei_free_buds, read_huawei_free_buds,
};
use crate::hid::{self, HidColl};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::util::{generic_level, guess_kind, hex4, scale_hid_battery, sleep_ms};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::iter;

const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;
const HIDP_STATUS_BUFFER_TOO_SMALL: i32 = 0xC011_0003_u32 as i32;
const HIDP_INPUT: i32 = 0;
const HIDP_FEATURE: i32 = 2;
const INVALID_HANDLE_VALUE: isize = -1;

// DEVPKEY_DeviceContainer_Category is a string or string-list property.
const DEVPKEY_DEVICE_CONTAINER_CATEGORY: DevPropKey = DevPropKey {
    fmtid: Guid {
        data1: 0x78C34FC8,
        data2: 0x104A,
        data3: 0x4ACA,
        data4: [0x9E, 0xA4, 0x52, 0x4D, 0x52, 0x99, 0x6E, 0x57],
    },
    pid: 94,
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HidpValueCaps {
    usage_page: u16,
    report_id: u8,
    is_alias: u8,
    bit_field: u16,
    link_collection: u16,
    link_usage: u16,
    link_usage_page: u16,
    is_range: u8,
    is_string_range: u8,
    is_designator_range: u8,
    is_absolute: u8,
    has_null: u8,
    reserved: u8,
    bit_size: u16,
    report_count: u16,
    reserved2: [u16; 5],
    units_exp: u32,
    units: u32,
    logical_min: i32,
    logical_max: i32,
    physical_min: i32,
    physical_max: i32,
    usages: [u16; 8],
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn CloseHandle(handle: isize) -> i32;
}

#[link(name = "hid", kind = "raw-dylib")]
unsafe extern "system" {
    fn HidD_GetPreparsedData(handle: isize, data: *mut *mut c_void) -> u8;
    fn HidD_FreePreparsedData(data: *mut c_void) -> u8;
    fn HidD_GetFeature(handle: isize, data: *mut c_void, length: u32) -> u8;
    fn HidD_GetInputReport(handle: isize, data: *mut c_void, length: u32) -> u8;
    fn HidP_GetValueCaps(
        report_type: i32,
        caps: *mut HidpValueCaps,
        count: *mut u16,
        preparsed: *const c_void,
    ) -> i32;
    fn HidP_GetUsageValue(
        report_type: i32,
        page: u16,
        link_collection: u16,
        usage: u16,
        value: *mut u32,
        preparsed: *const c_void,
        report: *const u8,
        length: u32,
    ) -> i32;
    fn HidP_MaxUsageListLength(
        report_type: i32,
        page: u16,
        preparsed: *const c_void,
    ) -> u32;
    fn HidP_GetUsages(
        report_type: i32,
        page: u16,
        link_collection: u16,
        usages: *mut u16,
        count: *mut u32,
        preparsed: *const c_void,
        report: *const u8,
        length: u32,
    ) -> i32;
}

fn value_caps(report_type: i32, preparsed: *const c_void) -> Vec<HidpValueCaps> {
    let mut count = 0_u16;
    if unsafe {
        HidP_GetValueCaps(
            report_type,
            std::ptr::null_mut(),
            &mut count,
            preparsed,
        )
    } != HIDP_STATUS_BUFFER_TOO_SMALL
        || count == 0
    {
        return Vec::new();
    }

    let mut caps = vec![HidpValueCaps::default(); usize::from(count)];
    if unsafe {
        HidP_GetValueCaps(report_type, caps.as_mut_ptr(), &mut count, preparsed)
    } != HIDP_STATUS_SUCCESS
    {
        return Vec::new();
    }
    caps.truncate(usize::from(count));
    caps
}

fn read_hid_charge(
    report_type: i32,
    preparsed: *const c_void,
    report: &[u8],
    status: &mut DeviceStatus,
) {
    let mut charging = false;
    let mut discharging = false;
    let mut full = false;
    let mut ac = false;
    let length = report.len() as u32;

    let max = unsafe { HidP_MaxUsageListLength(report_type, 0x85, preparsed) };
    if max != 0 {
        let mut usages = vec![0_u16; max as usize];
        let mut count = max;
        if unsafe {
            HidP_GetUsages(
                report_type,
                0x85,
                0,
                usages.as_mut_ptr(),
                &mut count,
                preparsed,
                report.as_ptr(),
                length,
            )
        } == HIDP_STATUS_SUCCESS
        {
            for usage in usages.into_iter().take(count as usize) {
                charging |= usage == 0x44;
                discharging |= usage == 0x45;
                full |= usage == 0x46;
                ac |= usage == 0xD0;
            }
        }
    }

    for cap in value_caps(report_type, preparsed) {
        let usage = cap.usages[0];
        if cap.usage_page != 0x85 || !matches!(usage, 0x44 | 0x45 | 0x46 | 0xD0) {
            continue;
        }
        let mut value = 0_u32;
        if unsafe {
            HidP_GetUsageValue(
                report_type,
                0x85,
                cap.link_collection,
                usage,
                &mut value,
                preparsed,
                report.as_ptr(),
                length,
            )
        } != HIDP_STATUS_SUCCESS
            || value == 0
        {
            continue;
        }
        charging |= usage == 0x44;
        discharging |= usage == 0x45;
        full |= usage == 0x46;
        ac |= usage == 0xD0;
    }

    status.full = full;
    status.charging = charging || full || (ac && !discharging);
}

fn is_battery_usage(page: u16, usage: u16) -> bool {
    (page == 0x06 && usage == 0x20) || (page == 0x85 && usage == 0x65)
}

fn is_bluetooth_hid(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.contains("{00001124-0000-1000-8000-00805f9b34fb}")
        || lower.contains("{00001812-0000-1000-8000-00805f9b34fb}")
}

pub fn hid_container(path: &[u16]) -> String {
    let end = path.iter().position(|&unit| unit == 0).unwrap_or(path.len());
    let text = String::from_utf16_lossy(&path[..end]);
    interface_container_id(&text).unwrap_or_default()
}

pub fn poll_generic_hid(ctx: &mut PollContext) {
    let digitizers: BTreeSet<(u16, u16)> = ctx
        .colls
        .iter()
        .filter(|coll| coll.page == 0x0D)
        .map(|coll| (coll.vid, coll.pid))
        .collect();
    let colls = ctx.colls.clone();

    for coll in &colls {
        if ctx.is_claimed(coll.vid, coll.pid)
            || coll.page == 0x84
            || coll.page == 0x85
            || digitizers.contains(&(coll.vid, coll.pid))
            || (coll.feat_len == 0 && coll.in_len == 0)
        {
            continue;
        }
        let container = hid_container(&coll.path);
        if !ctx.bt_containers.is_empty() && ctx.bt_containers.contains(&container) {
            continue;
        }

        let path: Vec<u16> = coll
            .path
            .iter()
            .copied()
            .take_while(|&unit| unit != 0)
            .chain(iter::once(0))
            .collect();
        let handle = unsafe {
            CreateFileW(path.as_ptr(), 0, 0x0000_0003, std::ptr::null(), 3, 0, 0)
        };
        if handle == INVALID_HANDLE_VALUE {
            continue;
        }

        let mut preparsed: *mut c_void = std::ptr::null_mut();
        if unsafe { HidD_GetPreparsedData(handle, &mut preparsed) } == 0 {
            unsafe {
                CloseHandle(handle);
            }
            continue;
        }

        let mut found = None;
        let mut status = DeviceStatus::new("", "", "", DeviceKind::Other);
        for (report_type, length) in [(HIDP_FEATURE, coll.feat_len), (HIDP_INPUT, coll.in_len)] {
            if length == 0 {
                continue;
            }
            for cap in value_caps(report_type, preparsed) {
                let usage = cap.usages[0];
                if !is_battery_usage(cap.usage_page, usage) {
                    continue;
                }
                crate::trace::note(coll.vid, coll.pid, "it says that it has a standard battery");

                let mut report = vec![0_u8; usize::from(length)];
                report[0] = cap.report_id;
                let got = unsafe {
                    if report_type == HIDP_FEATURE {
                        HidD_GetFeature(handle, report.as_mut_ptr().cast(), u32::from(length))
                    } else {
                        HidD_GetInputReport(handle, report.as_mut_ptr().cast(), u32::from(length))
                    }
                };
                if got == 0 {
                    continue;
                }

                let mut value = 0_u32;
                if unsafe {
                    HidP_GetUsageValue(
                        report_type,
                        cap.usage_page,
                        cap.link_collection,
                        usage,
                        &mut value,
                        preparsed,
                        report.as_ptr(),
                        u32::from(length),
                    )
                } != HIDP_STATUS_SUCCESS
                {
                    continue;
                }

                found = scale_hid_battery(
                    coll.vid,
                    value,
                    cap.logical_min,
                    cap.logical_max,
                );
                // Apple report 0x90 asserts Fully Charged while unplugged and discharging.
                if found.is_some() && coll.vid != 0x004C {
                    read_hid_charge(report_type, preparsed, &report, &mut status);
                }
                if found.is_some() {
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }

        unsafe {
            HidD_FreePreparsedData(preparsed);
            CloseHandle(handle);
        }
        let Some(percent) = found else {
            continue;
        };

        status.name = hid::hid_product(coll);
        if status.name.is_empty() {
            status.name = tr!("Wireless device").into();
        }
        status.key = format!("hid:{}:{}", hex4(coll.vid), hex4(coll.pid));
        status.via = if is_bluetooth_hid(&coll.path_string()) {
            "Bluetooth"
        } else {
            "HID"
        }
        .into();
        status.kind = hid::kind_from_collections(&ctx.colls, coll.vid, coll.pid);
        let guessed = guess_kind(&status.name);
        if status.kind == DeviceKind::Other {
            status.kind = guessed;
        } else if status.kind == DeviceKind::Mouse && guessed == DeviceKind::Touchpad {
            status.kind = DeviceKind::Touchpad;
        }
        status.percent = generic_level(i32::from(percent), status.charging);
        ctx.add(status, coll.vid, coll.pid);
    }
}

fn bt_address(instance: &str) -> Option<u64> {
    let start = instance.find("\\DEV_")? + 5;
    let digits = instance.get(start..start + 12)?;
    u64::from_str_radix(digits, 16).ok()
}

fn kind_from_class_of_device(cod: u32) -> DeviceKind {
    let major = (cod >> 8) & 0x1F;
    let minor = (cod >> 2) & 0x3F;
    match major {
        0x02 => DeviceKind::Phone,
        0x04 => DeviceKind::Headset,
        0x05 if matches!(minor & 0x0F, 1 | 2) => DeviceKind::Gamepad,
        0x05 if minor >> 4 == 1 => DeviceKind::Keyboard,
        0x05 if minor >> 4 == 2 => DeviceKind::Mouse,
        _ => DeviceKind::Other,
    }
}

fn kind_from_category(category: &str) -> DeviceKind {
    if category == "Communication.Phone" || category.starts_with("Communication.Phone.") {
        DeviceKind::Phone
    } else if category == "Input.Keyboard" {
        DeviceKind::Keyboard
    } else if category == "Input.Touchpad"
        || category.starts_with("Input.Digitizer.Touchpad")
    {
        DeviceKind::Touchpad
    } else if category == "Input.Mouse" {
        DeviceKind::Mouse
    } else if category == "Input.Gaming" {
        DeviceKind::Gamepad
    } else if category.starts_with("Communication.Headset") || category == "Audio.Headphones" {
        DeviceKind::Headset
    } else {
        DeviceKind::Other
    }
}

fn kind_from_ble_ids(vid: u16, pid: u16) -> DeviceKind {
    if (vid == 0x3151 && pid == 0x4013)
        || (vid == 0x19F5 && pid == 0x324A)
        || (vid == 0x0C45 && pid == 0xFEFE)
    {
        DeviceKind::Keyboard
    } else {
        DeviceKind::Other
    }
}

fn kind_from_duplicate_keyboard_collections(all: &[HidColl], vid: u16, pid: u16) -> DeviceKind {
    if all
        .iter()
        .filter(|coll| {
            coll.vid == vid && coll.pid == pid && coll.page == 0x01 && coll.usage == 0x06
        })
        .take(2)
        .count()
        == 2
    {
        DeviceKind::Keyboard
    } else {
        DeviceKind::Other
    }
}

fn strip_service_suffix(name: &str) -> String {
    for suffix in [
        " Hands-Free AG",
        " Hands-Free",
        " Avrcp Transport",
        " Stereo",
        " Audio Gateway",
    ] {
        if let Some(base) = name.strip_suffix(suffix) {
            if !base.is_empty() {
                return base.into();
            }
        }
    }
    name.into()
}

fn same_device_name(vendor_name: &str, bt_name: &str) -> bool {
    if vendor_name.is_empty() {
        return false;
    }
    let prefix: String = bt_name.chars().take(vendor_name.chars().count()).collect();
    if prefix.chars().count() != vendor_name.chars().count()
        || prefix.to_lowercase() != vendor_name.to_lowercase()
    {
        return false;
    }
    let suffix: String = bt_name.chars().skip(vendor_name.chars().count()).collect();
    suffix.is_empty() || suffix.starts_with(" - ")
}

fn duplicate_bluetooth_device(candidate: &DeviceStatus, existing: &[DeviceStatus]) -> bool {
    existing.iter().any(|other| {
        other.key == candidate.key
            || (!other.bt_container.is_empty() && other.bt_container == candidate.bt_container)
            || (!other.key.starts_with("bt:")
                && same_device_name(&other.name, &candidate.name))
    })
}

fn apply_fast_pair(status: &mut DeviceStatus, battery: FastPairBattery) {
    let discharging = [
        (battery.left, battery.left_charging),
        (battery.right, battery.right_charging),
    ]
    .into_iter()
    .filter_map(|(percent, charging)| if charging { None } else { percent })
    .min();
    let charging = [
        (battery.left, battery.left_charging),
        (battery.right, battery.right_charging),
    ]
    .into_iter()
    .filter_map(|(percent, is_charging)| if is_charging { percent } else { None })
    .min();

    if let Some(percent) = discharging.or(charging) {
        status.percent = Some(percent);
        status.charging = discharging.is_none();
    }

    for (label, percent, is_charging) in [
        ("L ", battery.left, battery.left_charging),
        ("R ", battery.right, battery.right_charging),
        ("case ", battery.case, battery.case_charging),
    ] {
        let Some(percent) = percent else {
            continue;
        };
        if !status.detail.is_empty() {
            status.detail.push_str(", ");
        }
        status.detail.push_str(&tf!(
            "{0}{1}%{2}",
            label,
            percent,
            if is_charging { " ⚡" } else { "" }
        ));
        let name = match label {
            "L " => tr!("Left"),
            "R " => tr!("Right"),
            _ => tr!("Case"),
        };
        status.batteries.push(BatteryComponent {
            name: name.into(),
            percent: Some(percent),
            charging: is_charging,
            full: percent >= 100 && is_charging,
        });
    }
}

#[derive(Clone)]
struct FoundBattery {
    percent: u8,
    name: String,
    connected: bool,
}

pub fn poll_bluetooth(ctx: &mut PollContext) {
    let mut container_name = BTreeMap::<String, String>::new();
    let mut container_cod = BTreeMap::<String, u32>::new();
    let mut container_category = BTreeMap::<String, String>::new();
    let mut container_connected = BTreeMap::<String, bool>::new();
    let mut container_address = BTreeMap::<String, u64>::new();
    let mut connected_classic_address = BTreeMap::<String, u64>::new();
    let mut battery = BTreeMap::<String, FoundBattery>::new();

    for device in all_present_devices() {
        let instance = &device.instance_id;
        if !instance.starts_with("BTHENUM\\")
            && !instance.starts_with("BTHLE\\")
            && !instance.starts_with("BTHLEDEVICE\\")
        {
            continue;
        }

        let cid = device
            .container_id
            .clone()
            .unwrap_or_else(|| instance.clone());
        let name = device.name.clone();
        let main_classic = instance.starts_with("BTHENUM\\DEV_");
        let main_le = instance.starts_with("BTHLE\\DEV_");

        if main_classic || main_le {
            container_name.insert(cid.clone(), name.clone());
            if let Some(address) = bt_address(instance) {
                container_address.insert(cid.clone(), address);
            }
            if let Some(cod) = device.u32_property(&DEVPKEY_BLUETOOTH_CLASS_OF_DEVICE) {
                container_cod.insert(cid.clone(), cod);
            }
            if let Some(category) = device.string_property(&DEVPKEY_DEVICE_CONTAINER_CATEGORY) {
                if !category.is_empty() {
                    container_category.insert(cid.clone(), category);
                }
            }
            if let Some(connected) = device
                .byte_property(&DEVPKEY_DEVICE_IS_CONNECTED)
                .map(|value| value != 0)
            {
                let entry = container_connected.entry(cid.clone()).or_default();
                *entry |= connected;
                if connected && main_classic {
                    if let Some(address) = bt_address(instance) {
                        connected_classic_address.insert(cid.clone(), address);
                    }
                }
            }
        }

        let Some(percent) = device.byte_property(&DEVPKEY_BLUETOOTH_BATTERY) else {
            continue;
        };
        if percent > 100
            || device
                .node_status()
                .is_some_and(|(status, _)| status & 0x0000_0400 != 0)
        {
            continue;
        }
        let connected = device
            .byte_property(&DEVPKEY_DEVICE_IS_CONNECTED)
            .map_or(true, |value| value != 0);
        if battery
            .get(&cid)
            .is_some_and(|previous| previous.connected && !connected)
        {
            continue;
        }
        battery.insert(
            cid,
            FoundBattery {
                percent,
                name: strip_service_suffix(&name),
                connected,
            },
        );
    }

    crate::reader::info("bluetooth", &format!("{} devices, {} of them connected, {} with a level from Windows", container_name.len(), container_connected.values().filter(|c| **c).count(), battery.len()));

    let mut reported = BTreeSet::<String>::new();
    let mut hid_ids = BTreeMap::<String, (u16, u16)>::new();
    for coll in &ctx.colls {
        let container = hid_container(&coll.path);
        hid_ids.insert(container.clone(), (coll.vid, coll.pid));
        if ctx.is_claimed(coll.vid, coll.pid) {
            reported.insert(container);
        }
    }

    let connected_huawei: Vec<u64> = connected_classic_address
        .iter()
        .filter_map(|(cid, address)| {
            container_name
                .get(cid)
                .filter(|name| huawei_free_buds_name(name))
                .map(|_| *address)
        })
        .collect();
    keep_huawei_free_buds(&connected_huawei);

    let levels: BTreeMap<String, u8> = battery.iter().map(|(cid, b)| (cid.clone(), b.percent)).collect();
    let mut watching = false;
    let mut waited = false;
    for (cid, found) in battery {
        if reported.contains(&cid) {
            continue;
        }
        let online = container_connected
            .get(&cid)
            .copied()
            .unwrap_or(found.connected);
        let mut status = DeviceStatus::new(
            &format!("bt:{cid}"),
            container_name
                .get(&cid)
                .filter(|name| !name.is_empty())
                .unwrap_or(&found.name),
            "Bluetooth",
            DeviceKind::Other,
        );
        if status.name.is_empty() {
            status.name = tr!("Bluetooth device").into();
        }
        if duplicate_bluetooth_device(&status, &ctx.out) {
            continue;
        }

        status.connected = online;
        status.percent = generic_level(i32::from(found.percent), false);
        status.kind = container_cod
            .get(&cid)
            .map_or(DeviceKind::Other, |cod| kind_from_class_of_device(*cod));
        if status.kind == DeviceKind::Other {
            if let Some(category) = container_category.get(&cid) {
                status.kind = kind_from_category(category);
            }
        }
        if let Some(&(vid, pid)) = hid_ids.get(&cid) {
            status.vid = vid;
            if status.kind == DeviceKind::Other {
                status.kind = kind_from_ble_ids(vid, pid);
            }
            if status.kind == DeviceKind::Other {
                status.kind = hid::kind_from_collections(&ctx.colls, vid, pid);
            }
            if status.kind == DeviceKind::Mouse {
                let strong = kind_from_duplicate_keyboard_collections(&ctx.colls, vid, pid);
                if strong != DeviceKind::Other {
                    status.kind = strong;
                }
            }
        }
        let guessed = guess_kind(&status.name);
        if status.kind == DeviceKind::Other {
            status.kind = guessed;
        } else if status.kind == DeviceKind::Mouse && guessed == DeviceKind::Touchpad {
            status.kind = DeviceKind::Touchpad;
        }

        let huawei = online
            && connected_classic_address
                .get(&cid)
                .is_some_and(|address| read_huawei_free_buds(*address, &mut status));
        if !huawei && status.kind == DeviceKind::Headset {
            if let Some(&address) = container_address.get(&cid) {
                // Wait once, up to three seconds, for the first headset broadcasts.
                let mut just_started = false;
                if !watching {
                    watching = true;
                    just_started = ensure_ble_watcher();
                }
                let mut reading = fast_pair_lookup(address);
                for _ in 0..15 {
                    if reading.is_some() || !just_started || waited {
                        break;
                    }
                    sleep_ms(200);
                    reading = fast_pair_lookup(address);
                }
                waited |= just_started;
                if let Some(reading) = reading {
                    apply_fast_pair(&mut status, reading);
                }
            }
        }
        if matches!(
            status.name.to_lowercase().as_str(),
            "major iv" | "marshall major iv" | "major 4" | "marshall major 4"
        ) {
            status.name = "Marshall Major IV".into();
            status.kind = DeviceKind::Headset;
        }

        status.bt_container = cid.clone();
        ctx.out.push(status);
        ctx.bt_containers.insert(cid);
    }

    // For the detailed log: numbers, never the names or addresses.
    for (n, (cid, name)) in container_name.iter().enumerate() {
        let level = levels.get(cid);
        let read = ctx.bt_containers.contains(cid);
        crate::trace::other(&format!("Bluetooth device {}", n + 1), || {
            let verdict = match level {
                Some(level) if read => format!("ACCEPTED: Windows says {level}%"),
                _ if reported.contains(cid) || ctx.out.iter().any(|s| s.bt_container == *cid || same_device_name(&s.name, name)) => "ACCEPTED: another driver reads it".into(),
                Some(_) => "REJECTED: it counts as one that is there already".into(),
                None => "REJECTED: Windows has no level for it, and no driver of ours read it".to_string(),
            };
            let connected = match container_connected.get(cid) {
                Some(true) => "connected",
                Some(false) => "not connected",
                None => "Windows doesn't say if it is connected",
            };
            let class = container_cod.get(cid).map_or(String::new(), |c| format!(", class {c:06X}"));
            let ids = hid_ids.get(cid).map_or(String::new(), |(vid, pid)| format!(", {}:{}", hex4(*vid), hex4(*pid)));
            format!("{verdict}. It is {connected}{class}{ids}")
        });
    }
}
