// ATK N9 Pro and first-generation N9 Ultra use a 9600 8N1 virtual COM port.
// Protocol from ATK HUB's "n9-pro" model; the N9 Ultra IDs and serial settings
// are documented at github.com/wushuai0802/myfinder-device-battery.
// Havit devices with VID 3206 may use the same protocol, but some require an
// encrypted handshake. They are included only if they answer the plain request.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::devices::PollContext;
use crate::devprops::{devices_of_class, GUID_DEVCLASS_PORTS};
use crate::model::{DeviceKind, DeviceStatus};
use crate::serial::{Serial, Settings};
use crate::util::{clamp100, hex4, tick_ms};

#[derive(Clone, Copy)]
struct Model {
    vid: u16,
    pid: u16,
    name: &'static str,
    wired: bool,
}

const MODELS: [Model; 7] = [
    Model { vid: 0x373B, pid: 0x11CB, name: "ATK N9 Pro", wired: false },
    Model { vid: 0x373B, pid: 0x11CA, name: "ATK N9 Pro", wired: true },
    Model { vid: 0x373B, pid: 0x1204, name: "ATK N9 Ultra", wired: false },
    Model { vid: 0x373B, pid: 0x1203, name: "ATK N9 Ultra", wired: true },
    Model { vid: 0x3206, pid: 0x0861, name: "Fuxi-H6", wired: false },
    Model { vid: 0x3206, pid: 0x0871, name: "Edge Wireless", wired: false },
    Model { vid: 0x3206, pid: 0x0881, name: "H898 Wireless", wired: false },
];

#[derive(Default)]
struct Pace {
    misses: u32,
    next_ask: u64,
}

static PACES: OnceLock<Mutex<HashMap<u16, Pace>>> = OnceLock::new();

fn paces() -> &'static Mutex<HashMap<u16, Pace>> {
    PACES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn find_ports() -> Vec<(String, Model)> {
    let mut ports = Vec::new();
    for device in devices_of_class(&GUID_DEVCLASS_PORTS, true) {
        let id = device.instance_id.to_ascii_uppercase();
        let mut matched = None;
        for model in MODELS {
            let needle = format!("VID_{}&PID_{}", hex4(model.vid), hex4(model.pid));
            if id.contains(&needle) {
                matched = Some(model);
            }
        }
        if let (Some(port), Some(model)) = (device.port_name, matched) {
            ports.push((port, model));
        }
    }
    ports
}

// Sends one 64-byte command and returns the data of the first matching frame.
// Unsolicited frames are discarded one complete frame at a time.
fn command(port: &Serial, cmd: u8, sub: u8) -> Option<Vec<u8>> {
    let mut frame = [0u8; 64];
    frame[0] = 2;
    frame[1] = cmd;
    frame[2] = sub;
    if !port.write_all(&frame) {
        return None;
    }

    let mut buffer = Vec::new();
    let end = tick_ms().saturating_add(800);
    while tick_ms() < end {
        let mut chunk = [0u8; 128];
        let count = port.read(&mut chunk)?;
        buffer.extend_from_slice(chunk.get(..count)?);

        while buffer.len() >= 64 {
            if buffer.get(1) == Some(&cmd) && buffer.get(2) == Some(&sub) {
                return buffer.get(3..64).map(<[u8]>::to_vec);
            }
            buffer.drain(..64);
        }
    }
    None
}

pub fn poll_atk_serial(ctx: &mut PollContext) {
    for (port_name, model) in find_ports() {
        let unproven = model.vid != 0x373B;
        if ctx.is_claimed(model.vid, model.pid) {
            continue;
        }
        if unproven {
            let guard = paces().lock().unwrap_or_else(|p| p.into_inner());
            if guard.get(&model.pid).is_some_and(|pace| tick_ms() < pace.next_ask) {
                continue;
            }
        }

        let settings = Settings {
            baud_rate: 9600,
            read_interval_ms: 50,
            read_multiplier_ms: 0,
            read_constant_ms: 300,
            write_constant_ms: 300,
            set_dtr_rts: true,
        };
        let Some(port) = Serial::open(&port_name, settings) else {
            continue; // The ATK app may hold the port.
        };

        let status_data = command(&port, 0x00, 0x04);
        let connected_byte = status_data.as_ref().and_then(|data| data.get(1)).copied();
        if connected_byte.is_none() || (unproven && connected_byte.is_some_and(|byte| byte > 1)) {
            if unproven {
                let mut guard = paces().lock().unwrap_or_else(|p| p.into_inner());
                let pace = guard.entry(model.pid).or_default();
                pace.misses = pace.misses.saturating_add(1);
                if pace.misses >= 5 {
                    pace.next_ask = tick_ms().saturating_add(10 * 60 * 1000);
                }
            }
            continue;
        }

        paces().lock().unwrap_or_else(|p| p.into_inner()).remove(&model.pid);

        let key = if unproven {
            format!("serial:{}:{}", hex4(model.vid), hex4(model.pid))
        } else {
            format!("atk-serial:{}", hex4(model.pid))
        };
        let via = if model.wired { "USB cable" } else { "2.4 GHz receiver" };
        let mut status = DeviceStatus::new(&key, model.name, via, DeviceKind::Headset);
        status.connected = connected_byte == Some(1);

        if status.connected {
            if let Some(battery_data) = command(&port, 0x00, 0x03) {
                if let Some(&battery_byte) = battery_data.get(1) {
                    status.percent = Some(clamp100(i32::from(battery_byte & 0x7F)));
                    status.charging = battery_byte & 0x80 != 0;
                }
            }
        }
        ctx.add(status, model.vid, model.pid);
    }
}
