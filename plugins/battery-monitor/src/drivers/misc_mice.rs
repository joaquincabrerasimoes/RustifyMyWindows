// Community protocol sources:
// github.com/Jacobz888/LGSTrayBattery-MotospeedX6
// github.com/AeonArcHQ/omarchy-delux-m900
// github.com/Rockeyxx/aj179-linux
// github.com/Aiacos/ajazz-control-center
// github.com/werquess/ajazz-aj139-macos
// github.com/nico2525nn/AjazzAJ139V2
// github.com/OmarK6/Incott-Manager
// github.com/HeHaoren/incott-mouse-app
// github.com/FelixNg21/MouseBattery
// github.com/oexi/incott-driver-desktop
// github.com/qu1ncky/BatteryTray
// github.com/attackshark-battery-windows
// https://hub.inphic.cn/assets/index-BcHQx9B6.js
// https://www.w1.software/

use crate::devices::PollContext;
use crate::drivers::xenta_protocol;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, sleep_ms, tick_ms};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

fn read_until(
    dev: &HidDev,
    timeout_ms: u64,
    mut matches: impl FnMut(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let end = tick_ms().saturating_add(timeout_ms);
    while tick_ms() < end {
        let left = end.saturating_sub(tick_ms()).min(u32::MAX as u64) as u32;
        let report = dev.read(left.max(1))?;
        if matches(&report) {
            return Some(report);
        }
    }
    None
}

fn poll_motospeed(ctx: &mut PollContext) {
    for pid in [0xFFE0, 0xFFE1, 0xFFE5, 0xFFE6, 0xFFE7, 0xFFF2, 0xFFF1] {
        if ctx.is_claimed(0x0BDA, pid) {
            continue;
        }
        let colls: Vec<_> = ctx
            .find(0x0BDA, pid, |c| c.iface == 4 && c.out_len >= 21)
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let other = pid == 0xFFE6 || pid == 0xFFE7;
            let name = if pid == 0xFFE6 {
                "L7 Mix 8K"
            } else if pid == 0xFFE7 {
                "AGM535R"
            } else {
                "Motospeed X6"
            };
            let mut status = DeviceStatus::new(
                &format!("motospeed:{}", hex4(pid)),
                name,
                if pid == 0xFFF1 {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                },
                DeviceKind::Mouse,
            );
            if pid == 0xFFF1 {
                status.charging = true;
                ctx.add(status, 0x0BDA, pid);
                break;
            }
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();
            if !dev.write(&[0xB5, 0x06], 1500) {
                continue;
            }
            let Some(report) = read_until(&dev, 1500, |r| {
                r.len() > 20 && r.first() == Some(&0xB4)
            }) else {
                continue;
            };
            let Some(&raw) = report.get(20) else {
                continue;
            };
            if other && !(1..=100).contains(&(raw & 0x7F)) {
                continue;
            }
            status.charging = raw >= 128;
            status.percent = Some(if status.charging { raw - 128 } else { raw }.min(100));
            ctx.add(status, 0x0BDA, pid);
            break;
        }
    }
}

const XENTA_MODELS: &[(u8, &str, bool)] = &[
    // The IN10 names follow the Inphic HUB firmware model table.
    (0x73, "Inphic IN10R MAX", false),
    (0x74, "Inphic IN10 MAX", false),
    (0x3D, "Delux M900 Pro", false),
    (0x30, "Delux M900 Pro", false),
    (0x50, "Delux M900 Pro", false),
    (0x55, "Attack Shark X11", false),
    (0x07, "Attack Shark X11 SE", false),
    (0xBE, "Attack Shark X11 Pro", false),
    (0x02, "Attack Shark X8 SE", false),
    (0x06, "Attack Shark X8 Plus", false),
    (0x08, "Attack Shark X8 Pro", false),
    (0x4E, "Attack Shark X3 Max", false),
    (0xE5, "Attack Shark V3 Pro", false),
    (0x24, "Attack Shark V6", false),
    (0x0E, "Attack Shark G3 Pro", false),
    (0x08, "Attack Shark X8 Pro", false),
    (0x47, "IO Nova SE", false),
    (0x10, "Attack Shark X6 / R1", true),
    (0xB3, "Press Play Atlas", true),
    (0x47, "IO Nova SE", false),
];

