//! The pictures of the puzzle: some are painted by code, the animals are photos (`photos/CREDITS.md`). Each is written as a
//! file the first time it is used.
use std::path::Path;

/// Never translated: they are in the file of the widgets.
pub const NAMES: [&str; 3] = ["hills", "sea", "gears"];
const N: usize = 480;
type C = [f32; 3];
/// Photos anyone may use for anything (CC0), square.
macro_rules! photos {
    ($($n:literal),*) => { [$(($n, include_bytes!(concat!("../photos/", $n, ".jpg")))),*] };
}
pub const ANIMALS: [(&str, &[u8]); 10] = photos!("butterfly", "capybara", "elephant", "giraffe", "kitten", "macaw", "penguin", "panda", "turtle", "tiger");

/// Is it the name of one of these?
pub fn ours(n: &str) -> bool {
    NAMES.contains(&n) || ANIMALS.iter().any(|a| a.0 == n)
}
pub fn name(n: &str) -> &'static str {
    match n {
        "butterfly" => tr!("Butterfly"),
        "capybara" => tr!("Capybara"),
        "elephant" => tr!("Elephant"),
        "giraffe" => tr!("Giraffe"),
        "kitten" => tr!("Kitten"),
        "macaw" => tr!("Macaw"),
        "penguin" => tr!("Penguin"),
        "panda" => tr!("Red panda"),
        "turtle" => tr!("Sea turtle"),
        "tiger" => tr!("Tiger"),
        "hills" => tr!("Hills"),
        "sea" => tr!("Sea at night"),
        _ => tr!("Gears"),
    }
}
/// The file of a picture, painted now if it isn't there. (The number is of the painting: another one, another file.)
pub fn file(folder: &str, name: &str) -> Option<String> {
    let photo = ANIMALS.iter().find(|a| a.0 == name);
    let path = format!(r"{folder}\{name}-1.{}", if photo.is_some() { "jpg" } else { "png" });
    if !Path::new(&path).is_file() {
        let new = format!("{path}.new");
        std::fs::write(&new, photo.map_or_else(|| png(&paint(name)), |p| p.1.to_vec())).and_then(|_| std::fs::rename(&new, &path)).ok()?;
    }
    Some(path)
}

fn hex(v: u32) -> C {
    [(v >> 16 & 255) as f32 / 255.0, (v >> 8 & 255) as f32 / 255.0, (v & 255) as f32 / 255.0]
}
fn mix(a: C, b: C, t: f32) -> C {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}
fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn chance(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ h >> 15).wrapping_mul(0xC2B2_AE3D);
    ((h ^ h >> 13) & 0xFFFF) as f32 / 65535.0
}
fn noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (u, v) = (step(0.0, 1.0, x - xi), step(0.0, 1.0, y - yi));
    let at = |dx: i32, dy: i32| chance(xi as i32 + dx, yi as i32 + dy);
    let row = |dy| at(0, dy) + (at(1, dy) - at(0, dy)) * u;
    row(0) + (row(1) - row(0)) * v
}
fn cloudy(x: f32, y: f32) -> f32 {
    (0..5).map(|i| noise(x * (1 << i) as f32 + i as f32 * 17.0, y * (1 << i) as f32) / (2 << i) as f32).sum()
}

/// Red, green, blue.
fn paint(name: &str) -> Vec<u8> {
    let color = match name {
        "hills" => hills,
        "sea" => sea,
        _ => gears,
    };
    let mut out = Vec::with_capacity(N * N * 3);
    for y in 0..N {
        for x in 0..N {
            let mut c = [0.0f32; 3];
            for i in 0..4 {
                let p = color((x as f32 + 0.25 + (i % 2) as f32 * 0.5) / N as f32, (y as f32 + 0.25 + (i / 2) as f32 * 0.5) / N as f32);
                (0..3).for_each(|k| c[k] += p[k].clamp(0.0, 1.0) / 4.0);
            }
            out.extend(c.map(|v| (v * 255.0 + 0.5) as u8));
        }
    }
    out
}

