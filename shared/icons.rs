// The icons of every project, drawn per pixel, and the .res that holds them and the program's name
// and version (no image files, no rc.exe). Included by the build.rs of the apps, the plugins and the
// installer, which link `app_res(..)`.
//
// Each app is a plate of forged, rusted iron with its symbol cut out and light behind it; the
// installer (`Logo`) is an enamelled window whose paint comes off to show that iron, and the OneDrive
// plugins are a cloud of the same kind (`OneDrive`). The ones of the Voicemeeter, Phone Link, Battery Monitor, Widgets, Spotify, Logitech, AULA, SteelSeries and Focusrite plugins are plain (`Vm`, `Phone`, `Battery`, `Widgets`, `Music`, `Mouse`, `Keys`, `Headset`, `Dial`). Small icons have drawings of their own, on a grid of 16 or 32 units, instead of being scaled down.
//
// To look at them, compile this file with a main() that writes `icon_pixels(app, size)`.

#[derive(Clone, Copy, PartialEq)]
#[allow(dead_code)] // each build script uses its own
enum App { Logo, Explorer, Tasks, Paint, Photos, Calc, Camera, Snip, ControlPanel, OneDrive, Cloud, Calendar, CalendarPanes, Notepad, Vm, VmLine, Phone, PhoneLine, Battery, BatteryLine, Widgets, WidgetsLine, Music, MusicLine, Mouse, MouseLine, Keys, KeysLine, Headset, HeadsetLine, Dial, DialLine }
type C = [f32; 3];
type P = (f32, f32);

