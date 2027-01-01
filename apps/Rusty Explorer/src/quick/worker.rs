//! The Quick Settings worker thread (MTA): everything that may block or needs
//! WinRT (media session, radios, Wi-Fi, Bluetooth, hotspot, DDC brightness)
//! runs here. The panel sends requests and repaints when told the shared
//! state changed.
use super::bluetooth::{self, Device};
use super::media::{self, MediaCmd, MediaInfo};
use super::radios::{self, RadioKind};
use super::system::{self, Projection};
use super::wifi::{self, WifiInfo};
use crate::sys::*;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

/// Posted to the panel when the shared state changed.
pub const WM_QS_UPDATE: u32 = WM_APP + 120;

#[derive(Clone, Default)]
pub struct State {
    pub media: Option<MediaInfo>,
    pub wifi: WifiInfo,
    /// Wired adapters: name, status line, connected.
    pub wired: Vec<(String, String, bool)>,
    /// Wi-Fi / Bluetooth radio state from Windows.Devices.Radios (None: no such radio).
    pub wifi_radio: Option<bool>,
    pub bt_radio: Option<bool>,
    pub bt_devices: Vec<Device>,
    pub airplane: Option<bool>,
    pub hotspot: Option<bool>,
    pub night: Option<bool>,
    pub saver: bool,
    pub plans: Vec<crate::cpanel::Plan>,
    pub projection: Option<Projection>,
    pub brightness: Option<u32>,
    /// A full refresh has completed at least once.
    pub loaded: bool,
    /// Wi-Fi connect in progress (SSID) and the last connect error.
    pub connecting: Option<String>,
    pub wifi_error: Option<String>,
}

pub enum Req {
    /// Everything (media, radios, Wi-Fi, Bluetooth, toggles); `slow` adds DDC brightness.
    Refresh { slow: bool },
    Media,
    MediaCmd(MediaCmd),
    WifiScan,
    WifiConnect(String),
    WifiConnectNew { ssid: String, key: Option<String>, auth: u32 },
    WifiDisconnect,
    WifiRadio(bool),
    BtRadio(bool),
    Airplane(bool),
    Hotspot(bool),
    NightLight(bool),
    EnergySaver(bool),
    PowerPlan(GUID),
    Brightness(u32),
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static TX: Mutex<Option<Sender<Req>>> = Mutex::new(None);
static NOTIFY: AtomicIsize = AtomicIsize::new(0);

pub fn state() -> State {
    STATE.lock().unwrap().clone().unwrap_or_default()
}
fn update(f: impl FnOnce(&mut State)) {
    {
        let mut g = STATE.lock().unwrap();
        f(g.get_or_insert_with(State::default));
    }
    let h = NOTIFY.load(Ordering::Relaxed);
    if h != 0 {
        unsafe { PostMessageW(h, WM_QS_UPDATE, 0, 0) };
    }
}

pub fn set_wifi_error(e: &str) {
    update(|s| s.wifi_error = Some(e.to_string()));
}
pub fn clear_wifi_error() {
    if let Some(s) = STATE.lock().unwrap().as_mut() {
        s.wifi_error = None;
    }
}

/// The window told about state changes (0 = none).
pub fn set_notify(h: HWND) {
    NOTIFY.store(h, Ordering::Relaxed);
}

pub fn send(r: Req) {
    let mut g = TX.lock().unwrap();
    if g.is_none() {
        let (tx, rx) = channel::<Req>();
        *g = Some(tx);
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 0 /*COINIT_MULTITHREADED*/) };
            let mut media_ctx = media::Ctx::default();
            while let Ok(first) = rx.recv() {
                // Coalesce what queued up meanwhile: one refresh, the last brightness.
                let mut batch = vec![first];
                while let Ok(r) = rx.try_recv() {
                    batch.push(r);
                }
                let mut refresh: Option<bool> = None;
                let mut media_only = false;
                let mut bright: Option<u32> = None;
                let mut actions = vec![];
                for r in batch {
                    match r {
                        Req::Refresh { slow } => refresh = Some(refresh.unwrap_or(false) | slow),
                        Req::Media => media_only = true,
                        Req::Brightness(v) => bright = Some(v),
                        other => actions.push(other),
                    }
                }
                if let Some(v) = bright {
                    system::set_brightness(v);
                    update(|s| s.brightness = Some(v));
                }
                for a in actions {
                    if matches!(a, Req::MediaCmd(_)) {
                        media_only = true;
                    } else {
                        refresh.get_or_insert(false);
                    }
                    run(a, &mut media_ctx);
                }
                if let Some(slow) = refresh {
                    refresh_all(&mut media_ctx, slow);
                } else if media_only {
                    let m = media_ctx.query();
                    update(|s| s.media = m);
                }
            }
        });
    }
    if let Some(tx) = g.as_ref() {
        let _ = tx.send(r);
    }
}

