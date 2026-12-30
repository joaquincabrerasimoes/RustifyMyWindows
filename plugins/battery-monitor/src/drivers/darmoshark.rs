// OGM Wireless Nordic battery query: https://owlnest.waizowl.com/
// Darmoshark M3 and M3S Telink protocol reference:
// https://github.com/Barba2k2/darmoshark-m3-configurator/blob/main/PROTOCOL.md

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{hex4, tick_ms};

const TELINK_VID: u16 = 0x248A;
const FEATURE: u8 = 0x51;
const BOND: u8 = 0x03;
const IDENTIFY: u8 = 0x06;
const RECEIVER_TIMEOUT_MS: u64 = 1000;
const FIRST_ATTEMPT_MS: u64 = 300;
const QUERY_TIMEOUT_MS: u64 = 500;

const NRF_VID: u16 = 0x1915;
const NRF_RECEIVER: u16 = 0x0723;
const NRF_FRAME: usize = 64;
const NRF_SUM: u8 = 0xA1;
const NRF_TIMEOUT_MS: u64 = 600;

struct Model {
    receiver: u16,
    mouse: u16,
    name: &'static str,
}

const MODELS: [Model; 2] = [
    Model {
        receiver: 0xFF30,
        mouse: 0xFF12,
        name: "Darmoshark M3",
    },
    Model {
        receiver: 0xFF31,
        mouse: 0xFF18,
        name: "Darmoshark M3S",
    },
];

fn read_id(reply: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from(*reply.get(offset)?) | (u16::from(*reply.get(offset + 1)?) << 8))
}

fn query(device: &HidDev, opcode: u8, receiver_deadline: u64) -> Option<Vec<u8>> {
    let start = tick_ms();
    if start >= receiver_deadline {
        return None;
    }
    let deadline = receiver_deadline.min(start + QUERY_TIMEOUT_MS);

    device.flush();
    if tick_ms() >= deadline || !device.set_feature(&[FEATURE, opcode]) {
        return None;
    }

    loop {
        let now = tick_ms();
        if now >= deadline {
            return None;
        }
        let wait_ms = 20_u64.min(deadline - now) as u32;
        if let Some(input) = device.read(wait_ms) {
            if input.get(0..3) == Some(&[0x54, 0xE4, 2][..]) {
                return None;
            }
        }
        if tick_ms() >= deadline {
            return None;
        }
        if let Some(reply) = device.get_feature(FEATURE) {
            if reply.len() >= 12
                && reply.first() == Some(&FEATURE)
                && reply.get(1) == Some(&opcode)
            {
                return (tick_ms() < deadline).then_some(reply);
            }
        }
    }
}

fn read_battery(device: &HidDev, mouse: u16, deadline: u64) -> Option<u8> {
    // The bond query replaces any previous battery reply in the receiver's feature buffer.
    let bond = query(device, BOND, deadline)?;
    if read_id(&bond, 3) != Some(TELINK_VID)
        || read_id(&bond, 5) != Some(mouse)
        || bond.get(7) == Some(&0)
    {
        return None;
    }

    let identify = query(device, IDENTIFY, deadline)?;
    if identify.get(2) != Some(&1)
        || read_id(&identify, 4) != Some(TELINK_VID)
        || read_id(&identify, 6) != Some(mouse)
    {
        return None;
    }
    identify.get(11).copied().filter(|&percent| percent <= 100)
}

