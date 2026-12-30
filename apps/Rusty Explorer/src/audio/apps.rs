//! The apps that use audio: name, icon, volume, mute, level and their own output and input device.
//! Shown by the mixer and inside of the panels of plugins (panelview.rs).
use super::core::{self, Device, Session, SessionSource, CAPTURE, RENDER};
use crate::gfx::{self, g, Fonts, Theme};
use crate::sys::*;
use crate::util::*;
use std::collections::HashMap;

pub struct App {
    /// 0: the system sounds.
    pub pid: u32,
    pub name: String,
    pub exe: String,
    pub system: bool,
    /// Indices into `AppList::sessions`.
    sessions: Vec<usize>,
    /// Output device (index into `outs`) it plays on.
    pub device: usize,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
}

pub struct AppList {
    pub outs: Vec<Device>,
    pub apps: Vec<App>,
    /// Per-app devices (output, input) from IAudioPolicyConfigFactory.
    pub own_dev: HashMap<u32, (Option<String>, Option<String>)>,
    source: SessionSource,
    sessions: Vec<Session>,
    names: HashMap<u32, (String, String)>,
    icons: HashMap<String, HICON>,
}

/// "Speakers (Focusrite USB Audio)" -> ("Speakers", "Focusrite USB Audio").
pub fn split_name(name: &str) -> (&str, &str) {
    match (name.find(" ("), name.ends_with(')')) {
        (Some(i), true) if i > 0 => (&name[..i], &name[i + 2..name.len() - 1]),
        _ => (name, ""),
    }
}
/// Is `name` (whole, or without what is in parentheses) the device `device`?
pub fn is_device(device: &str, name: &str) -> bool {
    device.eq_ignore_ascii_case(name) || split_name(device).0.eq_ignore_ascii_case(name)
}

/// A level that falls slowly.
pub fn decay(old: f32, new: f32) -> f32 {
    if new >= old { new } else { (old * 0.8).max(new) }
}

impl AppList {
    pub fn new() -> AppList {
        AppList { outs: core::devices(RENDER), apps: vec![], own_dev: HashMap::new(), source: SessionSource::new(), sessions: vec![], names: HashMap::new(), icons: HashMap::new() }
    }

    pub fn refresh_devices(&mut self) {
        self.outs = core::devices(RENDER);
    }

