// SteelSeries wireless headsets and mice (VID 1038).
// Headset protocols follow github.com/Sapd/HeadsetControl; mouse protocols follow
// github.com/flozz/rivalcfg. Aerox models were cross-checked against
// github.com/yurtemre7/steel-mouse. The spare battery of the Nova Pro Wireless: PeriControl, checked with a real one.
use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, hex4, map_to_100, tick_ms};

fn write_read(dev: &HidDev, request: &[u8], timeout_ms: u32) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(request, 500) {
        return None;
    }
    dev.read(timeout_ms).filter(|reply| !reply.is_empty())
}

fn headset(pid: u16, name: &str) -> DeviceStatus {
    DeviceStatus::new(
        &format!("steelseries:{}", hex4(pid)),
        name,
        "2.4 GHz receiver",
        DeviceKind::Headset,
    )
}

// Arctis 1 / 1 Xbox / 7X: 06 12 -> [2] == 01 offline, [3] percent.
fn arctis1(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    let reply = write_read(dev, &[0x06, 0x12], 1000)?;
    let state = *reply.get(2)?;
    let level = *reply.get(3)?;
    let mut status = headset(pid, "SteelSeries Arctis 1 Wireless");
    status.connected = state != 0x01;
    if status.connected {
        status.percent = Some(clamp100(i32::from(level)));
    }
    Some(status)
}

// Arctis 7 / 7 2019 / Pro 2019: 06 18 -> [2] percent.
fn arctis7(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    let reply = write_read(dev, &[0x06, 0x18], 1000)?;
    let level = *reply.get(2)?;
    let name = if pid == 0x1252 {
        "SteelSeries Arctis Pro"
    } else {
        "SteelSeries Arctis 7"
    };
    let mut status = headset(pid, name);
    status.percent = Some(clamp100(i32::from(level)));
    status.connected = level != 0;
    Some(status)
}

// Arctis 9: 00 20 -> [3] raw (0x64..0x9A), [4] == 01 charging.
fn arctis9(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    let reply = write_read(dev, &[0x00, 0x20], 1000)?;
    let raw = *reply.get(3)?;
    let charge = *reply.get(4)?;
    let mut status = headset(pid, "SteelSeries Arctis 9");
    status.percent = Some(map_to_100(i32::from(raw), 0x64, 0x9A));
    status.charging = charge == 0x01;
    Some(status)
}

// Interface 0 has unnumbered reports on Windows. Put 41 AA or 40 AA behind report ID 0,
// then try the numbered form in case a firmware uses numbered reports.
fn arctis_pro_cmd(dev: &HidDev, command: u8) -> Option<Vec<u8>> {
    if let Some(reply) = write_read(dev, &[0x00, command, 0xAA], 1000) {
        return Some(reply);
    }
    write_read(dev, &[command, 0xAA], 1000)
}

// 41 AA -> [0] == 02 offline (04 online); 40 AA -> [0] level 0..4.
fn arctis_pro_wireless(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    let reply = arctis_pro_cmd(dev, 0x41)?;
    let mut status = headset(pid, "SteelSeries Arctis Pro Wireless");
    status.connected = *reply.first()? != 0x02;
    if status.connected {
        if let Some(level) = arctis_pro_cmd(dev, 0x40)
            .and_then(|reply| reply.first().copied())
            .filter(|level| *level <= 4)
        {
            status.percent = Some(map_to_100(i32::from(level), 0, 4));
        }
    }
    Some(status)
}

const NOVA_PRO: &str = "SteelSeries Arctis Nova Pro Wireless";

