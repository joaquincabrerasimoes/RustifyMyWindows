//! Colour palettes. Modern (Windows 11 Fluent dark/light), Classic (Windows 7), Midnight and
//! High contrast, combined with an accent colour and an independent graph style.
use crate::settings::{GraphStyle, ThemeKind};
use crate::util::*;

#[derive(Clone, Debug)]
pub struct Theme {
    pub dark: bool,
    pub classic: bool,
    pub bg: u32,
    pub content: u32,
    pub content_border: u32,
    pub text: u32,
    pub text2: u32,
    pub text3: u32,
    pub hover: u32,
    pub pressed: u32,
    pub selected: u32,
    pub selected_border: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub grid: u32,
    pub heat_lo: u32,
    pub heat_hi: u32,
    pub heat_text: u32,
    pub input_bg: u32,
    pub input_border: u32,
    pub tab_bg: u32,
    pub tab_active: u32,
    pub tab_border: u32,
    pub status_bg: u32,
    pub section_bar: u32,
    pub section_bar2: u32,
    pub graph_bg: u32,
    pub graph_grid: u32,
    pub graph_border: u32,
    pub cpu: u32,
    pub mem: u32,
    pub disk: u32,
    pub net: u32,
    pub gpu: u32,
    pub warn: u32,
    pub danger: u32,
    pub link: u32,
    pub suspended: u32,
    pub graph_style: GraphStyle,
}

pub const ACCENTS: [(&str, u32); 8] = [
    ("Blue", 0xd47800),
    ("Teal", 0xc3b700),
    ("Green", 0x3e8910),
    ("Purple", 0xb86487),
    ("Orange", 0x1050ca),
    ("Pink", 0x8c00e3),
    ("Red", 0x2311e8),
    ("Graphite", 0x7a7069),
];

pub fn system_prefers_dark() -> bool {
    reg_open(HKEY_CURRENT_USER_CONST, "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", crate::ffi::KEY_READ)
        .and_then(|k| reg_dword(&k, "AppsUseLightTheme"))
        .map(|v| v == 0)
        .unwrap_or(false)
}
const HKEY_CURRENT_USER_CONST: isize = crate::ffi::HKEY_CURRENT_USER;

