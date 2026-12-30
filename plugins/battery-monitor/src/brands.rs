//! The color of a device's brand: from the start of its key, then the vendor id, then its name.
use crate::model::{DeviceKind, DeviceStatus};

#[derive(Clone, Copy, PartialEq)]
enum Brand {
    Razer,
    Logitech,
    SteelSeries,
    Corsair,
    HyperX,
    Rog,
    Zowie,
    PlayStation,
    Xbox,
    Galaxy,
    Apple,
    Jabra,
    Jbl,
    CoolerMaster,
    Steam,
    Endorfy,
    Redragon,
    Wobkey,
    Ardor,
    EightBitDo,
}
/// On a dark taskbar, and on a light one (deeper, so that it can be read).
fn colors(b: Brand) -> (&'static str, &'static str) {
    match b {
        Brand::Razer => ("#44D62C", "#168C14"),
        Brand::Logitech => ("#00B8FC", "#0078B4"),
        Brand::SteelSeries => ("#FF5200", "#CC4100"),
        Brand::Corsair => ("#F5E41A", "#967A00"),
        Brand::HyperX => ("#E8233F", "#C8102E"),
        Brand::Rog => ("#FF2E4D", "#D0002A"),
        Brand::Zowie => ("#F03C32", "#C0201A"),
        Brand::PlayStation => ("#1F8BFF", "#0062C4"),
        Brand::Xbox => ("#22A822", "#107C10"),
        Brand::Galaxy => ("#5B7BFF", "#1428A0"),
        Brand::Apple => ("#C7C7CC", "#6E6E73"),
        Brand::Jabra => ("#FFC800", "#8C6A00"),
        Brand::Jbl => ("#FF3D00", "#CC3400"),
        Brand::CoolerMaster => ("#9D6BFF", "#6A2BD9"),
        Brand::Steam => ("#1A9FFF", "#0B6FBF"),
        Brand::Endorfy => ("#4A70FF", "#2B0BA5"),
        Brand::Redragon => ("#E60012", "#C0000F"),
        Brand::Wobkey => ("#2D60FF", "#183FC7"),
        Brand::Ardor => ("#E4022C", "#BD0124"),
        Brand::EightBitDo => ("#D650DC", "#A01EAA"),
    }
}