/// A morning: a low sun, four rows of hills in the mist and a house.
fn hills(x: f32, y: f32) -> C {
    let (sx, sy) = (0.68, 0.36);
    let far = (x - sx).hypot(y - sy);
    let mut c = mix(hex(0x3f7fc4), hex(0xffd9a0), y / 0.55);
    c = mix(c, hex(0xffffff), step(0.5, 0.75, cloudy(x * 3.0, y * 9.0)) * 0.55 * (1.0 - step(0.3, 0.5, y)));
    c = mix(c, hex(0xfff1c4), (1.0 - far / 0.35).max(0.0).powi(2) * 0.8);
    c = mix(c, hex(0xfffbe8), 1.0 - step(0.072, 0.076, far));
    let rows = [(0.50, 0.10, 2.3, 0.4, 0x8fb0c9), (0.58, 0.09, 3.1, 7.0, 0x6d9d8d), (0.68, 0.10, 2.1, 3.3, 0x4c8a4a), (0.82, 0.08, 1.7, 9.1, 0x2f6b34)];
    for (i, (base, high, often, seed, color)) in rows.into_iter().enumerate() {
        let top = base - high * (((x * often + seed) * 2.0).sin() * 0.5 + (cloudy(x * 4.0 + seed, seed) - 0.5));
        if y < top {
            continue;
        }
        let grass = cloudy(x * 26.0, y * 60.0) - 0.5;
        c = mix(hex(color), mix(hex(color), [0.0; 3], 0.35), (y - top) / 0.3);
        c = c.map(|v| v + grass * 0.05 * (i + 1) as f32);
        // the light of the sun on the edge, and mist in the valley
        c = mix(c, hex(0xffe7a8), (1.0 - (y - top) / 0.02).max(0.0) * 0.45);
        c = mix(c, hex(0xf4e6d0), step(0.03, 0.16, y - top) * [0.5, 0.38, 0.2, 0.0][i]);
    }
    let (hx, hy) = (x - 0.24, y - 0.70);
    if hx.abs() < 0.055 && (0.0..0.075).contains(&hy) {
        let window = (hx.abs() - 0.026).abs() < 0.011 && (hy - 0.034).abs() < 0.013;
        c = if window { hex(0xffd873) } else { mix(hex(0xf3ead8), hex(0xc9b79c), hx / 0.11 + 0.5) };
    } else if (-0.05..=0.0).contains(&hy) && hx.abs() < 0.068 + hy * 1.36 {
        c = mix(hex(0xb4452f), hex(0x7f2b1d), hx / 0.13 + 0.5);
    }
    c
}

/// A moon over the water, a boat and stars.
fn sea(x: f32, y: f32) -> C {
    let (mx, my, level) = (0.62, 0.24, 0.58);
    let far = (x - mx).hypot(y - my);
    if y < level {
        let mut c = mix(hex(0x0b1538), hex(0x3b4f8f), y / level);
        let (gx, gy) = ((x * 34.0).floor(), (y * 34.0).floor());
        let (px, py) = (x * 34.0 - gx - 0.2 - 0.6 * chance(gx as i32, gy as i32), y * 34.0 - gy - 0.2 - 0.6 * chance(gy as i32, gx as i32 + 99));
        if chance(gx as i32 + 7, gy as i32 + 3) > 0.72 {
            c = mix(c, hex(0xffffff), (1.0 - px.hypot(py) / 0.12).max(0.0) * (1.0 - y / level));
        }
        c = mix(c, hex(0xc9d6ff), (1.0 - far / 0.4).max(0.0).powi(3) * 0.7);
        c = mix(c, mix(hex(0xfff8e4), hex(0xd6cfc0), step(0.5, 0.62, cloudy(x * 14.0, y * 14.0))), 1.0 - step(0.098, 0.102, far));
        c = mix(c, hex(0x8d9bd0), step(0.52, 0.8, cloudy(x * 2.5 + 4.0, y * 11.0)) * 0.6);
        let top = 0.575 - 0.12 * (1.0 - (x - 0.1).abs() / 0.22).max(0.0) - 0.02 * cloudy(x * 20.0, 1.0);
        if y > top && x < 0.33 {
            c = hex(0x0a1230);
        }
        // the boat: a mast and two sails
        let (bx, by) = (x - 0.36, y - 0.6);
        if (by > -0.2 && by < -0.03) && (bx > 0.004 && bx < (by + 0.2) * 0.52 || bx < -0.004 && bx > -(by + 0.17) * 0.4) {
            c = mix(hex(0xf6efe2), hex(0xb9b4c8), (by + 0.2) / 0.2);
        }
        return c;
    }
    let deep = (y - level) / (1.0 - level);
    let wave = cloudy(x * (10.0 - 6.0 * deep) + 3.0, y * 70.0 / (0.6 + 1.6 * deep));
    let mut c = mix(hex(0x2b3f7e), hex(0x070f2a), deep);
    c = c.map(|v| v + (wave - 0.5) * 0.18);
    // the way of the moon on the water
    let wide = 0.05 + 0.16 * deep;
    c = mix(c, hex(0xfff3d2), (1.0 - (x - mx).abs() / wide).max(0.0) * step(0.46, 0.62, wave) * 0.95);
    let (bx, by) = (x - 0.36, y - 0.6);
    if by.abs() < 0.03 && bx.abs() < 0.12 - (by + 0.03) * 0.7 {
        c = mix(hex(0x8a3b2a), hex(0x3a1510), (by + 0.03) / 0.06);
    }
    c
}

