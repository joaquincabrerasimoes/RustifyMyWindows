//! The CPU meter: two dials, one for the processor and one for the memory, which has a needle for each thing the Task
//! Manager draws too: what is in use, what is committed and, in a virtual machine, what the host has given it.
use crate::panel::{Canvas, Font};
use crate::store::Widget;
use crate::win::Memory;
use std::f32::consts::TAU;

/// The dial goes from here to the same place at the other side, in turns from the top.
const HALF: f32 = 0.375;
const COMMITTED: &str = "#E8912D";
const FROM_HOST: &str = "#22A86B";

pub fn draw(w: &Widget, cpu: f32, m: &Memory) -> Canvas {
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    let part = |b: u64| b as f32 / m.all.max(1) as f32;
    let mut lines = vec![(tr!("In use"), m.used, "accent"), (tr!("Committed"), m.committed, COMMITTED)];
    lines.extend(m.from_host.map(|b| (tr!("Reserved from the host"), b, FROM_HOST)));
    let mut c = Canvas::new(236.0, 158.0 + 16.0 * lines.len() as f32).scale(w.size);
    dial(&mut c, (72.0, 70.0), 54.0, cpu, tr!("CPU"));
    // (what is committed can be more than all the memory, with the page file: its needle stays at the end)
    let more: Vec<(f32, &str)> = lines[1..].iter().map(|l| (part(l.1), l.2)).collect();
    needles(&mut c, (180.0, 82.0), 40.0, part(m.used), tr!("Memory"), &more);
    c.text([128.0, 128.0, 104.0, 16.0], &format!("{:.1} / {:.0} GB", gb(m.used), gb(m.all)), Font { size: 11.0, weight: 400, align: "center", color: "dim" });
    for (i, (name, bytes, color)) in lines.into_iter().enumerate() {
        let y = 149.0 + 16.0 * i as f32;
        c.disc((22.0, y + 8.0), 3.5, color);
        c.text([32.0, y, 136.0, 16.0], name, Font { size: 11.0, weight: 400, align: "left", color: "dim" });
        c.text([168.0, y, 54.0, 16.0], &format!("{:.1} GB", gb(bytes)), Font { size: 11.0, weight: 400, align: "right", color: "text" });
    }
    c
}
pub fn dial(c: &mut Canvas, at: (f32, f32), r: f32, value: f32, name: &str) {
    needles(c, at, r, value, name, &[]);
}
/// `more`: other needles, thinner, and their colors. With them the one of the value has the color of its arc.
fn needles(c: &mut Canvas, (x, y): (f32, f32), r: f32, value: f32, name: &str, more: &[(f32, &str)]) {
    let v = value.clamp(0.0, 1.0);
    let turn = -HALF + 2.0 * HALF * v;
    c.disc((x, y), r + 8.0, "card");
    c.arc((x, y), r, (-HALF, HALF), 7.0, "text/14");
    if v > 0.004 {
        c.arc((x, y), r, (-HALF, turn), 7.0, if v >= 0.9 { "danger" } else { "accent" });
    }
    for i in 0..=10 {
        let (s, o) = ((-HALF + 2.0 * HALF * i as f32 / 10.0) * TAU).sin_cos();
        let (a, b) = (r - 8.0, r - if i % 5 == 0 { 14.0 } else { 11.0 });
        c.line(&[(x + a * s, y - a * o), (x + b * s, y - b * o)], 1.0, "dim/70");
    }
    let far = r - 15.0;
    let mut needle = |v: f32, far: f32, width: f32, color: &str| {
        let (s, o) = ((-HALF + 2.0 * HALF * v.clamp(0.0, 1.0)) * TAU).sin_cos();
        c.line(&[(x - 6.0 * s, y + 6.0 * o), (x + far * s, y - far * o)], width, color);
    };
    for (v, color) in more {
        needle(*v, far + 3.0, 1.6, color);
    }
    needle(v, far, 2.2, if more.is_empty() { "text" } else { "accent" });
    c.disc((x, y), 3.6, "text");
    c.text([x - r, y + r * 0.42, 2.0 * r, r * 0.42], &format!("{:.0}%", v * 100.0), Font { size: r * 0.33, weight: 600, align: "center", color: "text" });
    c.text([x - r, y + r * 0.84, 2.0 * r, 14.0], name, Font { size: 11.0, weight: 400, align: "center", color: "dim" });
}