// 06 B0 -> [15] status (01 offline, 02 charging, 08 online), [6] level 0..8 of the headset, [7] level 0..8 of the
// battery that charges in the base station. The first answer can be an old one, so the last of them counts.
fn nova_pro_reply(dev: &HidDev) -> Option<Vec<u8>> {
    dev.flush();
    if !dev.write(&[0x06, 0xB0], 500) {
        return None;
    }
    let mut last = None;
    let mut end = tick_ms().saturating_add(1000);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return last;
        }
        // (it also tells on its own when something changes)
        let Some(reply) = dev.read(left as u32) else { return last };
        if reply.len() >= 16 && reply[0] == 0x06 && reply[1] == 0xB0 {
            if last.is_some() {
                return Some(reply);
            }
            last = Some(reply);
            end = tick_ms().saturating_add(150);
        }
    }
}

fn nova_pro_headset(reply: &[u8], pid: u16) -> DeviceStatus {
    let mut status = headset(pid, NOVA_PRO);
    status.connected = reply[15] != 0x01;
    status.charging = reply[15] == 0x02;
    if status.connected {
        status.percent = Some(map_to_100(i32::from(reply[6]), 0, 8));
    }
    status
}

// A device of its own: it has a level also while the headset is off, and can have its own icon. The station charges
// it until it is full. 0 is taken as no battery in it.
fn nova_pro_spare(reply: &[u8], pid: u16) -> Option<DeviceStatus> {
    let level = reply[7];
    if !(1..=8).contains(&level) {
        return None;
    }
    let mut status = DeviceStatus::new(
        &format!("steelseries:{}:spare", hex4(pid)),
        &tf!("{0}: spare battery", NOVA_PRO),
        "Base station",
        DeviceKind::Headset,
    );
    status.percent = Some(map_to_100(i32::from(level), 0, 8));
    status.full = level == 8;
    status.charging = !status.full;
    Some(status)
}

fn poll_nova_pro(ctx: &mut PollContext) {
    // 12E5 is another Nova Pro Wireless base station ID; untested.
    for pid in [0x12E0u16, 0x12E5, 0x225D] {
        if ctx.is_claimed(0x1038, pid) {
            continue;
        }
        let mut colls = ctx.find(0x1038, pid, iface4).into_iter().cloned().collect::<Vec<_>>();
        // The one that answers first; the interface has two.
        colls.sort_by_key(|c| c.page != 0xFFC0);
        for coll in colls {
            let Some(reply) = HidDev::open(&coll).and_then(|dev| nova_pro_reply(&dev)) else {
                continue;
            };
            crate::reader::info(
                &format!("Nova Pro {}", hex4(pid)),
                &format!("headset {}/8, spare {}/8, state {:02X}", reply[6], reply[7], reply[15]),
            );
            ctx.add(nova_pro_headset(&reply, pid), 0x1038, pid);
            if let Some(spare) = nova_pro_spare(&reply, pid) {
                ctx.add(spare, 0x1038, pid);
            }
            break;
        }
    }
}

// Nova family: 00 B0 -> a model-specific status block.
fn nova_family(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    let reply = write_read(dev, &[0x00, 0xB0], 1000)?;
    if reply.len() < 7 {
        return None;
    }
    let mut status;
    if [0x220E, 0x2212, 0x2216, 0x2236].contains(&pid) {
        status = headset(pid, "SteelSeries Arctis 7+");
        status.connected = reply[1] != 0x01;
        status.percent = Some(map_to_100(i32::from(reply[2]), 0, 4));
        status.charging = reply[3] == 0x01;
    } else if [0x2269, 0x226D, 0x2232, 0x2253, 0x2255, 0x2264].contains(&pid) {
        // 2255 and 2264 have the same reply per Linux-Arctis-Manager and
        // Arctis-Sound-Manager. Reading 2264 is untested.
        let name = if pid == 0x2232 {
            "SteelSeries Arctis Nova 5"
        } else if [0x2253, 0x2255, 0x2264].contains(&pid) {
            "SteelSeries Arctis Nova 5X"
        } else {
            "SteelSeries Arctis Nova 3P Wireless"
        };
        status = headset(pid, name);
        status.connected = reply[1] != 0x02;
        status.percent = Some(clamp100(i32::from(reply[3])));
        status.charging = reply[4] == 0x01;
    } else if pid == 0x230A || pid == 0x2317 {
        // Use the lowest level among buds that are out of the case.
        let name = if pid == 0x2317 {
            "SteelSeries Arctis GameBuds X"
        } else {
            "SteelSeries Arctis GameBuds"
        };
        status = headset(pid, name);
        let mut level = None;
        if reply[3] == 0x03 {
            level = Some(reply[5]);
        }
        if reply[4] == 0x03 {
            level = Some(level.map_or(reply[6], |left: u8| left.min(reply[6])));
        }
        status.connected = level.is_some();
        status.percent = level.map(|value| clamp100(i32::from(value)));
    } else {
        let discrete = [0x2202, 0x2206, 0x220A, 0x223A, 0x227A, 0x22A4].contains(&pid);
        status = headset(pid, "SteelSeries Arctis Nova 7");
        status.connected = reply[3] != 0x00;
        status.charging = reply[3] == 0x01 || reply[3] == 0x02;
        status.percent = Some(if discrete {
            map_to_100(i32::from(reply[2]), 0, 4)
        } else {
            clamp100(i32::from(reply[2]))
        });
    }
    if !status.connected {
        status.percent = None;
    }
    Some(status)
}

