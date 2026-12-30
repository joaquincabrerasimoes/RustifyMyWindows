// AJAZZ AJ200 / AJ200P receivers, the SONiX FEFC keyboard receiver,
// AULA F99 MAX, and VGN Dragonfly Turbo mice. Untested here.
//
// AJ200P protocol: OpenMouse mouse-protocol
// docs/ajazz-aj200p.md and src/ajazz/aj200p.ts. Hardware checked there
// on the ED1C receiver only.
//
// SONiX FEFC protocol: HaloBattery, MIT, providers/aula.py. Recovered
// from AULA HUB and confirmed on an F87 Pro V2C.
//
// AULA F99 MAX and VGN Turbo protocols: MyFinder,
// github.com/wushuai0802/myfinder-device-battery, issue #1158 and
// engine/providers/vgn_kc2.py respectively.

use crate::devices::PollContext;
use crate::hid::{self, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{ask_hid, hex4, hid_frame};

pub fn poll_ajazz_aj200p(ctx: &mut PollContext) {
    const VID: u16 = 0x363C;
    const RECEIVERS: [u16; 14] = [
        0xED00, 0xED05, 0xED08, 0xED0A, 0xED0C, 0xED1C, 0xED1E, 0xED26,
        0xFC08, 0xFC0A, 0xFC0C, 0xFC1C, 0xFC1E, 0xFC26,
    ];

    for pid in RECEIVERS {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |c| {
                c.page == 0xFFA0 && c.usage == 0x0002 && c.in_len == 128 && c.out_len == 128
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(first) = colls.first() else {
            continue;
        };

        let name = hid::hid_product(first);
        let mut s = DeviceStatus::new(
            &format!("aj200p:{}", hex4(pid)),
            if name.is_empty() { "AJAZZ AJ200 mouse" } else { &name },
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        s.grace_sec = 1800;
        s.connected = false;

        for c in &colls {
            let Some(d) = HidDev::open(c) else {
                continue;
            };
            if ask_hid(&d, &[0x0B, 0x13, 0x00], 500, true, |r| {
                if r.len() < 21
                    || !matches!(r.first().copied(), Some(0x0A | 0x0B))
                    || r.get(1) != Some(&0x13)
                    || !r.get(2).is_some_and(|v| *v >= 18)
                    || r.get(3) != Some(&0x00)
                {
                    return false;
                }
                let Some(level @ 1..=100) = r.get(18).copied() else {
                    return false;
                };
                s.percent = Some(level);
                s.charging = r.get(20) != Some(&1) && r.get(17) == Some(&1);
                s.connected = true;
                true
            }) {
                break;
            }
        }
        ctx.add(s, VID, pid);
    }
}

pub fn poll_sonix_fefc(ctx: &mut PollContext) {
    const VID: u16 = 0x0C45;
    const PID: u16 = 0xFEFC;
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls = ctx
        .find(VID, PID, |c| {
            c.page == 0xFF80 && c.usage == 0x0001 && c.in_len == 33 && c.out_len == 33
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for c in &colls {
        let Some(d) = HidDev::open(c) else {
            continue;
        };
        let mut level = None;
        let mut accept = |r: &[u8]| {
            if r.len() <= 25 || r.first() != Some(&0x55) || r.get(1) != Some(&0x10) {
                return false;
            }
            let Some(value @ 1..=100) = r.get(25).copied() else {
                return false;
            };
            level = Some(value);
            true
        };
        if !ask_hid(&d, &[0x00, 0xAA, 0x10], 750, true, &mut accept)
            && !ask_hid(&d, &[0x00, 0xAA, 0x10], 750, true, &mut accept)
        {
            continue;
        }

        let name = hid::hid_product(c);
        let lower = name.to_lowercase();
        let generic = name.is_empty()
            || lower.contains("2.4g")
            || lower.contains("dongle")
            || lower.contains("receiver");
        let mut s = DeviceStatus::new(
            "aula-hub:fefc",
            if generic { "Wireless keyboard" } else { &name },
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        s.percent = level;
        s.grace_sec = 1800;
        ctx.add(s, VID, PID);
        return;
    }
}

fn query_aula_f99_max(d: &HidDev, level: &mut Option<u8>, charging: &mut bool) -> bool {
    let got_battery = ask_hid(
        d,
        &hid_frame(&[0x00, 0xAA, 0x10, 0x18, 0x00, 0x00, 0x00, 0x00], 33),
        750,
        true,
        |r| {
            if r.len() != 32
                || r.get(0..4) != Some(&[0x55, 0x10, 0x18, 0x00][..])
                || r.get(12..16) != Some(&[0x45, 0x0C, 0x0A, 0x80][..])
                || !r.get(26).is_some_and(|v| *v <= 1)
            {
                return false;
            }
            let Some(value @ 1..=100) = r.get(25).copied() else {
                return false;
            };
            *level = Some(value);
            *charging = r.get(26) == Some(&1);
            true
        },
    );
    if !got_battery {
        return false;
    }
    ask_hid(
        d,
        &hid_frame(&[0x00, 0xAA, 0x10, 0x18, 0x18, 0x00, 0x00, 0x01], 33),
        750,
        true,
        |r| {
            r.len() == 32
                && r.get(0..7) == Some(&[0x55, 0x10, 0x18, 0x18, 0x00, 0x00, 0x01][..])
        },
    )
}

pub fn poll_aula_f99_max(ctx: &mut PollContext) {
    const VID: u16 = 0x05AC;
    const PID: u16 = 0x024F;
    if ctx.is_claimed(VID, PID) {
        return;
    }
    let colls = ctx
        .find(VID, PID, |c| {
            c.iface == 3
                && c.page == 0xFF60
                && c.usage == 0x0061
                && c.in_len == 33
                && c.out_len == 33
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for c in &colls {
        if hid::hid_product(c).to_lowercase() != "f99 max dongle" {
            continue;
        }
        let Some(d) = HidDev::open(c) else {
            continue;
        };
        let mut level = None;
        let mut charging = false;
        // The first request can go unanswered while the wireless link wakes.
        // Retry the entire two-frame exchange once.
        if !query_aula_f99_max(&d, &mut level, &mut charging)
            && !query_aula_f99_max(&d, &mut level, &mut charging)
        {
            continue;
        }

        let mut s = DeviceStatus::new(
            &format!("aula-f99max:{}:{}", hex4(VID), hex4(PID)),
            "AULA F99 MAX",
            "2.4 GHz receiver",
            DeviceKind::Keyboard,
        );
        s.percent = level;
        s.charging = charging;
        s.grace_sec = 1800;
        ctx.add(s, VID, PID);
        return;
    }
}

pub fn poll_vgn_turbo(ctx: &mut PollContext) {
    const VID: u16 = 0x391D;
    const MICE: [(u16, &str); 9] = [
        (0x1A20, "VGN Dragonfly 3 Turbo"),
        (0x1A21, "VGN Dragonfly 3 Turbo+"),
        (0x1A22, "VGN Dragonfly F1 V5 Turbo"),
        (0x1A23, "VGN Dragonfly F1 V5 Turbo+"),
        (0x1A35, "VGN Dragonfly 3 MINI Turbo"),
        (0x1A36, "VGN Dragonfly 3 MINI Turbo+"),
        (0x1A3B, "VGN Dragonfly F1 V5 Air Turbo"),
        (0x1A3C, "VGN Dragonfly F1 V5 Air Turbo+"),
        (0x1A3E, "VGN Dragonfly 3 RT+"),
    ];

    for (pid, name) in MICE {
        if ctx.is_claimed(VID, pid) {
            continue;
        }
        let colls = ctx
            .find(VID, pid, |c| {
                c.page == 0xFFC1 && c.usage == 0x0001 && c.in_len == 64 && c.out_len == 64
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(first) = colls.first() else {
            continue;
        };
        let Some(d) = HidDev::open(first) else {
            continue;
        };

        let mut s = DeviceStatus::new(
            &format!("vgn:{}", hex4(pid)),
            name,
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        s.grace_sec = 1800;
        s.connected = false;
        ask_hid(&d, &[0xB3, 0x06], 600, true, |r| {
            if r.len() < 21 || r.first() != Some(&0xB4) || r.get(1) != Some(&0x06) {
                return false;
            }
            let Some(level @ 1..=100) = r.get(20).copied().map(|v| v & 0x7F) else {
                return false;
            };
            s.percent = Some(level);
            s.connected = true;
            true
        });
        ctx.add(s, VID, pid);
    }
}