struct XentaListener {
    dev: HidDev,
    last: Vec<u8>,
    prev: Vec<u8>,
    last_frame_at: u64,
    ardor_confirmed: Option<u8>,
    ardor_candidate: Option<u8>,
    ardor_candidate_count: u8,
    ardor_confirmed_at: u64,
}

static XENTA: OnceLock<Mutex<HashMap<String, XentaListener>>> = OnceLock::new();

fn ardor_fury_v2_percent(report: &[u8]) -> Option<u8> {
    if report.len() < 5
        || report.get(0) != Some(&0x03)
        || report.get(1) != Some(&0)
        || report.get(2) != Some(&0x40)
        || report.get(3).map(|b| b & 0x0F) != Some(0x03)
    {
        return None;
    }
    match report.get(3).map(|b| b >> 4) {
        Some(0x1) => Some(25),
        Some(0x3) => Some(50),
        Some(0x7) => Some(75),
        Some(0xF) => Some(100),
        _ => None,
    }
}

fn is_xenta_status(coll: &HidColl) -> bool {
    xenta_protocol::is_status_collection(
        coll.pid,
        coll.page,
        coll.usage,
        coll.in_len,
        coll.out_len,
    )
}

fn poll_xenta(ctx: &mut PollContext) {
    let mut listeners = XENTA
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut present = HashSet::new();
    for pid in [0xFA60, 0xFA61, 0xFA65, 0xFA55, 0x2155, 0x2015, 0x212C] {
        if ctx.is_claimed(0x1D57, pid) {
            continue;
        }
        let colls: Vec<_> = ctx
            .find(0x1D57, pid, is_xenta_status)
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let path = coll.path_string();
            present.insert(path.clone());
            let fresh = !listeners.contains_key(&path);
            if fresh {
                let Some(dev) = HidDev::open_read_only(&coll) else {
                    continue;
                };
                listeners.insert(
                    path.clone(),
                    XentaListener {
                        dev,
                        last: Vec::new(),
                        prev: Vec::new(),
                        last_frame_at: 0,
                        ardor_confirmed: None,
                        ardor_candidate: None,
                        ardor_candidate_count: 0,
                        ardor_confirmed_at: 0,
                    },
                );
            }
            let Some(listener) = listeners.get_mut(&path) else {
                continue;
            };
            let until = tick_ms().saturating_add(if fresh { 5000 } else { 0 });
            let mut got = 0;
            loop {
                if fresh && got < 2 && tick_ms() >= until {
                    break;
                }
                let wait = if fresh && got < 2 {
                    until
                        .saturating_sub(tick_ms())
                        .max(1)
                        .min(u32::MAX as u64) as u32
                } else {
                    30
                };
                let Some(report) = listener.dev.read(wait) else {
                    break;
                };
                if report.len() < 5 {
                    break;
                }
                if xenta_protocol::parse_battery_report(&report).is_none() {
                    continue;
                }
                listener.prev = listener.last.clone();
                listener.last = report[..5].to_vec();
                listener.last_frame_at = tick_ms();
                if pid == 0xFA60 && report.get(1) == Some(&0) {
                    if let Some(percent) = ardor_fury_v2_percent(&report) {
                        if listener.ardor_candidate == Some(percent) {
                            listener.ardor_candidate_count =
                                listener.ardor_candidate_count.saturating_add(1).min(2);
                        } else {
                            listener.ardor_candidate = Some(percent);
                            listener.ardor_candidate_count = 1;
                        }
                        if listener.ardor_candidate_count >= 2 {
                            listener.ardor_confirmed = Some(percent);
                            listener.ardor_confirmed_at = listener.last_frame_at;
                        }
                    }
                }
                got += 1;
            }
            let ardor_active = pid == 0xFA60
                && listener.ardor_confirmed.is_some()
                && tick_ms().saturating_sub(listener.ardor_confirmed_at) <= 45_000;
            if listener.last.is_empty()
                || (!ardor_active && tick_ms().saturating_sub(listener.last_frame_at) > 15_000)
            {
                continue;
            }
            let Some(frame) = xenta_protocol::parse_battery_report(&listener.last) else {
                continue;
            };
            let code = frame.model;
            let state = frame.state;
            let level = frame.level;
            let model = XENTA_MODELS.iter().rev().find(|m| m.0 == code);
            let cable = [0xFA55, 0x2155, 0x2015, 0x212C].contains(&pid);
            let mut status = DeviceStatus::new(
                &format!("xenta:{}", hex4(pid)),
                model.map_or("Wireless mouse", |m| m.1),
                if cable {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                },
                DeviceKind::Mouse,
            );
            let agreed = listener.prev == listener.last;
            let ardor_percent = if pid == 0xFA60 && !cable {
                ardor_fury_v2_percent(&listener.last)
            } else {
                None
            };
            let delux = pid == 0xFA65 && (code == 0x30 || code == 0x50);
            if delux {
                if state == 0x02 {
                    status.percent = Some(100);
                } else if state == 0x03 {
                    status.charging = true;
                    if level <= 100 {
                        status.percent = Some(level);
                    }
                } else if agreed && state == 0x01 && (1..=100).contains(&level) {
                    status.percent = Some(level);
                }
            } else if ardor_percent.is_some() {
                status.name = "ARDOR GAMING Fury V2".to_string();
                if ardor_active {
                    status.percent = listener.ardor_confirmed;
                }
            } else if cable || state == 0x02 || state == 0x03 {
                status.charging = true;
                if state == 0x02 && !cable {
                    status.percent = Some(100);
                }
                if pid == 0x2015 && (1..=100).contains(&level) {
                    status.percent = Some(level);
                }
            } else if agreed {
                if model.is_some_and(|m| m.2) {
                    if (1..=10).contains(&level) {
                        status.percent = Some(level * 10);
                    }
                } else if state == 0x01 && (1..=100).contains(&level) {
                    status.percent = Some(level);
                }
            }
            if status.percent.is_none() && !status.charging {
                status.asleep = true;
            }
            ctx.add(status, 0x1D57, pid);
            break;
        }
    }
    listeners.retain(|path, _| present.contains(path));
}