fn mouse(pid: u16, name: &str, wired: bool) -> DeviceStatus {
    DeviceStatus::new(
        &format!("steelseries:{}", hex4(pid)),
        name,
        if wired {
            "USB cable"
        } else {
            "2.4 GHz receiver"
        },
        DeviceKind::Mouse,
    )
}

// GG shares this interface. Resend every 100 ms for up to one second, skipping
// unrelated replies. 40 FF means the receiver cannot reach the mouse.
fn query_echo(dev: &HidDev, command: u8, min_len: usize) -> Option<Vec<u8>> {
    dev.flush();
    let start = tick_ms();
    let end = start.saturating_add(1000);
    let mut resend = start;
    loop {
        let now = tick_ms();
        if now >= end {
            return None;
        }
        if now >= resend {
            if !dev.write(&[0x00, command], 500) {
                return None;
            }
            resend = now.saturating_add(100);
        }
        let wait = resend.min(end).saturating_sub(now);
        if wait == 0 {
            continue;
        }
        if let Some(reply) = dev.read(wait as u32) {
            if reply.len() >= min_len && reply.first() == Some(&command) {
                return Some(reply);
            }
            if reply.first() == Some(&0x40) && reply.get(1) == Some(&0xFF) {
                return None;
            }
        }
    }
}

struct AeroxModel {
    pid: u16,
    receiver_pid: u16,
    name: &'static str,
    wired: bool,
    percent: bool,
}

