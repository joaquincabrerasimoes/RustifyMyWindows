// Glorious, Hitscan, G-Wolves and WLMouse wireless mice use the same supplier
// protocol. G-Wolves calls it "XVI"; its other models use Kysona instead.
// Request: feature report ID 0, 65 bytes including the report ID,
// with bytes [3]=02 [4]=02 [6]=83.
// Reply: [1]=status, [4]=02, [6]=83, [7]=charging, [8]=percent.
// A1 = awake, A4 = asleep, A0 = waking up.
// Protocol sources: github.com/ikajdan/glorious-indicator,
// github.com/louis4craft/glorious-ctl, control.hitscan.com,
// mouse.xyz/Config/env-models.json, gm.wlmouse.gg/Config/env-models.json.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, guess_kind, hex4, sleep_ms};

// Names and cable IDs come from mouse.xyz/Config/env-models.json.
// 33E4:3854 is shared by many models and has no specific name.
pub fn gwolves_model_name(pid: u16) -> Option<&'static str> {
    Some(match pid {
        0x3808 | 0x3817 => "G-Wolves HTM Plus",
        0x6808 | 0x6817 => "G-Wolves HSK Pro 2.0",
        0x5608 | 0x5617 | 0x5618 | 0x5619 => "G-Wolves HTXU",
        0x3608 | 0x3617 | 0x3619 => "G-Wolves Fenrir Pro",
        0x3908 | 0x3917 => "G-Wolves VUK",
        0x7904 | 0x7913 => "G-Wolves HT-S2",
        0x3708 | 0x3717 => "G-Wolves Fenrir Max",
        0x5308 | 0x5317 => "G-Wolves HTS Ultra",
        0x7704 | 0x7713 => "G-Wolves HTR",
        0x3508 | 0x3517 => "G-Wolves Fenrir",
        0x7908 | 0x7917 => "G-Wolves HT-S2 Pro",
        0x5808 | 0x5817 => "G-Wolves HSK Pro",
        0x2708 | 0x2717 | 0x2719 => "G-Wolves HTX Mini",
        0x5408 | 0x5417 | 0x5418 | 0x5419 => "G-Wolves HTS Plus",
        0x5708 | 0x5717 => "G-Wolves HTX",
        0x5908 | 0x5917 => "G-Wolves HSK Plus",
        0x7204 | 0x7203 => "G-Wolves HSK Lite",
        0x7708 | 0x7717 => "G-Wolves HTR Pro",
        0x5804 | 0x5803 => "G-Wolves HSK Pro ACE",
        0x5404 | 0x5403 => "G-Wolves HTS Plus ACE",
        0x5704 | 0x5703 => "G-Wolves HTX ACE",
        0x5904 | 0x5903 => "G-Wolves HSK Plus ACE",
        0x4718 | 0x4719 => "G-Wolves Lycan",
        0x4219 => "G-Wolves WARG",
        0x5219 => "G-Wolves HTS Plus Pro",
        0x3519 => "G-Wolves Fenrir Asym",
        0x2619 => "G-Wolves HTX Mini Asym",
        0x1619 => "G-Wolves Fenrir Max Asym",
        0x2119 => "G-Wolves VUK Mini",
        _ => "G-Wolves wireless mouse",
    })
}

pub fn gwolves_is_cable(pid: u16) -> bool {
    matches!(
        pid,
        0x1619 | 0x2119 | 0x2619 | 0x2708 | 0x2719 | 0x3508 | 0x3519
            | 0x3608 | 0x3619 | 0x3708 | 0x3808 | 0x3908 | 0x4219
            | 0x4718 | 0x4719 | 0x5219 | 0x5308 | 0x5404 | 0x5408
            | 0x5418 | 0x5419 | 0x5608 | 0x5618 | 0x5619 | 0x5704
            | 0x5708 | 0x5804 | 0x5808 | 0x5904 | 0x5908 | 0x6808
            | 0x7204 | 0x7704 | 0x7708 | 0x7904 | 0x7908
    )
}

fn glorious_name(pid: u16) -> Option<&'static str> {
    match pid {
        0x2022 | 0x2011 => Some("Glorious Model O Wireless"),
        0x2023 | 0x2012 => Some("Glorious Model D Wireless"),
        0x2024 | 0x2013 => Some("Glorious Model O- Wireless"),
        0x2025 | 0x2014 => Some("Glorious Model D- Wireless"),
        0x2033 => Some("Glorious Model O 2 Wireless"),
        0x2034 | 0x2036 | 0x201A => Some("Glorious Model D 2 PRO"),
        _ => None, // Another brand may use the same Sinowealth chip.
    }
}