impl Theme {
    pub fn build(kind: ThemeKind, accent_idx: usize, graph_style: GraphStyle) -> Theme {
        let kind = if kind == ThemeKind::System {
            if system_prefers_dark() {
                ThemeKind::Dark
            } else {
                ThemeKind::Light
            }
        } else {
            kind
        };
        let acc = ACCENTS[accent_idx % ACCENTS.len()].1;
        match kind {
            ThemeKind::Dark | ThemeKind::System => {
                let accent = blend(acc, 0xffffff, 0.45);
                Theme {
                    dark: true,
                    classic: false,
                    bg: rgb(32, 32, 32),
                    content: rgb(25, 25, 25),
                    content_border: rgb(45, 45, 45),
                    text: rgb(255, 255, 255),
                    text2: rgb(200, 200, 200),
                    text3: rgb(120, 120, 120),
                    hover: rgb(45, 45, 45),
                    pressed: rgb(55, 55, 55),
                    selected: rgb(45, 45, 45),
                    selected_border: rgb(70, 70, 70),
                    accent,
                    accent_text: rgb(0, 0, 0),
                    grid: rgb(50, 50, 50),
                    heat_lo: blend(rgb(25, 25, 25), accent, 0.14),
                    heat_hi: blend(rgb(25, 25, 25), accent, 0.55),
                    heat_text: rgb(255, 255, 255),
                    input_bg: rgb(45, 45, 45),
                    input_border: rgb(60, 60, 60),
                    tab_bg: rgb(32, 32, 32),
                    tab_active: rgb(25, 25, 25),
                    tab_border: rgb(55, 55, 55),
                    status_bg: rgb(32, 32, 32),
                    section_bar: rgb(44, 44, 44),
                    section_bar2: rgb(38, 38, 38),
                    graph_bg: rgb(25, 25, 25),
                    graph_grid: rgb(48, 48, 48),
                    graph_border: rgb(70, 70, 70),
                    cpu: rgb(60, 170, 220),
                    mem: rgb(170, 110, 220),
                    disk: rgb(110, 190, 60),
                    net: rgb(220, 140, 60),
                    gpu: rgb(80, 160, 230),
                    warn: rgb(250, 200, 60),
                    danger: rgb(255, 100, 100),
                    link: accent,
                    suspended: accent,
                    graph_style,
                }
            }
            ThemeKind::Light => {
                let accent = acc;
                Theme {
                    dark: false,
                    classic: false,
                    bg: rgb(243, 243, 243),
                    content: rgb(255, 255, 255),
                    content_border: rgb(229, 229, 229),
                    text: rgb(0, 0, 0),
                    text2: rgb(70, 70, 70),
                    text3: rgb(150, 150, 150),
                    hover: rgb(233, 233, 233),
                    pressed: rgb(220, 220, 220),
                    selected: rgb(204, 232, 255),
                    selected_border: rgb(153, 209, 255),
                    accent,
                    accent_text: rgb(255, 255, 255),
                    grid: rgb(232, 232, 232),
                    heat_lo: rgb(255, 244, 196),
                    heat_hi: rgb(255, 196, 92),
                    heat_text: rgb(0, 0, 0),
                    input_bg: rgb(255, 255, 255),
                    input_border: rgb(210, 210, 210),
                    tab_bg: rgb(243, 243, 243),
                    tab_active: rgb(255, 255, 255),
                    tab_border: rgb(218, 218, 218),
                    status_bg: rgb(240, 240, 240),
                    section_bar: rgb(236, 236, 236),
                    section_bar2: rgb(222, 222, 222),
                    graph_bg: rgb(255, 255, 255),
                    graph_grid: rgb(230, 236, 242),
                    graph_border: rgb(180, 200, 220),
                    cpu: rgb(17, 125, 187),
                    mem: rgb(139, 18, 174),
                    disk: rgb(77, 166, 12),
                    net: rgb(167, 79, 1),
                    gpu: rgb(17, 125, 187),
                    warn: rgb(200, 140, 0),
                    danger: rgb(200, 30, 30),
                    link: accent,
                    suspended: accent,
                    graph_style,
                }
            }
            ThemeKind::Classic => Theme {
                dark: false,
                classic: true,
                bg: rgb(240, 240, 240),
                content: rgb(255, 255, 255),
                content_border: rgb(160, 160, 160),
                text: rgb(0, 0, 0),
                text2: rgb(50, 50, 50),
                text3: rgb(140, 140, 140),
                hover: rgb(229, 243, 251),
                pressed: rgb(204, 232, 255),
                selected: rgb(51, 153, 255),
                selected_border: rgb(51, 153, 255),
                accent: rgb(51, 153, 255),
                accent_text: rgb(255, 255, 255),
                grid: rgb(240, 240, 240),
                heat_lo: rgb(255, 250, 225),
                heat_hi: rgb(255, 214, 140),
                heat_text: rgb(0, 0, 0),
                input_bg: rgb(255, 255, 255),
                input_border: rgb(171, 173, 179),
                tab_bg: rgb(240, 240, 240),
                tab_active: rgb(255, 255, 255),
                tab_border: rgb(137, 140, 149),
                status_bg: rgb(240, 240, 240),
                section_bar: rgb(232, 232, 232),
                section_bar2: rgb(205, 205, 205),
                graph_bg: rgb(0, 0, 0),
                graph_grid: rgb(0, 128, 64),
                graph_border: rgb(0, 0, 0),
                cpu: rgb(0, 255, 0),
                mem: rgb(255, 255, 0),
                disk: rgb(0, 255, 0),
                net: rgb(0, 255, 255),
                gpu: rgb(0, 255, 0),
                warn: rgb(200, 140, 0),
                danger: rgb(220, 0, 0),
                link: rgb(0, 102, 204),
                suspended: rgb(0, 102, 204),
                graph_style,
            },
            ThemeKind::Midnight => {
                let accent = blend(acc, 0xffffff, 0.35);
                Theme {
                    dark: true,
                    classic: false,
                    bg: rgb(10, 12, 22),
                    content: rgb(14, 17, 30),
                    content_border: rgb(32, 38, 62),
                    text: rgb(230, 236, 255),
                    text2: rgb(160, 170, 205),
                    text3: rgb(95, 105, 140),
                    hover: rgb(26, 31, 54),
                    pressed: rgb(34, 40, 70),
                    selected: rgb(30, 38, 72),
                    selected_border: rgb(60, 72, 130),
                    accent,
                    accent_text: rgb(0, 0, 0),
                    grid: rgb(26, 31, 50),
                    heat_lo: blend(rgb(14, 17, 30), accent, 0.12),
                    heat_hi: blend(rgb(14, 17, 30), accent, 0.55),
                    heat_text: rgb(240, 244, 255),
                    input_bg: rgb(22, 26, 45),
                    input_border: rgb(40, 47, 80),
                    tab_bg: rgb(10, 12, 22),
                    tab_active: rgb(14, 17, 30),
                    tab_border: rgb(32, 38, 62),
                    status_bg: rgb(10, 12, 22),
                    section_bar: rgb(22, 26, 45),
                    section_bar2: rgb(18, 21, 38),
                    graph_bg: rgb(8, 10, 20),
                    graph_grid: rgb(24, 30, 52),
                    graph_border: rgb(45, 55, 90),
                    cpu: rgb(0, 220, 255),
                    mem: rgb(200, 120, 255),
                    disk: rgb(120, 255, 120),
                    net: rgb(255, 170, 60),
                    gpu: rgb(90, 160, 255),
                    warn: rgb(255, 210, 80),
                    danger: rgb(255, 90, 110),
                    link: accent,
                    suspended: accent,
                    graph_style,
                }
            }
            ThemeKind::HighContrast => Theme {
                dark: true,
                classic: false,
                bg: rgb(0, 0, 0),
                content: rgb(0, 0, 0),
                content_border: rgb(255, 255, 255),
                text: rgb(255, 255, 255),
                text2: rgb(255, 255, 255),
                text3: rgb(63, 242, 63),
                hover: rgb(30, 30, 30),
                pressed: rgb(60, 60, 60),
                selected: rgb(26, 235, 255),
                selected_border: rgb(255, 255, 255),
                accent: rgb(255, 255, 0),
                accent_text: rgb(0, 0, 0),
                grid: rgb(80, 80, 80),
                heat_lo: rgb(0, 0, 0),
                heat_hi: rgb(90, 70, 0),
                heat_text: rgb(255, 255, 255),
                input_bg: rgb(0, 0, 0),
                input_border: rgb(255, 255, 255),
                tab_bg: rgb(0, 0, 0),
                tab_active: rgb(0, 0, 0),
                tab_border: rgb(255, 255, 255),
                status_bg: rgb(0, 0, 0),
                section_bar: rgb(0, 0, 0),
                section_bar2: rgb(40, 40, 40),
                graph_bg: rgb(0, 0, 0),
                graph_grid: rgb(60, 60, 60),
                graph_border: rgb(255, 255, 255),
                cpu: rgb(26, 235, 255),
                mem: rgb(255, 255, 0),
                disk: rgb(63, 242, 63),
                net: rgb(255, 140, 0),
                gpu: rgb(26, 235, 255),
                warn: rgb(255, 255, 0),
                danger: rgb(255, 80, 80),
                link: rgb(255, 255, 0),
                suspended: rgb(26, 235, 255),
                graph_style,
            },
        }
    }

    pub fn heat(&self, t: f32) -> u32 {
        if t <= 0.0 {
            return self.heat_lo;
        }
        // perceptual boost so small loads are already visible
        let t = t.clamp(0.0, 1.0).sqrt();
        blend(self.heat_lo, self.heat_hi, t)
    }

    /// Graph colours for a resource line: (background, grid, line, fill)
    pub fn graph_colors(&self, line: u32) -> (u32, u32, u32, u32) {
        match self.graph_style {
            GraphStyle::Classic => {
                let l = if self.classic { line } else { classic_line(line) };
                (0x000000, rgb(0, 128, 64), l, blend(0x000000, l, 0.35))
            }
            _ => {
                let bg = self.graph_bg;
                (bg, blend(bg, line, 0.14), line, blend(bg, line, 0.18))
            }
        }
    }
}

/// Map a modern resource colour to a phosphor-style colour for classic graphs.
fn classic_line(c: u32) -> u32 {
    let r = c & 0xff;
    let g = (c >> 8) & 0xff;
    let b = (c >> 16) & 0xff;
    if r > g && r > b {
        rgb(255, 200, 0)
    } else if b > g && r > 120 {
        rgb(255, 255, 0)
    } else {
        rgb(0, 255, 0)
    }
}