const AEROX: &[AeroxModel] = &[
    AeroxModel { pid: 0x1838, receiver_pid: 0x1838, name: "SteelSeries Aerox 3 Wireless", wired: false, percent: false },
    AeroxModel { pid: 0x183A, receiver_pid: 0x1838, name: "SteelSeries Aerox 3 Wireless", wired: true, percent: false },
    AeroxModel { pid: 0x1878, receiver_pid: 0x1878, name: "SteelSeries Aerox 3 Wireless CS2 Dragon Lore Edition", wired: false, percent: false },
    AeroxModel { pid: 0x187A, receiver_pid: 0x1878, name: "SteelSeries Aerox 3 Wireless CS2 Dragon Lore Edition", wired: true, percent: false },
    AeroxModel { pid: 0x1890, receiver_pid: 0x1890, name: "SteelSeries Aerox 3 Wireless Gen 2", wired: false, percent: true },
    AeroxModel { pid: 0x1892, receiver_pid: 0x1890, name: "SteelSeries Aerox 3 Wireless Gen 2", wired: true, percent: true },
    AeroxModel { pid: 0x1852, receiver_pid: 0x1852, name: "SteelSeries Aerox 5 Wireless", wired: false, percent: false },
    AeroxModel { pid: 0x1854, receiver_pid: 0x1852, name: "SteelSeries Aerox 5 Wireless", wired: true, percent: false },
    AeroxModel { pid: 0x185C, receiver_pid: 0x185C, name: "SteelSeries Aerox 5 Wireless Destiny 2 Lightfall Edition", wired: false, percent: false },
    AeroxModel { pid: 0x185E, receiver_pid: 0x185C, name: "SteelSeries Aerox 5 Wireless Destiny 2 Lightfall Edition", wired: true, percent: false },
    AeroxModel { pid: 0x1858, receiver_pid: 0x1858, name: "SteelSeries Aerox 9 Wireless", wired: false, percent: false },
    AeroxModel { pid: 0x185A, receiver_pid: 0x1858, name: "SteelSeries Aerox 9 Wireless", wired: true, percent: false },
    AeroxModel { pid: 0x1874, receiver_pid: 0x1874, name: "SteelSeries Aerox 9 Wireless WOW Edition", wired: false, percent: false },
    AeroxModel { pid: 0x1840, receiver_pid: 0x1840, name: "SteelSeries Prime Wireless", wired: false, percent: false },
    AeroxModel { pid: 0x1842, receiver_pid: 0x1840, name: "SteelSeries Prime Wireless", wired: true, percent: false },
    AeroxModel { pid: 0x1848, receiver_pid: 0x1848, name: "SteelSeries Prime Mini Wireless", wired: false, percent: false },
    AeroxModel { pid: 0x184A, receiver_pid: 0x1848, name: "SteelSeries Prime Mini Wireless", wired: true, percent: false },
    AeroxModel { pid: 0x1860, receiver_pid: 0x1860, name: "SteelSeries Aerox 5 Wireless Diablo IV Edition", wired: false, percent: false },
];

// Interface 3: 92 on the cable, D2 through the receiver. The receiver command
// carries the 0x40 flag. An off or sleeping mouse is omitted for the grace period.
fn aerox(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    let model = AEROX.iter().find(|model| model.pid == pid)?;
    let command = if model.wired { 0x92 } else { 0xD2 };
    let reply = query_echo(dev, command, if model.percent { 3 } else { 2 })?;
    let value = *reply.get(1)?;
    if model.percent && value > 0x02 {
        return None;
    }
    let off = if model.percent {
        !model.wired && value == 0x00 && reply.get(2) == Some(&0x00)
    } else {
        value & 0x7F == 0
    };
    if off {
        return None;
    }

    let mut status = mouse(pid, model.name, model.wired);
    status.key = format!("steelseries:{}", hex4(model.receiver_pid));
    status.grace_sec = 1800;
    if model.percent {
        status.charging = value != 0x00;
        status.percent = reply.get(2).copied().filter(|level| *level <= 100);
    } else if value & 0x7F <= 21 {
        status.percent = Some(((value & 0x7F) - 1) * 5);
        status.charging = value & 0x80 != 0;
    }
    Some(status)
}

// Rival 3 Wireless (+ Gen 2), Rival 650: AA 01 -> [0] percent, [2] charging.
fn rival(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    let reply = write_read(dev, &[0x00, 0xAA, 0x01], 300)?;
    let level = *reply.first()?;
    let charge = *reply.get(2)?;
    let rival650 = pid == 0x172B || pid == 0x1726;
    let name = if rival650 {
        "SteelSeries Rival 650 Wireless"
    } else if pid == 0x1872 {
        "SteelSeries Rival 3 Wireless Gen 2"
    } else {
        "SteelSeries Rival 3 Wireless"
    };
    let mut status = mouse(pid, name, pid == 0x172B);
    if rival650 {
        status.key = "steelseries:172B".to_string();
    }
    status.percent = Some(clamp100(i32::from(level)));
    status.charging = charge != 0;
    Some(status)
}

