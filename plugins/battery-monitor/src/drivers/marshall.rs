// Marshall EMBERTON II Bluetooth speaker.
//
// The Classic pairing exposes a Fast Pair Message Stream that announces the speaker's
// current rotating LE address. The stream is only read. On LE, only the standard
// Battery Level characteristic is read, without pairing, writes, or notifications.
//
// Protocol details were checked against an Android HCI log of the Marshall Bluetooth
// app, nRF Connect, and an EMBERTON II running firmware 14.0.35.
// Fast Pair Message Stream layout: Google Fast Pair specification,
// developers.google.com/nearby/fast-pair/specifications/extensions/messagestream.

use crate::devices::PollContext;
use crate::devprops::{
    self, DEVPKEY_DEVICE_FRIENDLY_NAME, DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::drivers::ble_adverts::ensure_ble_watcher;
use crate::model::{DeviceKind, DeviceStatus};
use crate::rfcomm::{Guid, RfcommSocket};
use crate::util::{sleep_ms, tick_ms};
use crate::winrt::{self, RoThread};
use std::collections::BTreeMap;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

const MESSAGE_STREAM: Guid = Guid {
    data1: 0xdf21fe2c,
    data2: 0x2515,
    data3: 0x4fdb,
    data4: [0x88, 0x86, 0xf1, 0x2c, 0x4d, 0x67, 0x92, 0x7c],
};
const STREAM_NODE_PREFIX: &str =
    "BTHENUM\\{DF21FE2C-2515-4FDB-8886-F12C4D67927C}";
const MODEL_IDS: &[u32] = &[0x15ae46]; // EMBERTON II; other models are unverified.
const QUERY_EVERY_MS: u64 = 120_000;
const RETRY_MS: u64 = 60_000;
const STALE_MS: u64 = 360_000;
const SETTLE_MS: u64 = 2_500;
const LOOKUP_TRIES: usize = 10;

#[derive(Clone)]
struct Speaker {
    name: String,
    addr_text: String,
    addr: u64,
}

#[derive(Default)]
struct Entry {
    last_attempt: u64,
    last_ok: u64,
    percent: Option<u8>,
}

#[derive(Default)]
struct State {
    running: bool,
    entries: BTreeMap<u64, Entry>,
    pending: Vec<Speaker>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

fn find_connected_speakers() -> Vec<Speaker> {
    let mut stream_nodes = Vec::new();
    let mut candidates = Vec::new();

    for device in devprops::all_present_devices() {
        let instance = &device.instance_id;
        if instance
            .get(..STREAM_NODE_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(STREAM_NODE_PREFIX))
        {
            stream_nodes.push(instance.clone());
            continue;
        }

        if !instance
            .get(..12)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("BTHENUM\\DEV_"))
        {
            continue;
        }

        let Some(hex) = instance.get(12..24) else {
            continue;
        };
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(addr) = u64::from_str_radix(hex, 16) else {
            continue;
        };
        if addr == 0 {
            continue;
        }

        let connected = device
            .property(&DEVPKEY_DEVICE_IS_CONNECTED)
            .is_some_and(|(kind, value)| kind == 0x11 && value.first() == Some(&0xff));
        if !connected {
            continue;
        }

        let name = if device
            .property(&DEVPKEY_DEVICE_FRIENDLY_NAME)
            .is_some_and(|(kind, _)| kind == 0x12)
        {
            device.string_property(&DEVPKEY_DEVICE_FRIENDLY_NAME)
        } else {
            None
        };
        let Some(name) = name else {
            continue;
        };
        if !name.to_lowercase().starts_with("emberton") {
            continue;
        }

        candidates.push(Speaker {
            name,
            addr_text: hex.to_ascii_uppercase(),
            addr,
        });
    }

    candidates
        .into_iter()
        .filter(|speaker| {
            let suffix = format!("&{}_", speaker.addr_text);
            stream_nodes.iter().any(|node| node.contains(&suffix))
        })
        .collect()
}

#[derive(Default)]
struct StreamInfo {
    model_id: Option<u32>,
    le_address: Option<u64>,
}

// Consume complete Fast Pair messages. Leave a partial message for the next socket read.
fn parse_stream(data: &[u8], info: &mut StreamInfo) -> usize {
    let mut pos = 0;
    while data.len().saturating_sub(pos) >= 4 {
        let Some(header) = data.get(pos..pos + 4) else {
            break;
        };
        let length = (usize::from(header[2]) << 8) | usize::from(header[3]);
        let end = pos + 4 + length;
        let Some(payload) = data.get(pos + 4..end) else {
            break;
        };

        if header[0] == 0x03 && header[1] == 0x01 && length == 3 {
            if let (Some(&a), Some(&b), Some(&c)) =
                (payload.first(), payload.get(1), payload.get(2))
            {
                info.model_id = Some((u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c));
            }
        } else if header[0] == 0x03 && header[1] == 0x02 && length == 6 {
            let address = payload
                .iter()
                .fold(0_u64, |value, &byte| (value << 8) | u64::from(byte));
            info.le_address = (address != 0).then_some(address);
        }

        pos = end;
    }
    pos
}

// The speaker sends both messages without a request. Nothing is written to the socket.
fn read_stream_info(addr: u64) -> Option<StreamInfo> {
    let mut socket =
        RfcommSocket::connect_uuid(addr, MESSAGE_STREAM, Duration::from_millis(3_000))?;
    let deadline = tick_ms().saturating_add(2_000);
    let mut info = StreamInfo::default();
    let mut buffered = Vec::new();

    while (info.model_id.is_none() || info.le_address.is_none()) && buffered.len() < 4_096 {
        let now = tick_ms();
        if now >= deadline {
            break;
        }

        let mut chunk = [0_u8; 512];
        let Some(count) =
            socket.recv_timeout(&mut chunk, Duration::from_millis(deadline - now))
        else {
            break;
        };
        if count == 0 {
            break;
        }
        if let Some(bytes) = chunk.get(..count) {
            buffered.extend_from_slice(bytes);
        } else {
            break;
        }

        let used = parse_stream(&buffered, &mut info);
        buffered.drain(..used);
    }

    (info.model_id.is_some() && info.le_address.is_some()).then_some(info)
}

// The address is random and may not be known to Windows until the passive watcher
// hears an advertisement. The first value after connecting may be a placeholder 100%.
fn read_battery_level(address: u64, random_address: bool, settle: bool) -> Option<u8> {
    let _ro_thread = RoThread::new()?;
    let mut device = None;

    for attempt in 0..LOOKUP_TRIES {
        if attempt != 0 {
            sleep_ms(500);
        }
        device = winrt::open_ble_device(
            address,
            Some(random_address),
            false,
            Duration::from_millis(5_000),
        );
        if device.is_some() {
            break;
        }
    }

    let device = device?;
    let level = (|| {
        let service = winrt::find_service(
            &device,
            winrt::Guid::bluetooth(0x180f),
            true,
            false,
            false,
            Duration::from_millis(15_000),
        )?;

        let result = (|| {
            let characteristic = winrt::find_characteristic(
                &service,
                winrt::Guid::bluetooth(0x2a19),
                true,
                false,
                Duration::from_millis(10_000),
            )?;

            let read_once = || {
                winrt::read_characteristic(&characteristic, Duration::from_millis(8_000))
                    .and_then(|value| value.first().copied())
                    .filter(|&value| value <= 100)
            };

            let first = read_once()?;
            if settle {
                sleep_ms(SETTLE_MS);
                read_once()
            } else {
                Some(first)
            }
        })();

        service.close();
        result
    })();

    device.close();
    level
}

pub fn read_le_battery_level(
    address: u64,
    random_address: bool,
    settle: bool,
) -> Option<u8> {
    read_battery_level(address, random_address, settle)
}

fn query_pending() {
    let speakers = {
        let mut guard = state().lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut guard.pending)
    };

    for speaker in speakers {
        let level = read_stream_info(speaker.addr).and_then(|info| {
            let model_id = info.model_id?;
            let le_address = info.le_address?;
            MODEL_IDS
                .contains(&model_id)
                .then(|| read_battery_level(le_address, true, true))
                .flatten()
        });

        if let Some(percent) = level {
            let mut guard = state().lock().unwrap_or_else(|p| p.into_inner());
            let entry = guard.entries.entry(speaker.addr).or_default();
            entry.percent = Some(percent);
            entry.last_ok = tick_ms();
        }
    }
}