    pub fn rebuild(&mut self) {
        let old_peaks: HashMap<u32, f32> = self.apps.iter().map(|a| (a.pid, a.peak)).collect();
        self.sessions = self.source.sessions(&self.outs);
        let mut apps: Vec<App> = vec![];
        for (si, x) in self.sessions.iter().enumerate() {
            let key = if x.system { 0 } else { x.pid };
            if let Some(a) = apps.iter_mut().find(|a| a.pid == key) {
                // Show the device the app is actually playing on (an active
                // session wins, then the default device).
                let cur = &self.sessions[a.sessions[0]];
                let better = (x.active && !cur.active) || (x.active == cur.active && self.outs.get(x.device).is_some_and(|d| d.default) && !self.outs.get(a.device).is_some_and(|d| d.default));
                if better {
                    a.device = x.device;
                    a.sessions.insert(0, si);
                } else {
                    a.sessions.push(si);
                }
                continue;
            }
            if !self.names.contains_key(&key) {
                let exe = if x.system { String::new() } else { process_path(x.pid).unwrap_or_default() };
                if !x.system && exe.is_empty() {
                    // The process is gone (or inaccessible): skip dead sessions.
                    if !x.active {
                        continue;
                    }
                }
                let name = if x.system {
                    tr!("System sounds").to_string()
                } else {
                    let d = core::indirect_string(&x.display);
                    if !d.trim().is_empty() {
                        d
                    } else if let Some(desc) = core::file_description(&exe) {
                        desc
                    } else if !exe.is_empty() {
                        split_ext(file_name(&exe)).0.to_string()
                    } else {
                        tf!("Process {0}", x.pid)
                    }
                };
                self.names.insert(key, (name, exe));
            }
            let (name, exe) = self.names.get(&key).cloned().unwrap_or_default();
            let (volume, muted) = x.get().unwrap_or((1.0, false));
            apps.push(App { pid: key, name, exe, system: x.system, sessions: vec![si], device: x.device, volume, muted, peak: old_peaks.get(&key).copied().unwrap_or(0.0) });
        }
        apps.sort_by(|a, b| b.system.cmp(&a.system).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        for a in &apps {
            if !a.system && !self.own_dev.contains_key(&a.pid) {
                self.own_dev.insert(a.pid, (core::app_device(a.pid, RENDER), core::app_device(a.pid, CAPTURE)));
            }
            if !a.exe.is_empty() && !self.icons.contains_key(&a.exe) {
                let mut sfi: SHFILEINFOW = zeroed();
                // ours show the icon chosen for them
                sfi.hIcon = crate::appicons::of_window(&a.exe, None).map_or(0, |i| unsafe { CopyIcon(crate::appicons::hicon(i, 32)) });
                if sfi.hIcon == 0 {
                    unsafe { SHGetFileInfoW(wz(&a.exe).as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) };
                }
                self.icons.insert(a.exe.clone(), sfi.hIcon);
            }
        }
        self.apps = apps;
    }

    /// Reads the levels. True when one changed enough to be seen.
    pub fn update_meters(&mut self) -> bool {
        let mut changed = false;
        for a in &mut self.apps {
            let p = a.sessions.iter().filter_map(|&i| self.sessions.get(i)).map(|s| s.peak()).fold(0.0f32, f32::max);
            let p = decay(a.peak, p);
            changed |= (a.peak - p).abs() > 0.004;
            a.peak = p;
        }
        changed
    }

    pub fn set_volume(&mut self, i: usize, v: f32) {
        let Some(a) = self.apps.get_mut(i) else { return };
        for s in a.sessions.iter().filter_map(|&i| self.sessions.get(i)) {
            s.set_level(v);
            if v > 0.0 && a.muted {
                s.set_mute(false);
            }
        }
        a.volume = v;
        if v > 0.0 {
            a.muted = false;
        }
    }

    pub fn set_mute(&mut self, i: usize, m: bool) {
        let Some(a) = self.apps.get_mut(i) else { return };
        for s in a.sessions.iter().filter_map(|&i| self.sessions.get(i)) {
            s.set_mute(m);
        }
        a.muted = m;
    }

    /// Every app back to the default devices and to 100% volume.
    pub fn reset(&mut self) {
        if !core::clear_app_devices() {
            for a in self.apps.iter().filter(|a| !a.system) {
                core::set_app_device(a.pid, RENDER, None);
                core::set_app_device(a.pid, CAPTURE, None);
            }
        }
        for x in &self.sessions {
            x.set_level(1.0);
        }
        self.own_dev.clear();
        self.rebuild();
    }

    /// The device an app plays on: its own one if it was given one, else the one its stream is on.
    pub fn device_of(&self, a: &App) -> Option<&Device> {
        let own = if a.system { None } else { self.own_dev.get(&a.pid).and_then(|x| x.0.as_deref()) };
        match own {
            Some(id) => self.outs.iter().find(|d| d.id.eq_ignore_ascii_case(id)),
            None => self.outs.get(a.device).or_else(|| self.outs.iter().find(|d| d.default)),
        }
    }

    /// The apps playing on any of the devices with these names.
    pub fn playing_on(&self, devices: &[String]) -> Vec<usize> {
        if devices.is_empty() {
            return vec![];
        }
        (0..self.apps.len()).filter(|&i| self.device_of(&self.apps[i]).is_some_and(|d| devices.iter().any(|n| is_device(&d.name, n)))).collect()
    }

    pub fn draw_icon(&self, dc: HDC, a: &App, r: &RECT, fonts: &Fonts, t: &Theme) {
        match self.icons.get(&a.exe).copied().filter(|&h| h != 0) {
            Some(ic) => crate::thumbs::draw_hicon(dc, ic, r.left, r.top, gfx::width(r)),
            None => gfx::glyph(dc, if gfx::width(r) < gfx::sc(20, fonts.dpi) { fonts.icon_sm } else { fonts.icon }, if a.system { '\u{E7F5}' } else { g::APPS }, r, t.text),
        }
    }

    /// Made-up apps, for pictures (`--panel-shot`): name, exe and output device.
    pub fn sample(devices: &[&str], apps: &[(&str, &str, usize)]) -> AppList {
        let mut l = AppList { outs: vec![], apps: vec![], own_dev: HashMap::new(), source: SessionSource::new(), sessions: vec![], names: HashMap::new(), icons: HashMap::new() };
        l.outs = devices.iter().enumerate().map(|(i, d)| Device { id: format!("{{sample}}.{i}"), name: d.to_string(), default: i == 0 }).collect();
        for (k, (name, exe, device)) in apps.iter().enumerate() {
            let exe = expand_env(exe);
            let mut sfi: SHFILEINFOW = zeroed();
            unsafe { SHGetFileInfoW(wz(&exe).as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) };
            l.icons.insert(exe.clone(), sfi.hIcon);
            l.apps.push(App { pid: k as u32 + 1, name: name.to_string(), exe, system: false, sessions: vec![], device: *device, volume: 0.8 - 0.2 * k as f32, muted: false, peak: 0.3 });
        }
        l
    }
}

impl Drop for AppList {
    fn drop(&mut self) {
        for (_, i) in self.icons.drain().filter(|x| x.1 != 0) {
            unsafe { DestroyIcon(i) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_names() {
        assert_eq!(split_name("Speakers (Focusrite USB Audio)"), ("Speakers", "Focusrite USB Audio"));
        assert_eq!(split_name("Analogue 1 + 2 (Focusrite USB Audio)"), ("Analogue 1 + 2", "Focusrite USB Audio"));
        assert_eq!(split_name("Speakers"), ("Speakers", ""));
        assert_eq!(split_name("Odd (name"), ("Odd (name", ""));
        assert!(is_device("Cable Input (Some Driver)", "cable input") && !is_device("Cable Input 2 (Some Driver)", "Cable Input"));
    }
}
