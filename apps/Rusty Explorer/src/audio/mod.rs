//! Audio: the master volume used by Quick Settings, the sound mixer panel
//! (output / input devices, per-app volume and per-app device, live meters)
//! and the Voicemeeter integration.
//!
//! * `core`  - Windows Core Audio by hand (MMDevice, endpoint volume, audio
//!   sessions, IPolicyConfig, IAudioPolicyConfigFactory).
//! * `vm`    - Voicemeeter Remote API (VoicemeeterRemote64.dll, loaded at runtime).
//! * `mixer` - the mixer popup that slides over the Quick Settings card.
//!
//! When Voicemeeter integration is on (config `vm_enabled`) and Voicemeeter is
//! running, the master volume drives a Voicemeeter bus (`vm_master`) instead of
//! the Windows default output.
pub mod core;
pub mod mixer;
pub mod vm;

use crate::sys::*;

/// The volume the Quick Settings slider shows and controls.
#[derive(Clone, Debug, PartialEq)]
pub struct Master {
    /// 0.0 ..= 1.0 (slider position).
    pub volume: f32,
    pub muted: bool,
    /// What the slider controls ("Speakers (Focusrite USB Audio)", "Voicemeeter A1"...).
    pub label: String,
}

/// Current master volume: the Voicemeeter bus when the integration is active,
/// otherwise the Windows default output device.
pub fn master() -> Option<Master> {
    if let Some(m) = vm::master() {
        return Some(m);
    }
    core::master()
}

#[allow(dead_code)] // Quick Settings (quick/)
pub fn set_master_volume(v: f32) {
    let v = v.clamp(0.0, 1.0);
    if vm::set_master_volume(v) {
        return;
    }
    core::set_master_volume(v);
}

#[allow(dead_code)] // Quick Settings (quick/)
pub fn set_master_mute(m: bool) {
    if vm::set_master_mute(m) {
        return;
    }
    core::set_master_mute(m);
}

/// Open the mixer over `area`. `alone`: it is the volume icon's whole panel, so
/// it appears at once, without a back button.
pub fn open_mixer(owner: HWND, area: RECT, alone: bool) {
    mixer::open(owner, area, alone);
}
/// Slide the mixer out (no-op when it is not open).
#[allow(dead_code)] // Quick Settings (quick/)
pub fn close_mixer() {
    mixer::close();
}
#[allow(dead_code)] // Quick Settings (quick/)
pub fn mixer_open() -> bool {
    mixer::is_open()
}

/// Release the Voicemeeter connection (process exit).
pub fn shutdown() {
    vm::shutdown();
}

// ------------------------------------------------------------------ pure helpers

/// Lowest gain of a Voicemeeter fader (dB).
pub const MIN_DB: f32 = -60.0;

/// Slider position (0..1) to dB with an audio taper: the top of the slider
/// has the fine steps (0.5 -> max - 15 dB for a 60 dB range).
pub fn slider_to_db(x: f32, max_db: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let range = max_db - MIN_DB;
    let db = max_db - range * (1.0 - x) * (1.0 - x);
    // Round to 0.1 dB like Voicemeeter's own display.
    (db * 10.0).round() / 10.0
}

/// Inverse of `slider_to_db`; gains above `max_db` pin the slider to 1.
pub fn db_to_slider(db: f32, max_db: f32) -> f32 {
    let range = max_db - MIN_DB;
    if range <= 0.0 {
        return 1.0;
    }
    let d = ((max_db - db) / range).clamp(0.0, 1.0);
    (1.0 - d.sqrt()).clamp(0.0, 1.0)
}

/// "-6.0 dB", "+3.5 dB", "0.0 dB".
pub fn fmt_db(db: f32) -> String {
    let r = (db * 10.0).round() / 10.0;
    if r > 0.0 {
        format!("+{r:.1} dB")
    } else if r == 0.0 {
        "0.0 dB".to_string()
    } else {
        format!("{r:.1} dB")
    }
}

