// Sony PlayStation wireless headsets whose 2.4 GHz dongles push an eight-byte B0 status report.
// Protocol: HeadsetControl (lib/devices/sony_pulse_3d.hpp) for PULSE 3D;
// hid-playstation-headset for Gold and Platinum.
// The Gold collection and reports were checked on a CUHYA-0080.
//
// B0 VV CC LL FF .. 11 00: LL is 0..100, or 0x80 while charging;
// FF bit 0x08 means the headset is connected.
//
// The dongle pushes reports only when something changes. Windows drops reports received
// without an open handle, so a thread holds each collection open. At startup it reads
// the current B0 input report once over the control pipe. Nothing is sent.

use std::sync::{Mutex, OnceLock};
use std::thread;

use crate::devices::PollContext;
use crate::hid::{HidColl, HidDev};
use crate::model::{DeviceKind, DeviceStatus};
use crate::util::{sleep_ms, tick_ms};

struct Model {
    vid: u16,
    pid: u16,
    key: &'static str,
    name: &'static str,
    unproven: bool,
}

const MODELS: [Model; 5] = [
    Model { vid: 0x054C, pid: 0x0D5E, key: "sony:pulse3d", name: "Sony PULSE 3D", unproven: false },
    Model { vid: 0x12BA, pid: 0x0035, key: "sony:gold-wireless", name: "Sony Gold Wireless", unproven: false },
    Model { vid: 0x12BA, pid: 0x0050, key: "sony:platinum-wireless", name: "Sony Platinum Wireless", unproven: false },
    // INZONE dongles show the PULSE 3D collections; their hardware is untested.
    Model { vid: 0x054C, pid: 0x0E4C, key: "sony:inzone-h9-ps", name: "Sony INZONE H9 / H7", unproven: true },
    Model { vid: 0x054C, pid: 0x0EC0, key: "sony:inzone-h5-ps", name: "Sony INZONE H5", unproven: true },
];

struct Slot {
    have_status: bool,
    level: Option<u8>,
    charging: bool,
    connected: bool,
    path: Vec<u16>,
    generation: u32,
    seen: u64,
}

impl Slot {
    fn new(generation: u32) -> Self {
        Self {
            have_status: false,
            level: None,
            charging: false,
            connected: true,
            path: Vec::new(),
            generation,
            seen: 0,
        }
    }
}

static SLOTS: OnceLock<Mutex<[Slot; 5]>> = OnceLock::new();

fn slots() -> &'static Mutex<[Slot; 5]> {
    SLOTS.get_or_init(|| Mutex::new(std::array::from_fn(|_| Slot::new(0))))
}

fn remember(i: usize, report: &[u8]) {
    if report.len() < 8 || report.first() != Some(&0xB0) {
        return;
    }
    let (Some(&level), Some(&flags)) = (report.get(3), report.get(4)) else {
        return;
    };

    let mut slots = slots().lock().unwrap_or_else(|p| p.into_inner());
    let slot = &mut slots[i];
    slot.have_status = true;
    slot.connected = (flags & 0x08) != 0;
    slot.charging = level == 0x80;
    if level <= 100 {
        slot.level = Some(level); // Charging reports have no level; retain the last one.
    }
}

fn wanted(i: usize, generation: u32) -> bool {
    let slots = slots().lock().unwrap_or_else(|p| p.into_inner());
    let slot = &slots[i];
    slot.generation == generation
        && !slot.path.is_empty()
        && tick_ms().wrapping_sub(slot.seen) < 120_000
}

fn listen(i: usize, generation: u32, coll: HidColl) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(dev) = HidDev::open_read_only(&coll) {
            if let Some(report) = dev.get_input(0xB0) {
                remember(i, &report);
            }
            let mut fails = 0;
            while fails < 10 && wanted(i, generation) {
                let started = tick_ms();
                if let Some(report) = dev.read(2_000) {
                    fails = 0;
                    remember(i, &report);
                } else if tick_ms().wrapping_sub(started) < 1_000 {
                    // An immediate failure means the handle is dead.
                    fails += 1;
                    sleep_ms(500);
                } else {
                    fails = 0;
                }
            }
        }
    }));

    let mut slots = slots().lock().unwrap_or_else(|p| p.into_inner());
    if slots[i].generation == generation {
        slots[i].path.clear();
    }
}

fn ensure_listener(i: usize, coll: &HidColl) {
    let generation = {
        let mut slots = slots().lock().unwrap_or_else(|p| p.into_inner());
        let slot = &mut slots[i];
        slot.seen = tick_ms();
        if slot.path == coll.path {
            return;
        }
        slot.generation = slot.generation.wrapping_add(1);
        slot.path = coll.path.clone();
        slot.generation
    };

    let coll = coll.clone();
    if thread::Builder::new()
        .spawn(move || listen(i, generation, coll))
        .is_err()
    {
        let mut slots = slots().lock().unwrap_or_else(|p| p.into_inner());
        if slots[i].generation == generation {
            slots[i].path.clear();
        }
    }
}

fn stop_listener(i: usize, forget: bool) {
    let mut slots = slots().lock().unwrap_or_else(|p| p.into_inner());
    slots[i].path.clear();
    if forget {
        let generation = slots[i].generation;
        slots[i] = Slot::new(generation);
    }
}

pub fn poll_sony_pulse3d(ctx: &mut PollContext) {
    for (i, model) in MODELS.iter().enumerate() {
        if ctx.is_claimed(model.vid, model.pid) {
            stop_listener(i, false);
            continue;
        }

        let colls = ctx
            .find(model.vid, model.pid, |coll| {
                coll.page == 0xFF01 && coll.usage == 0x0020 && coll.in_len >= 8
            })
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let Some(coll) = colls.first() else {
            stop_listener(i, true);
            continue;
        };

        ensure_listener(i, coll);

        let mut status = DeviceStatus::new(
            model.key,
            model.name,
            "Wireless adapter",
            DeviceKind::Headset,
        );
        {
            let slots = slots().lock().unwrap_or_else(|p| p.into_inner());
            let slot = &slots[i];
            if model.unproven && !slot.have_status {
                continue;
            }
            status.connected = slot.connected;
            status.percent = slot.level;
            status.charging = slot.charging;
        }
        status.grace_sec = 3_600; // A battery step arrives about once an hour.
        status.vid = 0x054C; // PlayStation colour, including the licensed 12BA dongles.
        ctx.add(status, model.vid, model.pid);
    }
}
