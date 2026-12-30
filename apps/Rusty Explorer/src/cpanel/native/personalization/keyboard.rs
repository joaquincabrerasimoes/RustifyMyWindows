//! The touch keyboard's look. The keyboard (twinui.pcshell.dll) doesn't know the themes by name:
//! it reads the colors under SelectedThemeLight and SelectedThemeDark, which Windows' settings
//! fill from the table below (SettingsHandlers_nt.dll).
use super::*;

/// What one theme looks like in the light or the dark mode ("r,g,b"; "" = the keyboard's own).
struct Look {
    label: &'static str,
    key: &'static str,
    /// Transparency of the keys.
    see_through: u32,
    kind: &'static str,
    back: &'static str,
    top: &'static str,
    bottom: &'static str,
    border: &'static str,
    accent: &'static str,
    /// Of the picture.
    opacity: u32,
    image: &'static str,
    mode: &'static str,
}
#[rustfmt::skip]
const KEYBOARDS: [(&str, &str, [Look; 2]); 15] = [
    ("LightTheme", "Light", [
        Look { label: "0,0,0", key: "", see_through: 0, kind: "theme", back: "243,243,243", top: "", bottom: "", border: "", accent: "", opacity: 0, image: "", mode: "Light" },
        Look { label: "0,0,0", key: "", see_through: 0, kind: "theme", back: "243,243,243", top: "", bottom: "", border: "", accent: "", opacity: 0, image: "", mode: "Light" },
    ]),
    ("DarkTheme", "Dark", [
        Look { label: "255,255,255", key: "", see_through: 87, kind: "theme", back: "28,28,28", top: "", bottom: "", border: "", accent: "", opacity: 0, image: "", mode: "Dark" },
        Look { label: "255,255,255", key: "", see_through: 87, kind: "theme", back: "28,28,28", top: "", bottom: "", border: "", accent: "", opacity: 0, image: "", mode: "Dark" },
    ]),
    ("ColorPopTheme", "Color pop", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 60, kind: "theme", back: "systemaccent", top: "", bottom: "", border: "", accent: "", opacity: 0, image: "", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "theme", back: "systemaccent", top: "", bottom: "", border: "", accent: "", opacity: 0, image: "", mode: "" },
    ]),
    ("BlackWhiteTheme", "Black and white", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 0, kind: "monochrome", back: "255,255,255", top: "", bottom: "", border: "0,0,0", accent: "0,0,0", opacity: 0, image: "", mode: "" },
        Look { label: "255,255,255", key: "0,0,0", see_through: 0, kind: "monochrome", back: "0,0,0", top: "", bottom: "", border: "255,255,255", accent: "255,255,255", opacity: 0, image: "", mode: "" },
    ]),
    ("PoppyRedTheme", "Poppy red", [
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "blade", back: "158,61,41", top: "", bottom: "", border: "", accent: "195,56,28", opacity: 0, image: "", mode: "Dark" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "blade", back: "158,61,41", top: "", bottom: "", border: "", accent: "195,56,28", opacity: 0, image: "", mode: "Dark" },
    ]),
    ("IceBlueTheme", "Ice blue", [
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "blade", back: "116,130,139", top: "", bottom: "", border: "", accent: "60,105,141", opacity: 0, image: "", mode: "Dark" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "blade", back: "116,130,139", top: "", bottom: "", border: "", accent: "60,105,141", opacity: 0, image: "", mode: "Dark" },
    ]),
    ("PlatinumTheme", "Platinum", [
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "blade", back: "101,103,104", top: "", bottom: "", border: "", accent: "93,96,98", opacity: 0, image: "", mode: "Dark" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "blade", back: "101,103,104", top: "", bottom: "", border: "", accent: "93,96,98", opacity: 0, image: "", mode: "Dark" },
    ]),
    ("TangerineTidesTheme", "Tangerine tides", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 60, kind: "image", back: "", top: "", bottom: "", border: "", accent: "187,59,33", opacity: 54, image: "TouchKeyboardThemeLight003.jpg", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 84, kind: "image", back: "", top: "", bottom: "", border: "", accent: "187,59,33", opacity: 46, image: "TouchKeyboardThemeDark003.jpg", mode: "" },
    ]),
    ("LilacRiverTheme", "Lilac river", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 60, kind: "image", back: "", top: "", bottom: "", border: "", accent: "113,60,183", opacity: 54, image: "TouchKeyboardThemeLight001.jpg", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 84, kind: "image", back: "", top: "", bottom: "", border: "", accent: "113,60,183", opacity: 46, image: "TouchKeyboardThemeDark001.jpg", mode: "" },
    ]),
    ("SilkyDawnTheme", "Silky dawn", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 60, kind: "image", back: "", top: "", bottom: "", border: "", accent: "164,73,24", opacity: 54, image: "TouchKeyboardThemeLight002.jpg", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 84, kind: "image", back: "", top: "", bottom: "", border: "", accent: "164,73,24", opacity: 46, image: "TouchKeyboardThemeDark002.jpg", mode: "" },
    ]),
    ("IndigoBreezeTheme", "Indigo breeze", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 60, kind: "image", back: "", top: "", bottom: "", border: "", accent: "19,124,132", opacity: 54, image: "TouchKeyboardThemeLight000.jpg", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 84, kind: "image", back: "", top: "", bottom: "", border: "", accent: "19,124,132", opacity: 46, image: "TouchKeyboardThemeDark000.jpg", mode: "" },
    ]),
    ("PinkBlueTheme", "Pink and blue", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 0, kind: "vertgradient", back: "", top: "246,231,242", bottom: "210,233,255", border: "", accent: "160,53,147", opacity: 0, image: "", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "vertgradient", back: "", top: "114,71,102", bottom: "43,79,113", border: "", accent: "160,53,147", opacity: 0, image: "", mode: "" },
    ]),
    ("GreenPurpleTheme", "Green and purple", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 0, kind: "vertgradient", back: "", top: "227,246,230", bottom: "230,231,255", border: "", accent: "20,139,61", opacity: 0, image: "", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 87, kind: "vertgradient", back: "", top: "72,105,89", bottom: "77,66,108", border: "", accent: "20,139,61", opacity: 0, image: "", mode: "" },
    ]),
    ("PinkOrangeTheme", "Pink and orange", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 60, kind: "vertgradient", back: "", top: "244,159,203", bottom: "249,193,148", border: "", accent: "198,54,28", opacity: 0, image: "", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 84, kind: "vertgradient", back: "", top: "182,37,111", bottom: "227,114,22", border: "", accent: "198,54,28", opacity: 0, image: "", mode: "" },
    ]),
    ("BlueGreenTheme", "Blue and green", [
        Look { label: "0,0,0", key: "255,255,255", see_through: 60, kind: "vertgradient", back: "", top: "124,220,245", bottom: "132,255,196", border: "", accent: "19,124,132", opacity: 0, image: "", mode: "" },
        Look { label: "255,255,255", key: "255,255,255", see_through: 84, kind: "vertgradient", back: "", top: "9,149,186", bottom: "16,160,91", border: "", accent: "19,124,132", opacity: 0, image: "", mode: "" },
    ]),
];