fn sinowealth_kind(all: &[HidColl], vid: u16, pid: u16, name: &str) -> DeviceKind {
    let kind = guess_kind(name);
    if kind != DeviceKind::Other {
        return kind;
    }
    let keyboards = all
        .iter()
        .filter(|c| c.vid == vid && c.pid == pid && c.page == 0x01 && c.usage == 0x06)
        .count();
    if keyboards >= 2 {
        return DeviceKind::Keyboard; // Boot and NKRO keyboard collections.
    }
    hid::kind_from_collections(all, vid, pid)
}

fn glorious_cable(pid: u16) -> bool {
    matches!(pid, 0x2011 | 0x2012 | 0x2013 | 0x2014 | 0x201A)
}

fn hitscan_name(pid: u16) -> Option<&'static str> {
    Some(match pid {
        0x0136 => "Hitscan Hyperlight X",
        0x0194 => "Hitscan Hyperlight N",
        _ => "Hitscan Hyperlight",
    })
}

fn hitscan_cable(pid: u16) -> bool {
    matches!(pid, 0x0136 | 0x0194)
}

fn wlmouse_name(_: u16) -> Option<&'static str> {
    Some("WLMouse YING")
}

fn wlmouse_cable(_: u16) -> bool {
    false
}

struct Vendor {
    vid: u16,
    key_prefix: &'static str,
    reply_delay_ms: u64,
    name: fn(u16) -> Option<&'static str>,
    is_cable: fn(u16) -> bool,
    matches: fn(&HidColl) -> bool,
}

fn any_collection(_: &HidColl) -> bool {
    true
}

fn wlmouse_collection(c: &HidColl) -> bool {
    c.pid == 0xA874 && c.page == 0xFFFF && c.usage == 0
}

const VENDORS: [Vendor; 4] = [
    Vendor {
        vid: 0x258A,
        key_prefix: "glorious:",
        reply_delay_ms: 50,
        name: glorious_name,
        is_cable: glorious_cable,
        matches: any_collection,
    },
    Vendor {
        vid: 0x3770,
        key_prefix: "hitscan:",
        reply_delay_ms: 200,
        name: hitscan_name,
        is_cable: hitscan_cable,
        matches: any_collection,
    },
    Vendor {
        vid: 0x33E4,
        key_prefix: "gwolves:",
        reply_delay_ms: 100,
        name: gwolves_model_name,
        is_cable: gwolves_is_cable,
        matches: any_collection,
    },
    Vendor {
        vid: 0x36A7,
        key_prefix: "wlmouse:",
        reply_delay_ms: 100,
        name: wlmouse_name,
        is_cable: wlmouse_cable,
        matches: wlmouse_collection,
    },
];

pub fn poll_glorious(ctx: &mut PollContext) {
    for vendor in &VENDORS {
        for (vid, pid) in ctx.products(vendor.vid) {
            let collections = ctx
                .find(vid, pid, |c| c.feat_len == 65 && (vendor.matches)(c))
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();

            for coll in collections {
                let Some(dev) = HidDev::open_feature_only(&coll) else {
                    continue;
                };

                let mut reply = None;
                for attempt in 0..2 {
                    let mut request = vec![0_u8; 65];
                    request[3] = 0x02;
                    request[4] = 0x02;
                    request[6] = 0x83;
                    if !dev.set_feature(&request) {
                        break;
                    }
                    sleep_ms(vendor.reply_delay_ms);
                    let Some(report) = dev.get_feature(0) else {
                        break;
                    };
                    if report.len() < 9 {
                        break;
                    }
                    if report.get(6) != Some(&0x83)
                        || report.get(1).is_none_or(|status| status & 0xF0 != 0xA0)
                    {
                        break;
                    }
                    if report.get(1) == Some(&0xA0) && attempt == 0 {
                        sleep_ms(400);
                        continue;
                    }
                    reply = Some(report);
                    break;
                }

                let Some(report) = reply else {
                    continue;
                };

                let (name, kind) = if let Some(known) = (vendor.name)(pid) {
                    (known.to_string(), DeviceKind::Mouse)
                } else {
                    let product = hid::hid_product(&coll);
                    let name = if product.is_empty() {
                        tr!("Wireless device").to_string()
                    } else {
                        product
                    };
                    let kind = sinowealth_kind(&ctx.colls, vid, pid, &name);
                    (name, kind)
                };
                let cable = (vendor.is_cable)(pid);
                let via = if cable {
                    "USB cable"
                } else {
                    "2.4 GHz receiver"
                };
                let key = format!("{}{}", vendor.key_prefix, hex4(pid));
                let mut status = DeviceStatus::new(&key, &name, via, kind);
                status.charging = cable || report.get(7) == Some(&0x01);
                if report.get(1) == Some(&0xA1) {
                    if let Some(&percent) = report.get(8).filter(|&&value| value <= 100) {
                        status.percent = Some(clamp100(i32::from(percent.max(1))));
                    } else {
                        status.asleep = true;
                    }
                } else {
                    status.asleep = true;
                }
                ctx.add(status, vid, pid);
                break;
            }
        }
    }
}