const MMDEVAPI_TOKEN: &str = "\\\\?\\SWD#MMDEVAPI#";
const DEVINTERFACE_AUDIO_RENDER: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
const DEVINTERFACE_AUDIO_CAPTURE: &str = "#{2eef81be-33fa-4800-9670-1cd474972c3f}";

/// MMDevice id ("{0.0.0.00000000}.{guid}") to the device interface path that
/// IAudioPolicyConfigFactory wants.
pub fn policy_device_id(mmdevice_id: &str, capture: bool) -> String {
    format!("{MMDEVAPI_TOKEN}{mmdevice_id}{}", if capture { DEVINTERFACE_AUDIO_CAPTURE } else { DEVINTERFACE_AUDIO_RENDER })
}

/// Device interface path back to the MMDevice id (case-insensitive suffixes).
pub fn unpack_policy_device_id(s: &str) -> String {
    let mut s = s;
    if s.len() >= MMDEVAPI_TOKEN.len() && s[..MMDEVAPI_TOKEN.len()].eq_ignore_ascii_case(MMDEVAPI_TOKEN) {
        s = &s[MMDEVAPI_TOKEN.len()..];
    }
    for suf in [DEVINTERFACE_AUDIO_RENDER, DEVINTERFACE_AUDIO_CAPTURE] {
        if s.len() >= suf.len() && s[s.len() - suf.len()..].eq_ignore_ascii_case(suf) {
            s = &s[..s.len() - suf.len()];
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_curve() {
        assert_eq!(slider_to_db(1.0, 0.0), 0.0);
        assert_eq!(slider_to_db(0.0, 0.0), -60.0);
        assert_eq!(slider_to_db(0.5, 0.0), -15.0);
        assert_eq!(slider_to_db(1.0, 12.0), 12.0);
        assert_eq!(slider_to_db(0.0, 12.0), -60.0);
        assert_eq!(slider_to_db(2.0, 0.0), 0.0);
        assert_eq!(slider_to_db(-1.0, 0.0), -60.0);
        // Monotonic and round trips.
        let mut last = -100.0;
        for i in 0..=100 {
            let x = i as f32 / 100.0;
            for max in [0.0, 6.0, 12.0] {
                let db = slider_to_db(x, max);
                let back = db_to_slider(db, max);
                assert!((back - x).abs() < 0.02, "x {x} max {max} db {db} back {back}");
            }
            let db = slider_to_db(x, 0.0);
            assert!(db >= last);
            last = db;
        }
        // Above the maximum pins to the top, below the floor to the bottom.
        assert_eq!(db_to_slider(6.0, 0.0), 1.0);
        assert_eq!(db_to_slider(-80.0, 0.0), 0.0);
        assert!((db_to_slider(-15.0, 0.0) - 0.5).abs() < 1e-4);
        assert_eq!(fmt_db(-6.04), "-6.0 dB");
        assert_eq!(fmt_db(3.0), "+3.0 dB");
        assert_eq!(fmt_db(-0.01), "0.0 dB");
    }

    #[test]
    fn policy_ids() {
        let id = "{0.0.0.00000000}.{5a7d3f1c-1111-2222-3333-444455556666}";
        let r = policy_device_id(id, false);
        assert_eq!(r, "\\\\?\\SWD#MMDEVAPI#{0.0.0.00000000}.{5a7d3f1c-1111-2222-3333-444455556666}#{e6327cad-dcec-4949-ae8a-991e976a79d2}");
        let c = policy_device_id("{0.0.1.00000000}.{abc}", true);
        assert_eq!(c, "\\\\?\\SWD#MMDEVAPI#{0.0.1.00000000}.{abc}#{2eef81be-33fa-4800-9670-1cd474972c3f}");
        assert_eq!(unpack_policy_device_id(&r), id);
        assert_eq!(unpack_policy_device_id(&c), "{0.0.1.00000000}.{abc}");
        assert_eq!(unpack_policy_device_id(&r.to_ascii_uppercase()), id.to_ascii_uppercase());
        assert_eq!(unpack_policy_device_id(id), id);
        assert_eq!(unpack_policy_device_id(""), "");
    }
}