fn poll_ajazz(ctx: &mut PollContext) {
    for vendor in [0x249A, 0x248A] {
        for (vid, pid) in ctx.products(vendor) {
            let colls: Vec<_> = ctx
                .find(vid, pid, |c| c.iface == 2 && c.out_len == 33 && c.in_len == 33)
                .into_iter()
                .cloned()
                .collect();
            for coll in colls {
                let Some(dev) = HidDev::open(&coll) else {
                    continue;
                };
                dev.flush();
                if !dev.write(&[0x00, 0x10], 1500) {
                    continue;
                }
                let Some(report) = read_until(&dev, 1500, |r| {
                    r.len() >= 32
                        && r.get(0) == Some(&0x10)
                        && r.get(1) == Some(&0)
                        && r.get(4..31).is_some_and(|bytes| {
                            bytes
                                .iter()
                                .fold(0u8, |sum, byte| sum.wrapping_add(*byte))
                                == r[31]
                        })
                }) else {
                    continue;
                };
                let Some(&percent) = report.get(13) else {
                    continue;
                };
                if percent > 100 {
                    continue;
                }
                let model: String = report
                    .get(4..8)
                    .unwrap_or(&[])
                    .iter()
                    .take_while(|b| (0x20..0x7F).contains(*b))
                    .map(|b| char::from(*b))
                    .collect();
                let name = if model.len() == 4 && model.starts_with('M') {
                    format!("Ajazz AJ{}", &model[1..])
                } else {
                    "Ajazz mouse".to_string()
                };
                let receiver = vid == 0x249A;
                let mut status = DeviceStatus::new(
                    &format!("ajazz:{}:{}", hex4(vid), hex4(pid)),
                    &name,
                    if receiver {
                        "2.4 GHz receiver"
                    } else {
                        "USB cable"
                    },
                    DeviceKind::Mouse,
                );
                status.connected = !receiver || report.get(14) != Some(&0);
                status.charging = report.get(12).is_some_and(|b| *b != 0);
                if status.connected {
                    status.percent = Some(percent);
                }
                ctx.add(status, vid, pid);
                break;
            }
        }
    }
}