// Rival Pro UWB: 92 -> 92 00 <mouse percent> <flag> <spare percent>.
// Protocol from github.com/flozz/rivalcfg/pull/294.
fn rival_pro(dev: &HidDev, pid: u16) -> Option<DeviceStatus> {
    dev.flush();
    if !dev.write(&[0x00, 0x92], 500) {
        return None;
    }
    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left as u32)?;
        if reply.len() < 3 {
            return None;
        }
        if reply.first() == Some(&0x92) && reply.get(1) == Some(&0x00) {
            let level = *reply.get(2)?;
            if level > 100 {
                return None;
            }
            let mut status = mouse(pid, "SteelSeries Rival Pro", false);
            status.via = "UWB base station".to_string();
            status.percent = Some(level);
            return Some(status);
        }
    }
}

fn page_ff43(coll: &HidColl) -> bool {
    coll.page == 0xFF43 && coll.usage == 0x0202
}

fn page_ffc0(coll: &HidColl) -> bool {
    coll.page == 0xFFC0 && coll.usage == 0x0001
}

fn iface0(coll: &HidColl) -> bool {
    coll.iface == 0 && coll.out_len > 0
}

fn iface2(coll: &HidColl) -> bool {
    coll.iface == 2 && coll.out_len > 0
}

fn iface3(coll: &HidColl) -> bool {
    coll.iface == 3 && coll.out_len > 0
}

fn iface4(coll: &HidColl) -> bool {
    coll.iface == 4 && coll.out_len > 0
}

struct Model {
    pids: &'static [u16],
    accept: fn(&HidColl) -> bool,
    poll: fn(&HidDev, u16) -> Option<DeviceStatus>,
}

const MODELS: &[Model] = &[
    Model { pids: &[0x12B3, 0x12B6, 0x12D7], accept: page_ff43, poll: arctis1 },
    Model { pids: &[0x1260, 0x12AD, 0x1252], accept: page_ff43, poll: arctis7 },
    Model { pids: &[0x12C2], accept: iface0, poll: arctis9 },
    Model { pids: &[0x1290], accept: iface0, poll: arctis_pro_wireless },
    Model {
        pids: &[
            0x220E, 0x2212, 0x2216, 0x2236, 0x2269, 0x226D, 0x2232, 0x2253,
            0x230A, 0x2317, 0x2202, 0x22A1, 0x227E, 0x2206, 0x2258, 0x229E,
            0x22AD, 0x223A, 0x22A9, 0x227A, 0x22A4, 0x22A5, 0x220A, 0x22A7,
            0x2264, 0x2255, 0x22AB,
        ],
        accept: page_ffc0,
        poll: nova_family,
    },
    Model { pids: &[0x1830, 0x1872], accept: iface3, poll: rival },
    Model { pids: &[0x172B, 0x1726], accept: iface0, poll: rival },
    Model { pids: &[0x1880], accept: iface2, poll: rival_pro },
];

pub fn poll_steelseries(ctx: &mut PollContext) {
    poll_nova_pro(ctx);
    for (vid, pid) in ctx.products(0x1038) {
        let model = MODELS.iter().find(|model| model.pids.contains(&pid));
        let (accept, poll): (fn(&HidColl) -> bool, fn(&HidDev, u16) -> Option<DeviceStatus>) =
            if let Some(model) = model {
                (model.accept, model.poll)
            } else if AEROX.iter().any(|model| model.pid == pid) {
                (iface3, aerox)
            } else {
                continue;
            };

        let collections = ctx
            .find(vid, pid, accept)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        for coll in collections {
            let Some(dev) = HidDev::open(&coll) else {
                continue;
            };
            let Some(status) = poll(&dev, pid) else {
                continue;
            };

            // Cable and receiver products share one entry; prefer the cable.
            if let Some(index) = ctx.out.iter().position(|other| other.key == status.key) {
                if status.via == "USB cable" {
                    ctx.out[index] = status;
                    ctx.out[index].vid = vid;
                }
                ctx.claim(vid, pid);
            } else {
                ctx.add(status, vid, pid);
            }
            break;
        }
    }
}