const KEYS: &[(&str, Brand)] = &[
    ("razer:", Brand::Razer),
    ("blackshark:", Brand::Razer),
    ("barracuda:", Brand::Razer),
    ("logi:", Brand::Logitech),
    ("logi-centurion:", Brand::Logitech),
    ("logi-g321:", Brand::Logitech),
    ("g435:", Brand::Logitech),
    ("g735:", Brand::Logitech),
    ("steelseries:", Brand::SteelSeries),
    ("corsair:", Brand::Corsair),
    ("hyperx:", Brand::HyperX),
    ("rog:", Brand::Rog),
    ("zowie:", Brand::Zowie),
    ("ps:", Brand::PlayStation),
    ("inzone:", Brand::PlayStation),
    ("xbox:", Brand::Xbox),
    ("xinput:", Brand::Xbox),
    ("galaxybuds:", Brand::Galaxy),
    ("airpods:", Brand::Apple),
    ("jabra:", Brand::Jabra),
    ("jbl:", Brand::Jbl),
    ("coolermaster:", Brand::CoolerMaster),
    ("steam:", Brand::Steam),
    ("redragon:", Brand::Redragon),
    ("endorfy:", Brand::Endorfy),
    ("wobkey:", Brand::Wobkey),
    ("xenta:", Brand::Ardor),
    ("8bitdo:", Brand::EightBitDo),
];
/// Vendor ids that only one of these brands uses.
const VIDS: &[(u16, Brand)] = &[
    (0x1532, Brand::Razer),
    (0x068E, Brand::Razer),
    (0x046D, Brand::Logitech),
    (0x1038, Brand::SteelSeries),
    (0x1B1C, Brand::Corsair),
    (0x0951, Brand::HyperX),
    (0x04A5, Brand::Zowie),
    (0x1D57, Brand::Ardor),
    (0x054C, Brand::PlayStation),
    (0x04E8, Brand::Galaxy),
    (0x05AC, Brand::Apple),
    (0x004C, Brand::Apple),
    (0x0B0E, Brand::Jabra),
    (0x0ECB, Brand::Jbl),
    (0x2516, Brand::CoolerMaster),
    (0x28DE, Brand::Steam),
];
#[derive(Clone, Copy)]
enum How {
    Contains,
    Word,
    Prefix,
    Exact,
}
const NAMES: &[(&str, How, Brand)] = &[
    ("razer", How::Contains, Brand::Razer),
    ("logitech", How::Contains, Brand::Logitech),
    ("logi ", How::Prefix, Brand::Logitech),
    ("mx ", How::Prefix, Brand::Logitech),
    ("lift", How::Prefix, Brand::Logitech),
    ("pop mouse", How::Prefix, Brand::Logitech),
    ("pop keys", How::Prefix, Brand::Logitech),
    ("pebble", How::Prefix, Brand::Logitech),
    ("ergo k", How::Prefix, Brand::Logitech),
    ("ergo m", How::Prefix, Brand::Logitech),
    ("steelseries", How::Contains, Brand::SteelSeries),
    ("arctis", How::Word, Brand::SteelSeries),
    ("aerox", How::Word, Brand::SteelSeries),
    ("rival ", How::Prefix, Brand::SteelSeries),
    ("corsair", How::Contains, Brand::Corsair),
    ("hyperx", How::Contains, Brand::HyperX),
    ("pulsefire", How::Word, Brand::HyperX),
    ("rog", How::Word, Brand::Rog),
    ("zowie", How::Contains, Brand::Zowie),
    ("dualsense", How::Contains, Brand::PlayStation),
    ("dualshock", How::Contains, Brand::PlayStation),
    ("playstation", How::Contains, Brand::PlayStation),
    ("inzone", How::Word, Brand::PlayStation),
    ("wireless controller", How::Exact, Brand::PlayStation),
    ("xbox", How::Word, Brand::Xbox),
    ("galaxy ", How::Prefix, Brand::Galaxy),
    ("samsung", How::Word, Brand::Galaxy),
    ("airpods", How::Contains, Brand::Apple),
    ("magic mouse", How::Prefix, Brand::Apple),
    ("magic keyboard", How::Prefix, Brand::Apple),
    ("magic trackpad", How::Prefix, Brand::Apple),
    ("apple", How::Word, Brand::Apple),
    ("iphone", How::Prefix, Brand::Apple),
    ("jabra", How::Word, Brand::Jabra),
    ("jbl", How::Word, Brand::Jbl),
    ("cooler master", How::Contains, Brand::CoolerMaster),
    ("coolermaster", How::Contains, Brand::CoolerMaster),
    ("steam controller", How::Contains, Brand::Steam),
    ("redragon", How::Contains, Brand::Redragon),
];

fn has_word(n: &str, w: &str) -> bool {
    n.match_indices(w).any(|(at, _)| !n[..at].ends_with(char::is_alphanumeric) && !n[at + w.len()..].starts_with(char::is_alphanumeric))
}
fn sony_audio(n: &str) -> bool {
    n.starts_with("wh-") || n.starts_with("wf-") || has_word(n, "linkbuds")
}
/// Names that are only a model number: "K380", "M720 Triathlon", "G502 X".
fn logitech_model(n: &str) -> bool {
    let c: Vec<char> = n.chars().take(5).collect();
    c.len() >= 4 && matches!(c[0], 'g' | 'k' | 'm') && c[1..4].iter().all(|x| x.is_ascii_digit()) && c.get(4).is_none_or(|x| !x.is_alphanumeric())
}
fn brand(s: &DeviceStatus) -> Option<Brand> {
    // 8BitDo's Xbox-licensed pads are read through the Xbox path, but keep their own brand
    if s.vid == 0x2DC8 {
        return Some(Brand::EightBitDo);
    }
    if let Some(k) = KEYS.iter().find(|k| s.key.starts_with(k.0)) {
        return Some(k.1);
    }
    let n = s.name.to_lowercase();
    if let Some(v) = VIDS.iter().find(|v| s.vid != 0 && v.0 == s.vid && !(v.1 == Brand::PlayStation && sony_audio(&n))) {
        return Some(v.1);
    }
    if s.vid == 0x045E && s.kind == DeviceKind::Gamepad {
        return Some(Brand::Xbox);
    }
    if sony_audio(&n) {
        return None;
    }
    let is = |r: &&(&str, How, Brand)| match r.1 {
        How::Contains => n.contains(r.0),
        How::Word => has_word(&n, r.0),
        How::Prefix => n.starts_with(r.0),
        How::Exact => n == r.0,
    };
    NAMES.iter().find(is).map(|r| r.2).or_else(|| logitech_model(&n).then_some(Brand::Logitech))
}
pub fn color(s: &DeviceStatus, light: bool) -> Option<&'static str> {
    brand(s).map(colors).map(|c| if light { c.1 } else { c.0 })
}