fn poll_ajazz_aj_series(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x3151) {
        let colls: Vec<_> = ctx
            .find(vid, pid, |c| {
                c.page == 0xFFFF && c.usage == 0x02 && c.feat_len >= 65
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let mut request = vec![0; usize::from(coll.feat_len)];
            request[1] = 0xF7;
            if !dev.set_feature(&request) {
                continue;
            }
            sleep_ms(30);
            let Some(report) = dev.get_feature(0x05) else {
                continue;
            };
            if report.len() < 4
                || report.get(0) != Some(&0x05)
                || report.get(1) != Some(&0)
                || report.get(2) != Some(&0)
            {
                continue;
            }
            let Some(&percent) = report.get(3) else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            let product = hid::hid_product(&coll);
            let mut status = DeviceStatus::new(
                &format!("ajazzaj:{}:{}", hex4(vid), hex4(pid)),
                if product.is_empty() {
                    "AJAZZ mouse"
                } else {
                    &product
                },
                "2.4 GHz receiver",
                DeviceKind::Mouse,
            );
            status.connected = percent > 0;
            if status.connected {
                status.percent = Some(percent);
            }
            ctx.add(status, vid, pid);
            break;
        }
    }
}

fn poll_ajazz_aj139(ctx: &mut PollContext) {
    for (vid, pid) in [(0xA8A5, 0x2255), (0xA8A4, 0x2255), (0xA8A5, 0x2266)] {
        if ctx.is_claimed(vid, pid) {
            continue;
        }
        let colls: Vec<_> = ctx
            .find(vid, pid, |c| {
                c.page == 0xFF01
                    && c.usage == 0x0010
                    && c.out_len >= 65
                    && c.in_len >= 65
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            dev.flush();
            let battery = |r: &[u8]| {
                r.len() > 9 && r.get(0) == Some(&0xAA) && r.get(1) == Some(&0x30)
            };
            let mut report = if dev.write(&[0x00, 0x55, 0x30, 0xA5, 0x2E, 0x2E], 700) {
                read_until(&dev, 700, battery)
            } else {
                None
            };
            if report.is_none()
                && dev.write(&[0x00, 0x55, 0x30, 0xA5, 0x0B, 0x2E, 0x01, 0x01], 800)
            {
                report = read_until(&dev, 800, battery);
            }
            let Some(report) = report else {
                continue;
            };
            let Some(&percent) = report.get(8) else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            let cable = vid == 0xA8A4;
            let mut status = DeviceStatus::new(
                &format!("ajazz139:{}:{}", hex4(vid), hex4(pid)),
                "AJAZZ wireless mouse",
                if cable {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                },
                DeviceKind::Mouse,
            );
            status.charging = report.get(9).is_some_and(|b| *b != 0);
            status.connected = cable || percent > 0;
            if status.connected {
                status.percent = Some(percent);
            }
            ctx.add(status, vid, pid);
            break;
        }
    }
}

static WRAITH_MODELS: OnceLock<Mutex<[u8; 2]>> = OnceLock::new();

fn wraith_read_button(dev: &HidDev, button: u8) -> bool {
    if !dev.set_feature(&[0x09, 0x86, button]) {
        return false;
    }
    for delay in [150, 20] {
        sleep_ms(delay);
        let Some(reply) = dev.get_feature(0x09) else {
            return true;
        };
        if reply.len() >= 4 && reply.get(1) == Some(&0x86) {
            break;
        }
    }
    true
}

fn wraith_listen(inputs: &[HidDev], milliseconds: u64) -> Option<Vec<u8>> {
    let end = tick_ms().saturating_add(milliseconds);
    while tick_ms() < end {
        for input in inputs {
            if let Some(report) = input.read(50) {
                if report.len() >= 2
                    && report.get(0) == Some(&0x09)
                    && report.get(1).is_some_and(|b| (b & 0x7F) <= 100)
                {
                    return Some(report);
                }
            }
        }
    }
    None
}

fn poll_wraith_w1(ctx: &mut PollContext) {
    let mut known = WRAITH_MODELS
        .get_or_init(|| Mutex::new([0; 2]))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    for pid in [0x522C, 0x622C] {
        if ctx.is_claimed(0x093A, pid) {
            continue;
        }
        let index = usize::from(pid == 0x622C);
        let mut colls: Vec<_> = ctx
            .find(0x093A, pid, |c| c.page == 0xFF05 && c.feat_len >= 9)
            .into_iter()
            .cloned()
            .collect();
        if colls.is_empty() {
            continue;
        }
        colls.reverse();
        let mut opened = None;
        let mut replied = 0i32;
        for coll in &colls {
            let Some(dev) = HidDev::open_feature_only(coll) else {
                continue;
            };
            if !dev.set_feature(&[0x09, 0x8F]) {
                continue;
            }
            for _ in 0..10 {
                sleep_ms(50);
                let Some(report) = dev.get_feature(0x09) else {
                    break;
                };
                if report.len() >= 4
                    && report.get(0) == Some(&0x09)
                    && report.get(1) == Some(&0x8F)
                {
                    replied = match report.get(3) {
                        Some(&18) => 18,
                        Some(&20) => 20,
                        _ => -1,
                    };
                    break;
                }
            }
            if replied != 0 {
                opened = Some(dev);
                break;
            }
        }
        if replied < 0 {
            known[index] = 0;
            continue;
        }
        if replied > 0 {
            known[index] = replied as u8;
        }
        if known[index] == 0 {
            continue;
        }
        let cable = pid == 0x622C;
        let mut status = DeviceStatus::new(
            &format!("wraithw1:{}", hex4(pid)),
            if known[index] == 20 {
                "Wraith W1 Freestyle"
            } else {
                "Wraith W1"
            },
            if cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            },
            DeviceKind::Mouse,
        );
        if !cable {
            status.grace_sec = 1800;
        }
        status.connected = false;
        if let Some(dev) = opened {
            let input_colls: Vec<_> = ctx
                .find(0x093A, pid, |c| c.page == 0xFF05 && c.in_len >= 2)
                .into_iter()
                .cloned()
                .collect();
            let mut inputs = Vec::new();
            for coll in input_colls {
                if let Some(input) = HidDev::open_read_only(&coll) {
                    input.flush();
                    inputs.push(input);
                }
            }
            if !inputs.is_empty() {
                sleep_ms(200);
                let mut sent = false;
                for button in [0, 1, 2, 4, 3] {
                    if wraith_read_button(&dev, button) {
                        sent = true;
                    }
                }
                if sent {
                    let mut report = wraith_listen(&inputs, 400);
                    for _ in 0..4 {
                        if report.is_some() || !wraith_read_button(&dev, 0) {
                            break;
                        }
                        report = wraith_listen(&inputs, 550);
                    }
                    if let Some(report) = report {
                        if let Some(&battery) = report.get(1) {
                            let percent = battery & 0x7F;
                            status.charging = battery & 0x80 != 0;
                            status.connected = cable || percent > 0 || status.charging;
                            if status.connected {
                                status.percent = Some(percent);
                            }
                        }
                    }
                }
            }
        }
        ctx.add(status, 0x093A, pid);
    }
}