fn refresh_all(mc: &mut media::Ctx, slow: bool) {
    let m = mc.query();
    update(|s| s.media = m);
    let w = wifi::query();
    let wired = crate::cpanel::wired();
    let radios = radios::list();
    let air = radios::airplane();
    update(|s| {
        s.wifi = w;
        s.wired = wired;
        s.wifi_radio = radios::state(&radios, RadioKind::WiFi);
        s.bt_radio = radios::state(&radios, RadioKind::Bluetooth);
        s.airplane = air;
    });
    let bt = bluetooth::paired();
    let night = system::night_light();
    let saver = system::energy_saver();
    let plans = crate::cpanel::power_plans();
    let proj = system::projection();
    let hs = radios::hotspot();
    update(|s| {
        s.bt_devices = bt;
        s.night = night;
        s.saver = saver;
        s.plans = plans;
        s.projection = proj;
        s.hotspot = hs;
        s.loaded = true;
    });
    if slow {
        let b = system::brightness();
        update(|s| s.brightness = b);
    }
}

fn run(r: Req, mc: &mut media::Ctx) {
    match r {
        Req::MediaCmd(c) => {
            mc.command(c);
            // the app needs a moment to publish its new state
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Req::WifiScan => wifi::scan(),
        Req::WifiConnect(p) => {
            update(|s| {
                s.connecting = Some(p.clone());
                s.wifi_error = None;
            });
            let e = wifi::connect(&p);
            finish_connect(e, &p);
        }
        Req::WifiConnectNew { ssid, key, auth } => {
            update(|s| {
                s.connecting = Some(ssid.clone());
                s.wifi_error = None;
            });
            let e = wifi::connect_new(&ssid, key.as_deref(), auth);
            finish_connect(e, &ssid);
        }
        Req::WifiDisconnect => {
            wifi::disconnect();
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        Req::WifiRadio(on) => {
            if !radios::set(RadioKind::WiFi, on) {
                wifi::set_radio(on);
            }
        }
        Req::BtRadio(on) => {
            radios::set(RadioKind::Bluetooth, on);
        }
        Req::Airplane(on) => {
            radios::set_airplane(on);
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        Req::Hotspot(on) => {
            radios::set_hotspot(on);
        }
        Req::NightLight(on) => {
            system::set_night_light(on);
        }
        Req::EnergySaver(on) => {
            system::set_energy_saver(on);
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
        Req::PowerPlan(id) => {
            crate::cpanel::select_power_plan(&id);
        }
        Req::Refresh { .. } | Req::Media | Req::Brightness(_) => {}
    }
}

/// WlanConnect returns at once; wait a little for the association.
fn finish_connect(e: u32, target: &str) {
    if e != 0 {
        update(|s| {
            s.connecting = None;
            s.wifi_error = Some(crate::util::error_text(e));
        });
        return;
    }
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let w = wifi::query();
        let done = w.connected().is_some_and(|n| n.ssid == target || n.profile.as_deref() == Some(target));
        update(|s| s.wifi = w);
        if done {
            break;
        }
    }
    update(|s| {
        if !s.wifi.connected().is_some_and(|n| n.ssid == target || n.profile.as_deref() == Some(target)) {
            s.wifi_error = Some(tr!("Can't connect to this network").into());
        }
        s.connecting = None;
    });
}
