//! Voicemeeter for Rusty Explorer (an exe plugin: Voicemeeter's DLL loads into this process, not
//! into Rusty Explorer).
//!
//! It provides one panel, in the volume panel or on its own (the setting `place`): every strip
//! with gain, mute, routing, device, level and the apps that play into it, and every bus. One
//! thread does all the talking with Voicemeeter, and only while the panel is open.
#![windows_subsystem = "windows"]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
#[path = "../../sdk/panel.rs"]
mod panel;
#[path = "../../sdk/win.rs"]
mod win;
mod vm;

use json::Json;
use panel::{Content, Event, Item, Opt, Slider, What};
use rpc::{Host, Plugin};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vm::{Snapshot, Vm};

const PANEL: &str = "mixer";
/// Between two readings while the panel is open.
const TICK: Duration = Duration::from_millis(50);
/// While it is closed: was Voicemeeter installed or removed?
const IDLE: Duration = Duration::from_secs(30);

enum Msg {
    Open,
    Close,
    Event(Event),
    Settings,
}

#[derive(Default)]
struct Voicemeeter {
    tx: Mutex<Option<Sender<Msg>>>,
}

fn capabilities(host: &Host) -> Json {
    let mut panels = vec![];
    if vm::installed() {
        let place = if host.setting("place").contains("own") { "taskbar" } else { "volume" };
        let mut p: Vec<(&str, Json)> = vec![("id", PANEL.into()), ("title", tr!("Voicemeeter").into()), ("glyph", "E9E9".into()), ("place", place.into()), ("pinnable", true.into())];
        // (the icons are in build.rs; without one, the glyph is what shows)
        match host.setting("icon").as_str() {
            "Faders" => {}
            "VM, without color" => p.extend([("icon", "voicemeeter.exe,1".into()), ("tint", true.into())]),
            _ => p.push(("icon", "voicemeeter.exe".into())),
        }
        panels.push(Json::obj(p));
    }
    Json::obj(vec![("panels", Json::Arr(panels))])
}

impl Plugin for Voicemeeter {
    fn initialize(&self, host: &Arc<Host>, _params: &Json) -> Result<Json, String> {
        let (tx, rx) = channel();
        *self.tx.lock().unwrap() = Some(tx);
        let h = host.clone();
        std::thread::spawn(move || work(&h, rx));
        Ok(Json::obj(vec![("capabilities", capabilities(host))]))
    }
    fn request(&self, _host: &Arc<Host>, method: &str, _params: &Json) -> Result<Json, String> {
        Err(format!("unknown method {method}"))
    }
    // (in the order they were sent)
    fn notification(&self, _host: &Arc<Host>, method: &str, params: &Json) {
        let msg = match method {
            "panel.open" => Msg::Open,
            "panel.close" => Msg::Close,
            "panel.event" => match Event::read(params) {
                Some(e) => Msg::Event(e),
                None => return,
            },
            "settings.changed" => Msg::Settings,
            _ => return,
        };
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(msg);
        }
    }
}

/// The devices to choose from, for strips and for buses. Listing them takes a while, so not at
/// every change.
#[derive(Default)]
struct Devices {
    inputs: Vec<(i32, String)>,
    outputs: Vec<(i32, String)>,
    read: Option<Instant>,
}
impl Devices {
    fn refresh(&mut self, vm: &Vm) {
        if self.read.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            *self = Devices { inputs: vm.devices(false), outputs: vm.devices(true), read: Some(Instant::now()) };
        }
    }
}

fn work(host: &Arc<Host>, rx: Receiver<Msg>) {
    let mut vm = Vm::default();
    let mut devices = Devices::default();
    let mut open = false;
    let mut installed = vm::installed();
    let mut status = String::new();
    loop {
        let msg = match rx.recv_timeout(if open { TICK } else { IDLE }) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // tell the panel what is new
        let mut tell = false;
        match msg {
            Some(Msg::Open) => {
                open = true;
                tell = true;
                devices.read = None;
            }
            Some(Msg::Close) => open = false,
            Some(Msg::Settings) => {
                host.capabilities(capabilities(host));
                tell = open;
            }
            Some(Msg::Event(e)) => {
                vm.poll();
                tell = act(host, &mut vm, e) && open;
            }
            None => {}
        }
        if !open && vm::installed() != installed {
            installed = !installed;
            host.capabilities(capabilities(host));
        }
        if open {
            tell |= vm.poll();
            if tell {
                devices.refresh(&vm);
                let c = content(vm.snapshot(), &devices, top(host));
                host.panel_update(PANEL, c);
            }
            if let Some(s) = vm.snapshot() {
                let strips = (0..s.strips.len()).map(|i| (format!("s{i}"), level_bar(vm.level(false, s.kind, i))));
                let buses = (0..s.buses.len()).map(|i| (format!("b{i}"), level_bar(vm.level(true, s.kind, i))));
                host.panel_levels(PANEL, strips.chain(buses).collect());
            }
        }
        let now = match vm.snapshot() {
            _ if !installed => tr!("Voicemeeter isn't installed").to_string(),
            Some(s) => tf!("Connected to {0}", s.kind.name()),
            None => String::new(),
        };
        if now != status {
            host.status(&now);
            status = now;
        }
    }
}