fn set_theme(i: usize) -> bool {
    let (id, _, looks) = &KEYBOARDS[i];
    // the keyboard waits for the end of the change
    set_dword(TABTIP, "KeyboardTheme_Updating", 1);
    let mut ok = set_dword(TABTIP, "SelectedThemeIndex", i as u32);
    for (part, l) in ["SelectedThemeLight", "SelectedThemeDark"].iter().zip(looks) {
        let k = format!("{TABTIP}\\{part}");
        let image = if l.image.is_empty() { String::new() } else { expand_env(&format!(r"%SystemRoot%\web\touchkeyboard\{}", l.image)) };
        for (n, v) in [
            ("KeyLabelColor", l.label),
            ("SuggestionTextColor", l.label),
            ("KeyColor", l.key),
            ("KeyboardBackgroundType", l.kind),
            ("KeyboardBackgroundSolidColor", l.back),
            ("KeyboardBackgroundGradientColorTop", l.top),
            ("KeyboardBackgroundGradientColorBottom", l.bottom),
            ("BorderColor", l.border),
            ("AccentColor", l.accent),
            ("KeyboardBackgroundImagePath", &image),
            ("KeyboardBackgroundImageStretchType", "fill"),
            ("ThemeOverride", l.mode),
        ] {
            ok &= reg_set_string(HKEY_CURRENT_USER, &k, n, v);
        }
        for (n, v) in [("KeyTransparency", l.see_through), ("KeyboardBackgroundImageOpacity", l.opacity), ("HasBorder", u32::from(!l.border.is_empty()))] {
            ok &= set_dword(&k, n, v);
        }
    }
    ok &= set_dword(TABTIP, "ThemeDataVersion", 2) && reg_set_string(HKEY_CURRENT_USER, TABTIP, "SelectedThemeName", id);
    set_dword(TABTIP, "KeyboardTheme_Updating", 0);
    ok
}
pub fn rows() -> Vec<Row<'static>> {
    let names: Vec<&str> = KEYBOARDS.iter().map(|t| t.1).collect();
    vec![
        Row::section(tr!("Touch keyboard")),
        Row::pick(tr!("Keyboard theme"), tr!("Also for voice typing and the emoji panel"), &names, || {
            let now = reg_get_string(HKEY_CURRENT_USER, TABTIP, "SelectedThemeName")?;
            KEYBOARDS.iter().position(|t| t.0.eq_ignore_ascii_case(&now))
        }, |i, h| work(h, move || save(h, set_theme(i)))),
        Row::new(tr!("Keyboard size"), tr!("In percent"), Kind::Range(20.0, 200.0, Box::new(|| dword(TABTIP, "UserKeyboardScalingFactor", 100) as f64), Box::new(|v, h| save(h, set_dword(TABTIP, "UserKeyboardScalingFactor", v as u32))))),
        Row::reg(tr!("Key background"), tr!("Show a background behind each key"), TABTIP, "IsKeyBackgroundEnabled", 1, ""),
        Row::reg_pick(tr!("Key text size"), "", TABTIP, "KeyLabelSize", 0, &[(0, "Small"), (1, "Medium"), (2, "Large")], ""),
    ]
}
