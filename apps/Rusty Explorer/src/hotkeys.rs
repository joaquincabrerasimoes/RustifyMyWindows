//! The shortcuts of our own tools (Command Palette, Color Picker, Always on top, the calendar), which the user can
//! change. No UI. The keyboard hook asks `find` for each key pressed with Win, and must never wait for the config: the
//! shortcuts are kept here as numbers, set each time the config is read or changed.
use crate::config::Config;
use crate::taskbar::Cmd;
use std::sync::atomic::{AtomicU32, Ordering};

const CTRL: u32 = 1 << 16;
const ALT: u32 = 1 << 17;
const SHIFT: u32 = 1 << 18;
const COMMANDS: [Cmd; 4] = [Cmd::Palette, Cmd::PickColor, Cmd::OnTop, Cmd::Calendar];
/// The virtual key and what is held with it besides Win; 0 = off.
static KEYS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

/// Keys that aren't a letter or a digit.
const NAMED: [(&str, u32); 18] = [
    ("Space", 0x20), ("Tab", 0x09), ("Enter", 0x0D), ("Backspace", 0x08), ("Insert", 0x2D), ("Delete", 0x2E), ("Home", 0x24), ("End", 0x23), ("PageUp", 0x21),
    ("PageDown", 0x22), ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28), (",", 0xBC), (".", 0xBE), ("-", 0xBD), ("`", 0xC0),
];

/// "Win+Shift+C" -> its number. Win has to be in it: without it the shortcuts of other programs would stop working.
pub fn parse(text: &str) -> Option<u32> {
    let (mut held, mut key, mut win) = (0, None, false);
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "win" | "windows" => win = true,
            "ctrl" | "control" => held |= CTRL,
            "alt" => held |= ALT,
            "shift" => held |= SHIFT,
            _ if key.is_some() => return None,
            p => key = Some(key_of(p)?),
        }
    }
    key.filter(|_| win).map(|k| held | k)
}
fn key_of(name: &str) -> Option<u32> {
    if let [c] = name.as_bytes() {
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase() as u32);
        }
    }
    if let Some(n) = name.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(0x70 + n - 1);
    }
    NAMED.iter().find(|x| x.0.eq_ignore_ascii_case(name)).map(|x| x.1)
}
/// The other way: always written the same.
pub fn text(keys: u32) -> String {
    let mut s = String::from("Win+");
    for (bit, name) in [(CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+")] {
        if keys & bit != 0 {
            s.push_str(name);
        }
    }
    let k = keys & 0xFFFF;
    match NAMED.iter().find(|x| x.1 == k) {
        Some(x) => s.push_str(x.0),
        None if (0x70..0x88).contains(&k) => s.push_str(&format!("F{}", k - 0x70 + 1)),
        None => s.push(char::from_u32(k).unwrap_or('?')),
    }
    s
}

/// The config was read or changed.
pub fn set(c: &Config) {
    crate::officekeys::set(c);
    let all = [(c.pal_on, &c.pal_key), (c.pick_on, &c.pick_key), (c.top_on, &c.top_key), (true, &c.cal_key)];
    for (k, (on, text)) in KEYS.iter().zip(all) {
        k.store(if on { parse(text).unwrap_or(0) } else { 0 }, Ordering::Relaxed);
    }
}
/// What this key does, pressed with Win and these.
pub fn find(vk: u32, ctrl: bool, alt: bool, shift: bool) -> Option<Cmd> {
    let bit = |on: bool, b: u32| if on { b } else { 0 };
    let now = vk | bit(ctrl, CTRL) | bit(alt, ALT) | bit(shift, SHIFT);
    KEYS.iter().position(|k| k.load(Ordering::Relaxed) == now).map(|i| COMMANDS[i])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts() {
        for s in ["Win+Shift+C", "Win+Alt+Space", "Win+Ctrl+T", "Win+F5", "Win+Ctrl+Alt+Shift+PageUp"] {
            assert_eq!(text(parse(s).unwrap()), s);
        }
        assert_eq!(parse("shift + win + c"), parse("Win+Shift+C"));
        for s in ["", "Win", "Ctrl+C", "Win+C+D", "Win+Nothing"] {
            assert_eq!(parse(s), None, "{s}");
        }
    }
}