/// Brass and steel wheels on rusty iron.
fn gears(x: f32, y: f32) -> C {
    let rust = cloudy(x * 7.0, y * 7.0);
    let mut c = mix(hex(0x4a2415), hex(0xa4552a), step(0.3, 0.7, rust)).map(|v| v * (0.75 + 0.5 * cloudy(x * 60.0, y * 60.0)));
    let wheels = [(0.30, 0.33, 0.25, 16, 0.0, 0xd9a441, 0x7c4f14), (0.735, 0.525, 0.20, 13, 0.24, 0xc3ccd4, 0x56626d), (0.36, 0.83, 0.165, 11, 0.1, 0xc97b45, 0x5e2c12), (0.80, 0.13, 0.13, 9, 0.2, 0x8fa7b8, 0x35495a), (0.78, 0.90, 0.12, 8, 0.3, 0xe0bc63, 0x80561a)];
    for (gx, gy, r, teeth, turn, light, dark) in wheels {
        let wheel = |x: f32, y: f32| {
            let (dx, dy) = (x - gx, y - gy);
            let (d, a) = (dx.hypot(dy), dy.atan2(dx) / std::f32::consts::TAU + turn);
            let tooth = step(-0.25, 0.25, (a * teeth as f32 * std::f32::consts::TAU).sin());
            let spoke = ((a * 5.0).rem_euclid(1.0) - 0.5).abs() * d * std::f32::consts::TAU / 5.0;
            let on = d < r * (0.86 + 0.14 * tooth) && d > r * 0.13 && (d > r * 0.62 || d < r * 0.3 || spoke < r * 0.075);
            (on, d)
        };
        // its shadow falls down and to the right
        if wheel(x - 0.012, y - 0.016).0 {
            c = c.map(|v| v * 0.42);
        }
        let (on, d) = wheel(x, y);
        if on {
            let shine = 0.5 - (x - gx + y - gy) / (2.4 * r);
            let turned = 0.06 * (d * 420.0).sin() + 0.12 * (cloudy(x * 40.0, y * 40.0) - 0.5);
            c = mix(hex(dark), hex(light), shine + turned);
            let edge = [r * 0.62, r * 0.3, r * 0.13].into_iter().map(|e| (d - e).abs()).fold(f32::MAX, f32::min);
            c = c.map(|v| v * (0.7 + 0.3 * step(0.0, 0.008, edge)));
        }
    }
    // darker towards the corners
    let v = 1.12 - 0.5 * (x - 0.5).hypot(y - 0.5);
    c.map(|k| k * v)
}

/// A PNG without compression: it needs no code to compress, and there are three of these.
fn png(rgb: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(rgb.len() + N);
    for row in rgb.chunks(N * 3) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let mut parts = raw.chunks(65535).peekable();
    while let Some(p) = parts.next() {
        z.push(parts.peek().is_none() as u8);
        z.extend((p.len() as u16).to_le_bytes());
        z.extend((!(p.len() as u16)).to_le_bytes());
        z.extend_from_slice(p);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for v in &raw {
        a = (a + *v as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend((b << 16 | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let body: Vec<u8> = [name, data].concat();
        out.extend_from_slice(&body);
        out.extend(crc(&body).to_be_bytes());
    };
    let side = (N as u32).to_be_bytes();
    chunk(b"IHDR", &[&side[..], &side, &[8, 2, 0, 0, 0]].concat());
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}
fn crc(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |mut c, v| {
        c ^= *v as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ c >> 1 } else { c >> 1 };
        }
        c
    })
}