pub fn poll_marshall(ctx: &mut PollContext) {
    let speakers = find_connected_speakers();
    if speakers.is_empty() {
        return;
    }

    let mut first_receiver = None;
    {
        let now = tick_ms();
        let mut guard = state().lock().unwrap_or_else(|p| p.into_inner());
        if !guard.running {
            let mut due = Vec::new();
            let mut is_first = false;

            for speaker in &speakers {
                let entry = guard.entries.entry(speaker.addr).or_default();
                let wait = if entry.last_ok != 0 && entry.last_ok >= entry.last_attempt {
                    QUERY_EVERY_MS
                } else {
                    RETRY_MS
                };
                if entry.last_attempt != 0
                    && now.wrapping_sub(entry.last_attempt) < wait
                {
                    continue;
                }

                is_first |= entry.last_attempt == 0;
                entry.last_attempt = now;
                due.push(speaker.clone());
            }

            if !due.is_empty() {
                // The shared watcher is started on the poll thread.
                let _ = ensure_ble_watcher();
                guard.pending = due;

                let (sender, receiver) = mpsc::channel();
                if std::thread::Builder::new()
                    .spawn(move || {
                        let _ = std::panic::catch_unwind(query_pending);
                        let mut guard = state().lock().unwrap_or_else(|p| p.into_inner());
                        guard.running = false;
                        let _ = sender.send(());
                    })
                    .is_ok()
                {
                    guard.running = true;
                    if is_first {
                        first_receiver = Some(receiver);
                    }
                }
            }
        }
    }

    if let Some(receiver) = first_receiver {
        // One absolute four-second wait for the first query batch.
        let _ = receiver.recv_timeout(Duration::from_millis(4_000));
    }

    let guard = state().lock().unwrap_or_else(|p| p.into_inner());
    let now = tick_ms();
    for speaker in speakers {
        let Some(entry) = guard.entries.get(&speaker.addr) else {
            continue;
        };
        if entry.last_ok == 0 || now.wrapping_sub(entry.last_ok) >= STALE_MS {
            continue;
        }

        let key = format!("marshall:{}", speaker.addr_text);
        let mut status =
            DeviceStatus::new(&key, &speaker.name, "Bluetooth", DeviceKind::Speaker);
        status.percent = entry.percent;
        status.grace_sec = 600;
        ctx.out.push(status);
    }
}
