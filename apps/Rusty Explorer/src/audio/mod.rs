//! Audio: the sound mixer panel (output / input devices, per-app volume and per-app device, live
//! meters).
//!
//! * `core`  - Windows Core Audio by hand (MMDevice, endpoint volume, audio
//!   sessions, IPolicyConfig, IAudioPolicyConfigFactory).
//! * `apps`  - the apps that use audio.
//! * `mixer` - the volume icon's panel, with a tab for each plugin that adds one.
pub mod apps;
pub mod core;
pub mod mixer;

use crate::sys::*;

/// Open the mixer over `area`. `alone`: it is the volume icon's whole panel, so
/// it slides out from under the taskbar, without a back button.
pub fn open_mixer(owner: HWND, area: RECT, alone: bool) {
    mixer::open(owner, area, alone);
}
/// The mixer's window, 0 when it is not open.
pub fn mixer_hwnd() -> HWND {
    mixer::hwnd()
}
pub fn mixer_open() -> bool {
    mixer::is_open()
}
/// The volume was changed by a key: show it at once, if the mixer is open.
pub fn mixer_levels() {
    let h = mixer::hwnd();
    if h != 0 {
        unsafe { PostMessageW(h, mixer::WM_LEVELS, 0, 0) };
    }
}

// ------------------------------------------------------------------ pure helpers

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