/// Highest gain of the faders.
fn top(host: &Host) -> f32 {
    match host.setting("max_gain").as_str() {
        "0 dB" => 0.0,
        "+6 dB" => 6.0,
        _ => vm::MAX_DB,
    }
}

/// Peak to a 0..1 bar with a 60 dB scale.
fn level_bar(l: f32) -> f32 {
    if l <= 0.0 { 0.0 } else { ((20.0 * l.log10() + 60.0) / 60.0).clamp(0.0, 1.0) }
}

/// "s3" is a strip, "b0" a bus: (is it a bus, which).
fn which(item: &str) -> Option<(bool, usize)> {
    let n = item.get(1..)?.parse().ok()?;
    match item.as_bytes()[0] {
        b's' => Some((false, n)),
        b'b' => Some((true, n)),
        _ => None,
    }
}

/// Does what the user asked. True when the panel has to hear of it.
fn act(host: &Host, vm: &mut Vm, e: Event) -> bool {
    match (e.event, which(&e.item)) {
        // the panel has already moved it
        (What::Slide(v), Some((bus, i))) => {
            vm.set_gain(bus, i, v);
            false
        }
        (What::Mute(on), Some((bus, i))) => {
            vm.set_mute(bus, i, on);
            true
        }
        (What::Toggle(name, on), Some((false, i))) => {
            vm.set_route(i, &name, on);
            true
        }
        (What::Choose(id), Some((bus, i))) => {
            let (ty, name) = id.split_once(':').and_then(|(t, n)| Some((t.parse().ok()?, n))).unwrap_or((vm::DEV_WDM, ""));
            vm.set_device(bus, i, ty, name);
            true
        }
        (What::Link, _) => {
            match e.item.as_str() {
                "start" => vm.start(),
                "show" => vm.command("Show"),
                "restart" => vm.command("Restart"),
                _ => {}
            }
            false
        }
        (What::Wheel(turn), _) => {
            let Some(s) = vm.snapshot() else {
                host.panel_icon(PANEL, None, tr!("Voicemeeter isn't running"));
                return false;
            };
            let b = s.kind.bus_index(&host.setting("wheel")).unwrap_or(0);
            let (name, gain) = (s.bus_name(b), s.buses.get(b).map_or(0.0, |x| x.gain));
            // (one that is already higher isn't pulled down by turning it up)
            let gain = (gain + turn).clamp(vm::MIN_DB, top(host).max(gain));
            vm.set_gain(true, b, gain);
            host.panel_icon(PANEL, None, &tf!("Voicemeeter {0}: {1} dB", name, format!("{:+.1}", gain)));
            true
        }
        _ => false,
    }
}

