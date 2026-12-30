//! Battery Monitor for Rusty Explorer: the batteries of wireless devices as icons and panels on the taskbar.
//!
//! `monitor.rs` has the threads (one reads the devices, another talks with Rusty Explorer), `window.rs` the
//! settings, `store.rs` what is kept, `drivers/` how each device is read. See DESIGN.md.
#![windows_subsystem = "windows"]
// each driver declares the functions of Windows it uses, some with pointers of another type
#![allow(clashing_extern_declarations)]

#[macro_use]
#[path = "../../../shared/i18n.rs"]
mod i18n;
#[path = "../../../shared/gui.rs"]
mod gui;
#[path = "../../../shared/json.rs"]
#[allow(dead_code)]
mod json;
#[macro_use]
#[allow(unused_macros)]
#[path = "../../sdk/rpc.rs"]
mod rpc;
mod brands;
mod bt_gate;
mod devices;
#[path = "../../../shared/displays.rs"]
mod displays;
mod devprops;
mod drivers;
mod hid;
mod log;
mod model;
mod monitor;
#[path = "../../sdk/panel.rs"]
mod panel;
mod prefs;
mod reader;
mod rfcomm;
mod serial;
mod store;
mod trace;
mod util;
mod window;
mod winrt;

use json::Json;
use monitor::{Msg, Shared};
use panel::{Event, What};
use rpc::{Host, Plugin};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock};

/// Empty in the copies that aren't the taskbar's: they do nothing.
#[derive(Default)]
struct BatteryMonitor(OnceLock<Arc<Shared>>);

impl Plugin for BatteryMonitor {
    fn initialize(&self, host: &Arc<Host>, params: &Json) -> Result<Json, String> {
        if params.str("role") != Some("shell") {
            return Ok(Json::obj(vec![("capabilities", Json::obj(vec![("panels", Json::Arr(vec![]))]))]));
        }
        let store = store::Store::load(params.str("data_dir").unwrap_or(""));
        let caps = monitor::capabilities(&store);
        let ((tx, rx), (ask, asked)) = (channel(), channel());
        let sh = Arc::new(Shared { host: host.clone(), store: Mutex::new(store), tx: Mutex::new(tx), ask: Mutex::new(ask) });
        if self.0.set(sh.clone()).is_ok() {
            monitor::watch(&sh);
            window::listen(sh.clone());
            let s = sh.clone();
            std::thread::spawn(move || monitor::work(s, rx));
            std::thread::spawn(move || monitor::read(sh, asked));
        }
        Ok(Json::obj(vec![("capabilities", caps)]))
    }
    fn request(&self, host: &Arc<Host>, method: &str, params: &Json) -> Result<Json, String> {
        if method == "action" && params.str("key") == Some("logs") {
            host.open_path(&host.data_dir())?;
            return Ok(Json::obj(vec![("message", "".into())]));
        }
        if method != "action" || params.str("key") != Some("configure") {
            return Err(format!("unknown method {method}"));
        }
        match self.0.get() {
            Some(sh) => window::open(sh),
            None if window::ask() => {}
            None => return Err(tr!("The taskbar isn't Rusty Explorer's now, so there is nothing to configure.").into()),
        }
        Ok(Json::obj(vec![("message", "".into())]))
    }
    fn notification(&self, _host: &Arc<Host>, method: &str, params: &Json) {
        let Some(sh) = self.0.get() else { return };
        let panel = params.str("panel").unwrap_or("").to_string();
        match method {
            "panel.open" => sh.tell(Msg::Open(panel)),
            "panel.close" => sh.tell(Msg::Close(panel)),
            "panel.event" => {
                if let Some(Event { event: What::Link, item, .. }) = Event::read(params) {
                    sh.tell(Msg::Link(item));
                }
            }
            // (the detailed log was turned on: it is wanted now)
            "settings.changed" => sh.read_now(monitor::Ask::Now),
            // its icon was dragged to the other side of the hidden icons
            "panel.side" => {
                let left = params.str("side") == Some("left");
                if let Some(i) = sh.store().icons.iter_mut().find(|i| i.id == panel) {
                    i.left = left;
                }
                sh.tell(Msg::Changed);
                window::news();
            }
            // (the process that reads ends with this one)
            "shutdown" => sh.store().save_seen(),
            _ => {}
        }
    }
}

fn main() {
    i18n::init("battery-monitor", lang_files!("lang"));
    let mut args = std::env::args().skip(1);
    let (what, dir) = (args.next().unwrap_or_default(), std::path::PathBuf::from(args.next().unwrap_or_default()));
    match what.as_str() {
        "--shot" => return window::shot(monitor::sample(rpc::nobody(), &dir), &dir),
        reader::ARG => return reader::child(dir),
        _ => {}
    }
    rpc::run_exe(BatteryMonitor::default());
}