#[derive(Clone, Copy, Default)]
enum IncottLayout {
    #[default]
    Unknown,
    Packed,
    Old,
}

#[derive(Clone, Copy, Default)]
struct IncottStatus {
    percent: Option<u8>,
    charging: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum IncottReceiver {
    #[default]
    Unknown,
    Other,
    EightK,
}

struct IncottListener {
    dev: HidDev,
    layout: IncottLayout,
}

struct IncottState {
    listeners: HashMap<String, IncottListener>,
    receiver: IncottReceiver,
}

static INCOTT: OnceLock<Mutex<IncottState>> = OnceLock::new();

fn parse_incott_push(report: &[u8], layout: &mut IncottLayout) -> Option<IncottStatus> {
    let data = report.get(1..8)?;
    if report.first() != Some(&0x09) || data.iter().all(|b| *b == 0) {
        return None;
    }
    let packed = (data[0] & 0x7F) <= 100
        && (data[1] & 0x0F) <= 6
        && (data[1] >> 4) <= 5
        && (data[2] & 0x3F) <= 30;
    let old = data[0] <= 1
        && data[1] <= 100
        && data[2] <= 5
        && data[3] <= 6
        && data[5] == 0
        && data[6] == 0;
    if !packed && !old {
        return None;
    }
    let use_layout = if packed != old {
        let found = if packed {
            IncottLayout::Packed
        } else {
            IncottLayout::Old
        };
        *layout = found;
        found
    } else if matches!(*layout, IncottLayout::Unknown) {
        IncottLayout::Old
    } else {
        *layout
    };
    Some(match use_layout {
        IncottLayout::Old => IncottStatus {
            percent: Some(data[1]),
            charging: data[0] != 0,
        },
        IncottLayout::Packed | IncottLayout::Unknown => IncottStatus {
            percent: Some(data[0] & 0x7F),
            charging: data[0] & 0x80 != 0,
        },
    })
}

fn parse_incott_feature(report: &[u8]) -> Option<IncottStatus> {
    let head = report.get(..4)?;
    if head[0] != 0x09 || head[1] != 0x89 || (head[2] | head[3]) == 0 {
        return None;
    }
    let percent = head[2] & 0x7F;
    if percent > 100 {
        return None;
    }
    Some(IncottStatus {
        percent: Some(percent),
        charging: head[2] & 0x80 != 0,
    })
}

fn parse_incott_receiver(report: &[u8]) -> IncottReceiver {
    if report.len() < 5
        || report.get(0) != Some(&0x09)
        || report.get(1) != Some(&0x8F)
        || report.get(2) != Some(&0x01)
    {
        return IncottReceiver::Unknown;
    }
    if report.get(4) == Some(&2) {
        IncottReceiver::EightK
    } else {
        IncottReceiver::Other
    }
}

fn drain_incott(
    listeners: &mut HashMap<String, IncottListener>,
    paths: &[String],
    wait_ms: u64,
) -> IncottStatus {
    let end = tick_ms().saturating_add(wait_ms.max(250));
    let mut newest = IncottStatus::default();
    let mut reports = 0;
    loop {
        for path in paths {
            let Some(listener) = listeners.get_mut(path) else {
                continue;
            };
            while reports < 64 && tick_ms() < end {
                let left = end.saturating_sub(tick_ms()).min(30).max(1) as u32;
                let Some(report) = listener.dev.read(left) else {
                    break;
                };
                reports += 1;
                if let Some(status) = parse_incott_push(&report, &mut listener.layout) {
                    newest = status;
                }
            }
        }
        if paths.is_empty()
            || wait_ms == 0
            || newest.percent.is_some()
            || reports >= 64
            || tick_ms() >= end
        {
            break;
        }
    }
    newest
}

fn incott_read<T>(
    colls: &[HidColl],
    command: u8,
    mut parse: impl FnMut(&[u8]) -> Option<T>,
) -> Option<T> {
    for coll in colls {
        let Some(dev) = HidDev::open_feature_only(coll) else {
            continue;
        };
        if !dev.set_feature(&[0x09, command]) {
            continue;
        }
        for _ in 0..10 {
            sleep_ms(50);
            let Some(report) = dev.get_feature(0x09) else {
                break;
            };
            if let Some(value) = parse(&report) {
                return Some(value);
            }
        }
    }
    None
}

fn poll_incott(ctx: &mut PollContext) {
    let mut state = INCOTT
        .get_or_init(|| {
            Mutex::new(IncottState {
                listeners: HashMap::new(),
                receiver: IncottReceiver::Unknown,
            })
        })
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut present = HashSet::new();
    let mut on_cable = false;
    for pid in [0x622C, 0x522C] {
        if ctx.is_claimed(0x093A, pid) {
            continue;
        }
        let cable = pid == 0x622C;
        let mut colls: Vec<_> = ctx
            .find(0x093A, pid, |c| c.page == 0xFF05 && c.feat_len >= 9)
            .into_iter()
            .cloned()
            .collect();
        colls.reverse();
        if !cable && colls.is_empty() {
            state.receiver = IncottReceiver::Unknown;
        }
        let input_colls: Vec<_> = ctx
            .find(0x093A, pid, |c| c.page == 0xFF05 && c.in_len >= 8)
            .into_iter()
            .cloned()
            .collect();
        let mut paths = Vec::new();
        let mut fresh = false;
        for coll in input_colls {
            let path = coll.path_string();
            present.insert(path.clone());
            if !state.listeners.contains_key(&path) {
                let Some(dev) = HidDev::open_read_only(&coll) else {
                    continue;
                };
                state.listeners.insert(
                    path.clone(),
                    IncottListener {
                        dev,
                        layout: IncottLayout::Unknown,
                    },
                );
                fresh = true;
            }
            paths.push(path);
        }
        if colls.is_empty() && paths.is_empty() {
            continue;
        }
        let mut push = drain_incott(&mut state.listeners, &paths, 0);
        let mut feature = IncottStatus::default();
        let mut receiver = IncottReceiver::Other;
        if !cable && on_cable && push.percent.is_none() {
            continue;
        }
        if push.percent.is_none() {
            if !cable {
                if state.receiver == IncottReceiver::Unknown {
                    if let Some(found) = incott_read(&colls, 0x8F, |r| {
                        let kind = parse_incott_receiver(r);
                        (kind != IncottReceiver::Unknown).then_some(kind)
                    }) {
                        state.receiver = found;
                    }
                }
                receiver = state.receiver;
            }
            if fresh && (cable || receiver == IncottReceiver::EightK) {
                push = drain_incott(&mut state.listeners, &paths, 3000);
            }
            if push.percent.is_none() && (cable || receiver == IncottReceiver::Other) {
                feature = incott_read(&colls, 0x89, parse_incott_feature).unwrap_or_default();
            }
        }
        let source = if push.percent.is_some() {
            Some((push, true))
        } else if feature.percent.is_some() && (cable || receiver != IncottReceiver::EightK) {
            Some((feature, false))
        } else {
            None
        };
        let mut status = DeviceStatus::new(
            &format!("incott:{}", hex4(pid)),
            "Incott mouse",
            if cable {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            },
            DeviceKind::Mouse,
        );
        if !cable {
            status.grace_sec = 1800;
        }
        if let Some((reading, from_push)) = source {
            status.charging = reading.charging;
            let percent = reading.percent.unwrap_or(0);
            status.connected = from_push || cable || percent > 0 || reading.charging;
            if status.connected {
                status.percent = reading.percent;
            }
        } else if !cable && receiver == IncottReceiver::EightK {
            status.connected = true;
            status.asleep = true;
        } else {
            continue;
        }
        if cable && status.percent.is_some() {
            on_cable = true;
        }
        ctx.add(status, 0x093A, pid);
    }
    state.listeners.retain(|path, _| present.contains(path));
}

struct DeluxLink {
    vid: u16,
    pid: u16,
    receiver: bool,
    key: &'static str,
    name: &'static str,
    receiver_pid: u16,
}

const DELUX_LINKS: &[DeluxLink] = &[
    DeluxLink {
        vid: 0x248A,
        pid: 0x5B2E,
        receiver: false,
        key: "delux:m800",
        name: "Delux M800 Pro",
        receiver_pid: 0x5B2F,
    },
    DeluxLink {
        vid: 0x248A,
        pid: 0x5B2F,
        receiver: true,
        key: "delux:m800",
        name: "Delux M800 Pro",
        receiver_pid: 0,
    },
    DeluxLink {
        vid: 0x248D,
        pid: 0x5B5E,
        receiver: false,
        key: "aula:sc580se",
        name: "AULA SC580 SE",
        receiver_pid: 0x5B5F,
    },
    DeluxLink {
        vid: 0x248D,
        pid: 0x5B5F,
        receiver: true,
        key: "aula:sc580se",
        name: "AULA SC580 SE",
        receiver_pid: 0,
    },
    DeluxLink {
        vid: 0x17EF,
        pid: 0x61AF,
        receiver: true,
        key: "legion:m6x",
        name: "Lenovo Legion M6X",
        receiver_pid: 0,
    },
    DeluxLink {
        vid: 0x17EF,
        pid: 0x61B7,
        receiver: true,
        key: "legion:m6xpro",
        name: "Lenovo Legion M6X Pro",
        receiver_pid: 0,
    },
    DeluxLink {
        vid: 0x088D,
        pid: 0x052E,
        receiver: false,
        key: "fuhlen:052f",
        name: "Fuhlen wireless mouse",
        receiver_pid: 0x052F,
    },
    DeluxLink {
        vid: 0x088D,
        pid: 0x052F,
        receiver: true,
        key: "fuhlen:052f",
        name: "Fuhlen wireless mouse",
        receiver_pid: 0,
    },
];

static DELUX_SEQUENCE: Mutex<u8> = Mutex::new(0);

fn next_delux_sequence() -> u8 {
    let mut sequence = DELUX_SEQUENCE.lock().unwrap_or_else(|p| p.into_inner());
    *sequence = sequence.wrapping_add(1);
    *sequence
}

fn valid_delux_reply(report: &[u8]) -> bool {
    report.len() >= 20 && report.get(0) == Some(&0x0C) && report.get(2) == Some(&0x20)
}

fn poll_delux_m800(ctx: &mut PollContext) {
    for link in DELUX_LINKS {
        if ctx.is_claimed(link.vid, link.pid) {
            continue;
        }
        let colls: Vec<_> = ctx
            .find(link.vid, link.pid, |c| {
                c.page == 0xFF00 && c.usage == 0x0001 && c.feat_len >= 33
            })
            .into_iter()
            .cloned()
            .collect();
        for coll in colls {
            let Some(dev) = HidDev::open_feature_only(&coll) else {
                continue;
            };
            let mut request = vec![0; usize::from(coll.feat_len)];
            request[0] = 0x0C;
            request[1] = 0x01;
            request[2] = 0x20;
            request[4] = next_delux_sequence();
            if !dev.set_feature(&request) {
                continue;
            }
            sleep_ms(20);
            let Some(mut report) = dev.get_feature(0x0C) else {
                continue;
            };
            if !valid_delux_reply(&report) {
                continue;
            }
            if link.receiver && report.get(6) == Some(&0) {
                request[4] = next_delux_sequence();
                if dev.set_feature(&request) {
                    sleep_ms(20);
                    if let Some(second) = dev.get_feature(0x0C) {
                        if valid_delux_reply(&second) {
                            report = second;
                        }
                    }
                }
            }
            let Some(&percent) = report.get(18) else {
                continue;
            };
            if percent > 100 {
                continue;
            }
            let Some(&battery_state) = report.get(19) else {
                continue;
            };
            let product = hid::hid_product(&coll);
            let name = if product.to_lowercase().contains("sora") {
                "Ninjutso Sora"
            } else {
                link.name
            };
            let mut status = DeviceStatus::new(
                link.key,
                name,
                if link.receiver {
                    "2.4 GHz receiver"
                } else {
                    "USB cable"
                },
                DeviceKind::Mouse,
            );
            status.connected = report.get(6).is_some_and(|b| *b != 0) || percent > 0;
            if battery_state == 2 {
                status.percent = Some(100);
                status.charging = true;
            } else if battery_state == 1 {
                status.charging = true;
                if status.connected && percent > 0 {
                    status.percent = Some(percent);
                }
            } else if status.connected && percent > 0 {
                status.percent = Some(percent);
            }
            if !link.receiver && status.connected {
                ctx.claim(link.vid, link.receiver_pid);
            }
            ctx.add(status, link.vid, link.pid);
            break;
        }
    }
}

pub fn poll_misc_mice(ctx: &mut PollContext) {
    poll_motospeed(ctx);
    poll_xenta(ctx);
    poll_delux_m800(ctx);
    poll_ajazz(ctx);
    poll_ajazz_aj_series(ctx);
    poll_ajazz_aj139(ctx);
    poll_wraith_w1(ctx);
    poll_incott(ctx);
}