fn content(snap: Option<&Snapshot>, devices: &Devices, top: f32) -> Json {
    let Some(s) = snap else {
        return Content::new(tr!("Voicemeeter"))
            .message(tr!("Voicemeeter isn't running"), tr!("Start it to change its inputs and buses here, and the volume of the apps that play into them."))
            .link("start", tr!("Start Voicemeeter"))
            .json();
    };
    let names = s.kind.bus_names();
    let hardware = s.kind.layout().0;
    let fader = |gain: f32| Slider::gain(gain, vm::MIN_DB, top.max(gain));
    let device = |item: Item, bus: bool, name: &str| {
        let (list, key) = if bus { (&devices.outputs, "outputs") } else { (&devices.inputs, "inputs") };
        // (Voicemeeter says which device it is, but not through which driver)
        let ty = list.iter().filter(|d| d.1 == name).map(|d| d.0).max_by_key(|t| *t == vm::DEV_WDM);
        let chosen = ty.map_or(String::new(), |t| format!("{t}:{name}"));
        item.menu(if name.is_empty() { tr!("No device") } else { name }, key, if name.is_empty() { "none" } else { &chosen })
    };
    let mut c = Content::new(tr!("Voicemeeter")).badge(s.kind.name()).columns().tabs();
    let mut inputs = vec![];
    for (i, x) in s.strips.iter().enumerate() {
        let item = Item::new(&format!("s{i}"), &s.strip_name(i)).slider(fader(x.gain)).meter().mute(x.mute);
        let item = item.toggles(names.iter().zip(&x.routes).map(|(n, on)| (n.clone(), n.clone(), *on)).collect());
        inputs.push(if s.kind.strip_is_virtual(i) {
            let from = vm::devices_of_input(i - hardware);
            for d in from {
                c = c.note(d, &s.strip_name(i));
            }
            item.glyph("E7F5").sub(tr!("Virtual")).apps(from)
        } else {
            device(item.glyph("E720"), false, &x.device)
        });
    }
    let mut buses = vec![];
    for (i, x) in s.buses.iter().enumerate() {
        let item = Item::new(&format!("b{i}"), &s.bus_name(i)).slider(fader(x.gain)).meter().mute(x.mute);
        buses.push(if s.kind.bus_is_virtual(i) { item.glyph("E8D6").sub(tr!("Virtual")) } else { device(item.glyph("E7F5"), true, &x.device) });
    }
    c.section(tr!("Inputs"), inputs)
        .section(tr!("Buses"), buses)
        .menu("inputs", options(&devices.inputs, false))
        .menu("outputs", options(&devices.outputs, true))
        .link("show", tr!("Open Voicemeeter"))
        .link("restart", tr!("Restart its audio engine"))
        .json()
}

/// WDM devices (the recommended driver type) first, the others in a submenu for each type.
fn options(list: &[(i32, String)], bus: bool) -> Vec<Opt> {
    let of = |ty: i32| -> Vec<Opt> { list.iter().filter(|d| d.0 == ty).map(|(t, n)| Opt::new(&format!("{t}:{n}"), n)).collect() };
    let mut v = vec![Opt::new("none", tr!("No device")), Opt::line()];
    v.extend(of(vm::DEV_WDM));
    v.push(Opt::line());
    for ty in [vm::DEV_MME, vm::DEV_KS, vm::DEV_ASIO] {
        let items = of(ty);
        if !items.is_empty() && vm::device_param(bus, 0, ty).is_some() {
            v.push(Opt::sub(vm::dev_type_name(ty), items));
        }
    }
    v
}

/// `--sample <edition>`: a content with made-up values, to look at with `rusty-explorer.exe --panel-shot`.
fn sample(edition: i32) -> String {
    let kind = vm::Kind::from_type(edition).unwrap_or(vm::Kind::Potato);
    let (hw, _, out, _) = kind.layout();
    let label = |l: &[&str], i: usize| l.get(i).unwrap_or(&"").to_string();
    let strips = (0..kind.strips())
        .map(|i| vm::Strip {
            label: label(&[tr!("Mic"), tr!("Guitar"), "", "", "", tr!("Desktop"), tr!("Music")], i),
            gain: [0.0, -6.0, 3.5, -12.0, 0.0, -20.0, 0.0, -3.0][i % 8],
            mute: i == 1,
            routes: (0..kind.buses()).map(|b| b == 0 || (b + i) % 4 == 0).collect(),
            device: if i < hw.min(2) { tr!("Microphone (USB Audio)").into() } else { String::new() },
        })
        .collect();
    let buses = (0..kind.buses()).map(|i| vm::Bus { label: label(&[tr!("Speakers"), tr!("Headset")], i), gain: -4.0 * i as f32, mute: i == 2, device: if i < out.min(2) { tr!("Speakers (USB Audio)").into() } else { String::new() } }).collect();
    content(Some(&Snapshot { kind, strips, buses }), &Devices::default(), vm::MAX_DB).to_string()
}

fn main() {
    i18n::init("voicemeeter", lang_files!("lang"));
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--sample") {
        println!("{}", sample(args.get(i + 1).and_then(|n| n.parse().ok()).unwrap_or(3)));
        return;
    }
    rpc::run_exe(Voicemeeter::default());
}