fn mix(a: C, b: C, t: f32) -> C { let t = t.clamp(0.0, 1.0); [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t] }
fn mul(a: C, k: f32) -> C { [a[0] * k, a[1] * k, a[2] * k] }
fn hex(v: u32) -> C { [(v >> 16) as f32 / 255.0, (v >> 8 & 255) as f32 / 255.0, (v & 255) as f32 / 255.0] }
fn step(a: f32, b: f32, x: f32) -> f32 { let t = ((x - a) / (b - a)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }

// ---- distances: negative inside, in pixels of the drawing grid ----
fn rect(p: P, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let (qx, qy) = ((p.0 - (x0 + x1) / 2.0).abs() - (x1 - x0) / 2.0 + r, (p.1 - (y0 + y1) / 2.0).abs() - (y1 - y0) / 2.0 + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}
fn circle(p: P, x: f32, y: f32, r: f32) -> f32 { (p.0 - x).hypot(p.1 - y) - r }
fn line(p: P, w: f32, pts: &[P]) -> f32 {
    let mut d = f32::MAX;
    for s in pts.windows(2) {
        let (ax, ay) = (p.0 - s[0].0, p.1 - s[0].1);
        let (bx, by) = (s[1].0 - s[0].0, s[1].1 - s[0].1);
        let t = ((ax * bx + ay * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
        d = d.min((ax - bx * t).hypot(ay - by * t));
    }
    d - w / 2.0
}
fn poly(p: P, v: &[P]) -> f32 {
    let mut d = f32::MAX;
    let mut inside = false;
    for i in 0..v.len() {
        let (a, b) = (v[i], v[(i + 1) % v.len()]);
        d = d.min(line(p, 0.0, &[a, b]));
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 { inside = !inside; }
    }
    if inside { -d } else { d }
}

// ---- rust: value noise from a hash ----
fn hash(x: i32, y: i32, s: i32) -> f32 {
    let mut h = (x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ s.wrapping_mul(1274126177)) as u32;
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}
fn noise(x: f32, y: f32, s: i32) -> f32 {
    let (i, j) = (x.floor(), y.floor());
    let (u, v) = (step(0.0, 1.0, x - i), step(0.0, 1.0, y - j));
    let (i, j) = (i as i32, j as i32);
    let (a, b) = (hash(i, j, s), hash(i, j + 1, s));
    let top = a + (hash(i + 1, j, s) - a) * u;
    let bot = b + (hash(i + 1, j + 1, s) - b) * u;
    top + (bot - top) * v
}
fn fbm(mut x: f32, mut y: f32, s: i32) -> f32 {
    let (mut sum, mut a) = (0.0, 0.5);
    for i in 0..5 { sum += a * noise(x, y, s + i); a *= 0.55; let t = x; x = x * 1.7 + y * 1.1 + 3.7; y = y * 1.7 - t * 1.1 + 1.3; }
    sum / 1.055
}

/// The colors of the iron, from dark (0) to light (1).
fn rust(v: f32) -> C {
    const RUST: [u32; 6] = [0x3a150c, 0x6e2610, 0xa03c12, 0xc55518, 0xde7a2c, 0xeca55a];
    let w = (v * 5.0).clamp(0.0, 4.999);
    mix(hex(RUST[w as usize]), hex(RUST[w as usize + 1]), w.fract())
}

/// Distance to the lit stencil. `g` is the drawing: 16, 32 or 256 units wide; `k` = pixels per unit.
fn symbol(app: App, p: P, g: u32, k: f32) -> f32 {
    let s = |v: f32| (v * k).round() / k; // straight edges sit on whole pixels
    let r = |x0: f32, y0: f32, x1: f32, y1: f32, c: f32| rect(p, s(x0), s(y0), s(x1), s(y1), c);
    let mirror = |f: &dyn Fn(P) -> f32, w: f32| f(p).min(f((w - p.0, p.1)));
    match (app, g) {
        // a folder and a close button
        (App::Logo, 16) => r(4., 6., 8., 8., 0.).min(r(4., 7., 12., 12., 0.)).min(line(p, 1.1, &[(11.2, 1.6), (13.8, 4.2)])).min(line(p, 1.1, &[(13.8, 1.6), (11.2, 4.2)])),
        (App::Logo, 32) => r(8., 12., 15., 15., 0.8).min(r(8., 14., 24., 16., 0.)).min(r(8., 17., 24., 25., 0.8)).min(line(p, 1.9, &[(23., 4.2), (27., 8.2)])).min(line(p, 1.9, &[(27., 4.2), (23., 8.2)])),
        (App::Logo, _) => r(58., 88., 118., 118., 8.).min(r(58., 104., 200., 122., 6.)).min(r(58., 130., 200., 206., 9.)).min(line(p, 10., &[(200., 30.), (222., 52.)])).min(line(p, 10., &[(222., 30.), (200., 52.)])),
        // three sliders
        (App::ControlPanel, _) => {
            let (x0, x1, w, knob, rows): (f32, f32, f32, f32, [P; 3]) = match g {
                16 => (2., 14., 1., 1.9, [(5., 4.), (11., 8.), (7., 12.)]),
                32 => (5., 27., 2., 3.3, [(11., 8.), (21., 16.), (14., 24.)]),
                _ => (46., 210., 15., 23., [(94., 70.), (166., 128.), (114., 186.)]),
            };
            rows.iter().fold(f32::MAX, |d, &(x, y)| d.min(r(x0, y - w / 2., x1, y + w / 2., w / 2.)).min(circle(p, x, y, knob)))
        }
        // plugins (`OneDrive` has no plate: see `cloud`)
        (App::OneDrive | App::Cloud, 16) => circle(p, 6.5, 7., 3.4).min(circle(p, 10.6, 8.2, 2.6)).min(r(2., 8., 14., 12., 2.)),
        (App::OneDrive | App::Cloud, 32) => circle(p, 13., 13.5, 6.6).min(circle(p, 21., 16., 5.2)).min(r(5., 16., 27., 24., 4.)),
        (App::OneDrive | App::Cloud, _) => circle(p, 104., 110., 50.).min(circle(p, 168., 130., 40.)).min(r(42., 124., 214., 192., 34.)),
        (App::Calendar, 16) => [5., 7.5, 10.].iter().fold(r(3., 3., 13., 6., 0.3).min(r(3., 7., 13., 13., 0.3)), |d, &x| d.max(-rect(p, x, 9., x + 1.2, 11., 0.))),
        (App::Calendar, _) => {
            let (head, page, x0, y0, dx, dy, w, h, c) = if g == 32 { ([6., 6., 26., 11.], [6., 13., 26., 27.], 9., 16., 5.5, 5., 3., 3., 0.5) } else { ([52., 54., 204., 92.], [52., 106., 204., 204.], 74., 126., 42., 36., 24., 22., 4.) };
            let mut d = r(head[0], head[1], head[2], head[3], c * 2.).min(r(page[0], page[1], page[2], page[3], c * 2.));
            for i in 0..3 { for j in 0..2 {
                let (x, y) = (x0 + dx * i as f32, y0 + dy * j as f32);
                d = d.max(-rect(p, x, y, x + w, y + h, c));
            } }
            d
        }
        (App::CalendarPanes, _) => {
            let (head, xs, ys, c): ([f32; 4], [f32; 4], [f32; 4], f32) = match g {
                16 => ([3., 3., 13., 6.], [3., 7., 9., 13.], [7., 9., 11., 13.], 0.),
                32 => ([6., 6., 26., 11.], [6., 15., 17., 26.], [13., 19., 21., 27.], 0.8),
                _ => ([52., 54., 204., 92.], [52., 121., 135., 204.], [106., 148., 162., 204.], 7.),
            };
            let mut d = r(head[0], head[1], head[2], head[3], c);
            for i in [0, 2] { for j in [0, 2] { d = d.min(r(xs[i], ys[j], xs[i + 1], ys[j + 1], c)); } }
            d
        }
        (App::Explorer, 16) => r(3., 3., 7., 6., 0.3).min(r(3., 5., 13., 12., 0.3)),
        (App::Explorer, 32) => r(6., 7., 14., 11., 1.).min(r(6., 9., 26., 12., 0.8)).min(r(6., 13., 26., 25., 1.4)),
        (App::Explorer, _) => r(48., 66., 120., 100., 10.).min(r(48., 84., 208., 104., 8.)).min(r(48., 113., 208., 192., 10.)),
        (App::Tasks, 16) => line(p, 1.6, &[(2., 8.5), (4.6, 8.5), (6.4, 3.8), (9.4, 12.6), (11.2, 8.5), (14., 8.5)]),
        (App::Tasks, 32) => line(p, 2.7, &[(5., 16.5), (9.6, 16.5), (13., 7.4), (18.6, 25.4), (21.8, 14.4), (23.2, 16.5), (27., 16.5)]),
        (App::Tasks, _) => line(p, 18., &[(44., 136.), (84., 136.), (108., 68.), (143., 194.), (168., 120.), (180., 136.), (212., 136.)]),
        (App::Paint, 16) => line(p, 2.1, &[(12.4, 3.6), (8.9, 7.1)]).min(poly(p, &[(6.2, 7.4), (8.6, 9.8), (7.4, 12.2), (5.2, 13.2), (2.4, 13.4), (3.6, 11.6), (4.0, 9.2)])),
        (App::Paint, 32) => line(p, 3.8, &[(25., 7.), (17.6, 14.4)]).min(poly(p, &[(12.6, 14.4), (17.6, 19.4), (16.4, 23.2), (12.8, 25.8), (8.4, 26.6), (4.8, 26.2), (7.2, 23.4), (7.8, 19.4), (9.8, 16.)])),
        (App::Paint, _) => line(p, 26., &[(194., 62.), (139., 117.)]).min(poly(p, &[(121., 115.), (141., 135.), (137., 155.), (122., 173.), (98., 184.), (70., 187.), (45., 183.), (61., 169.), (67., 148.), (78., 129.), (98., 117.)]) - 2.),
        (App::Photos, 16) => poly(p, &[(2., 13.), (5.5, 6.), (8.5, 11.8), (10.8, 8.2), (14., 13.)]).min(circle(p, 11.5, 4.5, 1.6)),
        (App::Photos, 32) => poly(p, &[(4.6, 25.), (12.4, 11.6), (17.4, 19.6), (21., 15.4), (27.4, 25.)]).min(circle(p, 22.5, 9., 2.9)),
        (App::Photos, _) => poly(p, &[(49., 188.), (100., 100.), (133., 152.), (156., 122.), (207., 188.)]).min(circle(p, 172., 80., 18.)) - 2.,
        (App::Calc, _) => {
            let (bar, x0, y0, dx, dy, w, h, c) = match g {
                16 => ([4., 3., 12., 6.], 4., 7., 3., 3., 2., 2., 0.),
                32 => ([7., 6., 25., 11.], 7., 13., 7., 5., 4., 3., 0.5),
                _ => ([74., 54., 182., 92.], 74., 106., 39., 33., 30., 25., 5.),
            };
            let mut d = r(bar[0], bar[1], bar[2], bar[3], c);
            for i in 0..3 { for j in 0..if g == 16 { 2 } else { 3 } {
                let (x, y) = (x0 + dx * i as f32, y0 + dy * j as f32);
                d = d.min(r(x, y, x + w, y + h, c));
            } }
            d
        }
        // lines of writing, and a caret after the last one
        (App::Notepad, _) => {
            let (x0, w, c, ys, ends, caret): (f32, f32, f32, [f32; 4], [f32; 4], [f32; 4]) = match g {
                16 => (3., 1., 0., [3., 6., 9., 12.], [13., 11., 13., 7.], [9., 11., 10., 14.]),
                32 => (6., 2.4, 0.8, [6.5, 12., 17.5, 23.], [26., 21., 26., 14.], [17., 21.2, 19., 27.2]),
                _ => (54., 17., 7., [60., 98., 136., 174.], [202., 166., 202., 112.], [132., 162., 146., 204.]),
            };
            (0..4).fold(r(caret[0], caret[1], caret[2], caret[3], 0.), |d, i| d.min(r(x0, ys[i], ends[i], ys[i] + w, c)))
        }
        (App::Camera, 16) => r(2., 5., 14., 13., 0.6).min(r(6., 3., 10., 6., 0.3)).max(-circle(p, 8., 9., 2.9)).min(circle(p, 8., 9., 1.45)),
        (App::Camera, 32) => r(5., 10., 27., 25., 2.2).min(r(12., 7., 20., 11., 1.)).max(-circle(p, 16., 17.5, 5.7)).min(circle(p, 16., 17.5, 3.3)),
        (App::Camera, _) => r(48., 90., 208., 188., 13.).min(poly(p, &[(92., 92.), (106., 66.), (150., 66.), (164., 92.)])).max(-circle(p, 128., 139., 35.)).min(circle(p, 128., 139., 22.)),
        (App::Snip, 16) => mirror(&|q| line(q, 1.5, &[(4.6, 2.8), (10.2, 10.)]).min(circle(q, 11.4, 11.6, 2.3)).max(-circle(q, 11.4, 11.6, 0.95)), 16.),
        (App::Snip, 32) => { let f = |q: P| line(q, 2.7, &[(9., 5.6), (20.4, 20.4)]).min(circle(q, 21.8, 22.8, 4.2)); mirror(&f, 32.).max(-circle(p, 21.8, 22.8, 1.8)).max(-circle(p, 10.2, 22.8, 1.8)) }
        (App::Snip, _) => { let f = |q: P| line(q, 17., &[(84., 58.), (156., 158.)]).min(circle(q, 167., 175., 26.)); mirror(&f, 256.).max(-circle(p, 167., 175., 11.)).max(-circle(p, 89., 175., 11.)) }
        (App::Vm | App::VmLine | App::Phone | App::PhoneLine | App::Battery | App::BatteryLine | App::Widgets | App::WidgetsLine | App::Music | App::MusicLine | App::Mouse | App::MouseLine | App::Keys | App::KeysLine | App::Headset | App::HeadsetLine | App::Dial | App::DialLine, _) => f32::MAX, // see `vm`, `phone`, `battery`, `widgets`, `music`, `mouse`, `keys`, `headset` and `dial`
    }
}

/// One point of an icon of n pixels: x, y in 0..n. Returns red, green, blue, alpha.
fn forged(app: App, x: f32, y: f32, n: u32) -> [f32; 4] {
    let g = if n <= 24 { 16 } else if n <= 64 { 32 } else { 256 };
    let k = n as f32 / g as f32;
    let p = (x / k, y / k);
    let big = g == 256;
    let u = g as f32 / 256.0; // sizes below are given for a 256 grid
    let (m, rad) = match g { 16 => (0.0, 3.2), 32 => (1.0, 6.0), _ => (8.0, 44.0) };
    let plate = |q: P| rect(q, m, m, g as f32 - m, g as f32 - m, rad);
    let d = plate(p);
    if d > 0.0 { return [0.0; 4]; }
    // rust, calmer the smaller the icon
    let (f, amp, bump) = match n { 0..=24 => (5., 0.18, 0.), 25..=40 => (7., 0.42, 0.), 41..=64 => (8., 0.62, 0.25), _ => (13., 0.72, 0.42) };
    let seed = 40 + app as i32 * 7;
    let tex = |q: P| fbm(q.0 / g as f32 * f + fbm(q.0 / g as f32 * 6., q.1 / g as f32 * 6., 9) * 0.8, q.1 / g as f32 * f, seed);
    let t = tex(p);
    let speck = if big { (fbm(p.0 / 5.0, p.1 / 5.0, seed + 50) - 0.5) * 0.34 } else { 0.0 };
    let v = if big { 0.40 } else { 0.42 } + speck + (t - 0.5) * 1.9 * amp - 0.10 * (p.1 / g as f32 - 0.5);
    let mut c = rust(v);
    if bump > 0.0 { let e = 1.0 / k; c = mul(c, 1.0 + bump * 5.0 * (t - tex((p.0 - e * 0.7, p.1 - e)))); }
    if big { // a few pits
        let q = noise(p.0 / 9.0, p.1 / 9.0, seed + 90) * 0.6 + noise(p.0 / 4.0, p.1 / 4.0, seed + 91) * 0.4;
        c = mul(c, 1.0 - 0.55 * step(0.76, 0.84, q));
    }
    // forged edge: light from the upper left
    let bw = match g { 16 => 1.1, 32 => 1.7 / k.max(1.0).sqrt(), _ => 11.0 };
    let e = 0.02 * bw;
    let nx = (plate((p.0 + e, p.1)) - plate((p.0 - e, p.1))) / (2.0 * e);
    let ny = (plate((p.0, p.1 + e)) - plate((p.0, p.1 - e))) / (2.0 * e);
    let edge = 1.0 - step(0.0, bw, -d);
    let light = -(nx * 0.38 + ny * 0.92);
    c = if light > 0.0 { mix(c, hex(0xf0b071), edge * light * 0.62) } else { mix(c, hex(0x260e08), edge * -light * 0.72) };
    if big {
        c = mul(c, 1.0 - 0.45 * (-((-d - 15.0) / 3.0).powi(2)).exp()); // groove inside the edge
        for (a, b) in [(34., 34.), (222., 34.), (34., 222.), (222., 222.)] {
            let q = circle(p, a, b, 6.5);
            if q < 0.0 { let l = ((a - p.0) * 0.4 + (b - p.1) * 0.9) / 6.5; c = mix(hex(0x7a3516), if l > 0. { hex(0xf0b478) } else { hex(0x2a0f08) }, l.abs() * 0.8); }
            else { c = mul(c, 1.0 - 0.5 * (-q / 2.5).exp()); }
        }
    }
    let s = symbol(app, p, g, k);
    // light from inside on the metal, and a worn, lit lip round the cut
    if s > 0.0 {
        let q = s / u;
        let near = if g == 16 { 0.35 * (-q / 22.).exp() } else { 0.62 * (-q / 15.).exp() + 0.22 * (-q / 50.).exp() };
        c = mix(c, hex(0xff8424), near);
        if big { c = mix(c, hex(0xffc27a), 0.55 * (-((q - 2.) / 1.7).powi(2)).exp()); }
        // dark hairline that keeps the shape crisp on the small ones
        if g == 32 { c = mix(c, hex(0x5a200c), 0.45 * (-(s * k / 0.9).powi(2)).exp()); }
        return [c[0], c[1], c[2], 1.0];
    }
    let depth = -s / u;
    let mut l = if big { mix(hex(0xff9c2a), hex(0xffe09a), step(-3.0, 13.0, depth)) }
    else { mix(hex(0xffd27a), hex(0xffe6a8), p.1 / g as f32) };
    // thickness of the plate, seen at the upper edge of each cut
    let cut = match g { 16 => 0.0, 32 => 1.0 / k * if n >= 48 { 1.4 } else { 0.8 }, _ => 7.0 };
    if cut > 0.0 {
        let above = symbol(app, (p.0 - cut * 0.3, p.1 - cut), g, k);
        if above > 0.0 { l = mix(hex(0xe0691a), hex(0x8f300a), if big { step(0.0, cut, above) } else { 0.25 }); }
    }
    [l[0], l[1], l[2], 1.0]
}

/// The logo: the iron window, still under its paint on the left.
fn logo(x: f32, y: f32, n: u32) -> [f32; 4] {
    let g = if n <= 24 { 16 } else if n <= 64 { 32 } else { 256 };
    let k = n as f32 / g as f32;
    let (big, p) = (g == 256, (x / k, y / k));
    let iron = forged(App::Logo, x, y, n);
    if iron[3] == 0.0 { return iron; }
    // where the paint ends, on the 256 grid
    let q = (p.0 * 256.0 / g as f32, p.1 * 256.0 / g as f32);
    let edge = 172.0 - 68.0 * q.1 / 256.0 + match g {
        16 => 0.0,
        32 => (noise(q.1 / 30.0, 3.5, 5) - 0.5) * 46.0,
        _ => (noise(q.1 / 34.0, 3.5, 5) - 0.5) * 46.0 + (noise(q.1 / 11.0, 1.5, 6) - 0.5) * 16.0 + (noise(q.1 / 4.0, 7.5, 7) - 0.5) * 5.0,
    };
    let s = q.0 - edge;
    let primer = match g { 16 => 0.0, 32 => 9.0, _ => 7.0 + 5.0 * noise(q.1 / 9.0, 2.5, 8) };
    if s > 0.0 {
        // the paint throws a shadow on the iron
        let c = mul([iron[0], iron[1], iron[2]], 1.0 - if g == 16 { 0.0 } else { 0.55 * (-s / if big { 6.0 } else { 9.0 }).exp() });
        return [c[0], c[1], c[2], 1.0];
    }
    if s > -primer {
        let c = mix(hex(0xfffaf0), hex(0xd9cdbb), if big { -s / primer } else { 0.0 });
        return [c[0], c[1], c[2], 1.0];
    }
    // enamel: a teal frame and title bar round a cream page with a folder
    let page = match g { 16 => rect(p, 1., 5., 20., 14., 0.), 32 => rect(p, 4., 10., 40., 28., 2.), _ => rect(p, 26., 62., 300., 230., 18.) };
    let part = |f: &dyn Fn(P) -> f32| f(p) <= 0.0;
    let (back, front): (&dyn Fn(P) -> f32, &dyn Fn(P) -> f32) = match g {
        16 => (&|p| rect(p, 4., 6., 8., 9., 0.), &|p| rect(p, 4., 8., 12., 12., 0.)),
        32 => (&|p| rect(p, 8., 12., 15., 17., 0.8).min(rect(p, 8., 14., 24., 18., 0.8)), &|p| rect(p, 8., 17., 24., 25., 0.8)),
        _ => (&|p| rect(p, 58., 88., 118., 126., 8.).min(rect(p, 58., 104., 200., 150., 8.)), &|p| rect(p, 58., 130., 200., 206., 9.)),
    };
    let down = q.1 / 256.0;
    let mut c = if part(front) { mix(hex(0x3aa0a8), hex(0x2b8089), (down - 0.45) * 2.5) }
        else if part(back) { hex(0x1d5f67) }
        else if page <= 0.0 { hex(0xf8f0e1) }
        else { mix(hex(0x3ba3ac), hex(0x267a84), down) };
    if big {
        // soft relief: the page sits lower than the frame, the folder higher than the page
        if page <= 0.0 && !part(front) && !part(back) {
            c = mul(c, 1.0 - 0.22 * (page / 5.0).exp() - 0.25 * (-back((p.0 - 3.0, p.1 - 5.0)).min(front((p.0 - 3.0, p.1 - 5.0))).max(0.0) / 5.0).exp());
        }
        if part(front) && !part(&|p| front((p.0, p.1 - 3.0))) { c = mix(c, hex(0xffffff), 0.35); }
        let rim = rect(p, 8., 8., 248., 248., 44.);
        c = if q.1 < 128.0 { mix(c, hex(0xffffff), 0.5 * (-((rim + 5.0) / 2.5).powi(2)).exp()) } else { mul(c, 1.0 - 0.4 * (rim / 6.0).exp()) };
        // cracks, with the light of the inside in them
        for (w, pts) in [(3.2, [(-2., 96.), (-20., 84.), (-34., 92.), (-52., 78.)]), (2.6, [(-20., 84.), (-26., 64.), (-22., 44.), (-34., 26.)]), (3.2, [(-2., 168.), (-22., 160.), (-36., 172.), (-58., 164.)]), (2.4, [(-36., 172.), (-40., 192.), (-54., 204.), (-52., 222.)])] {
            // placed from the middle line of the edge, which they start at
            let at = |(x, y): P| (172.0 - 68.0 * y / 256.0 + x + (noise(y / 34.0, 3.5, 5) - 0.5) * 46.0, y);
            let path = pts.map(at);
            let bend = ((noise(q.0 / 6.0, q.1 / 6.0, 21) - 0.5) * 5.0, (noise(q.0 / 6.0, q.1 / 6.0, 22) - 0.5) * 5.0);
            let d = line((p.0 + bend.0, p.1 + bend.1), 0.0, &path);
            c = mix(c, hex(0xffa63c), 0.35 * (-d / 5.0).exp());
            if d < w / 2.0 { c = mix(hex(0xffd27a), hex(0xe8751c), d / (w / 2.0)); }
        }
    }
    [c[0], c[1], c[2], 1.0]
}

/// The cloud of the OneDrive plugins: blue enamel in layers, and iron where it came off.
fn cloud(x: f32, y: f32, n: u32) -> [f32; 4] {
    let (small, big) = (n <= 24, n > 64);
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let (x0, x1) = if small { (0., 256.) } else { (8., 248.) }; // whole pixels
    let back = |p: P| circle(p, 104., 106., 58.);
    let right = |p: P| circle(p, 176., 132., 48.);
    let base = |p: P| rect(p, x0, 122., 150., 208., 43.).min(rect(p, 96., 142., x1, 208., 33.));
    let body = |p: P| back(p).min(right(p)).min(base(p));
    let d = body(p);
    if d > 0.0 { return [0.0; 4]; }
    // each layer throws a shadow on those behind it
    let front = base(p).min(right(p)).max(circle(p, 196., 246., 112.));
    let mut c = hex(0x0d5aa8);
    for (m, top, bottom, y0, y1) in [(back(p), 0x1a6fc4, 0x0b529c, 52., 168.), (right(p), 0x2f96e6, 0x1673c8, 84., 180.), (base(p), 0x3aa7f0, 0x1f86dc, 122., 206.), (front, 0x62c6fb, 0x35a4ee, 134., 206.)] {
        if m <= 0.0 { c = mix(hex(top), hex(bottom), (p.1 - y0) / (y1 - y0)); }
        else if !small { c = mul(c, 1.0 - 0.38 * (-m / 9.0).exp()); }
    }
    // where the paint ends
    let edge = 252.0 - 0.78 * p.1 + if small { 72.0 } else { 66.0 + (noise(p.1 / 30.0, 3.5, 5) - 0.5) * 46.0 }
        + if big { (noise(p.1 / 11.0, 1.5, 6) - 0.5) * 18.0 + (noise(p.1 / 4.0, 7.5, 7) - 0.5) * 6.0 } else { 0.0 };
    let s = p.0 - edge;
    let primer = if small { 0.0 } else { 7.0 + 5.0 * noise(p.1 / 9.0, 2.5, 8) };
    let iron = s > 0.0;
    if iron {
        let (f, amp) = if big { (13., 0.72) } else { (7., 0.42) };
        let t = fbm(p.0 / 256. * f + fbm(p.0 / 256. * 6., p.1 / 256. * 6., 9) * 0.8, p.1 / 256. * f, 180);
        let speck = if big { (fbm(p.0 / 5.0, p.1 / 5.0, 230) - 0.5) * 0.34 } else { 0.0 };
        c = rust(0.42 + speck + (t - 0.5) * 1.9 * amp);
        if big { c = mul(c, 1.0 - 0.55 * step(0.76, 0.84, noise(p.0 / 9.0, p.1 / 9.0, 270) * 0.6 + noise(p.0 / 4.0, p.1 / 4.0, 271) * 0.4)); }
        if !small { c = mul(c, 1.0 - 0.55 * (-s / 8.0).exp()); } // under the edge of the paint
    } else if s > -primer {
        c = hex(0xfffaf0);
    }
    // light from the upper left on the rim
    let e = 0.5;
    let nx = body((p.0 + e, p.1)) - body((p.0 - e, p.1));
    let ny = body((p.0, p.1 + e)) - body((p.0, p.1 - e));
    let rim = 1.0 - step(0.0, if small { 18.0 } else if big { 9.0 } else { 13.0 }, -d);
    let light = -(nx * 0.38 + ny * 0.92);
    let a = if small { 0.35 } else { 0.6 };
    c = if light > 0.0 { mix(c, hex(if iron { 0xf0b071 } else { 0xd8f1ff }), rim * light * a) } else { mix(c, hex(if iron { 0x260e08 } else { 0x06305e }), rim * -light * (a + 0.1)) };
    [c[0], c[1], c[2], 1.0]
}

/// How far a point is from the letters V and M, each in its box (left, top, right, bottom), with lines `w` thick.
fn vm_letters(p: P, w: f32, v: [f32; 4], m: [f32; 4]) -> f32 {
    let h = w / 2.0;
    // (longer than the letter, and cut off flat)
    let letter = |y0: f32, y1: f32, pts: &[P]| line(p, w, pts).max(y0 - p.1).max(p.1 - y1);
    let [x0, y0, x1, y1] = v;
    let v = letter(y0, y1, &[(x0 + h - w * 0.33, y0 - w), ((x0 + x1) / 2., y1 - h * 0.9), (x1 - h + w * 0.33, y0 - w)]);
    let [x0, y0, x1, y1] = m;
    v.min(letter(y0, y1, &[(x0 + h, y1 + w), (x0 + h, y0 + h * 0.9), ((x0 + x1) / 2., y0 + (y1 - y0) * 0.68), (x1 - h, y0 + h * 0.9), (x1 - h, y1 + w)]))
}
/// The same badge without colors: a frame and the letters, white. The taskbar draws it in the color of its text.
fn vm_line(x: f32, y: f32, n: u32) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let m = if n <= 24 { 0. } else { 8. };
    let plate = rect(p, m, m, 256. - m, 256. - m, 44.);
    let letters = vm_letters(p, s(26.).max(1.6 / k), [56., 32., 200., 120.].map(s), [56., 136., 200., 224.].map(s));
    if letters < 0.0 || (plate < 0.0 && plate > -s(16.).max(1.0 / k)) { [1.0; 4] } else { [0.0; 4] }
}
/// The badge of the Voicemeeter plugin: V over M, on two plain colors. It is also on the taskbar, 16 pixels wide,
/// so there is no iron here and the letters sit on whole pixels.
fn vm(x: f32, y: f32, n: u32) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let m = if n <= 24 { 0. } else { 8. };
    if rect(p, m, m, 256. - m, 256. - m, 44.) > 0.0 { return [0.0; 4]; }
    let letters = vm_letters(p, s(34.).max(1.6 / k), [60., 18., 196., 112.].map(s), [48., 144., 208., 238.].map(s));
    let c = if letters < 0.0 { [1.0; 3] } else if p.1 < s(128.) { hex(0xf4482c) } else { hex(0x34495c) };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the Phone Link plugin on the taskbar: the outline of a phone, white, drawn in the color of the text.
fn phone_line(x: f32, y: f32, n: u32) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let w = s(18.).max(1.0 / k);
    let body = rect(p, s(64.), s(16.), 256. - s(64.), 256. - s(16.), 34.);
    // (the line to swipe on, on whole pixels)
    let y0 = 256. - s(16.) - w - s(30.).max(2.0 / k);
    let bar = rect(p, s(104.), y0, 256. - s(104.), y0 + s(14.).max(1.0 / k), 0.);
    if (body < 0.0 && body > -w) || bar < 0.0 { [1.0; 4] } else { [0.0; 4] }
}
/// The same phone in color: a dark edge around a lit screen with a message on it.
fn phone(x: f32, y: f32, n: u32) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let (l, t) = (s(52.), if n <= 24 { 0. } else { 8. });
    let body = rect(p, l, t, 256. - l, 256. - t, 36.);
    if body > 0.0 { return [0.0; 4]; }
    let w = s(16.).max(1.0 / k);
    let c = if body > -w { hex(0x26323d) } else {
        let bubble = rect(p, s(84.), s(76.), 256. - s(84.), s(142.), 18.).min(poly(p, &[(98., 134.), (98., 172.), (136., 134.)]));
        if bubble < 0.0 { [1.0; 3] } else { mix(hex(0x35c3f0), hex(0x2b62d9), p.1 / 256.) }
    };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the Battery Monitor plugin: a battery standing up, three quarters full. Without color it is the
/// outline, white, drawn in the color of the text.
fn battery(x: f32, y: f32, n: u32, color: bool) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let w = s(20.).max(1.0 / k);
    let (l, t, b) = (s(56.), s(34.), 256. - s(8.));
    let body = rect(p, l, t, 256. - l, b, 30.);
    let tip = rect(p, s(100.), s(6.), 256. - s(100.), t, 6.);
    let gap = w + s(14.).max(1.0 / k);
    let level = rect(p, l + gap, s(100.), 256. - l - gap, b - gap, 8.);
    let edge = (body < 0.0 && body > -w) || tip < 0.0;
    if !color { return if edge || level < 0.0 { [1.0; 4] } else { [0.0; 4] }; }
    let c = if level < 0.0 { mix(hex(0x6fdc6a), hex(0x1f9d46), (p.1 - 90.) / 150.) } else if edge { hex(0x8b98a3) } else if body < 0.0 { hex(0x1d262e) } else { return [0.0; 4] };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the Widgets plugin: a clock and three small tiles. Without color it is the outline, white, drawn in the
/// color of the text.
fn widgets(x: f32, y: f32, n: u32, color: bool) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let w = s(18.).max(1.0 / k);
    let (a, b, c) = (s(16.), s(118.), s(138.));
    let tile = |l: f32, t: f32| rect(p, l, t, l + b - a, t + b - a, 22.);
    let mid = (a + b) / 2.;
    let face = circle(p, mid, mid, (b - a) / 2.);
    let hands = line(p, w * 0.8, &[(mid, mid - 30.), (mid, mid), (mid + 24., mid)]);
    let tiles = [(tile(c, a), 0x6fdc6a, 0x1f9d46), (tile(a, c), 0xffc24b, 0xf07f13), (tile(c, c), 0x62c6fb, 0x1f7fd6)];
    if !color {
        let ring = |v: f32| v < 0.0 && v > -w;
        return if ring(face) || hands < 0.0 || tiles.iter().any(|t| ring(t.0)) { [1.0; 4] } else { [0.0; 4] };
    }
    let c = if hands < 0.0 { hex(0x1d262e) } else if face < -w { hex(0xf6f8fa) } else if face < 0.0 { hex(0x5b6b78) } else {
        match tiles.iter().find(|t| t.0 < 0.0) {
            Some((_, top, bottom)) => mix(hex(*top), hex(*bottom), (p.1 % 122.) / 122.),
            None => return [0.0; 4],
        }
    };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the Spotify plugin: two notes on a dark tile (nothing of Spotify's). Without color only the notes, larger
/// and white, drawn in the color of the text.
fn music(x: f32, y: f32, n: u32, color: bool) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    // (the notes are drawn to fill the square, and are smaller on the tile)
    let q = if color { ((p.0 - 128.) / 0.68 + 128., (p.1 - 128.) / 0.68 + 128.) } else { p };
    let w = if n <= 24 { 26. } else { 20. };
    let (l, r) = (84., 226.);
    let heads = circle(q, l - 32., 204., 38.).min(circle(q, r - 32., 180., 38.));
    let stems = rect(q, l - w + 6., 52., l + 6., 204., 0.).min(rect(q, r - w + 6., 28., r + 6., 180., 0.));
    let beam = poly(q, &[(l - w + 6., 44.), (r + 6., 14.), (r + 6., 62.), (l - w + 6., 92.)]);
    let notes = heads.min(stems).min(beam);
    if !color { return if notes < 0.0 { [1.0; 4] } else { [0.0; 4] }; }
    let m = if n <= 24 { 0. } else { 8. };
    if rect(p, m, m, 256. - m, 256. - m, 52.) > 0.0 { return [0.0; 4]; }
    let c = if notes < 0.0 { mix(hex(0x6fdc6a), hex(0x1f9d46), (p.1 - 50.) / 150.) } else { hex(0x1d262e) };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the Logitech plugin: a mouse whose wheel is lit (nothing of Logitech's). Without color it is the outline,
/// white, drawn in the color of the text; the same goes for the next two.
fn mouse(x: f32, y: f32, n: u32, color: bool) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let w = s(20.).max(1.0 / k);
    let (l, t) = (s(52.), s(8.));
    let body = rect(p, l, t, 256. - l, 256. - t, 76.);
    let wheel = rect(p, 128. - w * 0.8, s(54.), 128. + w * 0.8, s(112.), w * 0.8);
    let edge = body < 0.0 && body > -w;
    if !color { return if edge || wheel < 0.0 { [1.0; 4] } else { [0.0; 4] }; }
    let c = if wheel < 0.0 { mix(hex(0x6fdc6a), hex(0x1f9d46), (p.1 - 54.) / 58.) } else if edge { hex(0x8b98a3) } else if body < 0.0 { hex(0x1d262e) } else { return [0.0; 4] };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the AULA plugin: a keyboard with keys of several colors.
fn keys(x: f32, y: f32, n: u32, color: bool) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let w = s(18.).max(1.0 / k);
    let (l, t) = (s(6.), s(50.));
    let body = rect(p, l, t, 256. - l, 256. - t, 26.);
    let edge = body < 0.0 && body > -w;
    // two rows of keys and the space bar
    let (side, gap) = (s(30.).max(1.0 / k), s(16.).max(1.0 / k));
    let first = 128. - 2. * side - 1.5 * gap;
    let row = |i: i32| s(82.) + i as f32 * (side + gap * 0.6);
    let mut lit = None;
    for i in 0..4 {
        let kx = first + i as f32 * (side + gap);
        for j in 0..2 {
            if rect(p, kx, row(j), kx + side, row(j) + side * 0.8, 4.) < 0.0 { lit = Some([0x6fdc6a, 0xffc24b, 0x62c6fb, 0xf0609a][((i + j) % 4) as usize]); }
        }
    }
    if rect(p, first + side, row(2), 256. - first - side, row(2) + side * 0.7, 4.) < 0.0 { lit = Some(0x6fdc6a); }
    if !color { return if edge || lit.is_some() { [1.0; 4] } else { [0.0; 4] }; }
    let c = match lit { Some(v) => hex(v), None if edge => hex(0x8b98a3), None if body < 0.0 => hex(0x1d262e), None => return [0.0; 4] };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the SteelSeries plugin: a headset with its microphone.
fn headset(x: f32, y: f32, n: u32, color: bool) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let s = |v: f32| (v * k).round() / k;
    let w = s(20.).max(1.0 / k);
    // the band: the upper half of a ring, and straight down to the ears
    let ring = circle(p, 128., 124., 104.).abs() - w / 2.;
    let band = if p.1 < 124. { ring } else { f32::MAX };
    let ear = |l: f32| rect(p, l, s(118.), l + s(50.), s(204.), 16.);
    let ears = ear(s(14.)).min(ear(256. - s(14.) - s(50.)));
    let arm = line(p, w * 0.8, &[(218., 200.), (206., 232.), (160., 236.)]);
    let tip = circle(p, 150., 236., 17.);
    if !color { return if band.min(ears).min(arm).min(tip) < 0.0 { [1.0; 4] } else { [0.0; 4] }; }
    let c = if ears < 0.0 { mix(hex(0x6fdc6a), hex(0x1f9d46), (p.1 - 118.) / 86.) } else if tip < 0.0 { hex(0x6fdc6a) } else if band.min(arm) < 0.0 { hex(0x5b6b78) } else { return [0.0; 4] };
    [c[0], c[1], c[2], 1.0]
}

/// The icon of the Focusrite plugin: a knob with its light around it, open below.
fn dial(x: f32, y: f32, n: u32, color: bool) -> [f32; 4] {
    let k = n as f32 / 256.0;
    let p = (x / k, y / k);
    let w = (24. * k).round().max(1.0) / k;
    let (cx, cy) = (128., 134.);
    let ring = circle(p, cx, cy, 108.).abs() - w / 2.;
    // from the lower left over the top to the lower right
    let open = p.1 - cy > (p.0 - cx).abs();
    let light = if open { f32::MAX } else { ring };
    let knob = circle(p, cx, cy, 72.);
    let mark = line(p, w, &[(150., 100.), (166., 76.)]);
    if !color {
        let edge = knob.abs() - w / 2.;
        return if light.min(edge).min(mark) < 0.0 { [1.0; 4] } else { [0.0; 4] };
    }
    let c = if light < 0.0 { if p.0 < 176. { mix(hex(0x6fdc6a), hex(0x1f9d46), p.1 / 256.) } else { hex(0x5b6b78) } } else if mark < 0.0 { [1.0; 3] } else if knob < 0.0 { mix(hex(0xd8323f), hex(0x8f1720), (p.1 - 62.) / 144.) } else { return [0.0; 4] };
    [c[0], c[1], c[2], 1.0]
}

/// An icon as rows of red, green, blue, alpha.
fn icon_pixels(app: App, n: u32) -> Vec<[u8; 4]> {
    let ss = if n >= 128 { 3 } else { 6 };
    let row = |y: u32| -> Vec<[u8; 4]> {
        (0..n).map(|x| {
            let mut acc = [0f32; 4];
            for i in 0..ss * ss {
                let at = |v: u32, i: u32| v as f32 + (i as f32 + 0.5) / ss as f32;
                let (px, py) = (at(x, i % ss), at(y, i / ss));
                let c = match app { App::Logo => logo(px, py, n), App::OneDrive => cloud(px, py, n), App::Vm => vm(px, py, n), App::VmLine => vm_line(px, py, n), App::Phone => phone(px, py, n), App::PhoneLine => phone_line(px, py, n), App::Battery => battery(px, py, n, true), App::BatteryLine => battery(px, py, n, false), App::Widgets => widgets(px, py, n, true), App::WidgetsLine => widgets(px, py, n, false), App::Music => music(px, py, n, true), App::MusicLine => music(px, py, n, false), App::Mouse => mouse(px, py, n, true), App::MouseLine => mouse(px, py, n, false), App::Keys => keys(px, py, n, true), App::KeysLine => keys(px, py, n, false), App::Headset => headset(px, py, n, true), App::HeadsetLine => headset(px, py, n, false), App::Dial => dial(px, py, n, true), App::DialLine => dial(px, py, n, false), _ => forged(app, px, py, n) };
                for q in 0..3 { acc[q] += c[q].clamp(0.0, 1.0) * c[3]; }
                acc[3] += c[3];
            }
            let c = |q: usize| if acc[3] > 0.0 { (acc[q] / acc[3] * 255.0 + 0.5) as u8 } else { 0 };
            [c(0), c(1), c(2), (acc[3] / (ss * ss) as f32 * 255.0 + 0.5) as u8]
        }).collect()
    };
    // build scripts run unoptimized: share the work
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get() as u32).min(n);
    std::thread::scope(|s| {
        let all: Vec<_> = (0..threads).map(|t| { let row = &row; s.spawn(move || (t..n).step_by(threads as usize).map(|y| (y, row(y))).collect::<Vec<_>>()) }).collect();
        let mut rows: Vec<_> = all.into_iter().flat_map(|t| t.join().unwrap()).collect();
        rows.sort_by_key(|r| r.0);
        rows.into_iter().flat_map(|r| r.1).collect()
    })
}

// ---- the .res ----
fn icon_dib(app: App, size: u32) -> Vec<u8> {
    let n = size as usize;
    let px = icon_pixels(app, size);
    let mut out = Vec::new();
    // BITMAPINFOHEADER: twice as high, for the mask below the picture
    for v in [40, size, size * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] { out.extend_from_slice(&v.to_le_bytes()); }
    for y in (0..n).rev() {
        for [r, g, b, a] in &px[y * n..(y + 1) * n] { out.extend_from_slice(&[*b, *g, *r, *a]); }
    }
    for y in (0..n).rev() {
        let mut row = vec![0u8; n.div_ceil(32) * 4];
        for x in 0..n { if px[y * n + x][3] == 0 { row[x / 8] |= 0x80 >> (x % 8); } }
        out.extend_from_slice(&row);
    }
    out
}

fn res_entry(buf: &mut Vec<u8>, ty: u16, name: u16, data: &[u8]) {
    for v in [data.len() as u32, 32, 0xFFFF | (ty as u32) << 16, 0xFFFF | (name as u32) << 16, 0, 0x1030 | 0x0409 << 16, 0, 0] { buf.extend_from_slice(&v.to_le_bytes()); }
    buf.extend_from_slice(data);
    buf.resize(buf.len().next_multiple_of(4), 0);
}

/// One block of a version resource; `kind` 1 = text.
fn version_block(key: &str, kind: u16, value_len: usize, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0, 0];
    b.extend_from_slice(&(value_len as u16).to_le_bytes());
    b.extend_from_slice(&kind.to_le_bytes());
    b.extend(key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    for part in std::iter::once(value).chain(children.iter().map(|c| c.as_slice())).filter(|p| !p.is_empty()) {
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend_from_slice(part);
    }
    let len = b.len() as u16;
    b[..2].copy_from_slice(&len.to_le_bytes());
    b
}

/// VERSIONINFO: the name Windows shows in Open with, Task Manager and administrator prompts
/// (without it, the file's name), and the version of the Cargo.toml.
fn version_info(name: &str) -> Vec<u8> {
    let (version, exe) = (std::env::var("CARGO_PKG_VERSION").unwrap(), std::env::var("CARGO_PKG_NAME").unwrap() + if std::env::var_os("RES_DLL").is_some() { ".dll" } else { ".exe" });
    let part = |k: &str| std::env::var(format!("CARGO_PKG_VERSION_{k}")).ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let (high, low) = (part("MAJOR") << 16 | part("MINOR"), part("PATCH") << 16);
    let prerelease = if version.contains('-') { 2 } else { 0 };
    let fixed: Vec<u8> = [0xFEEF_04BD, 0x1_0000, high, low, high, low, 0x3F, prerelease, 0x4_0004, 1, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes).collect();
    let text = |key: &str, v: &str| {
        let w: Vec<u16> = v.encode_utf16().chain([0]).collect();
        version_block(key, 1, w.len(), &w.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>(), &[])
    };
    let strings = [text("CompanyName", "Rustify My Windows"), text("FileDescription", name), text("FileVersion", &version), text("InternalName", name), text("OriginalFilename", &exe), text("ProductName", name), text("ProductVersion", &version)];
    let table = version_block("040904B0", 1, 0, &[], &strings);
    let translation = version_block("Translation", 0, 4, &[0x09, 0x04, 0xB0, 0x04], &[]);
    version_block("VS_VERSION_INFO", 0, fixed.len(), &fixed, &[version_block("StringFileInfo", 1, 0, &[], &[table]), version_block("VarFileInfo", 1, 0, &[], &[translation])])
}

/// A .res with the program's name and version, and these icons, each under its resource id.
fn app_res(name: &str, icons: &[(u16, App)]) -> Vec<u8> {
    const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
    let mut buf = vec![0, 0, 0, 0, 0x20, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0];
    buf.extend_from_slice(&[0u8; 16]);
    for &(group_id, app) in icons {
        let mut group = Vec::new();
        for v in [0u16, 1, SIZES.len() as u16] { group.extend_from_slice(&v.to_le_bytes()); }
        for (i, &s) in SIZES.iter().enumerate() {
            let dib = icon_dib(app, s);
            let id = group_id * 100 + i as u16;
            res_entry(&mut buf, 3, id, &dib);
            let side = if s >= 256 { 0u8 } else { s as u8 };
            group.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0]);
            group.extend_from_slice(&(dib.len() as u32).to_le_bytes());
            group.extend_from_slice(&id.to_le_bytes());
        }
        res_entry(&mut buf, 14, group_id, &group);
    }
    res_entry(&mut buf, 16, 1, &version_info(name));
    buf
}
