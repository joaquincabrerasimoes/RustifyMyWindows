//! Audio for the Quick Settings panel: master volume and the mixer panel.
//!
//! This is the interface the Quick Settings panel (src/quick/) uses. The
//! first version only wraps the taskbar's endpoint volume; the mixer panel
//! (per-app volume and output device, input device, Voicemeeter) fills in
//! the rest behind the same functions.
#![allow(dead_code)]

use crate::sys::{HWND, RECT};

/// What the volume row of Quick Settings shows.
#[derive(Clone, Debug, Default)]
pub struct Master {
    /// 0.0 ..= 1.0
    pub volume: f32,
    pub muted: bool,
    /// Name of what the slider controls (device name, or a Voicemeeter strip/bus).
    pub label: String,
}

/// Current master volume, None when there is no output device.
pub fn master() -> Option<Master> {
    crate::taskbar::with(|s| s.volume.get()).flatten().map(|(volume, muted)| Master { volume, muted, label: String::new() })
}
pub fn set_master_volume(v: f32) {
    crate::taskbar::with(|s| {
        s.volume.set_level(v.clamp(0.0, 1.0));
        s.vol = s.volume.get();
    });
    crate::taskbar::repaint_all();
}
pub fn set_master_mute(m: bool) {
    crate::taskbar::with(|s| {
        s.volume.set_mute(m);
        s.vol = s.volume.get();
    });
    crate::taskbar::repaint_all();
}

/// Open the mixer panel over `area` (screen pixels: the part of the Quick
/// Settings panel it replaces), sliding in. `owner` is the Quick Settings
/// window; the mixer closes with it.
pub fn open_mixer(owner: HWND, area: RECT) {
    let _ = (owner, area);
}
pub fn close_mixer() {}
pub fn mixer_open() -> bool {
    false
}