fn poll_model(ctx: &mut PollContext, model: &Model) {
    if ctx.is_claimed(TELINK_VID, model.receiver) {
        return;
    }
    let collections = ctx
        .find(TELINK_VID, model.receiver, |c| {
            c.iface == 1
                && c.page == 0x008C
                && c.usage == 1
                && c.in_len == 33
                && c.out_len == 33
                && c.feat_len == 1001
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        let deadline = tick_ms() + RECEIVER_TIMEOUT_MS;
        let Some(device) = HidDev::open(&coll) else {
            continue;
        };

        // Leave time to reread the bond and retry an unanswered first battery request.
        let first_deadline = deadline.min(tick_ms() + FIRST_ATTEMPT_MS);
        let mut percent = read_battery(&device, model.mouse, first_deadline);
        if percent.is_none() && tick_ms() < deadline {
            percent = read_battery(&device, model.mouse, deadline);
        }
        let Some(percent) = percent else {
            continue;
        };

        let key = ctx.stable_key(&format!("darmoshark:{}", hex4(model.receiver)));
        let mut status =
            DeviceStatus::new(&key, model.name, "2.4 GHz receiver", DeviceKind::Mouse);
        status.percent = Some(percent);
        ctx.add(status, TELINK_VID, model.receiver);
        return;
    }
}

pub fn poll_darmoshark(ctx: &mut PollContext) {
    for model in &MODELS {
        poll_model(ctx, model);
    }
}

// M3S Pro on the Nordic 1K receiver: verified on hardware. A 64-byte frame
// sums to 0xA1 modulo 256. M3 Pro Max replies with 0x8E instead of 0x8C.
fn nrf_checksum(frame: &[u8]) -> u8 {
    let sum = frame
        .iter()
        .take(NRF_FRAME - 1)
        .fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    NRF_SUM.wrapping_sub(sum)
}

struct NrfReading {
    percent: u8,
    charging: bool,
    reply_type: u8,
}

fn nrf_read_battery(device: &HidDev, op: u8) -> Option<NrfReading> {
    // 0x41 queries a receiver; 0x01 queries the M3 PRO cable. The cable reply
    // has not been observed to carry the trailing checksum.
    let mut request = vec![0_u8; NRF_FRAME + 1];
    request[1] = op;
    request[3] = 0x81;
    request[4] = 0x01;
    request[NRF_FRAME] = nrf_checksum(&request[1..]);

    device.flush();
    if !device.write(&request, 500) {
        return None;
    }

    let deadline = tick_ms() + NRF_TIMEOUT_MS;
    loop {
        let now = tick_ms();
        if now >= deadline {
            return None;
        }
        let wait_ms = 100_u64.min(deadline - now) as u32;
        let Some(reply) = device.read(wait_ms) else {
            continue;
        };
        if reply.len() < NRF_FRAME
            || reply.first() != Some(&op)
            || reply.get(3) != Some(&0x01)
        {
            continue;
        }
        let Some(&reply_type) = reply.get(2) else {
            continue;
        };
        if reply_type != 0x8C && !(op == 0x41 && reply_type == 0x8E) {
            continue;
        }
        if op == 0x41 && reply.get(NRF_FRAME - 1) != Some(&nrf_checksum(&reply)) {
            continue;
        }
        let Some(&percent) = reply.get(6) else {
            continue;
        };
        if percent > 100 || (op == 0x01 && percent == 0) {
            continue;
        }
        return Some(NrfReading {
            percent,
            charging: reply.get(5).copied().unwrap_or(0) != 0,
            reply_type,
        });
    }
}

// One Launcher request uses report ID 0 and a 64-byte payload. Its checksum
// and reply echo rule match the Keychron Launcher protocol.
fn launcher_query(device: &HidDev, command: u8) -> Option<Vec<u8>> {
    let mut payload = vec![0_u8; NRF_FRAME];
    payload[0] = command;
    payload[2] = 0x81;
    payload[3] = 0x01;
    payload[NRF_FRAME - 1] = nrf_checksum(&payload);

    let mut request = Vec::with_capacity(NRF_FRAME + 1);
    request.push(0);
    request.extend_from_slice(&payload);

    device.flush();
    if !device.write(&request, 500) {
        return None;
    }

    let deadline = tick_ms() + NRF_TIMEOUT_MS;
    loop {
        let now = tick_ms();
        if now >= deadline {
            return None;
        }
        let wait_ms = 100_u64.min(deadline - now) as u32;
        let Some(raw_reply) = device.read(wait_ms) else {
            continue;
        };
        if raw_reply.len() < 13 {
            continue;
        }
        // Read normally removes report ID 0. Normalize a reply that still has it.
        let offset = usize::from(
            raw_reply.len() == NRF_FRAME + 1 && raw_reply.first() == Some(&0),
        );
        let end = raw_reply.len().min(offset + NRF_FRAME);
        let Some(reply) = raw_reply.get(offset..end) else {
            continue;
        };
        if reply.first() == Some(&command) && reply.get(3) == Some(&0x01) {
            return Some(reply.to_vec());
        }
    }
}

// Try the Nordic layout first, then the Keychron 4K layout. The 8K tags
// 0x3434 and 0x362D are not decoded by this reader.
pub fn launcher_read_battery(coll: &HidColl) -> Option<(u8, bool)> {
    let device = HidDev::open(coll)?;

    if let Some(reply) = launcher_query(&device, 0x41) {
        if reply.len() >= NRF_FRAME
            && reply.get(2) == Some(&0x8C)
            && reply.get(3) == Some(&0x01)
            && reply.get(NRF_FRAME - 1) == Some(&nrf_checksum(&reply))
        {
            if let Some(&percent) = reply.get(6) {
                if percent <= 100 {
                    return Some((percent, false));
                }
            }
        }
    }

    let probe = launcher_query(&device, 0x01)?;
    let tag = read_id(&probe, 6)?;
    if tag == 0x3434 || tag == 0x362D {
        return None;
    }
    let reply = launcher_query(&device, 0x41)?;
    let percent = *reply.get(6)?;
    if !(1..=100).contains(&percent) {
        return None;
    }
    Some((percent, *reply.get(5)? != 0))
}

pub fn darmoshark_nrf_query(coll: &HidColl) -> Option<u8> {
    let device = HidDev::open(coll)?;
    // Charging has not been verified on the receivers using this query.
    Some(nrf_read_battery(&device, 0x41)?.percent)
}

pub fn poll_darmoshark_nrf(ctx: &mut PollContext) {
    // The M3 PRO cable is queried first and claims its receiver entries.
    for (pid, op, m3pro) in [
        (0x072D_u16, 0x01_u8, true),
        (NRF_RECEIVER, 0x41, false),
        (0x0725, 0x41, true),
        (0x0734, 0x41, true),
    ] {
        if ctx.is_claimed(NRF_VID, pid) {
            continue;
        }
        let collections = ctx
            .find(NRF_VID, pid, |c| {
                (pid != NRF_RECEIVER || c.iface == 3)
                    && c.page == 0xFF0A
                    && c.usage == 1
                    && c.in_len == 65
                    && c.out_len == 65
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        for coll in collections {
            let Some(device) = HidDev::open(&coll) else {
                continue;
            };
            let Some(reading) = nrf_read_battery(&device, op) else {
                continue;
            };
            let m3_pro_max = !m3pro && reading.reply_type == 0x8E;
            let key = if m3pro {
                "darmoshark:m3pro".to_string()
            } else {
                format!("darmoshark:{}:{}", hex4(NRF_VID), hex4(NRF_RECEIVER))
            };
            let name = if m3pro {
                "Darmoshark M3 PRO"
            } else if m3_pro_max {
                "Darmoshark M3 Pro Max"
            } else {
                "Darmoshark M3S Pro"
            };
            let via = if op == 0x01 {
                "USB cable"
            } else {
                "2.4 GHz receiver"
            };
            let mut status = DeviceStatus::new(&key, name, via, DeviceKind::Mouse);
            status.percent = Some(reading.percent);
            status.charging = m3pro && reading.charging;
            status.grace_sec = if m3pro { 1800 } else { 0 };
            ctx.add(status, NRF_VID, pid);
            if op == 0x01 {
                ctx.claim(NRF_VID, 0x0725);
                ctx.claim(NRF_VID, 0x0734);
            }
            break;
        }
    }
}

pub fn poll_waizowl_ogm(ctx: &mut PollContext) {
    // Owlnest uses the same Nordic query. Probe only its vendor collection.
    const OGM: u16 = 0x0727;
    if ctx.is_claimed(NRF_VID, OGM) {
        return;
    }
    let collections = ctx
        .find(NRF_VID, OGM, |c| {
            c.iface == 3
                && c.page == 0xFF0A
                && c.usage == 1
                && c.in_len == 65
                && c.out_len == 65
        })
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    for coll in collections {
        let Some(device) = HidDev::open(&coll) else {
            continue;
        };
        let Some(reading) = nrf_read_battery(&device, 0x41) else {
            continue;
        };
        let key = format!("waizowl:{}:{}", hex4(NRF_VID), hex4(OGM));
        let mut status = DeviceStatus::new(
            &key,
            "WAIZOWL OGM Wireless",
            "2.4 GHz receiver",
            DeviceKind::Mouse,
        );
        status.percent = Some(reading.percent);
        ctx.add(status, NRF_VID, OGM);
        return;
    }
}
