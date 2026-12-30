// Corsair wireless headsets, mice and keyboards (VID 1B1C).
// Void family battery protocol: github.com/Sapd/HeadsetControl.
// Bragi slot routing: github.com/ckb-next/ckb-next, usb_bragi.c and keymap.c.
// Compx protocol reference: HeyOkay/HaloBattery protocol documentation.

use crate::devices::PollContext;
use crate::hid::{self, HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{clamp100, guess_kind, hex4, tick_ms};

const VOID_PIDS: &[u16] = &[
    0x1B1C, 0x1B27, 0x0A14, 0x0A16, 0x0A17, 0x0A1D, 0x0A1A, 0x1B2A, 0x1B23,
    0x1B29, 0x0A55, 0x0A51, 0x0A52, 0x0A38, 0x0A4F, 0x0A2B, 0x0A75, 0x0A56,
];

// 2B22 is listed for the mouse on its own USB cable; it was untested there.
// 1BDC and 1BA6 are Slipstream receivers using the same unnumbered GET.
const BRAGI_PIDS: &[u16] = &[
    0x2A08, 0x2A02, 0x0A97, 0x0A64, 0x0A62, 0x0A3E, 0x0A3D, 0x2B00, 0x2B22,
    0x1BDC, 0x1BA6,
];

const COMPX_MODELS: &[(u16, &str)] = &[
    (0x2B2A, "Corsair Sabre V2 Pro Ultralight"),
    (0x2B34, "Corsair Sabre v2 PRO WIRELESS MG"), // Device request #2563, untested.
    (0x2B35, "Corsair Sabre v2 PRO WIRELESS CF"), // Device request, untested.
    (0x2B28, "Corsair Sabre v2 Pro Ultralight"),  // Device request, untested.
];

const PAIRED_MODELS: &[(u16, &str, DeviceKind)] = &[
    (0x1B7E, "Corsair Dark Core RGB Pro SE", DeviceKind::Mouse),
];

const PROP_CHILDREN: u8 = 0x36;

fn poll_void(c: &HidColl) -> Option<DeviceStatus> {
    let dev = HidDev::open(c)?;
    dev.flush();
    if !dev.write(&[0xC9, 0x64], 500) {
        return None;
    }

    let end = tick_ms().saturating_add(1000);
    let left = end.saturating_sub(tick_ms());
    if left == 0 {
        return None;
    }
    let reply = dev.read(left.min(u32::MAX as u64) as u32)?;
    if reply.len() < 5 {
        return None;
    }

    let state = *reply.get(4)?;
    let mut name = hid::hid_product(c);
    if name.is_empty() {
        name = "Corsair wireless headset".to_string();
    }
    let mut status = DeviceStatus::new(
        &format!("corsair:{}", hex4(c.pid)),
        &name,
        "2.4 GHz receiver",
        DeviceKind::Headset,
    );
    status.connected = state != 0;
    status.charging = state == 4 || state == 5;
    if state == 1 || state == 2 || status.charging {
        status.percent = Some(clamp100(i32::from(*reply.get(2)? & 0x7F)));
    }
    Some(status)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BragiMode {
    Unknown,
    Prefixed,
    Plain,
}

struct Bragi {
    dev: HidDev,
    numbered: bool,
    mode: BragiMode,
}

impl Bragi {
    fn open(c: &HidColl) -> Option<Self> {
        Some(Self {
            dev: HidDev::open(c)?,
            numbered: c.out_len == 64,
            mode: BragiMode::Unknown,
        })
    }

    fn get(&mut self, target: u8, property: u8, timeout_ms: u32) -> Option<u32> {
        if self.mode != BragiMode::Plain {
            if let Some(value) = self.get_framed(false, target, property, timeout_ms) {
                self.mode = BragiMode::Prefixed;
                return Some(value);
            }
        }
        if self.mode == BragiMode::Prefixed {
            return None;
        }
        let value = self.get_framed(true, target, property, timeout_ms)?;
        self.mode = BragiMode::Plain;
        Some(value)
    }

    fn get_framed(
        &self,
        plain: bool,
        target: u8,
        property: u8,
        timeout_ms: u32,
    ) -> Option<u32> {
        let request: &[u8] = if plain {
            &[0x00, target, 0x02, property]
        } else if self.numbered {
            &[0x02, target, 0x02, property]
        } else {
            &[0x00, 0x02, target, 0x02, property]
        };

        self.dev.flush();
        if !self.dev.write(request, 500) {
            return None;
        }

        let source = target & 0x07;
        let offset = if plain { 0 } else { 1 };
        let end = tick_ms().saturating_add(u64::from(timeout_ms));
        loop {
            let left = end.saturating_sub(tick_ms());
            if left == 0 {
                return None;
            }
            let reply = self.dev.read(left.min(u32::MAX as u64) as u32)?;
            if reply.len() < offset + 7 {
                continue;
            }
            if reply.get(offset + 1) != Some(&0x02)
                || reply.get(offset) != Some(&source)
            {
                continue;
            }
            if reply.get(offset + 2) != Some(&0x00) {
                return None;
            }
            let bytes = [
                *reply.get(offset + 3)?,
                *reply.get(offset + 4)?,
                *reply.get(offset + 5)?,
                *reply.get(offset + 6)?,
            ];
            return Some(u32::from_le_bytes(bytes));
        }
    }
}

fn is_headset_pid(pid: u32) -> bool {
    matches!(pid >> 8, 0x0A | 0x2A)
}

// Property 36 names connected receiver children. If it supplies no child bits,
// ask children 1–3. Ask target 08 last.
fn targets(have_bits: bool, bits: u32) -> Vec<u8> {
    let mut result = Vec::new();
    for child in 1..=7 {
        if if have_bits {
            (bits >> child) & 1 != 0
        } else {
            child <= 3
        } {
            result.push(0x08 | child as u8);
        }
    }
    result.push(0x08);
    result
}

fn compx_checksum(bytes: &[u8]) -> u8 {
    let sum: u32 = bytes.iter().take(16).map(|&byte| u32::from(byte)).sum();
    0x55u8.wrapping_sub(sum as u8)
}

fn compx_query(dev: &HidDev, command: u8) -> Option<Vec<u8>> {
    let mut request = vec![0u8; 17];
    request[0] = 0x08;
    request[1] = command;
    request[16] = compx_checksum(&request);

    dev.flush();
    if !dev.write(&request, 500) {
        return None;
    }

    let end = tick_ms().saturating_add(500);
    loop {
        let left = end.saturating_sub(tick_ms());
        if left == 0 {
            return None;
        }
        let reply = dev.read(left.min(u32::MAX as u64) as u32)?;
        if reply.len() < 17 {
            return None;
        }
        if reply.get(0) == Some(&0x08)
            && reply.get(1) == Some(&command)
            && reply.get(16) == Some(&compx_checksum(&reply))
        {
            return Some(reply);
        }
    }
}

fn poll_compx(
    ctx: &mut PollContext,
    coll: &HidColl,
    vid: u16,
    pid: u16,
    name: &str,
) -> bool {
    let Some(dev) = HidDev::open(coll) else {
        return false;
    };

    let mut status = DeviceStatus::new(
        &format!("corsair:{}", hex4(pid)),
        name,
        "2.4 GHz receiver",
        DeviceKind::Mouse,
    );
    let mut answered = false;

    // Check whether the mouse is connected to the receiver.
    if let Some(reply) = compx_query(&dev, 0x03) {
        answered = true;
        status.connected = reply.get(6).is_some_and(|&byte| byte != 0);
    }

    // If command 03 is unsupported, try the battery query directly.
    if !answered || status.connected {
        if let Some(reply) = compx_query(&dev, 0x04) {
            answered = true;
            status.connected = true;
            if let Some(&percent) = reply.get(6) {
                if percent <= 100 {
                    status.percent = Some(percent);
                }
            }
            status.charging = reply.get(7).is_some_and(|&byte| byte != 0);
            if let (Some(&high), Some(&low)) = (reply.get(8), reply.get(9)) {
                status.millivolts = (u16::from(high) << 8) | u16::from(low);
            }
        } else if answered && status.connected {
            // The receiver reports the mouse online, but the battery query failed.
            status.asleep = true;
        }
    }

    if !answered {
        return false;
    }
    if !status.connected {
        ctx.claim(vid, pid);
        return true;
    }

    status.grace_sec = 1800;
    ctx.add(status, vid, pid);
    true
}

pub fn poll_corsair(ctx: &mut PollContext) {
    for (vid, pid) in ctx.products(0x1B1C) {
        if VOID_PIDS.contains(&pid) {
            let colls: Vec<HidColl> = ctx
                .find(vid, pid, |coll| {
                    (coll.page == 0xFFC5 || coll.page == 0xFF00) && coll.out_len > 0
                })
                .into_iter()
                .cloned()
                .collect();
            for coll in &colls {
                if let Some(status) = poll_void(coll) {
                    ctx.add(status, vid, pid);
                    break;
                }
            }
            continue;
        }

        if let Some((_, name)) = COMPX_MODELS
            .iter()
            .find(|(model_pid, _)| *model_pid == pid)
        {
            let colls: Vec<HidColl> = ctx
                .find(vid, pid, |coll| {
                    coll.page == 0xFF02
                        && coll.usage == 0x0002
                        && coll.out_len >= 17
                        && coll.in_len >= 17
                })
                .into_iter()
                .cloned()
                .collect();
            for coll in &colls {
                if poll_compx(ctx, coll, vid, pid, name) {
                    break;
                }
            }
            continue;
        }

        let known_bragi = BRAGI_PIDS.contains(&pid);
        let colls: Vec<HidColl> = ctx
            .find(vid, pid, |coll| {
                let sizes = (coll.out_len == 64 || coll.out_len == 65)
                    && (coll.in_len == 64 || coll.in_len == 65);
                sizes
                    && (coll.page == 0xFF42
                        || (known_bragi && coll.page >= 0xFF00)
                        || (known_bragi && coll.iface == 4))
            })
            .into_iter()
            .cloned()
            .collect();

        for coll in &colls {
            let Some(mut bragi) = Bragi::open(coll) else {
                continue;
            };
            let mut any = false;
            let product = hid::hid_product(coll);

            // Paired devices behind a receiver first, then the device itself.
            let bits = bragi.get(0x08, PROP_CHILDREN, 300);
            let have_bits = bits.is_some_and(|value| value & 0xFE != 0);
            for target in targets(have_bits, bits.unwrap_or(0)) {
                if target == 0x08 && any {
                    break;
                }

                let mut level = bragi.get(target, 0x0F, 300);
                for _ in 0..2 {
                    if !matches!(level, Some(0) | Some(1001..)) {
                        break;
                    }
                    level = bragi.get(target, 0x0F, 300);
                }
                let Some(level) = level.filter(|&value| value <= 1000) else {
                    continue;
                };

                let name = if product.is_empty() {
                    "Corsair wireless device"
                } else {
                    &product
                };
                let mut status = DeviceStatus::new(
                    &format!("corsair:{}:{}", hex4(pid), target),
                    name,
                    if target == 0x08 {
                        "USB / Bluetooth"
                    } else {
                        "Corsair receiver"
                    },
                    guess_kind(name),
                );

                // A receiver names itself, not the paired device. Property 12
                // supplies the paired device's product ID without switching modes.
                let mut other_device = false;
                let receiver = product.is_empty() || product.contains("Receiver");
                if target != 0x08 {
                    if let Some(dev_pid) = bragi
                        .get(target, 0x12, 300)
                        .filter(|&value| value != 0)
                    {
                        if let Some((_, paired_name, paired_kind)) = PAIRED_MODELS
                            .iter()
                            .find(|(model_pid, _, _)| u32::from(*model_pid) == dev_pid)
                        {
                            status.name = (*paired_name).to_string();
                            status.kind = *paired_kind;
                        } else if is_headset_pid(dev_pid) {
                            status.kind = DeviceKind::Headset;
                            if receiver {
                                status.name = "Corsair wireless headset".to_string();
                            }
                        } else {
                            other_device = true;
                            if receiver {
                                status.name = "Corsair wireless device".to_string();
                            }
                            if status.kind == DeviceKind::Headset {
                                status.kind = DeviceKind::Other;
                            }
                        }
                    }
                }

                // A mouse or keyboard behind a headset receiver cannot be
                // classified from that receiver's own collections alone.
                let headset_receiver = pid >> 8 == 0x0A;
                if status.kind == DeviceKind::Other && headset_receiver && !other_device {
                    status.kind = DeviceKind::Headset;
                }
                if status.kind == DeviceKind::Other && !(headset_receiver && other_device) {
                    status.kind = hid::kind_from_collections(&ctx.colls, vid, pid);
                }
                if other_device && receiver && status.kind == DeviceKind::Mouse {
                    status.name = "Corsair wireless mouse".to_string();
                }
                if other_device && receiver && status.kind == DeviceKind::Keyboard {
                    status.name = "Corsair wireless keyboard".to_string();
                }

                status.percent = Some(clamp100(((level + 5) / 10) as i32));
                if let Some(charge) = bragi.get(target, 0x10, 300) {
                    status.charging = charge == 1 || charge == 3;
                    status.full = charge == 3;
                }
                ctx.out.push(status);
                any = true;
            }
            if any {
                ctx.claim(vid, pid);
                break;
            }
        }
    }
}
