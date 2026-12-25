//! Rusty Explorer's own desktop pictures, painted for the size of the screen: a stripped-down
//! Windows has none, and Microsoft's are not ours to give. No Windows calls in here.

/// Name, painter, dark, accent (0xRRGGBB).
pub const ALL: [(&str, Paint, bool, u32); 6] = [
    ("Ember", ember, true, 0xD9622B),
    ("Tide", tide, true, 0x2F7FE0),
    ("Silk", silk, false, 0x2B78C8),
    ("Aurora", aurora, true, 0x1FA67A),
    ("Ridges", ridges, false, 0x3C8791),
    ("Dusk", dusk, true, 0xB4507E),
];
type C = [f32; 3];
/// The colour (0 to 1, as the screen shows it) at x (0 to width / height) and y (0 to 1).
type Paint = fn(f32, f32, f32) -> C;

/// A picture as BGRA rows.
pub fn paint(i: usize, w: usize, h: usize) -> Vec<u8> {
    let f = ALL[i % ALL.len()].1;
    // edges are about a pixel soft on a big screen; the small ones take several looks at each pixel
    let n = match h {
        0..=400 => 4,
        401..=1500 => 2,
        _ => 1,
    };
    let mut px = vec![255u8; w * h * 4];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let rows = h.div_ceil(threads);
    std::thread::scope(|s| {
        for (part, chunk) in px.chunks_mut(rows * w * 4).enumerate() {
            s.spawn(move || {
                for (y, row) in chunk.chunks_exact_mut(w * 4).enumerate() {
                    let y = part * rows + y;
                    for (x, p) in row.chunks_exact_mut(4).enumerate() {
                        let mut c = [0f32; 3];
                        for s in 0..n * n {
                            let at = |v: usize, s: usize| (v as f32 + (s as f32 + 0.5) / n as f32) / h as f32;
                            let one = f(at(x, s % n), at(y, s / n), w as f32 / h as f32);
                            c = std::array::from_fn(|k| c[k] + one[k] / (n * n) as f32);
                        }
                        // a grain too fine to see keeps the long gradients from showing steps
                        let grain = (hash(x as i32, y as i32) - 0.5) / 255.0;
                        for k in 0..3 {
                            p[2 - k] = ((c[k] + grain).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                        }
                    }
                }
            });
        }
    });
    px
}

fn hash(x: i32, y: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    n = (n ^ n >> 15).wrapping_mul(0x2C1B_3C6D);
    n = (n ^ n >> 12).wrapping_mul(0x297A_2D39);
    ((n ^ n >> 15) & 0xFF_FFFF) as f32 / 16_777_216.0
}
fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn mix(a: C, b: C, t: f32) -> C {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn hex(c: u32) -> C {
    [(c >> 16 & 255) as f32 / 255.0, (c >> 8 & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}
/// Smooth noise along a line, -1 to 1.
fn wave(x: f32, seed: i32) -> f32 {
    let i = x.floor();
    let t = x - i;
    let t = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (a, b) = (hash(i as i32, seed), hash(i as i32 + 1, seed));
    (a + (b - a) * t) * 2.0 - 1.0
}
fn fractal(x: f32, seed: i32, octaves: i32) -> f32 {
    let (mut v, mut k, mut f) = (0.0, 0.5, 1.0);
    for o in 0..octaves {
        v += wave(x * f, seed + o * 17) * k;
        k *= 0.5;
        f *= 2.03;
    }
    v
}

/// Sheets that overlap like folded cloth, each lit along its upper edge and shading the one behind.
struct Cloth {
    back: [C; 2],
    /// Colours from the sheet behind to the one in front: in the shade, lit.
    sheets: [(C, C); 7],
    glow: C,
    shadow: f32,
    /// What a shadow leaves of each colour.
    shade: C,
}
fn cloth(x: f32, y: f32, aspect: f32, s: &Cloth) -> C {
    let u = x / aspect;
    // the folds gather in the middle right and open towards the sides
    let (dx, dy) = (u - 0.62, y - 0.5);
    let halo = (-(dx * dx * 5.0 + dy * dy * 4.0)).exp();
    let mut c = mix(mix(s.back[0], s.back[1], smooth(0.0, 1.0, y * 0.6 + u * 0.4)), s.glow, halo * 0.35);
    let n = s.sheets.len() as f32;
    for (i, (shade, lit)) in s.sheets.iter().enumerate() {
        let k = i as f32 / (n - 1.0);
        let spread = 0.40 + 0.80 * ((u - 0.36) * (u - 0.36) + 0.004).powf(0.62);
        let mid = 0.66 - 0.24 * (u * 2.6 + 0.35).sin();
        let bend = 0.055 * (u * (4.2 + k * 1.1) + k * 2.1).sin() + 0.02 * (u * 9.0 - k * 3.4).sin();
        let edge = mid + (k - 0.46) * spread + bend;
        let d = y - edge;
        // what lies behind gets darker right above the sheet
        if d < 0.0 {
            let near = (d * 24.0).exp() * s.shadow;
            c = mix(c, [c[0] * s.shade[0], c[1] * s.shade[1], c[2] * s.shade[2]], near);
        }
        let inside = smooth(-0.0007, 0.0007, d);
        if inside > 0.0 {
            // light falls on the edge and turns with the fold
            let turn = 0.5 + 0.5 * (u * (3.1 + k) + k * 4.4 + d * 3.0).sin();
            let fall = (-d.max(0.0) * (5.5 - 2.0 * k)).exp();
            let light = (fall * (0.45 + 0.55 * turn) + 0.10 * turn).clamp(0.0, 1.0);
            let mut sheet = mix(*shade, *lit, light);
            let rim = (-d.max(0.0) * 260.0).exp() * (0.25 + 0.75 * turn) * 0.55;
            sheet = mix(sheet, mix(*lit, [1.0, 1.0, 1.0], 0.55), rim);
            c = mix(c, sheet, inside);
        }
    }
    c
}
fn sheets(from: (u32, u32), mid: (u32, u32), to: (u32, u32)) -> [(C, C); 7] {
    std::array::from_fn(|i| {
        let k = i as f32 / 6.0;
        let at = |a: u32, b: u32, c: u32| if k < 0.5 { mix(hex(a), hex(b), k * 2.0) } else { mix(hex(b), hex(c), k * 2.0 - 1.0) };
        (at(from.0, mid.0, to.0), at(from.1, mid.1, to.1))
    })
}
fn once(cell: &'static std::sync::OnceLock<Cloth>, make: fn() -> Cloth) -> &'static Cloth {
    cell.get_or_init(make)
}
fn ember(x: f32, y: f32, a: f32) -> C {
    static S: std::sync::OnceLock<Cloth> = std::sync::OnceLock::new();
    cloth(x, y, a, once(&S, || Cloth { back: [hex(0x0B0A0D), hex(0x1A0F0D)], sheets: sheets((0x2A0F0C, 0xF2A03C), (0x5A1A0E, 0xF0692A), (0x1C0A0C, 0xA8321C)), glow: hex(0x8A3214), shadow: 0.85, shade: [0.24, 0.13, 0.14] }))
}
fn tide(x: f32, y: f32, a: f32) -> C {
    static S: std::sync::OnceLock<Cloth> = std::sync::OnceLock::new();
    cloth(x, y, a, once(&S, || Cloth { back: [hex(0x050912), hex(0x0A1626)], sheets: sheets((0x0A2A4A, 0x5FD4E8), (0x0A2C78, 0x3C86F4), (0x0B1038, 0x3B48C8)), glow: hex(0x16508F), shadow: 0.85, shade: [0.12, 0.17, 0.30] }))
}
fn silk(x: f32, y: f32, a: f32) -> C {
    static S: std::sync::OnceLock<Cloth> = std::sync::OnceLock::new();
    cloth(x, y, a, once(&S, || Cloth { back: [hex(0xDCE9F3), hex(0xBFD5E6)], sheets: sheets((0x9DC3DE, 0xF3F9FD), (0x6EA6D2, 0xDDEEFA), (0x3F7DBB, 0xA9D0EE)), glow: hex(0xFAFCFE), shadow: 0.80, shade: [0.58, 0.72, 0.84] }))
}

/// Mountains one behind the other, paler with the distance.
struct Land {
    sky: [C; 3],
    far: C,
    near: C,
    mist: C,
    sun: (f32, f32, f32),
    sun_color: C,
}
fn land(x: f32, y: f32, aspect: f32, s: &Land) -> C {
    let mut c = if y < 0.38 { mix(s.sky[0], s.sky[1], smooth(0.0, 0.38, y)) } else { mix(s.sky[1], s.sky[2], smooth(0.38, 0.68, y)) };
    let (sx, sy) = (x - s.sun.0 * aspect, y - s.sun.1);
    let d = (sx * sx + sy * sy).sqrt();
    c = mix(c, s.sun_color, 0.55 * (-d * 3.4).exp());
    c = mix(c, mix(s.sun_color, [1.0; 3], 0.5), 1.0 - smooth(s.sun.2 - 0.0012, s.sun.2 + 0.0012, d));
    for i in 0..7 {
        let k = i as f32 / 6.0;
        let base = 0.50 + 0.075 * i as f32;
        let tall = 0.13 + 0.035 * (1.0 - k);
        let ridge = base - tall * (0.55 * fractal(x * (1.25 + 0.42 * k) + i as f32 * 7.3, 40 + i, 6) + 0.30);
        let inside = smooth(-0.0009, 0.0009, y - ridge);
        if inside > 0.0 {
            let body = mix(s.far, s.near, k.powf(0.85));
            // mist gathers at the foot
            let foot = smooth(0.0, 0.20, y - ridge) * (0.72 - 0.60 * k);
            c = mix(c, mix(body, s.mist, foot), inside);
        }
    }
    c
}
fn ridges(x: f32, y: f32, a: f32) -> C {
    land(x, y, a, &Land { sky: [hex(0x8FC1D4), hex(0xCFE5E6), hex(0xF7EBD8)], far: hex(0xA9CBD0), near: hex(0x17434B), mist: hex(0xEAF0EA), sun: (0.68, 0.33, 0.036), sun_color: hex(0xFFF0CF) })
}
fn dusk(x: f32, y: f32, a: f32) -> C {
    land(x, y, a, &Land { sky: [hex(0x1C1B3F), hex(0x7A3B72), hex(0xF08A5D)], far: hex(0xA5506F), near: hex(0x120E22), mist: hex(0xD9775F), sun: (0.33, 0.47, 0.052), sun_color: hex(0xFFC27A) })
}

fn aurora(x: f32, y: f32, aspect: f32) -> C {
    let u = x / aspect;
    let mut c = mix(hex(0x050A18), hex(0x0E2A3A), smooth(0.1, 0.85, y));
    // stars: one in some of the cells of a grid
    let g = 90.0;
    let (cx, cy) = ((x * g).floor(), (y * g).floor());
    let r = hash(cx as i32, cy as i32 + 900);
    if r > 0.90 {
        let (px, py) = (0.2 + 0.6 * hash(cx as i32, cy as i32 + 1900), 0.2 + 0.6 * hash(cx as i32, cy as i32 + 2900));
        let d = ((x * g - cx - px).powi(2) + (y * g - cy - py).powi(2)).sqrt();
        let b = (1.0 - smooth(0.02, 0.09, d)) * (r - 0.90) * 8.5 * (1.0 - smooth(0.45, 0.8, y));
        c = mix(c, [0.86, 0.93, 1.0], b.min(1.0));
    }
    // curtains hanging from a wavy hem, brightest at the bottom
    for (i, (low, high)) in [(0x1FD49A, 0x2B4FB0), (0x3BE08A, 0x7A3FB8), (0x22C7B8, 0x3A3FA0)].into_iter().enumerate() {
        let f = i as f32;
        let hem = 0.60 - 0.13 * f + 0.085 * (u * (4.4 + f) + f * 2.2).sin() + 0.035 * (u * 10.0 + f * 1.3).sin();
        let up = hem - y;
        let fade = if up < 0.0 { (up * 42.0).exp() } else { (-up * (4.4 - f * 0.5)).exp() };
        let rays = 0.62 + 0.38 * wave(u * 34.0 + 1.6 * (y * 3.0 + f).sin() * 0.4, 300 + i as i32) * (0.6 + 0.4 * wave(u * 9.0, 330 + i as i32));
        let along = 0.35 + 0.65 * smooth(-0.5, 0.7, wave(u * 3.1 + f * 5.0, 360 + i as i32));
        let v = (fade * rays * along * (0.80 - 0.14 * f)).clamp(0.0, 1.0);
        let col = mix(hex(low), hex(high), smooth(0.02, 0.42, up));
        c = [c[0] + col[0] * v * (1.0 - c[0]), c[1] + col[1] * v * (1.0 - c[1]), c[2] + col[2] * v * (1.0 - c[2])];
    }
    for i in 0..3 {
        let k = i as f32 / 2.0;
        let ridge = 0.80 + 0.07 * i as f32 - 0.11 * (0.6 * fractal(x * (1.5 + 0.5 * k) + i as f32 * 5.1, 80 + i, 6) + 0.25);
        c = mix(c, mix(hex(0x0C2633), hex(0x03070D), k), smooth(-0.0009, 0.0009, y - ridge));
    }
    c
}
