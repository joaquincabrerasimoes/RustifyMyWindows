// ASUS ROG wireless keyboards, mice, and headsets (VID 0B05).
// Protocol and model table: github.com/SteveWang92/peripheral-battery-tray
// (rog-battery, MIT; based on G-Helper) and github.com/1gcat/BatteryTool.
// TUF / TX mouse IDs: G-Helper app/Peripherals/Mouse/Models (GPL-3.0).
// Query commands only; offsets below include the report ID byte.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{BatteryComponent, DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const VID: u16 = 0x0B05;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Keyboard,
    Mouse,
}

#[derive(Clone, Copy)]
struct Model {
    pid: u16,
    name: &'static str,
    kind: Kind,
    report_id: u8,
    iface: i32,
    col: Option<&'static str>,
    offset: usize,
    scale: u16,
}

const KB: Kind = Kind::Keyboard;
const MS: Kind = Kind::Mouse;

const MODELS: &[Model] = &[
    // Keyboards: Omni uses col02/report 02; receiver or wired uses unnumbered interface 1.
    Model { pid: 0x1A85, name: "ROG Azoth", kind: KB, report_id: 2, iface: 2, col: Some("col02"), offset: 6, scale: 1 },
    Model { pid: 0x1A85, name: "ROG Azoth", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1A83, name: "ROG Azoth", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1C10, name: "ROG Azoth 96 HE", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1B42, name: "ROG Azoth Extreme", kind: KB, report_id: 2, iface: 2, col: Some("col02"), offset: 6, scale: 1 },
    Model { pid: 0x1B3F, name: "ROG Azoth Extreme", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1CF1, name: "ROG Azoth Extreme SE", kind: KB, report_id: 2, iface: 2, col: Some("col02"), offset: 6, scale: 1 },
    Model { pid: 0x1CEF, name: "ROG Azoth Extreme SE", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1C25, name: "ROG Azoth X", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1C24, name: "ROG Azoth X", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x193E, name: "ROG Falchion", kind: KB, report_id: 0, iface: 1, col: None, offset: 11, scale: 1 },
    Model { pid: 0x193C, name: "ROG Falchion", kind: KB, report_id: 0, iface: 1, col: None, offset: 11, scale: 1 },
    Model { pid: 0x1B04, name: "ROG Falchion RX", kind: KB, report_id: 0, iface: -1, col: None, offset: 11, scale: 1 },
    Model { pid: 0x1B06, name: "ROG Falchion RX Low Profile", kind: KB, report_id: 2, iface: 2, col: Some("col02"), offset: 11, scale: 1 },
    Model { pid: 0x1AB0, name: "ROG Strix Scope II 96", kind: KB, report_id: 2, iface: 2, col: Some("col02"), offset: 6, scale: 1 },
    Model { pid: 0x1AAE, name: "ROG Strix Scope II 96", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1B7A, name: "ROG Strix Scope II 96 RX", kind: KB, report_id: 2, iface: 2, col: Some("col02"), offset: 6, scale: 1 },
    Model { pid: 0x1B78, name: "ROG Strix Scope II 96 RX", kind: KB, report_id: 0, iface: 1, col: None, offset: 6, scale: 1 },
    Model { pid: 0x1A07, name: "ROG Strix Scope RX TKL", kind: KB, report_id: 0, iface: -1, col: None, offset: 6, scale: 1 },
    // Mice: Omni uses col03/report 03; receiver or wired uses unnumbered interface 0.
    Model { pid: 0x18E5, name: "ROG Chakram", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x18E3, name: "ROG Chakram", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1A1A, name: "ROG Chakram X", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1A18, name: "ROG Chakram X", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x18A0, name: "ROG Gladius II Wireless", kind: MS, report_id: 0, iface: 2, col: None, offset: 5, scale: 25 },
    Model { pid: 0x197F, name: "ROG Gladius III Wireless", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x197D, name: "ROG Gladius III Wireless", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1A72, name: "ROG Gladius III Aimpoint", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1A72, name: "ROG Gladius III Aimpoint", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1A70, name: "ROG Gladius III Aimpoint", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1B0C, name: "ROG Gladius III Aimpoint EVA-02", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1B0A, name: "ROG Gladius III Aimpoint EVA-02", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1A94, name: "ROG Harpe Ace Aim Lab Edition", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1A94, name: "ROG Harpe Ace Aim Lab Edition", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1A92, name: "ROG Harpe Ace Aim Lab Edition", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1B68, name: "ROG Harpe Ace Extreme", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1B69, name: "ROG Harpe Ace Extreme", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1B67, name: "ROG Harpe Ace Extreme", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1B65, name: "ROG Harpe Ace Mini", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1B63, name: "ROG Harpe Ace Mini", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1AD0, name: "ROG Harpe II Ace", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1C69, name: "ROG Harpe II Ace", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1960, name: "ROG Keris Wireless", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x195E, name: "ROG Keris Wireless", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1A59, name: "ROG Keris Wireless EVA Edition", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1A57, name: "ROG Keris Wireless EVA Edition", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1A68, name: "ROG Keris Wireless Aimpoint", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1A6A, name: "ROG Keris Wireless Aimpoint", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1A68, name: "ROG Keris Wireless Aimpoint", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1A66, name: "ROG Keris Wireless Aimpoint", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1B1A, name: "ROG Keris II Ace", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1B18, name: "ROG Keris II Ace", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1B16, name: "ROG Keris II Ace", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1C0E, name: "ROG Keris II Origin", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1C0C, name: "ROG Keris II Origin", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1D4E, name: "ROG Keris II Origin KJP", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    Model { pid: 0x1D4C, name: "ROG Keris II Origin KJP", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1908, name: "ROG Pugio II", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1906, name: "ROG Pugio II", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1979, name: "ROG Spatha X", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1977, name: "ROG Spatha X", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x18B4, name: "ROG Strix Carry", kind: MS, report_id: 0, iface: 1, col: None, offset: 7, scale: 25 },
    Model { pid: 0x1949, name: "ROG Strix Impact II Wireless", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1947, name: "ROG Strix Impact II Wireless", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 25 },
    Model { pid: 0x1AD7, name: "ROG Strix Impact III Wireless", kind: MS, report_id: 3, iface: 2, col: Some("col03"), offset: 5, scale: 1 },
    // TUF / TX IDs from G-Helper model files; these interface 0 reads are untested here.
    Model { pid: 0x19F4, name: "TUF Gaming M4 Wireless", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1A8D, name: "TX Gaming Mouse", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1AF5, name: "TX Gaming Mouse Mini", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1AF3, name: "TX Gaming Mouse Mini", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1C57, name: "TUF Gaming Mini Miku Edition", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
    Model { pid: 0x1C56, name: "TUF Gaming Mini Miku Edition", kind: MS, report_id: 0, iface: 0, col: None, offset: 5, scale: 1 },
];

fn path_has(coll: &HidColl, tag: &str) -> bool {
    coll.path_string().to_lowercase().contains(tag)
}

enum Reply {
    Ok(Vec<u8>),
    Asleep,
    None,
}

fn remaining(end: u64) -> Option<u32> {
    let left = end.saturating_sub(tick_ms());
    if left == 0 {
        None
    } else {
        Some(left.min(u32::MAX as u64) as u32)
    }
}

fn query(dev: &HidDev, rid: u8, cmd: u8, sub: u8) -> Reply {
    dev.flush();
    if !dev.write(&[rid, cmd, sub], 500) {
        return Reply::None;
    }
    let end = tick_ms().saturating_add(500);
    while let Some(left) = remaining(end) {
        let Some(mut report) = dev.read(left) else {
            return Reply::None;
        };
        if report.len() < 11 {
            return Reply::None;
        }
        if rid == 0 {
            report.insert(0, 0);
        }
        if report.len() < 12 {
            continue;
        }
        if report.get(1..3) == Some(&[0xFF, 0xAA][..]) {
            return Reply::Asleep;
        }
        if report.get(1..3) == Some(&[cmd, sub][..]) {
            return Reply::Ok(report);
        }
    }
    Reply::None
}

fn read_model(dev: &HidDev, model: &Model) -> Option<DeviceStatus> {
    let sub = if model.kind == KB { 0x01 } else { 0x07 };
    let reply = query(dev, model.report_id, 0x12, sub);
    if matches!(reply, Reply::None) {
        return None;
    }
    let suffix = if model.kind == KB { "kb" } else { "ms" };
    let kind = if model.kind == KB {
        DeviceKind::Keyboard
    } else {
        DeviceKind::Mouse
    };
    let via = if model.report_id == 0 {
        "2.4 GHz receiver / USB"
    } else {
        "ROG Omni Receiver"
    };
    let mut status = DeviceStatus::new(
        &format!("rog:{}:{suffix}", hex4(model.pid)),
        model.name,
        via,
        kind,
    );
    match reply {
        Reply::Asleep => status.asleep = true,
        Reply::Ok(report) if model.kind == KB => {
            status.percent = report.get(model.offset).copied().filter(|v| *v <= 100);
            status.charging = report.get(9) == Some(&1);
        }
        Reply::Ok(report) => {
            let level = report
                .get(model.offset)
                .map(|v| u16::from(*v) * model.scale);
            if let Some(level @ 1..=100) = level {
                status.percent = Some(level as u8);
            } else {
                // Zero means unavailable, not empty.
                status.asleep = true;
            }
            status.charging = report.get(10).is_some_and(|v| *v != 0);
        }
        Reply::None => return None,
    }
    Some(status)
}

fn add_once(ctx: &mut PollContext, first_rog: usize, status: DeviceStatus) {
    for existing in ctx.out.iter_mut().skip(first_rog) {
        if existing.name != status.name || existing.kind != status.kind {
            continue;
        }
        // Prefer a live cable reading while keeping the existing history key.
        if (existing.asleep || existing.percent.is_none())
            && !status.asleep
            && status.percent.is_some()
        {
            existing.connected = true;
            existing.percent = status.percent;
            existing.asleep = false;
            existing.via = status.via;
        }
        existing.charging |= status.charging;
        return;
    }
    ctx.out.push(status);
}

// The HID device instance distinguishes physical Omni receivers that share a container ID.
fn receiver_key(coll: &HidColl) -> Option<String> {
    let path = coll.path_string().to_lowercase();
    let prefix = r"\\?\hid#vid_0b05&pid_1ace&mi_02&col";
    if !path.starts_with(prefix) {
        return None;
    }
    let rest = path.get(prefix.len()..)?;
    let first = rest.find('#')?;
    if first != 2 {
        return None;
    }
    let after_first = rest.get(first + 1..)?;
    let last = after_first.find('#')?;
    if last == 0 {
        return None;
    }
    let mut instance = after_first.get(..last)?.to_string();
    if let Some(suffix) = instance.rfind('&') {
        let tail = instance.get(suffix + 1..)?;
        if tail.len() == 4 && tail.bytes().all(|b| b.is_ascii_hexdigit()) {
            instance.truncate(suffix);
        }
    }
    Some(instance)
}

fn poll_omni(ctx: &mut PollContext, first_rog: usize) {
    if ctx.is_claimed(VID, 0x1ACE) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, 0x1ACE, |c| {
            c.iface == 2
                && c.out_len >= 12
                && (path_has(c, "col01") || path_has(c, "col02") || path_has(c, "col03"))
        })
        .into_iter()
        .cloned()
        .collect();
    let mut receivers: BTreeMap<String, Vec<HidColl>> = BTreeMap::new();
    for coll in colls {
        if let Some(key) = receiver_key(&coll) {
            receivers.entry(key).or_default().push(coll);
        }
    }
    let mut queried = false;
    for group in receivers.values() {
        let mut paired_reply = None;
        for coll in group {
            if !path_has(coll, "col01") {
                continue;
            }
            if let Some(dev) = HidDev::open(coll) {
                if let Reply::Ok(report) = query(&dev, 0x01, 0xA0, 0x00) {
                    paired_reply = Some(report);
                    break;
                }
            }
        }
        let Some(report) = paired_reply else {
            continue;
        };
        queried = true;
        for at in (5..report.len().saturating_sub(1)).step_by(4) {
            let (Some(&lo), Some(&hi)) = (report.get(at), report.get(at + 1)) else {
                break;
            };
            let pid = u16::from(lo) | (u16::from(hi) << 8);
            if pid == 0 {
                break;
            }
            for model in MODELS {
                if model.pid != pid || model.report_id == 0 {
                    continue;
                }
                for coll in group {
                    if !model.col.is_some_and(|tag| path_has(coll, tag)) {
                        continue;
                    }
                    if let Some(dev) = HidDev::open(coll) {
                        if let Some(status) = read_model(&dev, model) {
                            add_once(ctx, first_rog, status);
                            break;
                        }
                    }
                }
                break;
            }
        }
    }
    // Claim only after every physical receiver has been attempted.
    if queried {
        ctx.claim(VID, 0x1ACE);
    }
}

// SpeedNova 8K PID 1AD0 is also the Harpe II Ace mouse channel. Its col02 keyboard
// answer is shown asleep only after an awake answer in this session.
fn poll_azoth_dongle(ctx: &mut PollContext, first_rog: usize) {
    static AWAKE: Mutex<bool> = Mutex::new(false);
    let colls: Vec<HidColl> = ctx
        .find(VID, 0x1AD0, |c| {
            c.iface == 2 && c.out_len >= 12 && path_has(c, "col02")
        })
        .into_iter()
        .cloned()
        .collect();
    let mut saw_asleep = false;
    for coll in &colls {
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        match query(&dev, 0x02, 0x12, 0x01) {
            Reply::Asleep => saw_asleep = true,
            Reply::Ok(report) => {
                *AWAKE.lock().unwrap_or_else(|p| p.into_inner()) = true;
                let mut status = DeviceStatus::new(
                    "rog:1C10:kb",
                    "ROG Azoth 96 HE",
                    "2.4 GHz receiver",
                    DeviceKind::Keyboard,
                );
                status.percent = report.get(6).copied().filter(|v| *v <= 100);
                status.charging = report.get(9) == Some(&1);
                add_once(ctx, first_rog, status);
                return;
            }
            Reply::None => {}
        }
    }
    if saw_asleep && *AWAKE.lock().unwrap_or_else(|p| p.into_inner()) {
        let mut status = DeviceStatus::new(
            "rog:1C10:kb",
            "ROG Azoth 96 HE",
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        status.asleep = true;
        add_once(ctx, first_rog, status);
    }
}

#[derive(Clone, Copy)]
struct HeadsetModel {
    pid: u16,
    name: &'static str,
    key_pid: u16,
    cable: bool,
}

const HEADSETS: &[HeadsetModel] = &[
    HeadsetModel { pid: 0x1B82, name: "ROG Pelta", key_pid: 0x1B84, cable: true },
    HeadsetModel { pid: 0x1B84, name: "ROG Pelta", key_pid: 0x1B84, cable: false },
    HeadsetModel { pid: 0x1AFA, name: "ROG Delta II", key_pid: 0x1AFA, cable: false },
    HeadsetModel { pid: 0x1E6B, name: "ROG Delta II", key_pid: 0x1E6B, cable: false },
];

// The first answer after reconnecting can take roughly 750 ms.
fn pelta_query(dev: &HidDev, cmd: u8) -> Reply {
    dev.flush();
    let end = tick_ms().saturating_add(1200);
    let request = [0xCC, 0x12, cmd];
    let mut report = dev.set_output_and_read(&request, 1200);
    if report.is_none() && dev.write(&request, 500) {
        if let Some(left) = remaining(end) {
            report = dev.read(left);
        }
    }
    while let Some(r) = report {
        if r.len() < 8 {
            return Reply::None;
        }
        if r.get(0..3) == Some(&[0xCC, 0xFF, 0xAA][..]) {
            return Reply::Asleep;
        }
        if r.get(0..2) == Some(&[0xCC, 0x12][..]) {
            if r.get(5..7) == Some(&[0xFF, 0xAA][..]) {
                return Reply::Asleep;
            }
            if r.get(2) == Some(&cmd) {
                return Reply::Ok(r);
            }
        }
        let Some(left) = remaining(end) else {
            break;
        };
        report = dev.read(left);
    }
    Reply::None
}

fn headset_collection(coll: &HidColl) -> bool {
    coll.iface == 3
        && coll.page == 0xFF00
        && coll.usage == 0x0001
        && coll.in_len >= 8
        && coll.out_len >= 8
}

fn poll_pelta(ctx: &mut PollContext) {
    for hs in HEADSETS {
        if ctx.is_claimed(VID, hs.pid) {
            continue;
        }
        let key = format!("rog:{}:hs", hex4(hs.key_pid));
        if ctx.out.iter().any(|status| status.key == key) {
            ctx.claim(VID, hs.pid);
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, hs.pid, headset_collection)
            .into_iter()
            .cloned()
            .collect();
        for coll in &colls {
            let Some(dev) = HidDev::open(coll) else {
                continue;
            };
            let reply = pelta_query(&dev, 0x07);
            if matches!(reply, Reply::None) {
                continue;
            }
            let via = if hs.cable { "USB cable" } else { "2.4 GHz receiver" };
            let mut status = DeviceStatus::new(&key, hs.name, via, DeviceKind::Headset);
            match reply {
                Reply::Asleep => status.asleep = true,
                Reply::Ok(report) => {
                    status.percent = report.get(6).copied().filter(|v| *v <= 100);
                    if status.percent.is_none() {
                        // FE means the level is not known yet.
                        status.asleep = true;
                    }
                    if let Reply::Ok(charge) = pelta_query(&dev, 0x08) {
                        status.charging = charge.get(5) == Some(&1);
                    }
                    if hs.cable {
                        status.charging = true;
                    }
                }
                Reply::None => continue,
            }
            ctx.out.push(status);
            ctx.claim(VID, hs.pid);
            break;
        }
    }
}

// Cetra Open uses subcommand 12; subcommand 07 returns unrelated data.
// The case level is its last reported level, not a live measurement.
fn cetra_level(report: &[u8], at: usize) -> Option<u8> {
    report.get(at).copied().filter(|v| (1..=100).contains(v))
}

fn poll_cetra_open(ctx: &mut PollContext) {
    const PID: u16 = 0x1CAC;
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls: Vec<HidColl> = ctx
        .find(VID, PID, headset_collection)
        .into_iter()
        .cloned()
        .collect();
    for coll in &colls {
        let Some(dev) = HidDev::open(coll) else {
            continue;
        };
        let reply = pelta_query(&dev, 0x12);
        if matches!(reply, Reply::None) {
            continue;
        }
        let mut status = DeviceStatus::new(
            &format!("rog:{}:hs", hex4(PID)),
            "ROG Cetra Open Wireless",
            "2.4 GHz receiver",
            DeviceKind::Headset,
        );
        let (left, right, case) = match reply {
            Reply::Ok(report) => (
                cetra_level(&report, 5),
                cetra_level(&report, 6),
                cetra_level(&report, 7),
            ),
            Reply::Asleep | Reply::None => (None, None, None),
        };
        if left.is_none() && right.is_none() {
            status.asleep = true;
        } else {
            status.percent = match (left, right) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            };
            let mut detail = Vec::new();
            if let Some(percent) = left {
                detail.push(tf!("L {0}%", percent));
                status.batteries.push(BatteryComponent {
                    name: tr!("Left").to_string(),
                    percent: Some(percent),
                    charging: false,
                    full: false,
                });
            }
            if let Some(percent) = right {
                detail.push(tf!("R {0}%", percent));
                status.batteries.push(BatteryComponent {
                    name: tr!("Right").to_string(),
                    percent: Some(percent),
                    charging: false,
                    full: false,
                });
            }
            if let Some(percent) = case {
                detail.push(tf!("case {0}%", percent));
                status.batteries.push(BatteryComponent {
                    name: tr!("Case").to_string(),
                    percent: Some(percent),
                    charging: false,
                    full: false,
                });
            }
            status.detail = detail.join(", ");
        }
        ctx.out.push(status);
        ctx.claim(VID, PID);
        break;
    }
}

pub fn poll_rog(ctx: &mut PollContext) {
    static AWAKE_MODELS: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    let first_rog = ctx.out.len();
    poll_pelta(ctx);
    poll_cetra_open(ctx);
    poll_omni(ctx, first_rog);
    poll_azoth_dongle(ctx, first_rog);

    for model in MODELS {
        if ctx.is_claimed(VID, model.pid) {
            continue;
        }
        let colls: Vec<HidColl> = ctx
            .find(VID, model.pid, |coll| {
                coll.out_len >= 12
                    && coll.page >= 0xFF00
                    && (model.iface < 0 || coll.iface == model.iface)
                    && model.col.is_none_or(|tag| path_has(coll, tag))
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in &colls {
            let Some(dev) = HidDev::open(coll) else {
                continue;
            };
            let Some(status) = read_model(&dev, model) else {
                continue;
            };
            if model.report_id != 0 {
                let awake = AWAKE_MODELS.get_or_init(|| Mutex::new(HashSet::new()));
                let mut awake = awake.lock().unwrap_or_else(|p| p.into_inner());
                if status.asleep && !awake.contains(&model.pid) {
                    // An unpaired receiver channel also answers asleep.
                    continue;
                }
                if !status.asleep {
                    awake.insert(model.pid);
                }
            }
            add_once(ctx, first_rog, status);
            ctx.claim(VID, model.pid);
            break;
        }
    }
}
